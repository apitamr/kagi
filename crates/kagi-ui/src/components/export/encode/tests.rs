use super::*;

fn names(list: &[&str]) -> Vec<SharedString> {
    list.iter()
        .map(|s| SharedString::from((*s).to_owned()))
        .collect()
}

fn run(options: ExportOptions, selected: &[usize], rows: &[&[&str]]) -> String {
    let columns = names(&["id", "name", "note"]);
    let mut out = String::new();
    let rows = rows.iter().map(|r| names(r));
    let (status, _) = export_rows::<()>(
        options,
        &columns,
        selected,
        rows,
        |piece| {
            out.push_str(piece);
            Ok(())
        },
        |_| true,
    )
    .unwrap();
    assert_eq!(status, ExportStatus::Done);
    out
}

fn csv() -> ExportOptions {
    ExportOptions::default()
}

fn json() -> ExportOptions {
    ExportOptions {
        format: ExportFormat::Json,
        ..ExportOptions::default()
    }
}

fn sql() -> ExportOptions {
    ExportOptions {
        format: ExportFormat::SqlInserts,
        table: "public.users".into(),
        ..ExportOptions::default()
    }
}

#[test]
fn numbers_follow_the_json_grammar() {
    for ok in [
        "0", "-1", "12", "3.14", "-0.5", "1e5", "1E-5", "2.5e+10", "0.0",
    ] {
        assert!(is_number(ok), "{ok}");
    }
    for bad in [
        "", "-", "01", "1.", ".5", "1e", "1e+", "+1", "1 ", "0x10", "NaN", "--1", "1.2.3", "007",
    ] {
        assert!(!is_number(bad), "{bad:?}");
    }
}

#[test]
fn csv_has_a_header_and_quotes_only_what_needs_it() {
    let out = run(
        csv(),
        &[0, 1, 2],
        &[
            &["1", "Ada", "plain"],
            &["2", "a,b", "say \"hi\""],
            &["3", "x\ny", ""],
        ],
    );
    assert_eq!(
        out,
        "id,name,note\n1,Ada,plain\n2,\"a,b\",\"say \"\"hi\"\"\"\n3,\"x\ny\",\n"
    );
}

#[test]
fn csv_options_delimiter_header_crlf_and_quote_all() {
    let options = ExportOptions {
        delimiter: ';',
        header: false,
        crlf: true,
        quote_all: true,
        ..csv()
    };
    let out = run(options, &[0, 1], &[&["1", "a;b"], &["2", "c"]]);
    assert_eq!(out, "\"1\";\"a;b\"\r\n\"2\";\"c\"\r\n");
    let out = run(
        ExportOptions {
            delimiter: ';',
            header: false,
            ..csv()
        },
        &[0, 1],
        &[&["1", "a,b"]],
    );
    assert_eq!(out, "1;a,b\n");
}

#[test]
fn csv_nulls_use_the_null_text_and_are_never_quoted() {
    let options = ExportOptions {
        null_text: "\\N".into(),
        quote_all: true,
        header: false,
        ..csv()
    };
    let out = run(options, &[0, 1], &[&["1", NULL_CELL]]);
    assert_eq!(out, "\"1\",\\N\n");
    let out = run(
        ExportOptions {
            header: false,
            ..csv()
        },
        &[0, 1],
        &[&["1", NULL_CELL]],
    );
    assert_eq!(out, "1,\n", "empty by default");
}

#[test]
fn chosen_columns_come_out_in_the_order_given_and_bad_indexes_are_ignored() {
    let out = run(csv(), &[2, 0, 9], &[&["1", "Ada", "n"]]);
    assert_eq!(out, "note,id\nn,1\n");
}

#[test]
fn json_arrays_keep_numbers_nulls_and_escape_strings() {
    let out = run(
        json(),
        &[0, 1, 2],
        &[&["1", "Ada", NULL_CELL], &["007", "q\"\\\n\t\u{1}", "2.5"]],
    );
    assert_eq!(
        out,
        "[\n  {\"id\": 1, \"name\": \"Ada\", \"note\": null},\n  {\"id\": \"007\", \"name\": \"q\\\"\\\\\\n\\t\\u0001\", \"note\": 2.5}\n]\n"
    );
}

#[test]
fn json_lines_and_an_empty_array() {
    let lines = ExportOptions {
        json: JsonLayout::Lines,
        ..json()
    };
    let out = run(lines, &[0], &[&["1"], &["2"]]);
    assert_eq!(out, "{\"id\": 1}\n{\"id\": 2}\n");
    assert_eq!(run(json(), &[0], &[]), "[\n]\n");
    let lines = ExportOptions {
        json: JsonLayout::Lines,
        ..json()
    };
    assert_eq!(run(lines, &[0], &[]), "");
}

