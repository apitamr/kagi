//! What goes to the `sqlite3` shell and comes back: one checked statement in, `.mode quote`'s rows out.

use std::fmt::Write as _;

use kagi_core::{Dialect, Error, Result, Value};

/// The catalog's own SQL with its `?1` and `?2` as the text of `params`.
pub(super) fn numbered(sql: &str, params: &[&str]) -> Result<String> {
    let mut filled = String::with_capacity(sql.len());
    let mut pieces = pieces(sql)?.into_iter();
    while let Some(piece) = pieces.next() {
        match piece {
            Piece::Dark("?") => {
                let param = match pieces.next() {
                    Some(Piece::Dark(number)) => number.parse::<usize>().ok(),
                    _ => None,
                }
                .and_then(|number| params.get(number.checked_sub(1)?));
                filled.push_str(&text_literal(param.copied().unwrap_or_default()));
            }
            Piece::Semicolon => filled.push(';'),
            Piece::Quoted(text) | Piece::Blank(text) | Piece::Dark(text) => filled.push_str(text),
        }
    }
    Ok(filled)
}

/// A piece of a statement, as the shell tells them apart.
enum Piece<'a> {
    /// A quoted string or name.
    Quoted(&'a str),
    /// A comment, or blanks.
    Blank(&'a str),
    Semicolon,
    /// A word or a symbol.
    Dark(&'a str),
}

fn pieces<'a>(sql: &'a str) -> Result<Vec<Piece<'a>>> {
    let mut found = Vec::new();
    let mut rest = sql;
    while let Some(first) = rest.chars().next() {
        let until = |close: &str, from: usize| {
            rest[from..]
                .find(close)
                .map(|at| from + at + close.len())
                .ok_or_else(|| Error::Query("A quote or comment is never closed".into()))
        };
        let run = |same: fn(char) -> bool| rest.find(|c| !same(c)).unwrap_or(rest.len());
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let (len, piece): (usize, fn(&'a str) -> Piece<'a>) = if rest.starts_with("--") {
            (rest.find('\n').unwrap_or(rest.len()), Piece::Blank)
        } else if rest.starts_with("/*") {
            (until("*/", 2)?, Piece::Blank)
        } else {
            match first {
                '\'' | '"' | '`' => (until(&rest[..1], 1)?, Piece::Quoted),
                '[' => (until("]", 1)?, Piece::Quoted),
                ';' => (1, |_| Piece::Semicolon),
                c if c.is_whitespace() => (run(char::is_whitespace), Piece::Blank),
                c if word(c) => (run(word), Piece::Dark),
                c => (c.len_utf8(), Piece::Dark),
            }
        };
        let (text, after) = rest.split_at(len);
        found.push(piece(text));
        rest = after;
    }
    Ok(found)
}

/**
 * `sql` as the shell must get it, `None` when it says nothing. The shell reads lines, so an open
 * quote or an unfinished trigger would swallow what follows, a line starting with a dot would run
 * as the shell's own command (`.shell`), and a lone `/` or `go` would end the statement early.
 *
 * # Errors
 * [`Error::Query`] for those the shell can't be given, and for more than one statement.
 */
pub(super) fn prepared(sql: &str) -> Result<Option<String>> {
    if sql.contains('\0') {
        return Err(Error::Query(
            "A statement can't hold a NUL character".into(),
        ));
    }
    let pieces = pieces(sql)?;
    one_statement(&pieces)?;
    let mut out = String::with_capacity(sql.len() + 8);
    let mut line_start = true;
    let mut says_something = false;
    for piece in &pieces {
        match piece {
            Piece::Blank(text) => {
                // The same lines, but none the shell could take for a command.
                for (ix, line) in text.split('\n').enumerate() {
                    if ix > 0 {
                        out.push('\n');
                        line_start = true;
                        if line.starts_with(['.', '#', '/', 'g', 'G']) {
                            out.push(' ');
                        }
                    }
                    out.push_str(line);
                }
            }
            Piece::Semicolon => out.push(';'),
            Piece::Quoted(text) | Piece::Dark(text) => {
                if text.contains("\r\n") {
                    return Err(Error::Query(
                        "Windows line breaks inside quotes can't be sent through sqlite3".into(),
                    ));
                }
                let command = text.starts_with(['.', '#', '/']) || text.eq_ignore_ascii_case("go");
                if line_start && command {
                    out.push_str("/**/");
                }
                out.push_str(text);
                line_start = false;
                says_something = true;
            }
        }
    }
    Ok(says_something.then_some(out))
}

/// Refuses what must not reach the server, a second statement, and a trigger whose `END` is missing, for which the shell would wait.
fn one_statement(pieces: &[Piece<'_>]) -> Result<()> {
    let dark: Vec<&str> = pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Blank(_) => None,
            Piece::Semicolon => Some(";"),
            Piece::Quoted(text) | Piece::Dark(text) => Some(*text),
        })
        .collect();
    no_server_functions(&dark)?;
    let is = |ix: usize, words: &[&str]| {
        dark.get(ix)
            .is_some_and(|word| words.iter().any(|w| word.eq_ignore_ascii_case(w)))
    };
    // `EXPLAIN [QUERY PLAN] CREATE [TEMP] TRIGGER`, as SQLite's own check reads it.
    let mut at = 0;
    if is(0, &["explain"]) {
        at = if is(1, &["query"]) { 3 } else { 1 };
    }
    let kind = at + 1 + usize::from(is(at + 1, &["temp", "temporary"]));
    let end = if is(at, &["create"]) && is(kind, &["trigger"]) {
        let closed = dark
            .windows(2)
            .position(|pair| pair[0] == ";" && pair[1].eq_ignore_ascii_case("end"))
            .ok_or_else(|| Error::Query("The trigger has no END after its statements".into()))?;
        closed + 2
    } else {
        dark.iter()
            .position(|word| *word == ";")
            .unwrap_or(dark.len())
    };
    if dark
        .get(end..)
        .unwrap_or_default()
        .iter()
        .any(|w| *w != ";")
    {
        return Err(Error::Query("Run one statement at a time".into()));
    }
    Ok(())
}

