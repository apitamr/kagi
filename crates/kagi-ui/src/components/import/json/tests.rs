use super::*;

fn ok(text: &str) -> Json {
    parse(text).unwrap_or_else(|e| panic!("{text:?}: {e:?}"))
}

fn fails(text: &str) -> JsonError {
    parse(text).expect_err(text)
}

#[test]
fn scalars() {
    assert_eq!(ok(" null "), Json::Null);
    assert_eq!(ok("true"), Json::Bool(true));
    assert_eq!(ok("false"), Json::Bool(false));
    assert_eq!(ok("-12.5e+3"), Json::Number("-12.5e+3".into()));
    assert_eq!(ok("\"hi\""), Json::String("hi".into()));
}

#[test]
fn numbers_follow_the_grammar() {
    for bad in ["01", "1.", "-", "+1", ".5", "1e", "--1"] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn strings_unescape_including_unicode_and_surrogate_pairs() {
    assert_eq!(
        ok(r#""a\"b\\c\/d\n\t""#),
        Json::String("a\"b\\c/d\n\t".into())
    );
    assert_eq!(ok(r#""éA""#), Json::String("éA".into()));
    assert_eq!(ok(r#""😀""#), Json::String("😀".into()));
    assert_eq!(ok("\"héllo ж\""), Json::String("héllo ж".into()));
}

#[test]
fn bad_strings_are_errors_not_panics() {
    assert_eq!(fails("\"open").message, "unterminated string");
    assert!(parse(r#""\ud83d""#).is_err(), "lone high surrogate");
    assert!(parse(r#""\ude00""#).is_err(), "lone low surrogate");
    assert!(parse(r#""\u12""#).is_err());
    assert!(parse(r#""\x""#).is_err());
    assert!(parse("\"a\nb\"").is_err(), "raw newline");
    assert!(parse("\"\\").is_err());
    assert!(parse(r#""\u+123""#).is_err(), "sign in the digits");
}

#[test]
fn arrays_and_objects_keep_order_and_nest() {
    assert_eq!(
        ok(r#" {"b": [1, {"c": null}], "a": "x"} "#),
        Json::Object(vec![
            (
                "b".into(),
                Json::Array(vec![
                    Json::Number("1".into()),
                    Json::Object(vec![("c".into(), Json::Null)])
                ])
            ),
            ("a".into(), Json::String("x".into())),
        ])
    );
    assert_eq!(ok("[]"), Json::Array(vec![]));
    assert_eq!(ok("{}"), Json::Object(vec![]));
}

#[test]
fn structural_errors_say_where() {
    assert_eq!(fails("[1,]").at, 3);
    assert_eq!(fails("[1 2]").message, "expected , or ]");
    assert_eq!(fails("{\"a\" 1}").message, "expected :");
    assert_eq!(fails("{a: 1}").message, "expected a key");
    assert_eq!(fails("1 2").message, "unexpected text after the value");
    assert_eq!(fails("").message, "unexpected end");
    assert_eq!(fails("nul").message, "unexpected character");
}

#[test]
fn deep_nesting_is_refused() {
    let deep = format!("{}1{}", "[".repeat(200), "]".repeat(200));
    assert_eq!(fails(&deep).message, "nested too deeply");
    let fine = format!("{}1{}", "[".repeat(60), "]".repeat(60));
    assert!(parse(&fine).is_ok());
}

#[test]
fn cells_are_text_with_null_as_none_and_nested_as_compact_json() {
    assert_eq!(ok("null").cell(), None);
    assert_eq!(ok("true").cell().as_deref(), Some("true"));
    assert_eq!(ok("\"007\"").cell().as_deref(), Some("007"));
    assert_eq!(ok("12.50").cell().as_deref(), Some("12.50"), "as written");
    assert_eq!(ok("\"a\"").cell().as_deref(), Some("a"));
    assert_eq!(
        ok(r#"{"a": [1, "x\"y"], "b": null}"#).cell().as_deref(),
        Some(r#"{"a":[1,"x\"y"],"b":null}"#)
    );
}
