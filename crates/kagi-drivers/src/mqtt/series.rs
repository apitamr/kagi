/*!
 * `SERIES filter [path]`: the messages on the topics `filter` matches, oldest
 * first, a number column per topic, for the query tab's Chart.
 */

use std::collections::BTreeSet;

use kagi_core::{Column, Error, Result, ResultSet, Value};
use serde_json::Value as Json;

use super::{buffer::Buffer, tables};

/// Most topics drawn at once: more lines than this read as noise.
pub(super) const TOPICS_AT_MOST: usize = 12;

/**
 * The series `filter` and `path` name, from `buffer`.
 *
 * # Errors
 * [`Error::Query`] when no message kept has a number where `path` points.
 */
pub(super) fn series(buffer: &Buffer, filter: &str, path: Option<&str>) -> Result<ResultSet> {
    let steps = path.map(steps).transpose()?.unwrap_or_default();
    let points: Vec<(&str, String, f64)> = buffer
        .messages()
        .filter(|m| topic_matches(filter, &m.topic))
        .filter_map(|m| {
            let value = number(&m.payload, &steps)?;
            Some((m.topic.as_str(), tables::when(m.received), value))
        })
        .collect();
    let topics: BTreeSet<&str> = points.iter().map(|(topic, _, _)| *topic).collect();
    if topics.is_empty() {
        let what = path.map_or_else(
            || "a number as its payload".to_owned(),
            |path| format!("a number at {path}"),
        );
        return Err(Error::Query(format!(
            "No message kept on {filter} has {what}."
        )));
    }
    if topics.len() > TOPICS_AT_MOST {
        return Err(Error::Query(format!(
            "{filter} matches {} topics with numbers; narrow it to {TOPICS_AT_MOST} or fewer.",
            topics.len()
        )));
    }
    let topics: Vec<&str> = topics.into_iter().collect();
    let mut columns = vec![Column {
        name: "received".into(),
        data_type: Some("timestamp".into()),
    }];
    columns.extend(topics.iter().map(|topic| Column {
        name: (*topic).to_owned(),
        data_type: Some("double".into()),
    }));
    let rows = points
        .into_iter()
        .map(|(topic, received, value)| {
            let mut row = vec![Value::Null; columns.len()];
            row[0] = Value::Text(received);
            if let Some(ix) = topics.iter().position(|t| *t == topic) {
                row[ix + 1] = Value::Float(value);
            }
            row
        })
        .collect();
    Ok(ResultSet {
        columns,
        rows,
        ..ResultSet::default()
    })
}

/**
 * Whether `filter` names `topic`: `+` a level, `#` the rest (and the level
 * above it); a wildcard first never matches a `$` topic.
 */
pub(super) fn topic_matches(filter: &str, topic: &str) -> bool {
    if topic.starts_with('$') && filter.starts_with(['+', '#']) {
        return false;
    }
    let mut levels = topic.split('/');
    for wanted in filter.split('/') {
        match (wanted, levels.next()) {
            ("#", _) => return true,
            ("+", Some(_)) => {}
            (wanted, Some(level)) if wanted == level => {}
            _ => return false,
        }
    }
    levels.next().is_none()
}

/**
 * As [`topic_matches`], a shared subscription (`$share/group/filter`) by the
 * filter after its group.
 */
pub(super) fn filter_matches(filter: &str, topic: &str) -> bool {
    let filter = filter
        .strip_prefix("$share/")
        .and_then(|rest| rest.split_once('/'))
        .map_or(filter, |(_, filter)| filter);
    topic_matches(filter, topic)
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Key(String),
    Index(usize),
}

/// `path` as steps: `$.a.b[2]`, `a.b`, `[0]`.
fn steps(path: &str) -> Result<Vec<Step>> {
    let bad = || {
        Error::Query(format!(
            "{path} isn't a path like t, $.reading.t or values[0]"
        ))
    };
    let path = path.trim();
    let path = path.strip_prefix('$').unwrap_or(path);
    let mut steps = Vec::new();
    for part in path.split('.').filter(|part| !part.is_empty()) {
        let (key, mut rest) = part
            .split_once('[')
            .map_or((part, ""), |(key, rest)| (key, rest));
        if !key.is_empty() {
            steps.push(Step::Key(key.to_owned()));
        }
        while !rest.is_empty() {
            let (index, after) = rest.split_once(']').ok_or_else(bad)?;
            steps.push(Step::Index(index.trim().parse().map_err(|_| bad())?));
            rest = after.strip_prefix('[').unwrap_or(after);
            if !after.is_empty() && !after.starts_with('[') {
                return Err(bad());
            }
        }
    }
    Ok(steps)
}