/// `sql`, one statement, from its first word and without its semicolon.
pub(super) fn bare(sql: &str) -> Result<String> {
    Ok(pieces(sql)?
        .iter()
        .skip_while(|piece| matches!(piece, Piece::Blank(_)))
        .map(|piece| match piece {
            Piece::Semicolon => "",
            Piece::Blank(text) | Piece::Quoted(text) | Piece::Dark(text) => text,
        })
        .collect())
}

/**
 * Refuses the functions the program adds to SQLite's own: they read and write the server's files
 * and run programs there, in what looks like a `SELECT`, which no read-only mode stops.
 */
fn no_server_functions(dark: &[&str]) -> Result<()> {
    const REFUSED: [&str; 6] = [
        "readfile",
        "writefile",
        "edit",
        "load_extension",
        "fsdir",
        "zipfile",
    ];
    // After these a name is a new or written table's, its columns in the brackets.
    const WRITTEN: [&str; 3] = ["into", "table", "references"];
    // Read as a table too, its argument in the `WHERE`.
    const LISTS: [&str; 2] = ["fsdir", "zipfile"];
    // End a `FROM`; all reserved, so none can be an alias inside one.
    const ENDS: [&str; 11] = [
        "select",
        "values",
        "set",
        "where",
        "group",
        "having",
        "order",
        "limit",
        "union",
        "intersect",
        "except",
    ];
    let is_any = |word: &str, words: &[&str]| words.iter().any(|w| word.eq_ignore_ascii_case(w));
    let at = |ix: Option<usize>| ix.and_then(|ix| dark.get(ix)).copied().unwrap_or_default();
    // Whether a `FROM` is being read, in the brackets around and in these.
    let mut around = Vec::new();
    let mut in_from = false;
    // Whether a table's name comes next.
    let mut table_next = false;
    for (ix, word) in dark.iter().enumerate() {
        let is_table = std::mem::take(&mut table_next);
        match *word {
            "(" => {
                around.push(in_from);
                in_from = is_table;
                table_next = is_table;
            }
            ")" => in_from = around.pop().unwrap_or_default(),
            "," => table_next = in_from,
            // `IS DISTINCT FROM` compares values.
            word if is_any(word, &["from", "join"])
                && !is_any(at(ix.checked_sub(1)), &["distinct"]) =>
            {
                in_from = true;
                table_next = true;
            }
            word if is_any(word, &ENDS) => in_from = false,
            _ => {}
        }
        // The schema before a name says nothing of what it is: `main.fsdir`.
        if is_table && at(ix.checked_add(1)) == "." {
            table_next = true;
        }
        if *word == "." {
            table_next = is_table;
        }
        let name = word.trim_matches(['"', '`', '[', ']', '\'']);
        let first = if at(ix.checked_sub(1)) == "." {
            ix.checked_sub(2)
        } else {
            Some(ix)
        };
        let before = at(first.and_then(|first| first.checked_sub(1)));
        // `USING zipfile(…)` makes a table over a file.
        let called =
            at(ix.checked_add(1)) == "(" && !is_any(before, &WRITTEN) && is_any(name, &REFUSED);
        if called || (is_table && is_any(name, &LISTS)) {
            return Err(Error::Query(format!(
                "{name}() reaches the server's own files, so Kagi doesn't run it"
            )));
        }
    }
    Ok(())
}

