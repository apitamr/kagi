//! What the home page and a connect say about a saved connection.

use crate::{ConnectionProfile, EngineForm};

/**
 * What a connect to `profile` does, in order, each step told apart as it ends: the SSH tunnel if
 * it goes through one, the server and how the way to it is protected, then the schema.
 */
#[must_use]
pub fn connection_steps(profile: &ConnectionProfile) -> Vec<String> {
    let schema = "Reading the schema".to_owned();
    if let Some(server) = profile.file_server() {
        return vec![format!("Opening the file on {}", server.host), schema];
    }
    if profile.engine.is_file_based() {
        return vec!["Opening the file".to_owned(), schema];
    }
    let ssh = profile.ssh.as_ref().map(|ssh| match &ssh.user {
        Some(user) => format!("SSH tunnel through {user}@{}", ssh.host),
        None => format!("SSH tunnel through {}", ssh.host),
    });
    let protection =
        EngineForm(profile.engine).protection(profile.tls.mode, &profile.host, profile.srv);
    let server = format!("Connecting and signing in \u{b7} {protection}");
    ssh.into_iter().chain([server, schema]).collect()
}

/// How long ago something was opened, `secs` seconds back: "just now", "5 min ago", "yesterday".
#[must_use]
pub fn opened_ago(secs: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    match secs {
        0..MINUTE => "just now".to_owned(),
        MINUTE..HOUR => format!("{} min ago", secs / MINUTE),
        HOUR..DAY => format!("{} h ago", secs / HOUR),
        _ if secs < 2 * DAY => "yesterday".to_owned(),
        _ if secs < 14 * DAY => format!("{} days ago", secs / DAY),
        _ if secs < 60 * DAY => format!("{} weeks ago", secs / (7 * DAY)),
        _ if secs < 365 * DAY => format!("{} months ago", secs / (30 * DAY)),
        _ => match secs / (365 * DAY) {
            1 => "a year ago".to_owned(),
            years => format!("{years} years ago"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionId, Engine, ProfileDraft, SshTunnel, TlsMode};

    #[test]
    fn steps_name_the_ssh_server_and_how_the_last_leg_is_protected() {
        let mut profile = ProfileDraft {
            host: "db.example.com".into(),
            port: "5432".into(),
            username: "app".into(),
            ..ProfileDraft::new(Engine::Postgres)
        }
        .build(ConnectionId("a".into()))
        .unwrap();
        assert_eq!(
            connection_steps(&profile),
            [
                "Connecting and signing in \u{b7} TLS if offered",
                "Reading the schema"
            ]
        );
        profile.tls.mode = TlsMode::VerifyFull;
        profile.ssh = Some(SshTunnel {
            host: "bastion".into(),
            port: None,
            user: Some("ops".into()),
            key_file: None,
            jump: None,
        });
        assert_eq!(
            connection_steps(&profile),
            [
                "SSH tunnel through ops@bastion",
                "Connecting and signing in \u{b7} TLS",
                "Reading the schema"
            ]
        );
        profile.engine = Engine::Sqlite;
        assert_eq!(
            connection_steps(&profile),
            ["Opening the file on bastion", "Reading the schema"]
        );
        profile.engine = Engine::Duckdb;
        assert_eq!(
            connection_steps(&profile),
            ["Opening the file", "Reading the schema"],
            "a file has no tunnel"
        );
    }

    #[test]
    fn a_search_finds_every_word_in_what_the_card_says() {
        let mut profile = ProfileDraft {
            host: "db.example.com".into(),
            port: "5432".into(),
            username: "app".into(),
            ..ProfileDraft::new(Engine::Postgres)
        }
        .build(ConnectionId("a".into()))
        .unwrap();
        profile.name = "Caf\u{c9} orders".into();
        profile.group = Some("Work".into());
        for found in [
            "",
            "  ",
            "caf\u{e9}",
            "ORD",
            "example 5432",
            "postgres work",
        ] {
            assert!(profile.matches(found), "{found}");
        }
        for not in ["orders mysql", "a.b", "caf\u{e9}orders"] {
            assert!(!profile.matches(not), "{not}");
        }
    }

    #[test]
    fn opened_ago_reads_like_speech() {
        assert_eq!(opened_ago(0), "just now");
        assert_eq!(opened_ago(59), "just now");
        assert_eq!(opened_ago(60), "1 min ago");
        assert_eq!(opened_ago(3 * 3600 + 5), "3 h ago");
        assert_eq!(opened_ago(30 * 3600), "yesterday");
        assert_eq!(opened_ago(4 * 86_400), "4 days ago");
        assert_eq!(opened_ago(15 * 86_400), "2 weeks ago");
        assert_eq!(opened_ago(90 * 86_400), "3 months ago");
        assert_eq!(opened_ago(400 * 86_400), "a year ago");
        assert_eq!(opened_ago(800 * 86_400), "2 years ago");
    }
}
