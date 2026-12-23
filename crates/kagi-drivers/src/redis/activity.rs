/*!
 * The server's clients from `CLIENT LIST`, and stopping one (`CLIENT UNBLOCK`,
 * `CLIENT KILL ID`).
 */

use std::time::Duration;

use kagi_core::{Activity, Error, Kill, Phase, Result};

/// The clients `list` (`CLIENT LIST`'s reply) names, `own` marked.
pub fn parse(list: &str, own: i64) -> Vec<Activity> {
    list.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let field = |key: &str| {
                line.split(' ')
                    .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
                    .unwrap_or_default()
            };
            let seconds = |key: &str| field(key).parse::<u64>().ok().map(Duration::from_secs);
            let idle = seconds("idle").unwrap_or_default();
            let blocked = field("flags").contains('b');
            let (state, phase) = if blocked {
                ("blocked", Phase::Blocked)
            } else if idle.is_zero() {
                ("active", Phase::Running)
            } else {
                ("idle", Phase::Idle)
            };
            Activity {
                id: field("id").to_owned(),
                user: field("user").to_owned(),
                database: format!("db{}", field("db")),
                client: field("addr").to_owned(),
                state: state.to_owned(),
                phase,
                /*
                 * A blocked command has waited as long as its client idles;
                 * Redis doesn't say how long a running command has run, and
                 * an idle client runs nothing.
                 */
                running: blocked.then_some(idle),
                query: field("cmd").to_owned(),
                own: field("id").parse::<i64>().is_ok_and(|id| id == own),
            }
        })
        .collect()
}

/// The command stopping client `id`'s blocked command, or the client.
pub fn kill_command(id: &str, kill: Kill) -> Result<redis::Cmd> {
    let id: i64 = id
        .parse()
        .map_err(|_| Error::Query(format!("\u{201c}{id}\u{201d} is no client id.")))?;
    let mut command = redis::cmd("CLIENT");
    match kill {
        Kill::Query => command.arg("UNBLOCK").arg(id),
        Kill::Session => command.arg("KILL").arg("ID").arg(id),
    };
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_list_lines_become_rows() {
        let list = "id=3 addr=127.0.0.1:5000 laddr=127.0.0.1:6379 fd=8 name= age=120 idle=0 flags=N db=0 sub=0 psub=0 cmd=client|list user=default\n\
                    id=7 addr=10.0.0.2:41000 fd=9 name=worker age=900 idle=30 flags=b db=2 cmd=blpop user=app\n";
        let rows = parse(list, 3);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].own && !rows[1].own);
        assert_eq!(rows[0].state, "active");
        assert_eq!(rows[0].running, None, "no time for a running command");
        assert_eq!(rows[1].state, "blocked");
        assert_eq!(rows[1].query, "blpop");
        assert_eq!(rows[1].database, "db2");
        assert_eq!(rows[1].running, Some(Duration::from_secs(30)));
        assert_eq!(rows[1].phase, Phase::Blocked);
        assert_eq!(parse("", 0), []);
    }

    #[test]
    fn only_a_number_is_killed() {
        assert!(kill_command("7", Kill::Session).is_ok());
        assert!(kill_command("7; FLUSHALL", Kill::Session).is_err());
    }
}
