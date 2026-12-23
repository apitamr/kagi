/*!
 * The two tables a broker's catalog lists, read from the [`Buffer`]:
 * `messages` and `topics`, both without a key, so read-only.
 */

use std::cmp::Ordering;

use jiff::{Timestamp, tz::TimeZone};
use kagi_core::{
    BrowseRequest, ColumnDef, Direction, Error, Filter, ForeignKeyDef, PublishFrom, Result,
    ResultSet, TableDef, TableKind, TableStructure, Value,
};

use super::buffer::{Buffer, Message, Topic};
use crate::shared::filter::text_passes;

/// The messages' table's name.
pub(super) const MESSAGES: &str = "messages";
/// The topics' table's name.
pub(super) const TOPICS: &str = "topics";

/// Which of the two tables.
#[derive(Debug, Clone, Copy)]
pub(super) enum Table {
    Messages,
    Topics,
}

impl Table {
    /// The table named `name`.
    pub(super) fn named(name: &str) -> Result<Self> {
        match name {
            MESSAGES => Ok(Self::Messages),
            TOPICS => Ok(Self::Topics),
            other => Err(Error::Query(format!(
                "{other} is neither messages nor topics"
            ))),
        }
    }

    /// Its definition, as the catalog lists it.
    pub(super) fn def(self) -> TableDef {
        let column = |(name, data_type, nullable): &(&str, &str, bool)| ColumnDef {
            name: (*name).into(),
            data_type: (*data_type).into(),
            nullable: *nullable,
            primary_key: false,
        };
        let (name, columns): (&str, &[(&str, &str, bool)]) = match self {
            Self::Messages => (
                MESSAGES,
                &[
                    ("seq", "integer", false),
                    ("received", "timestamp", false),
                    ("topic", "text", false),
                    ("qos", "integer", false),
                    ("retain", "boolean", false),
                    ("payload", "json", true),
                    ("size", "integer", false),
                    ("content_type", "text", true),
                    ("properties", "json", true),
                    ("decoded", "json", true),
                    ("matched", "text", true),
                ],
            ),
            Self::Topics => (
                TOPICS,
                &[
                    ("topic", "text", false),
                    ("messages", "integer", false),
                    ("last_received", "timestamp", false),
                    ("last_size", "integer", false),
                    ("retained", "boolean", false),
                ],
            ),
        };
        let publish = match self {
            Self::Messages => PublishFrom {
                qos: Some("qos"),
                retain: Some("retain"),
                ..PublishFrom::to("topic").body("payload")
            },
            Self::Topics => PublishFrom::to("topic"),
        };
        TableDef {
            name: name.into(),
            kind: TableKind::Table,
            columns: columns.iter().map(column).collect(),
            publish: Some(publish),
            caution: None,
        }
    }

    /// Its structure: a topic's name opens its messages.
    pub(super) fn structure(self) -> TableStructure {
        let keys = match self {
            Self::Topics => vec![ForeignKeyDef::link(
                "topic_messages",
                "topic",
                MESSAGES,
                "topic",
            )],
            Self::Messages => Vec::new(),
        };
        TableStructure::virtual_table(self.def(), keys)
    }

    /// Messages newest first, topics by name.
    fn items(self, buffer: &Buffer) -> Vec<Item<'_>> {
        self.iter(buffer).collect()
    }

    fn iter(self, buffer: &Buffer) -> Box<dyn Iterator<Item = Item<'_>> + '_> {
        match self {
            Self::Messages => Box::new(
                buffer
                    .messages()
                    .rev()
                    .map(|m| Item::Message(m, buffer.protobuf)),
            ),
            Self::Topics => Box::new(
                buffer
                    .topics()
                    .iter()
                    .map(|(name, topic)| Item::Topic(name, topic)),
            ),
        }
    }
}

/// A row before its cells are made: only those filtered, sorted or shown ever are.
#[derive(Clone, Copy)]
enum Item<'a> {
    /// A message, and whether its binary payload reads as Protobuf.
    Message(&'a Message, bool),
    Topic(&'a str, &'a Topic),
}