/// The number `steps` point at in `payload`'s JSON, or with none the payload itself.
fn number(payload: &[u8], steps: &[Step]) -> Option<f64> {
    let text = std::str::from_utf8(payload).ok()?.trim();
    if steps.is_empty()
        && let Ok(n) = text.parse::<f64>()
    {
        return n.is_finite().then_some(n);
    }
    let json: Json = serde_json::from_str(text).ok()?;
    let mut at = &json;
    for step in steps {
        at = match step {
            Step::Key(key) => at.get(key)?,
            Step::Index(ix) => at.get(ix)?,
        };
    }
    match at {
        Json::Number(n) => n.as_f64(),
        Json::String(s) => s.trim().parse().ok(),
        Json::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;
    use crate::mqtt::packet::Incoming;

    #[test]
    fn filters_match_as_brokers_match_them() {
        assert!(topic_matches("a/+/t", "a/1/t"));
        assert!(!topic_matches("a/+/t", "a/1/2/t"));
        assert!(topic_matches("a/#", "a"));
        assert!(topic_matches("a/#", "a/b/c"));
        assert!(topic_matches("#", "x"));
        assert!(!topic_matches("#", "$SYS/load"));
        assert!(topic_matches("$SYS/#", "$SYS/load"));
        assert!(!topic_matches("a/b", "a/b/c"));
        assert!(!topic_matches("a/b/c", "a/b"));
        assert!(filter_matches("$share/g/a/+", "a/1"));
        assert!(!filter_matches("$share/g/a/+", "b/1"));
    }

    #[test]
    fn paths_pick_numbers_out_of_json() {
        assert_eq!(
            steps("$.a.b[2][0]").unwrap(),
            [
                Step::Key("a".into()),
                Step::Key("b".into()),
                Step::Index(2),
                Step::Index(0)
            ]
        );
        assert!(steps("a[x]").is_err());
        assert!(steps("a[1]b").is_err());
        assert_eq!(
            number(br#"{"r":{"t":[1, 2.5]}}"#, &steps("r.t[1]").unwrap()),
            Some(2.5)
        );
        assert_eq!(number(b" 412.7 ", &[]), Some(412.7));
        assert_eq!(number(br#"{"t":"7"}"#, &steps("t").unwrap()), Some(7.0));
        assert_eq!(number(br#"{"t":null}"#, &steps("t").unwrap()), None);
        assert_eq!(number(&[0xFF], &[]), None);
    }

    #[test]
    fn a_series_is_a_column_per_topic_oldest_first() {
        let mut buffer = Buffer::default();
        for (topic, payload) in [
            ("p/1/temp", r#"{"t":70}"#),
            ("p/2/temp", r#"{"t":72}"#),
            ("p/1/state", r#"{"s":"on"}"#),
            ("p/1/temp", r#"{"t":71}"#),
        ] {
            buffer.push(
                Incoming {
                    topic: topic.into(),
                    payload: payload.into(),
                    ..Incoming::default()
                },
                Timestamp::UNIX_EPOCH,
            );
        }
        let set = series(&buffer, "p/+/temp", Some("$.t")).unwrap();
        let names: Vec<_> = set.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["received", "p/1/temp", "p/2/temp"]);
        assert_eq!(set.rows.len(), 3);
        assert_eq!(set.rows[0][1], Value::Float(70.0));
        assert_eq!(set.rows[1][2], Value::Float(72.0));
        assert_eq!(set.rows[1][1], Value::Null);
        assert_eq!(set.rows[2][1], Value::Float(71.0));
        assert!(series(&buffer, "p/1/state", Some("t")).is_err());
        let plan = kagi_core::chart_plan(&set.columns, &set.rows).expect("charts");
        assert_eq!(plan.kind, kagi_core::ChartKind::Line);
        assert_eq!(
            (plan.category, plan.series.as_slice()),
            (Some(0), &[1, 2][..])
        );
    }
}