#[test]
fn sql_inserts_quote_identifiers_and_values() {
    let out = run(sql(), &[0, 1], &[&["1", "O'Brien"], &["2", NULL_CELL]]);
    assert_eq!(
        out,
        "INSERT INTO \"public\".\"users\" (\"id\", \"name\") VALUES\n  (1, 'O''Brien');\n\
         INSERT INTO \"public\".\"users\" (\"id\", \"name\") VALUES\n  (2, NULL);\n"
    );
}

#[test]
fn sql_batches_rows_and_flushes_the_rest() {
    let options = ExportOptions {
        rows_per_insert: 2,
        ident_quote: IdentQuote::Backtick,
        table: "t".into(),
        ..sql()
    };
    let out = run(options, &[0], &[&["1"], &["2"], &["3"]]);
    assert_eq!(
        out,
        "INSERT INTO `t` (`id`) VALUES\n  (1),\n  (2);\nINSERT INTO `t` (`id`) VALUES\n  (3);\n"
    );
    assert_eq!(run(sql(), &[0], &[]), "", "no rows, no statement");
    let zero = ExportOptions {
        rows_per_insert: 0,
        ..sql()
    };
    assert!(run(zero, &[0], &[&["1"]]).contains("(1)"), "0 means 1");
}

#[test]
fn identifiers_with_quotes_are_doubled() {
    let columns = names(&["we\"ird"]);
    let mut encoder = RowEncoder::new(sql(), &columns, &[0]);
    encoder.begin();
    let insert = encoder.row(&names(&["1"]));
    assert!(insert.contains("\"we\"\"ird\""), "{insert}");
}

#[test]
fn cancelling_stops_after_the_row_and_skips_the_footer() {
    let columns = names(&["id"]);
    let mut out = String::new();
    let rows = (0..10).map(|i| names(&[&i.to_string()]));
    let (status, written) = export_rows::<()>(
        json(),
        &columns,
        &[0],
        rows,
        |piece| {
            out.push_str(piece);
            Ok(())
        },
        |done| done < 3,
    )
    .unwrap();
    assert_eq!((status, written), (ExportStatus::Cancelled, 3));
    assert!(!out.ends_with("]\n"), "{out}");
}

#[test]
fn a_write_error_stops_the_run_and_is_returned() {
    let columns = names(&["id"]);
    let mut calls = 0;
    let result = export_rows(
        csv(),
        &columns,
        &[0],
        (0..5).map(|i| names(&[&i.to_string()])),
        |_| {
            calls += 1;
            if calls == 3 { Err("disk full") } else { Ok(()) }
        },
        |_| true,
    );
    assert_eq!(result, Err("disk full"));
    assert_eq!(calls, 3);
}

#[test]
fn formats_have_keys_labels_and_extensions() {
    for format in [
        ExportFormat::Csv,
        ExportFormat::Json,
        ExportFormat::SqlInserts,
        ExportFormat::Excel,
    ] {
        assert_eq!(ExportFormat::from_key(format.key()), Some(format));
        assert!(!format.label().is_empty() && !format.extension().is_empty());
    }
    assert_eq!(ExportFormat::from_key("x"), None);
}

#[test]
fn known_kinds_replace_guessing() {
    let columns = names(&["code", "n", "ok", "doc", "guess"]);
    let kinds = [
        CellKind::Text,
        CellKind::Number,
        CellKind::Boolean,
        CellKind::Json,
    ];
    let row = names(&["42", "NaN", "true", "{\"a\":[1]}", "7"]);
    let all = [0, 1, 2, 3, 4];

    let mut encoder = RowEncoder::new(json(), &columns, &all).kinds(&kinds);
    encoder.begin();
    let object = encoder.row(&row);
    assert!(
        object.contains("\"code\": \"42\""),
        "text stays text: {object}"
    );
    assert!(
        object.contains("\"n\": \"NaN\""),
        "not a JSON number: {object}"
    );
    assert!(object.contains("\"ok\": true"), "{object}");
    assert!(
        object.contains("\"doc\": {\"a\":[1]}"),
        "embedded: {object}"
    );
    assert!(
        object.contains("\"guess\": 7"),
        "past the kinds, guessed: {object}"
    );

    let mut encoder = RowEncoder::new(sql(), &columns, &all).kinds(&kinds);
    encoder.begin();
    let insert = encoder.row(&row);
    assert!(
        insert.contains("('42', 'NaN', TRUE, '{\"a\":[1]}', 7)"),
        "{insert}"
    );
}