impl Item<'_> {
    fn cell(self, ix: usize) -> Value {
        let int = |n: u64| Value::Int(i64::try_from(n).unwrap_or(i64::MAX));
        match (self, ix) {
            (Self::Message(m, _), 0) => int(m.seq),
            (Self::Message(m, _), 1) => Value::Text(when(m.received)),
            (Self::Message(m, _), 2) => Value::Text(m.topic.clone()),
            (Self::Message(m, _), 3) => Value::Int(i64::from(m.qos)),
            (Self::Message(m, _), 4) => Value::Bool(m.retain),
            // NULL for a message too large to keep.
            (Self::Message(m, _), 5) if m.payload.len() < m.size => Value::Null,
            (Self::Message(m, _), 5) => payload(&m.payload),
            (Self::Message(m, _), 6) => int(m.size as u64),
            (Self::Message(m, _), 7) => m.content_type.clone().map_or(Value::Null, Value::Text),
            (Self::Message(m, _), 8) => properties(&m.user_properties),
            (Self::Message(m, protobuf), 9) => {
                let is_text = std::str::from_utf8(&m.payload).is_ok();
                super::decode::decoded(&m.payload, m.content_type.as_deref(), is_text, protobuf)
                    .map_or(Value::Null, Value::Text)
            }
            (Self::Message(m, _), 10) if m.matched.is_empty() => Value::Null,
            (Self::Message(m, _), 10) => Value::Text(m.matched.join(", ")),
            (Self::Topic(name, _), 0) => Value::Text(name.to_owned()),
            (Self::Topic(_, t), 1) => int(t.messages),
            (Self::Topic(_, t), 2) => Value::Text(when(t.last)),
            (Self::Topic(_, t), 3) => int(t.last_size as u64),
            (Self::Topic(_, t), 4) => Value::Bool(t.retained),
            _ => Value::Null,
        }
    }

    /// A topic or payload is read where it lies, not copied into a cell first.
    fn passes(self, ix: usize, filter: &Filter) -> bool {
        let text = match (self, ix) {
            (Self::Message(m, _), 2) => Some(std::borrow::Cow::Borrowed(m.topic.as_str())),
            // One too large to keep is NULL.
            (Self::Message(m, _), 5) if m.payload.len() == m.size => {
                Some(String::from_utf8_lossy(&m.payload))
            }
            (Self::Topic(name, _), 0) => Some(std::borrow::Cow::Borrowed(name)),
            _ => None,
        };
        match text {
            Some(text) => text_passes(&text, filter),
            None => crate::shared::filter::passes(&self.cell(ix), filter),
        }
    }
}

/// One page of `table`'s rows that pass `request`'s filters.
pub(super) fn browse(table: Table, buffer: &Buffer, request: &BrowseRequest) -> Result<ResultSet> {
    let def = table.def();
    let unfiltered = request.filters.iter().all(Vec::is_empty);
    // A live table's usual page: only its rows are made, not all first.
    let (items, more) = if unfiltered && request.sort.is_empty() {
        let mut page: Vec<Item> = table
            .iter(buffer)
            .skip(request.offset)
            .take(request.limit.saturating_add(1))
            .collect();
        let more = page.len() > request.limit;
        page.truncate(request.limit);
        (page, more)
    } else {
        sorted_page(table, &def, buffer, request)?
    };
    Ok(page_result(&def, items, more))
}

fn sorted_page<'a>(
    table: Table,
    def: &TableDef,
    buffer: &'a Buffer,
    request: &BrowseRequest,
) -> Result<(Vec<Item<'a>>, bool)> {
    let mut items = matching(table, def, buffer, request)?;
    if !request.sort.is_empty() {
        let keys = request
            .sort
            .iter()
            .map(|(name, direction)| {
                Ok((crate::shared::filter::column_index(def, name)?, *direction))
            })
            .collect::<Result<Vec<_>>>()?;
        let directions: Vec<Direction> = keys.iter().map(|(_, direction)| *direction).collect();
        // Ties keep the newest first.
        items = crate::shared::filter::sorted(
            items,
            &directions,
            |item| keys.iter().map(|&(ix, _)| item.cell(ix)).collect(),
            crate::shared::filter::compare,
            |_, _| Ordering::Equal,
        );
    }
    Ok(crate::shared::filter::page(
        items,
        request.offset,
        request.limit,
    ))
}

