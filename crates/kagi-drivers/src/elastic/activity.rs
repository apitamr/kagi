//! The Activity tab and Stop, which finds its session's tasks by the `X-Opaque-Id` each of its requests names.

use std::time::Duration;

use kagi_core::{Activity, Canceller, Error, Kill, Phase, Result};
use serde_json::Value as Json;

use super::http::{Http, checked, encoded};

const TASKS: &str = "/_tasks?detailed=true&group_by=none";
/// The listing's own tasks, which show nothing of use.
const LISTING: &str = "cluster:monitor/tasks/lists";

fn tasks(reply: &Json) -> impl Iterator<Item = &Json> {
    reply
        .get("tasks")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
}

fn opaque_id(task: &Json) -> Option<&str> {
    task.pointer("/headers/X-Opaque-Id").and_then(Json::as_str)
}

fn text(task: &Json, key: &str) -> String {
    task.get(key)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn task_id(task: &Json) -> Option<String> {
    let node = task.get("node")?.as_str()?;
    let id = task.get("id")?.as_u64()?;
    Some(format!("{node}:{id}"))
}

fn cancel_path(id: &str) -> String {
    format!("/_tasks/{}/_cancel", encoded(id))
}

/// The tasks a request began, not the parts it runs on other nodes.
pub(super) fn activities(reply: &Json, own_tag: &str) -> Vec<Activity> {
    tasks(reply)
        .filter(|task| task.get("parent_task_id").is_none())
        .filter(|task| !text(task, "action").starts_with(LISTING))
        .filter_map(|task| {
            let client = opaque_id(task).unwrap_or_default();
            let action = text(task, "action");
            Some(Activity {
                id: task_id(task)?,
                user: String::new(),
                database: String::new(),
                client: client.to_owned(),
                state: action.clone(),
                phase: Phase::Running,
                running: task
                    .get("running_time_in_nanos")
                    .and_then(Json::as_u64)
                    .map(Duration::from_nanos),
                query: task
                    .get("description")
                    .and_then(Json::as_str)
                    .filter(|description| !description.is_empty())
                    .map_or(action, str::to_owned),
                own: client == own_tag,
            })
        })
        .collect()
}

/**
 * Reads the Activity tab's tasks.
 *
 * # Errors
 * [`Error::Query`] if the server refuses the list.
 */
pub(super) fn read(http: &Http) -> Result<Vec<Activity>> {
    let reply = http.send_short("GET", TASKS, "")?;
    Ok(activities(&checked(&reply)?, &http.tag))
}

/**
 * Cancels task `id`.
 *
 * # Errors
 * [`Error::Query`] if the server refuses (a task that can't be cancelled or is gone), or for a whole session.
 */
pub(super) fn kill(http: &Http, id: &str, kill: Kill) -> Result<()> {
    if kill == Kill::Session {
        return Err(Error::Query(
            "This server stops tasks only: it keeps no sessions".into(),
        ));
    }
    let reply = http.send_short("POST", &cancel_path(id), "")?;
    let answer = checked(&reply)?;
    match answer
        .pointer("/node_failures/0")
        .or(answer.pointer("/task_failures/0"))
    {
        Some(failure) => Err(Error::Query(super::http::reason_of(
            failure.get("caused_by").unwrap_or(failure),
        ))),
        None => Ok(()),
    }
}

impl Canceller for Http {
    fn cancel(&self) -> Result<()> {
        self.stop();
        let reply = self.send_short("GET", TASKS, "")?;
        let Some(answer) = reply.json() else {
            return Ok(());
        };
        let own = tasks(&answer)
            .filter(|task| opaque_id(task) == Some(self.tag.as_str()))
            .filter(|task| task.get("parent_task_id").is_none())
            .filter(|task| task.get("cancellable").and_then(Json::as_bool) == Some(true))
            .filter_map(task_id);
        for id in own {
            // Finished meanwhile: nothing left to stop.
            self.send_short("POST", &cancel_path(&id), "").ok();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn reply() -> Json {
        json!({"tasks": [
            {"node": "n1", "id": 7, "action": "indices:data/read/search",
             "description": "indices[orders]", "cancellable": true,
             "running_time_in_nanos": 2_000_000_000_u64,
             "headers": {"X-Opaque-Id": "kagi-1-0"}},
            {"node": "n2", "id": 8, "action": "indices:data/read/search[phase/query]",
             "parent_task_id": "n1:7", "headers": {"X-Opaque-Id": "kagi-1-0"}},
            {"node": "n1", "id": 9, "action": "cluster:monitor/tasks/lists", "headers": {}},
            {"node": "n1", "id": 10, "action": "indices:data/write/bulk", "headers": {}},
        ]})
    }

    #[test]
    fn lists_the_tasks_requests_began() {
        let reply = reply();
        let list = activities(&reply, "kagi-1-0");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "n1:7");
        assert_eq!(list[0].query, "indices[orders]");
        assert_eq!(list[0].running, Some(Duration::from_secs(2)));
        assert!(list[0].own);
        assert_eq!(list[1].query, "indices:data/write/bulk");
        assert!(!list[1].own);
    }
}
