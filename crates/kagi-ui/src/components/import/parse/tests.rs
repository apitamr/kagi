use super::*;

fn csv(text: &str) -> ImportData {
    read(text, &ImportOptions::default()).unwrap()
}

fn cells(data: &ImportData) -> Vec<Vec<&str>> {
    data.rows
        .iter()
        .map(|r| r.iter().map(AsRef::as_ref).collect())
        .collect()
}

#[test]
fn csv_has_a_header_and_rows() {
    let data = csv("id,name\n1,Ada\n2,Grace\n");
    assert_eq!(data.columns, ["id", "name"]);
    assert_eq!(cells(&data), [["1", "Ada"], ["2", "Grace"]]);
    assert_eq!(data.ragged, 0);
}

#[test]
fn quotes_escape_delimiters_quotes_and_newlines() {
    let data = csv("a,b\n\"x,y\",\"say \"\"hi\"\"\"\n\"line1\nline2\",z\n");
    assert_eq!(cells(&data), [["x,y", "say \"hi\""], ["line1\nline2", "z"]]);
}

#[test]
fn line_endings_bom_and_blank_lines() {
    let data = csv("\u{feff}a,b\r\n1,2\r\n\r\n3,4\r5,6");
    assert_eq!(data.columns, ["a", "b"]);
    assert_eq!(cells(&data), [["1", "2"], ["3", "4"], ["5", "6"]]);
}

#[test]
fn a_quoted_empty_value_is_a_row_but_a_blank_line_is_not() {
    let data = csv("a\n\"\"\n\nx");
    assert_eq!(cells(&data), [[""], ["x"]]);
}

#[test]
fn without_a_header_columns_are_numbered() {
    let options = ImportOptions {
        header: false,
        ..ImportOptions::default()
    };
    let data = read("1,2\n3,4", &options).unwrap();
    assert_eq!(data.columns, ["column1", "column2"]);
    assert_eq!(data.rows.len(), 2);
}

#[test]
fn blank_header_names_are_numbered() {
    let data = csv("a,,c\n1,2,3");
    assert_eq!(data.columns, ["a", "column2", "c"]);
}

#[test]
fn ragged_rows_are_padded_cut_and_counted() {
    let data = csv("a,b,c\n1\n1,2,3,4\n1,2,3");
    assert_eq!(data.ragged, 2);
    assert_eq!(data.rows[0], ["1", NULL_CELL, NULL_CELL]);
    assert_eq!(cells(&data)[1], ["1", "2", "3"]);
}

#[test]
fn a_chosen_text_means_null() {
    let options = ImportOptions {
        null_text: Some("\\N".into()),
        ..ImportOptions::default()
    };
    let data = read("a,b\n1,\\N\n\\N,", &options).unwrap();
    assert_eq!(data.rows[0][1].as_ref(), NULL_CELL);
    assert_eq!(data.rows[1][0].as_ref(), NULL_CELL);
    assert_eq!(data.rows[1][1].as_ref(), "", "empty stays empty");
}

#[test]
fn another_delimiter_and_an_unterminated_quote() {
    let options = ImportOptions {
        delimiter: ';',
        ..ImportOptions::default()
    };
    assert_eq!(
        cells(&read("a;b\n1,5;2", &options).unwrap()),
        [["1,5", "2"]]
    );
    let error = read("a,b\n1,\"oops\n2,3", &ImportOptions::default()).unwrap_err();
    assert_eq!(error.line, Some(3));
}

#[test]
fn empty_text_is_no_data() {
    assert_eq!(csv(""), ImportData::default());
    assert_eq!(csv("\n\n"), ImportData::default());
    let only_header = csv("a,b");
    assert_eq!((only_header.columns.len(), only_header.rows.len()), (2, 0));
}

#[test]
fn unicode_is_kept() {
    assert_eq!(cells(&csv("n\nhéllo ж 😀")), [["héllo ж 😀"]]);
}

#[test]
fn json_arrays_give_columns_in_order_of_first_appearance() {
    let data = read(
        r#"[{"id": 1, "name": "Ada"}, {"name": "Grace", "age": 36, "tags": ["a", "b"], "x": null}]"#,
        &ImportOptions { format: ImportFormat::Json, ..ImportOptions::default() },
    )
    .unwrap();
    assert_eq!(data.columns, ["id", "name", "age", "tags", "x"]);
    assert_eq!(data.rows[0], ["1", "Ada", NULL_CELL, NULL_CELL, NULL_CELL]);
    assert_eq!(
        data.rows[1],
        [NULL_CELL, "Grace", "36", "[\"a\",\"b\"]", NULL_CELL]
    );
}

#[test]
fn json_errors_say_where_and_non_objects_are_refused() {
    let json = ImportOptions {
        format: ImportFormat::Json,
        ..ImportOptions::default()
    };
    let error = read("[\n{\"a\": 1},\n{\"a\": }\n]", &json).unwrap_err();
    assert_eq!(error.line, Some(3));
    assert!(
        read("[1, 2]", &json)
            .unwrap_err()
            .message
            .contains("item 1")
    );
    assert!(read("42", &json).is_err());
    assert_eq!(
        read("{\"a\": 1}", &json).unwrap().rows.len(),
        1,
        "one object is one row"
    );
    assert_eq!(read("[]", &json).unwrap(), ImportData::default());
}

#[test]
fn json_lines() {
    let lines = ImportOptions {
        format: ImportFormat::JsonLines,
        ..ImportOptions::default()
    };
    let data = read("{\"a\": 1}\n\n{\"a\": 2, \"b\": true}\n", &lines).unwrap();
    assert_eq!(data.columns, ["a", "b"]);
    assert_eq!(data.rows.len(), 2);
    let error = read("{\"a\": 1}\n[1]\n", &lines).unwrap_err();
    assert_eq!(error.line, Some(2));
    assert_eq!(
        read("{\"a\": 1}\n{oops}\n", &lines).unwrap_err().line,
        Some(2)
    );
}

#[test]
fn the_format_is_guessed_from_the_text() {
    assert_eq!(detect_format("[{\"a\":1}]"), ImportFormat::Json);
    assert_eq!(detect_format("  {\"a\":1}"), ImportFormat::Json);
    assert_eq!(
        detect_format("{\"a\":1}\n{\"a\":2}\n"),
        ImportFormat::JsonLines
    );
    assert_eq!(
        detect_format("{\n  \"a\": 1\n}"),
        ImportFormat::Json,
        "one pretty object"
    );
    assert_eq!(detect_format("a,b\n1,2"), ImportFormat::Csv);
    assert_eq!(detect_format(""), ImportFormat::Csv);
    assert_eq!(detect_format("\u{feff}[1]"), ImportFormat::Json);
}

#[test]
fn the_delimiter_is_guessed_from_consistent_lines() {
    assert_eq!(detect_delimiter("a,b,c\n1,2,3"), ',');
    assert_eq!(detect_delimiter("a;b;c\n1;2;3"), ';');
    assert_eq!(detect_delimiter("a\tb\n1\t2"), '\t');
    assert_eq!(detect_delimiter("a|b\n1|2"), '|');
    assert_eq!(
        detect_delimiter("a;b\n1,5;2,5"),
        ';',
        "decimal commas don't win"
    );
    assert_eq!(detect_delimiter("single"), ',');
    assert_eq!(detect_delimiter(""), ',');
}