/// `text` as a literal; the characters the shell's lines would lose are put in on the server.
pub(super) fn text_literal(text: &str) -> String {
    let mut text = text.to_owned();
    let mut put_in = String::new();
    let mut open = String::new();
    for (lost, code) in [('\0', 0), ('\r', 13)] {
        if text.contains(lost) {
            // Its ends differ, so it can't begin in the text around it.
            let stand_in = (0..=text.len())
                .map(|n| format!("~{n};"))
                .find(|stand_in| !text.contains(stand_in.as_str()))
                .unwrap_or_default();
            text = text.replace(lost, &stand_in);
            open.push_str("replace(");
            let _ = write!(put_in, ", '{stand_in}', char({code}))");
        }
    }
    format!("{open}{}{put_in}", Dialect::Sqlite.string_literal(&text))
}

pub(super) fn blob_literal(bytes: &[u8]) -> String {
    let mut literal = String::with_capacity(bytes.len() * 2 + 3);
    literal.push_str("x'");
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(literal, "{byte:02x}");
    }
    literal.push('\'');
    literal
}

/// `value` as [`rows`] reads it back whole: the program prints text only up to a NUL character.
/// An `a` before it shows the encoding, which `hex` takes from the database.
pub(super) fn whole(value: &str, mark: &str) -> String {
    format!(
        "CASE WHEN typeof({value}) = 'text' AND instr({value}, char(0)) \
         THEN '{mark}:' || hex('a') || ':' || hex({value}) ELSE {value} END"
    )
}

/// `.mode quote`'s rows, each cell an SQL literal, [`whole`]'s with `mark`; `None` for anything else.
pub(super) fn rows(mut out: &[u8], mark: &str) -> Option<Vec<Vec<Value>>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    while !out.is_empty() {
        let (value, rest) = cell(out, mark)?;
        row.push(value);
        let (separator, rest) = rest.split_first()?;
        match separator {
            b',' => {}
            b'\n' => rows.push(std::mem::take(&mut row)),
            _ => return None,
        }
        out = rest;
    }
    row.is_empty().then_some(rows)
}

fn cell<'a>(out: &'a [u8], mark: &str) -> Option<(Value, &'a [u8])> {
    if out.starts_with(b"'") {
        let (text, rest) = quoted(out)?;
        let hex = text
            .strip_prefix(mark)
            .and_then(|marked| marked.strip_prefix(':'));
        let text = match hex {
            Some(hex) => decoded(hex)?,
            None => text,
        };
        return Some((Value::Text(text), rest));
    }
    // Newer shells write control characters this way.
    if let Some(inner) = out.strip_prefix(b"unistr(") {
        let (text, rest) = quoted(inner)?;
        return Some((Value::Text(unescaped(&text)?), rest.strip_prefix(b")")?));
    }
    if out.starts_with(b"X'") || out.starts_with(b"x'") {
        let (hex, rest) = quoted(&out[1..])?;
        return Some((Value::Bytes(unhexed(&hex)?), rest));
    }
    let end = out.iter().position(|b| matches!(b, b',' | b'\n'))?;
    let (word, rest) = out.split_at(end);
    let word = std::str::from_utf8(word).ok()?;
    let value = match word {
        "NULL" => Value::Null,
        // `Inf` and `9.0e+999` both read as infinity.
        _ => match word.parse() {
            Ok(int) => Value::Int(int),
            Err(_) => Value::Float(word.parse().ok()?),
        },
    };
    Some((value, rest))
}

/// Text as [`whole`] sends it: an `a`, then the text, both in the database's encoding.
fn decoded(hex: &str) -> Option<String> {
    let (a, text) = hex.split_once(':')?;
    let bytes = unhexed(text)?;
    let unit: fn([u8; 2]) -> u16 = match a {
        "61" => return Some(String::from_utf8_lossy(&bytes).into_owned()),
        "6100" => u16::from_le_bytes,
        "0061" => u16::from_be_bytes,
        _ => return None,
    };
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| unit(*pair)).collect();
    Some(String::from_utf16_lossy(&units))
}

