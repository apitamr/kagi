//! The server's connections from its process list, and stopping one.

use std::time::Duration;

use kagi_core::{Activity, Error, Kill, Phase, Result};
use mysql::{Conn, prelude::Queryable as _};

use super::query_error;

/// Id, user, database, host, command, seconds, statement, whether it is this connection.
type ProcessRow = (u64, String, String, String, String, i64, String, i64);

/// Every connection the server shows this user, this one marked.
pub fn read(conn: &mut Conn) -> Result<Vec<Activity>> {
    let rows: Vec<ProcessRow> = conn
        .query(
            "SELECT ID, COALESCE(USER, ''), COALESCE(DB, ''), COALESCE(HOST, ''), \
                    COALESCE(COMMAND, ''), COALESCE(TIME, 0), COALESCE(INFO, ''), \
                    ID = CONNECTION_ID() \
             FROM information_schema.PROCESSLIST ORDER BY ID",
        )
        .map_err(query_error)?;
    Ok(rows
        .into_iter()
        .map(
            |(id, user, database, client, state, secs, query, own)| Activity {
                id: id.to_string(),
                user,
                database,
                client,
                phase: if state == "Sleep" || query.is_empty() {
                    Phase::Idle
                } else {
                    Phase::Running
                },
                state,
                running: u64::try_from(secs).ok().map(Duration::from_secs),
                query,
                own: own != 0,
            },
        )
        .collect())
}

/// Stops connection `id`'s statement (`KILL QUERY`), or the connection (`KILL`).
pub fn kill(conn: &mut Conn, id: &str, kill: Kill) -> Result<()> {
    // A number only: it goes into the statement as written.
    let id: u64 = id
        .parse()
        .map_err(|_| Error::Query(format!("\u{201c}{id}\u{201d} is no connection id.")))?;
    let sql = match kill {
        Kill::Query => format!("KILL QUERY {id}"),
        Kill::Session => format!("KILL {id}"),
    };
    conn.query_drop(sql).map_err(query_error)
}
