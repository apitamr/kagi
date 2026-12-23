use super::*;

const DAY: i64 = 86_400;
/// 2024-03-10 12:00:00 UTC.
const NOW: i64 = 1_710_072_000;

fn entry(id: u64, sql: &str, at: i64) -> HistoryEntry {
    HistoryEntry::new(id, sql.to_owned(), at)
}

#[test]
fn the_first_line_skips_blank_lines_and_trims() {
    assert_eq!(
        entry(1, "\n  \n  SELECT 1\nFROM t", 0).first_line(),
        "SELECT 1"
    );
    assert_eq!(entry(1, "", 0).first_line(), "");
    assert_eq!(entry(1, "   \n ", 0).first_line(), "");
}

#[test]
fn text_matches_every_word_in_any_case_across_sql_title_and_tags() {
    let e = entry(1, "SELECT name FROM Users", 0)
        .title("Active users")
        .tag("report");
    let f = |text: &str| {
        HistoryFilter {
            text: text.into(),
            favourites: false,
        }
        .matches(&e)
    };
    assert!(f(""));
    assert!(f("select users"));
    assert!(f("ACTIVE"));
    assert!(f("report from"));
    assert!(!f("select orders"));
    assert!(!f("zzz"));
}

#[test]
fn the_favourites_switch_keeps_only_favourites() {
    let f = HistoryFilter {
        text: String::new(),
        favourites: true,
    };
    assert!(!f.matches(&entry(1, "a", 0)));
    assert!(f.matches(&entry(1, "a", 0).favourite(true)));
}

#[test]
fn buckets_follow_local_days_not_24_hour_spans() {
    assert_eq!(bucket(NOW, NOW, 0), Bucket::Today);
    assert_eq!(bucket(NOW + 5 * DAY, NOW, 0), Bucket::Today, "the future");
    assert_eq!(bucket(NOW - DAY, NOW, 0), Bucket::Yesterday);
    assert_eq!(bucket(NOW - 2 * DAY, NOW, 0), Bucket::LastWeek);
    assert_eq!(bucket(NOW - 6 * DAY, NOW, 0), Bucket::LastWeek);
    assert_eq!(bucket(NOW - 7 * DAY, NOW, 0), Bucket::Older);
    /*
     * 23:59:59 UTC the day before is yesterday here, but already today for
     * someone three hours east, where it is 02:59:59.
     */
    let late = NOW - 12 * 3600 - 1;
    assert_eq!(bucket(late, NOW, 0), Bucket::Yesterday);
    assert_eq!(bucket(late, NOW, 3 * 3600), Bucket::Today);
    assert_eq!(bucket(NOW - 9 * 3600 - 1, NOW, 0), Bucket::Today);
}

#[test]
fn lines_are_newest_first_under_headings_with_counts() {
    let entries = vec![
        entry(1, "old", NOW - 30 * DAY),
        entry(2, "today a", NOW - 100),
        entry(3, "yesterday", NOW - DAY),
        entry(4, "today b", NOW - 50),
        entry(5, "tie", NOW - 100),
    ];
    let got = lines(&entries, &HistoryFilter::default(), NOW, 0);
    assert_eq!(
        got,
        [
            Line::Heading(Bucket::Today, 3),
            Line::Entry(3),
            Line::Entry(4),
            Line::Entry(1),
            Line::Heading(Bucket::Yesterday, 1),
            Line::Entry(2),
            Line::Heading(Bucket::Older, 1),
            Line::Entry(0),
        ],
        "equal times: the larger id first"
    );
}

#[test]
fn a_filter_drops_empty_buckets() {
    let entries = vec![entry(1, "alpha", NOW), entry(2, "beta", NOW - 30 * DAY)];
    let filter = HistoryFilter {
        text: "beta".into(),
        favourites: false,
    };
    assert_eq!(
        lines(&entries, &filter, NOW, 0),
        [Line::Heading(Bucket::Older, 1), Line::Entry(1)]
    );
    let none = HistoryFilter {
        text: "zzz".into(),
        favourites: false,
    };
    assert_eq!(lines(&entries, &none, NOW, 0), []);
    assert_eq!(lines(&[], &HistoryFilter::default(), NOW, 0), []);
}

#[test]
fn durations_read_naturally() {
    assert_eq!(duration_text(0), "0 ms");
    assert_eq!(duration_text(999), "999 ms");
    assert_eq!(duration_text(1000), "1.0 s");
    assert_eq!(duration_text(1234), "1.2 s");
    assert_eq!(duration_text(59_999), "60.0 s");
    assert_eq!(duration_text(60_000), "1 m 00 s");
    assert_eq!(duration_text(123_000), "2 m 03 s");
}

#[test]
fn times_are_clock_yesterday_or_date() {
    assert_eq!(time_text(NOW, NOW, 0), "12:00");
    assert_eq!(time_text(NOW - DAY, NOW, 0), "yesterday 12:00");
    assert_eq!(time_text(NOW - 10 * DAY, NOW, 0), "2024-02-29 12:00");
    assert_eq!(time_text(NOW, NOW, 2 * 3600 + 30 * 60), "14:30");
    assert_eq!(time_text(-1, NOW, 0), "1969-12-31 23:59");
    assert_eq!(time_text(i64::MIN, NOW, 0).len(), 5, "no such date");
}

#[test]
fn position_finds_an_id() {
    let entries = vec![entry(7, "a", 0), entry(9, "b", 0)];
    assert_eq!(position(&entries, 9), Some(1));
    assert_eq!(position(&entries, 1), None);
}