fn page_result(def: &TableDef, items: Vec<Item>, more: bool) -> ResultSet {
    let rows = items
        .into_iter()
        .map(|item| (0..def.columns.len()).map(|ix| item.cell(ix)).collect())
        .collect();
    ResultSet {
        columns: def
            .columns
            .iter()
            .map(|c| kagi_core::Column {
                name: c.name.clone(),
                data_type: Some(c.data_type.clone()),
            })
            .collect(),
        rows,
        truncated: more,
        ..ResultSet::default()
    }
}

/// How many of `table`'s rows pass `request`'s filters.
pub(super) fn count(table: Table, buffer: &Buffer, request: &BrowseRequest) -> Result<u64> {
    if request.filters.iter().all(Vec::is_empty) {
        return Ok(match table {
            Table::Messages => buffer.len(),
            Table::Topics => buffer.topics().len(),
        } as u64);
    }
    Ok(matching(table, &table.def(), buffer, request)?.len() as u64)
}

/// The rows passing every filter of one of `request`'s groups.
fn matching<'a>(
    table: Table,
    def: &TableDef,
    buffer: &'a Buffer,
    request: &BrowseRequest,
) -> Result<Vec<Item<'a>>> {
    let groups = request
        .filters
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| {
            group
                .iter()
                .map(|(name, filter)| Ok((crate::shared::filter::column_index(def, name)?, filter)))
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    let mut items = table.items(buffer);
    if !groups.is_empty() {
        items.retain(|item| {
            groups
                .iter()
                .any(|group| group.iter().all(|&(ix, filter)| item.passes(ix, filter)))
        });
    }
    Ok(items)
}

/// 5.0's user properties as one JSON object; a name given twice keeps its last value.
fn properties(pairs: &[(String, String)]) -> Value {
    if pairs.is_empty() {
        return Value::Null;
    }
    let object: serde_json::Map<String, serde_json::Value> = pairs
        .iter()
        .map(|(key, value)| (key.clone(), value.clone().into()))
        .collect();
    Value::Text(serde_json::Value::Object(object).to_string())
}

/// Text when it reads as text, else its bytes: copied once.
fn payload(bytes: &[u8]) -> Value {
    let value = Value::Bytes(bytes.to_vec());
    if !bytes.is_empty() && value.bytes_as_text().is_none() {
        return value;
    }
    match value {
        Value::Bytes(bytes) => String::from_utf8(bytes)
            .map_or_else(|error| Value::Bytes(error.into_bytes()), Value::Text),
        other => other,
    }
}

/// `at` in this machine's time zone, to the millisecond, as sortable text.
pub(super) fn when(at: Timestamp) -> String {
    at.to_zoned(TimeZone::system())
        .strftime("%Y-%m-%d %H:%M:%S%.3f")
        .to_string()
}

#[cfg(test)]
mod tests {
    use kagi_core::CompareOp;

    use super::*;
    use crate::mqtt::packet::Incoming;

    #[test]
    fn publish_names_columns_each_table_has() {
        for table in [Table::Messages, Table::Topics] {
            let def = table.def();
            let from = def.publish.expect("its rows go somewhere");
            let has = |name: &str| def.columns.iter().any(|c| c.name == name);
            assert!(from.to.is_some_and(has), "{table:?}");
            for column in [from.body, from.qos, from.retain].into_iter().flatten() {
                assert!(has(column), "{table:?} lacks {column}");
            }
        }
    }

