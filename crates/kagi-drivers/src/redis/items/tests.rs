use super::*;

fn key_is(key: &str) -> (String, Filter) {
    ("key".into(), Filter::Compare(CompareOp::Eq, key.into()))
}

fn item(name: &str, value: Option<&str>) -> Item {
    Item {
        name: name.as_bytes().to_vec(),
        value: value.map(|v| v.as_bytes().to_vec()),
    }
}

#[test]
fn every_group_names_the_same_key() {
    assert_eq!(named_key(&[vec![key_is("user:1")]]).unwrap(), "user:1");
    let other = ("item".to_owned(), Filter::Contains("a".into()));
    assert_eq!(
        named_key(&[vec![key_is("h"), other.clone()], vec![key_is("h")]]).unwrap(),
        "h"
    );
    for filters in [
        Vec::new(),
        vec![vec![other]],
        vec![vec![("key".into(), Filter::Contains("h".into()))]],
        vec![vec![key_is("h")], Vec::new()],
    ] {
        let error = named_key(&filters).unwrap_err();
        assert!(
            matches!(&error, Error::FilterNeeded { column, .. } if column == "key"),
            "{filters:?}: {error}"
        );
    }
    let error = named_key(&[vec![key_is("a")], vec![key_is("b")]]).unwrap_err();
    assert!(error.to_string().contains("one key"));
}

#[test]
fn numbers_filter_and_sort_as_numbers() {
    let gt = |n: &str| Filter::Compare(CompareOp::Gt, n.into());
    assert!(passes(Some(b"10"), &gt("9")));
    assert!(!passes(Some(b"10"), &gt("90")));
    assert!(passes(Some(b"b"), &gt("a")), "text compares as text");
    assert!(passes(
        Some(b"2.5"),
        &Filter::Between("1".into(), "3".into())
    ));
    assert!(passes(None, &Filter::IsNull));
    assert!(!passes(None, &Filter::Contains("x".into())));
    assert!(passes(Some(b"Login"), &Filter::Contains("log".into())));
    assert_eq!(number(b" 2.5 "), Some(2.5));
    for word in [&b"inf"[..], b"Infinity", b"NaN", b"5x", &[0xff]] {
        assert_eq!(number(word), None, "{word:?}");
    }

    let mut items = vec![item("10", Some("b")), item("9", None), item("x", Some("a"))];
    sort(&mut items, &[("item".into(), Direction::Ascending)]).unwrap();
    let names: Vec<_> = items.iter().map(|i| i.name.clone()).collect();
    assert_eq!(names, [b"9".to_vec(), b"10".to_vec(), b"x".to_vec()]);
    sort(&mut items, &[("value".into(), Direction::Ascending)]).unwrap();
    assert_eq!(items[0].name, b"x", "no value last");
    assert_eq!(items[2].name, b"9");
    let mut mixed = vec![
        item("10", None),
        item("5x", None),
        item("9", None),
        item("NaN", None),
    ];
    sort(&mut mixed, &[("item".into(), Direction::Ascending)]).unwrap();
    let names: Vec<_> = mixed.iter().map(|i| i.name.clone()).collect();
    assert_eq!(
        names,
        [
            b"9".to_vec(),
            b"10".to_vec(),
            b"5x".to_vec(),
            b"NaN".to_vec()
        ],
        "numbers, then words"
    );
    sort(&mut items, &[]).unwrap();
    assert_eq!(items[0].name, b"x", "no sort keeps the order");
    assert!(sort(&mut items, &[("ttl".into(), Direction::Ascending)]).is_err());
}

#[test]
fn sorted_set_and_stream_replies_on_either_protocol() {
    let bulk = |text: &str| Reply::BulkString(text.as_bytes().to_vec());
    let resp3 = Reply::Array(vec![
        Reply::Array(vec![bulk("ana"), Reply::Double(1.0)]),
        Reply::Array(vec![bulk("bo"), Reply::Double(2.5)]),
    ]);
    let resp2 = Reply::Array(vec![bulk("ana"), bulk("1"), bulk("bo"), bulk("2.5")]);
    for reply in [resp3, resp2] {
        assert_eq!(
            members(reply),
            [
                (b"ana".to_vec(), Some(b"1".to_vec())),
                (b"bo".to_vec(), Some(b"2.5".to_vec()))
            ]
        );
    }
    let stream = Reply::Array(vec![Reply::Array(vec![
        bulk("1-1"),
        Reply::Array(vec![bulk("kind"), bulk("login")]),
    ])]);
    assert_eq!(
        entries(stream),
        [(b"1-1".to_vec(), Some(br#"{"kind":"login"}"#.to_vec()))]
    );
    assert_eq!(text_or_bytes(vec![0xff]), Value::Bytes(vec![0xff]));
}
