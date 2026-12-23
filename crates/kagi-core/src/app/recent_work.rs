//! What was worked on lately across connections, for the home page.

use crate::HistoryItem;

/// A statement run lately, on the connection `on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentQuery<K> {
    /// Where it ran.
    pub on: K,
    /// The run, by [`HistoryItem::id`].
    pub id: u64,
    /// The name it was saved under, else the statement on one line.
    pub label: String,
    /// When it last ran, in Unix seconds.
    pub at: i64,
}

/// The `limit` statements run last over every connection's `runs`, the newest first, one run again only once per connection.
pub fn recent_queries<'a, K: Clone>(
    runs: impl IntoIterator<Item = (K, &'a [HistoryItem])>,
    limit: usize,
) -> Vec<RecentQuery<K>> {
    let mut found = Vec::new();
    for (on, items) in runs {
        // Compared rather than hashed, which would read every script whole at each draw.
        let mut newest: Vec<&HistoryItem> = Vec::new();
        for item in items.iter().rev() {
            if newest.len() == limit {
                break;
            }
            let sql = item.sql.trim();
            if !sql.is_empty() && !newest.iter().any(|seen| seen.sql.trim() == sql) {
                newest.push(item);
            }
        }
        found.extend(newest.into_iter().map(|item| (on.clone(), items, item)));
    }
    found.sort_by_key(|(_, _, item)| std::cmp::Reverse(item.at));
    found.truncate(limit);
    found
        .into_iter()
        .map(|(on, items, item)| RecentQuery {
            on,
            id: item.id,
            label: name_of(items, &item.sql).unwrap_or_else(|| one_line(&item.sql)),
            at: item.at,
        })
        .collect()
}

/// The name `sql` was last saved under, whichever of its runs holds it.
fn name_of(items: &[HistoryItem], sql: &str) -> Option<String> {
    let named = items.iter().rev().filter(|item| item.name.is_some());
    let mut same = named.filter(|item| item.sql.trim() == sql.trim());
    same.next()?.name.clone()
}

/// As much of `sql` as a row could show, its line breaks and indents as single spaces.
fn one_line(sql: &str) -> String {
    const SHOWN: usize = 300;
    // Enough for its indents, not a whole script's one long word.
    let start: String = sql.trim_start().chars().take(SHOWN * 4).collect();
    let mut line = String::new();
    for word in start.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.extend(word.chars().take(SHOWN));
        if line.len() >= SHOWN {
            break;
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(sql: &str, at: i64) -> HistoryItem {
        HistoryItem {
            id: u64::try_from(at).unwrap(),
            sql: sql.into(),
            at,
            duration_ms: None,
            rows: None,
            error: None,
            favourite: false,
            name: None,
        }
    }

    #[test]
    fn the_newest_come_first_across_connections_each_once() {
        let shop = [run("select 1", 1), run("select 2", 5), run("select 1 ", 9)];
        let logs = [run(" ", 20), run("select 1", 7)];
        let found = recent_queries([("shop", &shop[..]), ("logs", &logs[..])], 3);
        let found: Vec<_> = found.iter().map(|q| (q.on, q.at)).collect();
        assert_eq!(found, [("shop", 9), ("logs", 7), ("shop", 5)]);
        assert!(recent_queries::<&str>([], 3).is_empty());
    }

    #[test]
    fn a_label_is_its_name_or_one_short_line() {
        let named = HistoryItem {
            name: Some("Late orders".into()),
            ..run("select 1", 1)
        };
        let long = run(&"é".repeat(5000), 2);
        let items = [named, long, run("select *\n  from\tusers", 3)];
        let found = recent_queries([((), &items[..])], 9);
        assert_eq!(found[0].label, "select * from users");
        assert_eq!(found[0].id, 3);
        assert_eq!(found[1].label.chars().count(), 300);
        assert_eq!(found[2].label, "Late orders");
    }

    #[test]
    fn a_saved_query_run_again_keeps_its_name() {
        let saved = HistoryItem {
            name: Some("Late orders".into()),
            ..run("select 1", 1)
        };
        let items = [saved, run("select 1 ", 2)];
        let found = recent_queries([((), &items[..])], 9);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].label.as_str(), found[0].at), ("Late orders", 2));
    }
}