#[test]
fn a_json_cell_that_isnt_json_is_written_as_a_string() {
    let columns = names(&["a", "b", "c", "d", "e", "f", "g"]);
    let kinds = [CellKind::Json; 7];
    let row = names(&[
        "hello",
        "{\"cut\":",
        "42",
        "\"x\"",
        "[1, null]",
        "1, 2",
        "1,\"k\":2",
    ]);
    let mut encoder = RowEncoder::new(json(), &columns, &[0, 1, 2, 3, 4, 5, 6]).kinds(&kinds);
    encoder.begin();
    let object = encoder.row(&row);
    for kept in [
        "\"a\": \"hello\"",
        "\"b\": \"{\\\"cut\\\":\"",
        "\"c\": 42",
        "\"d\": \"x\"",
        "\"e\": [1, null]",
        "\"f\": \"1, 2\"",
        "\"g\": \"1,\\\"k\\\":2\"",
    ] {
        assert!(object.contains(kept), "{kept} in {object}");
    }
}

#[test]
fn geojson_makes_a_feature_per_row_with_its_shape_and_properties() {
    let options = ExportOptions {
        format: ExportFormat::GeoJson,
        ..ExportOptions::default()
    };
    let columns = names(&["id", "place", "name"]);
    let mut encoder = RowEncoder::new(options, &columns, &[0, 1, 2]).kinds(&[
        CellKind::Number,
        CellKind::Geometry,
        CellKind::Text,
    ]);
    let mut out = encoder.begin();
    out.push_str(&encoder.row(&names(&[
        "1",
        r#"{"type":"Point","coordinates":[1,2]}"#,
        "Monas",
    ])));
    out.push_str(&encoder.row(&names(&["2", NULL_CELL, "nowhere"])));
    out.push_str(&encoder.finish());
    assert_eq!(
        out,
        r#"{"type":"FeatureCollection","features":[
  {"type": "Feature", "geometry": {"type":"Point","coordinates":[1,2]}, "properties": {"id": 1, "name": "Monas"}},
  {"type": "Feature", "geometry": null, "properties": {"id": 2, "name": "nowhere"}}
]}
"#
    );
    assert_eq!(
        ExportFormat::from_key("geojson"),
        Some(ExportFormat::GeoJson)
    );
    assert_eq!(ExportFormat::GeoJson.extension(), "geojson");
}

#[test]
fn markdown_keeps_each_value_in_its_cell() {
    let options = ExportOptions {
        format: ExportFormat::Markdown,
        ..ExportOptions::default()
    };
    let out = run(
        options,
        &[0, 1, 2],
        &[
            &["1", "a|b", "two\nlines"],
            &["2", NULL_CELL, "back\\slash"],
        ],
    );
    assert_eq!(
        out,
        "| id | name | note |\n| --- | --- | --- |\n\
         | 1 | a\\|b | two<br>lines |\n\
         | 2 |  | back\\\\slash |\n"
    );
}

