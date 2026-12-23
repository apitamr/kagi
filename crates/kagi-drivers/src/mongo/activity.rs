/*!
 * The server's operations from `$currentOp`, and stopping one with
 * `killOp`. MongoDB stops operations, not connections.
 */

use std::time::Duration;

use bson::{Bson, Document, doc};
use kagi_core::{Activity, Error, Kill, Phase, Result};
use mongodb::sync::Client;

use super::query_error;

/// The comment the list's own operation carries, which marks it.
const OWN: &str = "kagi:activity";

const SHOWN: usize = 2000;

/// Every operation the user may see, the one reading them marked.
pub fn read(client: &Client) -> Result<Vec<Activity>> {
    let found = client
        .database("admin")
        .aggregate([doc! { "$currentOp": { "allUsers": true, "idleConnections": false } }])
        .comment(Bson::String(OWN.into()))
        .run()
        .map_err(query_error)?;
    let mut activities = Vec::new();
    for op in found {
        activities.push(row(&op.map_err(query_error)?));
    }
    Ok(activities)
}

fn row(op: &Document) -> Activity {
    let text = |key: &str| op.get_str(key).unwrap_or_default().to_owned();
    let command = op.get_document("command").ok();
    let active = op.get_bool("active").unwrap_or(false);
    let own = command.is_some_and(|c| c.get_str("comment").is_ok_and(|c| c == OWN));
    let mut query = command.map_or_default(|command| {
        Bson::Document(command.clone())
            .into_relaxed_extjson()
            .to_string()
    });
    if let Some((cut, _)) = query.char_indices().nth(SHOWN) {
        query.truncate(cut);
        query.push('\u{2026}');
    }
    Activity {
        id: op.get("opid").map_or_default(opid_text),
        user: op
            .get_array("effectiveUsers")
            .ok()
            .and_then(|users| users.first()?.as_document()?.get_str("user").ok())
            .unwrap_or_default()
            .to_owned(),
        database: text("ns").split('.').next().unwrap_or_default().to_owned(),
        client: text("client"),
        state: if active { "active" } else { "idle" }.into(),
        phase: if active { Phase::Running } else { Phase::Idle },
        running: op
            .get("secs_running")
            .and_then(|secs| secs.as_i64().or_else(|| secs.as_i32().map(i64::from)))
            .and_then(|secs| u64::try_from(secs).ok())
            .map(Duration::from_secs),
        own,
        query,
    }
}

/// An operation id as the list shows it: a number, or a shard's `name:n`.
fn opid_text(opid: &Bson) -> String {
    match opid {
        Bson::String(text) => text.clone(),
        Bson::Int32(n) => n.to_string(),
        Bson::Int64(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// Stops operation `id`.
pub fn kill(client: &Client, id: &str, kill: Kill) -> Result<()> {
    if kill == Kill::Session {
        return Err(Error::Query(
            "MongoDB stops operations, not connections: cancel the query instead.".into(),
        ));
    }
    let op = id
        .parse::<i64>()
        .map_or_else(|_| Bson::String(id.to_owned()), Bson::Int64);
    client
        .database("admin")
        .run_command(doc! { "killOp": 1, "op": op })
        .run()
        .map(drop)
        .map_err(query_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_current_op_document_becomes_a_row() {
        let op = doc! {
            "opid": 4242_i32,
            "active": true,
            "secs_running": 12_i64,
            "ns": "shop.orders",
            "client": "10.0.0.5:51000",
            "effectiveUsers": [{ "user": "app", "db": "admin" }],
            "command": { "find": "orders", "filter": { "paid": false } },
        };
        let row = row(&op);
        assert_eq!(row.id, "4242");
        assert_eq!(row.user, "app");
        assert_eq!(row.database, "shop");
        assert_eq!(row.state, "active");
        assert_eq!(row.running, Some(Duration::from_secs(12)));
        assert!(row.query.contains("\"find\":\"orders\""), "{}", row.query);
        assert!(!row.own);
        let mine = doc! { "opid": 1_i32, "command": { "aggregate": 1, "comment": OWN } };
        assert!(super::row(&mine).own);
        assert_eq!(opid_text(&Bson::String("shard1:77".into())), "shard1:77");
    }
}
