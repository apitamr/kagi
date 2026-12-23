/*!
 * The query tab's commands, split as `redis-cli` does (`kagi_core::command_line`),
 * and the server's replies as rows: a map reply (RESP3) a key and value per row, an
 * array or set a value per row, anything else one cell; nested replies are JSON.
 */

use kagi_core::{Column, Error, Result, ResultSet, Value};
use redis::Value as Reply;
use serde_json::Value as Json;

/**
 * `reply` as rows, the first `row_limit` of them.
 *
 * # Errors
 * [`Error::Query`] for an error reply.
 */
pub(super) fn result(reply: Reply, row_limit: Option<usize>) -> Result<ResultSet> {
    let column = |name: &str| Column {
        name: name.into(),
        data_type: None,
    };
    let mut set = ResultSet::default();
    match reply {
        Reply::ServerError(error) => return Err(Error::Query(error.to_string())),
        Reply::Map(pairs) => {
            set.columns = vec![column("key"), column("value")];
            set.rows = pairs
                .into_iter()
                .map(|(key, value)| vec![cell(key), cell(value)])
                .collect();
        }
        Reply::Array(items) | Reply::Set(items) => {
            set.columns = vec![column("value")];
            set.rows = items.into_iter().map(|item| vec![cell(item)]).collect();
        }
        Reply::Okay => {
            set.columns = vec![column("reply")];
            set.rows = vec![vec![Value::Text("OK".into())]];
        }
        other => {
            set.columns = vec![column("reply")];
            set.rows = vec![vec![cell(other)]];
        }
    }
    if let Some(limit) = row_limit
        && set.rows.len() > limit
    {
        set.rows.truncate(limit);
        set.truncated = true;
    }
    Ok(set)
}

/// One reply as a cell; anything nested as JSON.
pub(super) fn cell(reply: Reply) -> Value {
    match reply {
        Reply::Nil => Value::Null,
        Reply::Int(n) => Value::Int(n),
        Reply::Double(n) => Value::Float(n),
        Reply::Boolean(b) => Value::Bool(b),
        Reply::BulkString(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Value::Text(text),
            Err(error) => Value::Bytes(error.into_bytes()),
        },
        Reply::SimpleString(text) | Reply::VerbatimString { text, .. } => Value::Text(text),
        Reply::Okay => Value::Text("OK".into()),
        other => Value::Text(json(other).to_string()),
    }
}

/// A reply as JSON; a map's keys as text.
pub(super) fn json(reply: Reply) -> Json {
    match reply {
        Reply::Nil => Json::Null,
        Reply::Int(n) => n.into(),
        Reply::Double(n) => n.into(),
        Reply::Boolean(b) => b.into(),
        Reply::BulkString(bytes) => String::from_utf8_lossy(&bytes).into_owned().into(),
        Reply::SimpleString(text) | Reply::VerbatimString { text, .. } => text.into(),
        Reply::Okay => "OK".into(),
        Reply::Array(items) | Reply::Set(items) => items.into_iter().map(json).collect(),
        Reply::Map(pairs) => Json::Object(
            pairs
                .into_iter()
                .map(|(key, value)| (key_text(key), json(value)))
                .collect(),
        ),
        Reply::ServerError(error) => error.to_string().into(),
        other => format!("{other:?}").into(),
    }
}

fn key_text(key: Reply) -> String {
    match json(key) {
        Json::String(text) => text,
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_become_rows() {
        let map = Reply::Map(vec![(
            Reply::BulkString(b"name".to_vec()),
            Reply::BulkString(b"Ana".to_vec()),
        )]);
        let set = result(map, None).unwrap();
        assert_eq!(set.columns.len(), 2);
        assert_eq!(
            set.rows,
            [[Value::Text("name".into()), Value::Text("Ana".into())]]
        );

        let list = Reply::Array((0..5).map(Reply::Int).collect());
        let set = result(list, Some(3)).unwrap();
        assert_eq!((set.rows.len(), set.truncated), (3, true));

        assert_eq!(result(Reply::Nil, None).unwrap().rows, [[Value::Null]]);
        assert_eq!(
            cell(Reply::BulkString(vec![0, 255])),
            Value::Bytes(vec![0, 255])
        );
        let nested = Reply::Array(vec![Reply::Array(vec![Reply::Int(1), Reply::Nil])]);
        assert_eq!(
            result(nested, None).unwrap().rows,
            [[Value::Text("[1,null]".into())]]
        );
    }
}