fn unhexed(hex: &str) -> Option<Vec<u8>> {
    hex.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

/// The text between quotes at the start of `out`, a doubled one being one; and what follows.
fn quoted(out: &[u8]) -> Option<(String, &[u8])> {
    let mut rest = out.strip_prefix(b"'")?;
    let mut text = Vec::new();
    loop {
        let end = rest.iter().position(|b| *b == b'\'')?;
        text.extend_from_slice(&rest[..end]);
        rest = &rest[end + 1..];
        let Some(more) = rest.strip_prefix(b"'") else {
            // As for a local file, bytes that aren't UTF-8 are replaced.
            let text = String::from_utf8(text)
                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
            return Some((text, rest));
        };
        text.push(b'\'');
        rest = more;
    }
}

/// `unistr`'s escapes: `\\` and `\u000a`.
fn unescaped(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('\\') {
            out.push('\\');
            rest = after;
        } else {
            let hex = rest.strip_prefix('u')?.get(..4)?;
            out.push(char::from_u32(u32::from_str_radix(hex, 16).ok()?)?);
            rest = &rest[5..];
        }
    }
    out.push_str(rest);
    Some(out)
}

/// The shell's error in what it said on stderr, without its "Runtime error near line 9:".
pub(super) fn error(said: &str) -> Option<String> {
    const STARTS: [&str; 4] = ["Error", "Parse error", "Runtime error", "SQL error"];
    let line = said
        .lines()
        .find(|line| STARTS.iter().any(|start| line.starts_with(start)))?;
    let message = match line.split_once("near line ") {
        Some((_, rest)) => rest.split_once(": ").map_or(rest, |(_, message)| message),
        None => line.split_once(": ").map_or(line, |(_, message)| message),
    };
    // Its result code, in brackets at the end.
    let code = message
        .rsplit_once(" (")
        .filter(|(_, code)| code.trim_end_matches(')').parse::<u32>().is_ok());
    Some(code.map_or(message, |(message, _)| message).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(sql: &str) -> String {
        prepared(sql).unwrap().unwrap()
    }

    #[test]
    fn no_line_reads_as_the_shell_s_own_command() {
        assert_eq!(sent("SELECT 1"), "SELECT 1");
        assert_eq!(sent(".shell rm x"), "/**/.shell rm x");
        assert_eq!(sent("-- a\n.shell x"), "-- a\n/**/.shell x");
        assert_eq!(
            sent("/* a\n.shell x\n*/ SELECT 1"),
            "/* a\n .shell x\n*/ SELECT 1"
        );
        assert_eq!(
            sent("UPDATE t SET a = b\n/\n2 WHERE id = 1"),
            "UPDATE t SET a = b\n/**//\n2 WHERE id = 1"
        );
        assert_eq!(sent("SELECT 1 AS\n  GO"), "SELECT 1 AS\n  /**/GO");
        assert_eq!(sent("SELECT 'a\n.b'"), "SELECT 'a\n.b'", "data stays");
        let select = bare("-- a\n /* b */ SELECT ';' ; -- c;").unwrap();
        assert_eq!(select, "SELECT ';'  -- c;");
        assert!(prepared(" -- nothing\n ; ").unwrap().is_none());
    }

    #[test]
    fn numbered_parameters_leave_quoted_names_alone() {
        assert_eq!(
            numbered("SELECT ?2 FROM \"a?1\" WHERE x=?1", &["it's", "b"]).unwrap(),
            "SELECT 'b' FROM \"a?1\" WHERE x='it''s'"
        );
    }

    #[test]
    fn only_one_finished_statement_is_sent() {
        for sql in [
            "SELECT 1; SELECT 2",
            "SELECT 'open",
            "SELECT [open",
            "/* open",
            "SELECT 'a\r\nb'",
            "SELECT '\0'",
            "CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1",
            "CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; END; DROP TABLE a",
        ] {
            assert!(prepared(sql).is_err(), "{sql}");
        }
        for sql in [
            "SELECT 1;",
            "SELECT ';' AS [;] -- ;",
            "CREATE TEMP TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; SELECT CASE 1 WHEN 1 THEN 2 END; END;",
        ] {
            assert!(prepared(sql).unwrap().is_some(), "{sql}");
        }
    }

    #[test]
    fn functions_that_reach_the_server_s_files_are_refused() {
        for sql in [
            "SELECT writefile('/x', 'y')",
            "SELECT \"WriteFile\" /* a */ ('/x', 'y')",
            "SELECT edit('', 'sh')",
            "CREATE VIRTUAL TABLE z USING zipfile('/x')",
            "SELECT data FROM fsdir WHERE path = '/x'",
            "SELECT data FROM t, fsdir AS f WHERE f.path = '/x'",
            "SELECT data FROM t JOIN u ON t.a = u.a, \"fsdir\" WHERE path = '/x'",
            "SELECT data FROM t AS window, fsdir WHERE path = '/x'",
            "SELECT data FROM (fsdir) WHERE path = '/x'",
            "SELECT data FROM ((t, FSDIR)) WHERE path = '/x'",
            "SELECT data FROM 'fsdir' WHERE path = '/x'",
            "SELECT data FROM main.fsdir WHERE path = '/x'",
            "SELECT data FROM t, main /**/ . [fsdir] WHERE path = '/x'",
            "SELECT data FROM main.fsdir('/x')",
            "SELECT a FROM t WHERE a IN (SELECT data FROM u, zipfile WHERE file = '/x')",
        ] {
            assert!(prepared(sql).is_err(), "{sql}");
        }
        for sql in [
            "INSERT INTO edit (a) VALUES ('writefile(1)')",
            "INSERT INTO \"main\".\"edit\" (a) VALUES (1)",
            "SELECT edit FROM t",
            "SELECT a, zipfile, t.zipfile FROM t, u WHERE zipfile = 'zipfile' ORDER BY a, zipfile",
            "SELECT a FROM t, (SELECT b, fsdir FROM u) WHERE a IN ('b', 'fsdir')",
            "SELECT a FROM t, json_each(t.b, 'zipfile')",
            "SELECT a FROM (VALUES (1, 'a'), (2, 'zipfile'))",
            "SELECT a FROM t WHERE a IS NOT DISTINCT FROM 'zipfile'",
            "INSERT INTO main.zipfile (a, zipfile) VALUES ('b', 'zipfile'), ('zipfile', 'c')",
            "UPDATE t SET a = 1, zipfile = 'zipfile' WHERE a = 'fsdir'",
        ] {
            assert!(prepared(sql).is_ok(), "{sql}");
        }
    }

    #[test]
    fn quoted_rows_read_back_as_typed_values() {
        let old = "'id','it''s'\n1,'a\nb,c'\n-9223372036854775808,X'00ff'\nNULL,-Inf\n3.0,x''\n";
        let text = |s: &str| Value::Text(s.into());
        assert_eq!(
            rows(old.as_bytes(), "m").unwrap(),
            [
                vec![text("id"), text("it's")],
                vec![Value::Int(1), text("a\nb,c")],
                vec![Value::Int(i64::MIN), Value::Bytes(vec![0, 255])],
                vec![Value::Null, Value::Float(f64::NEG_INFINITY)],
                vec![Value::Float(3.0), Value::Bytes(Vec::new())],
            ]
        );
        assert_eq!(
            rows(b"unistr('a\\u000a\\\\''\xc3\xa9'),9.0e+999\n", "m").unwrap(),
            [vec![text("a\n\\'\u{e9}"), Value::Float(f64::INFINITY)]]
        );
        assert_eq!(rows(b"m:61:610062'\n", "m"), None);
        assert_eq!(
            rows(
                b"'m:61:610062','m:6100:E9000000','m:0061:00E90000','m'\n",
                "m"
            )
            .unwrap(),
            [vec![
                text("a\0b"),
                text("\u{e9}\0"),
                text("\u{e9}\0"),
                text("m")
            ]]
        );
        assert_eq!(rows(b"", "m").unwrap(), Vec::<Vec<Value>>::new());
        for bad in ["1", "'open\n", "what\n", "1,", "x'0g'\n", "unistr('\\q')\n"] {
            assert!(rows(bad.as_bytes(), "m").is_none(), "{bad}");
        }
    }

    #[test]
    fn literals_survive_the_shell_s_lines() {
        assert_eq!(text_literal("it's\n.x"), "'it''s\n.x'");
        assert_eq!(
            text_literal("~0;\r\n\0"),
            "replace(replace('~0;~2;\n~1;', '~1;', char(0)), '~2;', char(13))"
        );
        assert_eq!(blob_literal(&[0, 255]), "x'00ff'");
    }

    #[test]
    fn errors_lose_the_shell_s_line_numbers() {
        let said = |text| error(text).unwrap();
        assert_eq!(
            said("Runtime error near line 3: UNIQUE constraint failed: t.id (19)\n"),
            "UNIQUE constraint failed: t.id"
        );
        assert_eq!(
            said(
                "Parse error near line 9: near \".\": syntax error\n  .shell\n  ^--- error here\n"
            ),
            "near \".\": syntax error"
        );
        assert_eq!(said("Error: near line 1: interrupted\n"), "interrupted");
        assert_eq!(
            said("Error: file is not a database\n"),
            "file is not a database"
        );
        assert_eq!(error("Program interrupted.\n"), None);
    }
}