    fn buffer() -> Buffer {
        let mut buffer = Buffer::default();
        let at = Timestamp::UNIX_EPOCH;
        for (topic, payload, retain) in [
            ("factory/line-1/temp", &b"{\"t\":70}"[..], false),
            ("factory/line-1/status", b"running", true),
            ("factory/line-2/temp", b"{\"t\":181}", false),
            ("factory/camera", &[0xFF, 0xD8, 0x00][..], false),
        ] {
            buffer.push(
                Incoming {
                    topic: topic.into(),
                    payload: payload.to_vec(),
                    qos: 1,
                    retain,
                    user_properties: vec![("site".into(), "a\"b".into())],
                    ..Incoming::default()
                },
                at,
            );
        }
        buffer
    }

    fn request(table: Table) -> BrowseRequest {
        BrowseRequest {
            namespace: None,
            table: table.def(),
            sort: Vec::new(),
            filters: Vec::new(),
            offset: 0,
            limit: 2,
        }
    }

    #[test]
    fn messages_page_newest_first_with_payloads_as_text_or_bytes() {
        let buffer = buffer();
        let page = browse(Table::Messages, &buffer, &request(Table::Messages)).unwrap();
        assert!(page.truncated);
        assert_eq!(page.rows.len(), 2);
        assert_eq!(page.rows[0][2], Value::Text("factory/camera".into()));
        assert_eq!(page.rows[0][5], Value::Bytes(vec![0xFF, 0xD8, 0x00]));
        assert_eq!(page.rows[1][5], Value::Text("{\"t\":181}".into()));
        assert_eq!(page.rows[0][8], Value::Text("{\"site\":\"a\\\"b\"}".into()));
        assert_eq!(
            count(Table::Messages, &buffer, &request(Table::Messages)).unwrap(),
            4
        );
    }

    #[test]
    fn filters_and_sorts_run_here() {
        let buffer = buffer();
        let mut request = request(Table::Messages);
        request.limit = 10;
        request.filters = vec![
            vec![("topic".into(), Filter::EndsWith("/TEMP".into()))],
            vec![("retain".into(), Filter::IsTrue)],
        ];
        request.sort = vec![("topic".into(), Direction::Ascending)];
        let page = browse(Table::Messages, &buffer, &request).unwrap();
        let topics: Vec<_> = page.rows.iter().map(|row| row[2].clone()).collect();
        assert_eq!(
            topics,
            [
                Value::Text("factory/line-1/status".into()),
                Value::Text("factory/line-1/temp".into()),
                Value::Text("factory/line-2/temp".into()),
            ]
        );
        request.filters = vec![vec![(
            "size".into(),
            Filter::Compare(CompareOp::Gt, "7".into()),
        )]];
        assert_eq!(count(Table::Messages, &buffer, &request).unwrap(), 2);
        request.filters = vec![vec![("nope".into(), Filter::NotNull)]];
        assert!(browse(Table::Messages, &buffer, &request).is_err());
    }

    #[test]
    fn topics_list_each_once_and_link_to_their_messages() {
        let buffer = buffer();
        let mut request = request(Table::Topics);
        request.limit = 10;
        let page = browse(Table::Topics, &buffer, &request).unwrap();
        assert_eq!(page.rows.len(), 4);
        assert_eq!(page.rows[0][0], Value::Text("factory/camera".into()));
        let status = page
            .rows
            .iter()
            .find(|row| row[0] == Value::Text("factory/line-1/status".into()))
            .unwrap();
        assert_eq!(status[4], Value::Bool(true));
        let structure = Table::Topics.structure();
        assert_eq!(structure.foreign_keys[0].ref_table, MESSAGES);
        assert!(Table::named("keys").is_err());
    }

    #[test]
    fn properties_are_json_and_empty_payloads_text() {
        assert_eq!(
            properties(&[("a\u{1}".into(), "b\\".into())]),
            Value::Text("{\"a\\u0001\":\"b\\\\\"}".into())
        );
        assert_eq!(properties(&[]), Value::Null);
        assert_eq!(payload(b""), Value::Text(String::new()));
    }
}