#[test]
fn svg_draws_the_grid_in_the_given_look_and_says_what_was_left_out() {
    let options = ExportOptions {
        format: ExportFormat::Svg,
        svg: SvgLook {
            text: "#112233".into(),
            muted: "#999999".into(),
            ..SvgLook::default()
        }
        .into(),
        ..ExportOptions::default()
    };
    let out = run(
        options,
        &[0, 1],
        &[&["1", "<Ada & co>"], &["22", NULL_CELL]],
    );
    assert!(
        out.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""),
        "{out}"
    );
    assert!(out.trim_end().ends_with("</svg>"));
    assert!(out.contains("&lt;Ada &amp; co&gt;"), "escaped");
    assert!(
        out.contains(r##"fill="#999999" text-anchor="start">NULL<"##),
        "NULL muted"
    );
    assert!(
        out.contains(r#"text-anchor="end">22<"#),
        "numbers to the right"
    );
    assert!(out.contains("JetBrains Mono"));
    assert!(!out.contains("more row"));

    let options = ExportOptions {
        format: ExportFormat::Svg,
        ..ExportOptions::default()
    };
    let columns = names(&["id"]);
    let mut encoder = RowEncoder::new(options, &columns, &[0]);
    let mut out = encoder.begin();
    for n in 0..SVG_MAX_ROWS + 2 {
        out.push_str(&encoder.row(&names(&[&n.to_string()])));
    }
    out.push_str(&encoder.finish());
    assert!(
        out.contains("\u{2026} 2 more rows"),
        "{}",
        &out[out.len() - 200..]
    );
    assert!(
        !out.contains(&format!(">{SVG_MAX_ROWS}<")),
        "the first past the cap isn't drawn"
    );
}

#[test]
fn a_long_value_is_cut_in_the_picture() {
    let options = ExportOptions {
        format: ExportFormat::Svg,
        ..ExportOptions::default()
    };
    let long = "x".repeat(100);
    let out = run(options, &[1], &[&["1", &long]]);
    assert!(out.contains(&format!("{}\u{2026}", "x".repeat(39))));
    assert!(!out.contains(&"x".repeat(41)));
}

#[test]
fn a_picture_renders_to_a_png_twice_its_size() {
    let options = ExportOptions {
        format: ExportFormat::Svg,
        ..ExportOptions::default()
    };
    let svg = run(options, &[0, 1], &[&["1", "Ada"]]);
    let png = crate::components::svg_to_png(&svg, 2.).expect("renders");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    // The PNG's width (bytes 16..20 of its header) is twice the SVG's.
    let width = u32::from_be_bytes(png[16..20].try_into().expect("header"));
    let svg_width: f32 = svg
        .split("width=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .and_then(|w| w.parse().ok())
        .expect("width");
    assert_eq!(width, (svg_width * 2.).round() as u32);
    assert!(crate::components::svg_to_png("not svg", 1.).is_err());
}

#[test]
fn markdown_right_aligns_number_columns() {
    let options = ExportOptions {
        format: ExportFormat::Markdown,
        ..ExportOptions::default()
    };
    let columns = names(&["id", "note"]);
    let mut encoder =
        RowEncoder::new(options, &columns, &[0, 1]).kinds(&[CellKind::Number, CellKind::Text]);
    let mut out = encoder.begin();
    out.push_str(&encoder.row(&names(&["1", "a|b"])));
    out.push_str(&encoder.finish());
    assert_eq!(out, "| id | note |\n| ---: | --- |\n| 1 | a\\|b |\n");
}

#[test]
fn excel_writes_a_worksheet_of_typed_cells() {
    let columns = names(&["id", "name", "ok", "big"]);
    let kinds = [
        CellKind::Number,
        CellKind::Text,
        CellKind::Boolean,
        CellKind::Auto,
    ];
    let options = ExportOptions {
        format: ExportFormat::Excel,
        ..ExportOptions::default()
    };
    let mut encoder = RowEncoder::new(options, &columns, &[0, 1, 2, 3]).kinds(&kinds);
    let mut sheet = encoder.begin();
    sheet.push_str(&encoder.row(&names(&[
        "7",
        "a < b & \u{1}c",
        "true",
        "12345678901234567",
    ])));
    sheet.push_str(&encoder.row(&names(&["-0.5", NULL_CELL, "maybe", "1e3"])));
    sheet.push_str(&encoder.finish());
    assert!(sheet.contains(r#"<pane ySplit="1""#), "{sheet}");
    assert!(
        sheet.contains(r#"<c t="inlineStr" s="1"><is><t xml:space="preserve">id</t></is></c>"#)
    );
    assert!(sheet.contains("<row><c><v>7</v></c>"), "{sheet}");
    assert!(sheet.contains("a &lt; b &amp; c</t>"), "{sheet}");
    assert!(sheet.contains(r#"<c t="b"><v>1</v></c>"#));
    assert!(sheet.contains(">12345678901234567</t>"), "{sheet}");
    assert!(sheet.contains("<row><c><v>-0.5</v></c><c/>"), "{sheet}");
    assert!(sheet.contains(">maybe</t>") && sheet.contains("<v>1e3</v>"));
    assert!(sheet.ends_with("</sheetData></worksheet>"));
    assert_eq!(ExportFormat::Excel.extension(), "xlsx");
}

#[test]
fn excel_stops_at_a_worksheets_rows() {
    let options = ExportOptions {
        format: ExportFormat::Excel,
        ..ExportOptions::default()
    };
    let mut encoder = RowEncoder::new(options, &names(&["n"]), &[0]);
    encoder.begin();
    let mut written = 0;
    while !encoder.is_full() {
        assert!(!encoder.row(&names(&["1"])).is_empty());
        written += 1;
    }
    assert_eq!(
        written,
        XLSX_MAX_ROWS - 1,
        "the names' row counts among the sheet's"
    );
}

#[test]
fn excel_cells_hold_what_xml_and_excel_take() {
    let options = ExportOptions {
        format: ExportFormat::Excel,
        ..ExportOptions::default()
    };
    let mut encoder = RowEncoder::new(options, &names(&["t"]), &[0]).kinds(&[CellKind::Text]);
    // Emoji count two in UTF-16, as Excel counts a cell's length.
    let long = "\u{1f600}".repeat(XLSX_MAX_CELL);
    let row = encoder.row(&names(&[&format!("a\u{fffe}b{long}")]));
    let text = row
        .split("preserve\">")
        .nth(1)
        .and_then(|rest| rest.split("</t>").next())
        .unwrap();
    assert!(text.starts_with("ab\u{1f600}"), "U+FFFE left out");
    assert_eq!(text.encode_utf16().count(), XLSX_MAX_CELL - 1);
}
