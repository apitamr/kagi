/*!
 * A stream's messages as a table, newest first: a plain page a window of
 * sequence numbers back from the last, a filtered or sorted one the newest [`SCAN_CAP`].
 */

use kagi_core::{BrowseRequest, CompareOp, Filter, Result, ResultSet, TableDef, Value};

use super::{
    jetstream::{From, JetStream, Stored, StreamInfo, StreamMark},
    proto::subject_problem,
    rows,
};

/// Most of a stream's newest messages a filtered or sorted page reads.
pub(super) const SCAN_CAP: usize = 5_000;
const KEPT_BYTES_AT_MOST: usize = super::buffer::BYTES_CAP;

/// A message's row, as the stream's table lists its columns.
pub(super) fn row(stored: &Stored) -> Vec<Value> {
    vec![
        rows::int(stored.seq),
        stored
            .time
            .map_or(Value::Null, |at| Value::Text(rows::when(at))),
        Value::Text(stored.subject.clone()),
        rows::int(stored.payload.len() as u64),
        rows::payload(&stored.payload),
        rows::headers(&stored.headers),
    ]
}

/**
 * One page of stream `info`'s messages as `request` asks.
 *
 * # Errors
 * As [`JetStream::read`]'s, or [`rows::page`]'s.
 */
pub(super) fn browse(
    js: &JetStream,
    info: &StreamInfo,
    def: &TableDef,
    request: &BrowseRequest,
    scanned: &mut Option<Scanned>,
) -> Result<ResultSet> {
    if info.messages == 0 {
        return rows::page(def, std::iter::empty(), row, request);
    }
    if rows::is_plain(request) {
        let Some(end) = info.last_seq.checked_sub(request.offset as u64) else {
            return rows::page(def, std::iter::empty(), row, request);
        };
        if end < info.first_seq {
            return rows::page(def, std::iter::empty(), row, request);
        }
        let start = end
            .saturating_sub(request.limit as u64)
            .saturating_add(1)
            .max(info.first_seq);
        let stored = js.read(&info.name, From::Seq(start), None, request.limit)?;
        let rows: Vec<_> = stored
            .iter()
            .rev()
            .filter(|s| s.seq <= end)
            .map(row)
            .collect();
        return Ok(ResultSet {
            columns: rows::columns(def),
            rows,
            truncated: start > info.first_seq,
            ..ResultSet::default()
        });
    }
    let (filter, request) = server_filter(request);
    let newest = newest(js, info, filter, scanned)?;
    let mut set = rows::page(def, newest.iter().rev(), row, &request)?;
    if info.messages > SCAN_CAP as u64 {
        set.scan_cap = Some(SCAN_CAP as u64);
    }
    Ok(set)
}

/**
 * How many messages `request` finds in stream `info`.
 *
 * # Errors
 * As [`browse`]'s.
 */
pub(super) fn count(
    js: &JetStream,
    info: &StreamInfo,
    def: &TableDef,
    request: &BrowseRequest,
    scanned: &mut Option<Scanned>,
) -> Result<u64> {
    if request.filters.iter().all(Vec::is_empty) {
        return Ok(if info.messages == 0 {
            0
        } else {
            info.last_seq - info.first_seq + 1
        });
    }
    let (filter, request) = server_filter(request);
    let newest = newest(js, info, filter, scanned)?;
    rows::count(def, newest.iter(), row, &request)
}

/// A filtered page's read, kept while the stream stands where it did.
pub(super) struct Scanned {
    stream: String,
    mark: StreamMark,
    filter: Option<String>,
    messages: std::sync::Arc<Vec<Stored>>,
}

fn newest(
    js: &JetStream,
    info: &StreamInfo,
    filter: Option<String>,
    scanned: &mut Option<Scanned>,
) -> Result<std::sync::Arc<Vec<Stored>>> {
    let mark = info.mark();
    if let Some(kept) = scanned
        .as_ref()
        .filter(|k| k.stream == info.name && k.mark == mark && k.filter == filter)
    {
        return Ok(kept.messages.clone());
    }
    let start = info
        .last_seq
        .saturating_sub(SCAN_CAP as u64)
        .saturating_add(1)
        .max(info.first_seq);
    let messages =
        std::sync::Arc::new(js.read(&info.name, From::Seq(start), filter.as_deref(), SCAN_CAP)?);
    let bytes: usize = messages.iter().map(|m| m.payload.len()).sum();
    *scanned = (bytes <= KEPT_BYTES_AT_MOST).then(|| Scanned {
        stream: info.name.clone(),
        mark,
        filter,
        messages: messages.clone(),
    });
    Ok(messages)
}

/// The subject filter the server can apply, and the request without it.
fn server_filter(request: &BrowseRequest) -> (Option<String>, BrowseRequest) {
    let mut rest = request.clone();
    let [group] = rest.filters.as_mut_slice() else {
        return (None, rest);
    };
    let Some(at) = group.iter().position(|(column, filter)| {
        column == "subject"
            && matches!(filter, Filter::Compare(CompareOp::Eq, s) if subject_problem(s, true).is_none())
    }) else {
        return (None, rest);
    };
    let (_, filter) = group.remove(at);
    let Filter::Compare(_, subject) = filter else {
        return (None, request.clone());
    };
    (Some(subject), rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nats::tables::Place;

    fn request(filters: Vec<Vec<(String, Filter)>>) -> BrowseRequest {
        BrowseRequest {
            namespace: None,
            table: Place::Stream("S".into()).def(),
            sort: Vec::new(),
            filters,
            offset: 0,
            limit: 10,
        }
    }

    #[test]
    fn an_equal_subject_goes_to_the_server() {
        let eq = |s: &str| {
            (
                "subject".to_owned(),
                Filter::Compare(CompareOp::Eq, s.into()),
            )
        };
        let (filter, rest) = server_filter(&request(vec![vec![
            eq("orders.*"),
            ("size".into(), Filter::NotNull),
        ]]));
        assert_eq!(filter.as_deref(), Some("orders.*"));
        assert_eq!(rest.filters[0].len(), 1);
        let (filter, _) = server_filter(&request(vec![vec![eq("a b")]]));
        assert_eq!(filter, None, "not a subject: filtered here");
        let (filter, _) = server_filter(&request(vec![vec![eq("a")], vec![eq("b")]]));
        assert_eq!(filter, None, "an OR stays here");
    }
}
