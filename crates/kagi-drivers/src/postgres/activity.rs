/*!
 * The server's sessions (`pg_stat_activity`) and stopping one. `CockroachDB`
 * and `CrateDB` list theirs their own way; `CrateDB` shows no sessions, so a
 * statement stands for one.
 */

use std::time::Duration;

use kagi_core::{Activity, Error, Kill, Phase, Result};
use postgres::Client;

use super::{Server, query_error};

const POSTGRES_SESSIONS: &str = "SELECT pid::text, COALESCE(usename, ''), COALESCE(datname, ''), \
        COALESCE(client_addr::text, 'local'), COALESCE(state, ''), \
        EXTRACT(EPOCH FROM now() - COALESCE(query_start, backend_start))::float8, \
        COALESCE(query, ''), pid = pg_backend_pid() \
     FROM pg_stat_activity WHERE usename IS NOT NULL ORDER BY pid";

/// A session shows its last query while idle, with no time; it names no database.
const COCKROACH_SESSIONS: &str = "SELECT session_id, COALESCE(user_name, ''), '', \
        COALESCE(client_address, 'local'), \
        CASE WHEN COALESCE(active_queries, '') = '' THEN 'idle' ELSE 'active' END, \
        EXTRACT(EPOCH FROM now() - active_query_start)::float8, \
        COALESCE(NULLIF(active_queries, ''), last_active_query, ''), \
        session_id = current_setting('session_id') \
     FROM crdb_internal.cluster_sessions WHERE session_end IS NULL ORDER BY session_start";

/// This one (the list itself) is told by its text, after.
const CRATE_JOBS: &str = "SELECT id::text, COALESCE(username, ''), '', '', 'active', \
        (CAST(CURRENT_TIMESTAMP AS BIGINT) - CAST(started AS BIGINT)) / 1000.0, \
        COALESCE(stmt, ''), false \
     FROM sys.jobs ORDER BY started";

/// Every client session of the server, this one marked.
pub fn read(client: &mut Client, server: Server) -> Result<Vec<Activity>> {
    let sql = match server {
        Server::Postgres => POSTGRES_SESSIONS,
        Server::Cockroach => COCKROACH_SESSIONS,
        Server::Crate => CRATE_JOBS,
    };
    let rows = client.query(sql, &[]).map_err(query_error)?;
    Ok(rows
        .iter()
        .map(|row| {
            let state: String = row.get(4);
            Activity {
                id: row.get(0),
                user: row.get(1),
                database: row.get(2),
                client: row.get(3),
                // "idle in transaction" waits for the client too.
                phase: if state.is_empty() || state.starts_with("idle") {
                    Phase::Idle
                } else {
                    Phase::Running
                },
                state,
                running: row
                    .get::<_, Option<f64>>(5)
                    .filter(|secs| secs.is_finite() && *secs >= 0.0)
                    .map(Duration::from_secs_f64),
                own: row.get::<_, bool>(7)
                    || (server == Server::Crate && row.get::<_, &str>(6) == CRATE_JOBS),
                query: row.get(6),
            }
        })
        .collect())
}

/// Stops session `id`'s statement, or the session.
pub fn kill(client: &mut Client, server: Server, id: &str, kill: Kill) -> Result<()> {
    match server {
        Server::Cockroach => return kill_cockroach(client, id, kill),
        Server::Crate => return kill_crate(client, id, kill),
        Server::Postgres => {}
    }
    let pid: i32 = id
        .parse()
        .map_err(|_| Error::Query(format!("\u{201c}{id}\u{201d} is no session id.")))?;
    let sql = match kill {
        Kill::Query => "SELECT pg_cancel_backend($1)",
        Kill::Session => "SELECT pg_terminate_backend($1)",
    };
    let stopped: bool = client.query_one(sql, &[&pid]).map_err(query_error)?.get(0);
    if stopped {
        Ok(())
    } else {
        Err(Error::Query(
            "The server didn't stop it: it is gone, or not yours to stop.".into(),
        ))
    }
}

/// Session ids are hex text; stopping one that has ended does nothing.
fn kill_cockroach(client: &mut Client, id: &str, kill: Kill) -> Result<()> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Query(format!(
            "\u{201c}{id}\u{201d} is no session id."
        )));
    }
    let sql = match kill {
        Kill::Query => {
            "CANCEL QUERIES IF EXISTS \
             (SELECT query_id FROM crdb_internal.cluster_queries WHERE session_id = $1)"
        }
        Kill::Session => "CANCEL SESSION IF EXISTS $1",
    };
    client.execute(sql, &[&id]).map_err(query_error)?;
    Ok(())
}

/// A job's id is a UUID; it closes no connections.
fn kill_crate(client: &mut Client, id: &str, kill: Kill) -> Result<()> {
    if kill == Kill::Session {
        return Err(Error::Query(
            "CrateDB stops statements, not connections: stop the query instead.".into(),
        ));
    }
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err(Error::Query(format!("\u{201c}{id}\u{201d} is no job id.")));
    }
    // Its id is checked to be a UUID's characters, so it goes in quoted.
    client
        .batch_execute(&format!("KILL '{id}'"))
        .map_err(query_error)
}
