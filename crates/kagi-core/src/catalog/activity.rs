//! A server's sessions and running statements, as the Activity tab lists them.

use std::time::Duration;

/// One session (MongoDB: one operation) on the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Activity {
    /// What [`crate::Session::kill`] stops it by: a process, connection or operation id.
    pub id: String,
    /// Who it runs as.
    pub user: String,
    /// The database it is on, if the server says.
    pub database: String,
    /// Where it connects from.
    pub client: String,
    /// What it is doing, in the server's words (`active`, `Sleep`).
    pub state: String,
    /// What that comes to, whatever the server's words.
    pub phase: Phase,
    /// How long its statement (or, idle, the session) has run, if known.
    pub running: Option<Duration>,
    /// The statement, or the last one; empty for none.
    pub query: String,
    /// Whether it is the session reading the list, which isn't stopped.
    pub own: bool,
}

/// Where a session is, whatever its server calls it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Phase {
    /// It runs a statement.
    Running,
    /// Its command waits for data (a blocked list pop), which a cancel ends.
    Blocked,
    /// It waits for the client (PostgreSQL's idle in transaction too).
    #[default]
    Idle,
}

/// How much of a session a kill stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kill {
    /// Its running statement; the session stays.
    Query,
    /// The whole session: its connection is closed.
    Session,
}

impl Activity {
    /// Whether it runs a statement now.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.phase != Phase::Idle
    }
}

/// How long something has run: `38 s`, `12 min 34 s`, `3 h 5 min`.
#[must_use]
pub fn age_text(age: Duration) -> String {
    let secs = age.as_secs();
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min {} s", secs / 60, secs % 60),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

/// `activities` with running statements first, the longest first.
#[must_use]
pub fn busiest_first(mut activities: Vec<Activity>) -> Vec<Activity> {
    activities.sort_by(|a, b| {
        b.is_busy()
            .cmp(&a.is_busy())
            .then_with(|| b.running.cmp(&a.running))
            .then_with(|| a.id.cmp(&b.id))
    });
    activities
}

#[cfg(test)]
mod tests {
    use super::*;

    fn activity(id: &str, phase: Phase, query: &str, secs: Option<u64>) -> Activity {
        Activity {
            id: id.into(),
            phase,
            query: query.into(),
            running: secs.map(Duration::from_secs),
            ..Activity::default()
        }
    }

    #[test]
    fn running_statements_come_first_longest_first() {
        let sorted = busiest_first(vec![
            activity("1", Phase::Idle, "SELECT 1", Some(900)),
            activity("2", Phase::Running, "SELECT pg_sleep(9)", Some(5)),
            activity("3", Phase::Running, "UPDATE t SET a = 1", Some(60)),
            activity("4", Phase::Idle, "", None),
        ]);
        let ids: Vec<&str> = sorted.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["3", "2", "1", "4"]);
    }

    #[test]
    fn only_idle_is_not_busy() {
        assert!(!activity("1", Phase::Idle, "SELECT 1", None).is_busy());
        assert!(activity("1", Phase::Running, "SELECT 1", None).is_busy());
        assert!(activity("1", Phase::Blocked, "BLPOP q 0", None).is_busy());
    }

    #[test]
    fn ages_read_at_a_list_s_precision() {
        assert_eq!(age_text(Duration::from_millis(400)), "0 s");
        assert_eq!(age_text(Duration::from_secs(38)), "38 s");
        assert_eq!(age_text(Duration::from_secs(754)), "12 min 34 s");
        assert_eq!(age_text(Duration::from_mins(185)), "3 h 5 min");
    }
}
