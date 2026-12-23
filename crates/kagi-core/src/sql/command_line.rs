/*!
 * Command lines for the engines whose query tab takes commands a line each, split and quoted as
 * `redis-cli` does. The driver runs what these split, and safe mode judges the same words.
 */

use std::fmt::Write as _;

use crate::{Error, Result};

/**
 * The words of one command line; `"…"` and `'…'` keep spaces, `"…"` taking `redis-cli`'s escapes (`\n`, `\xHH`).
 *
 * # Errors
 * [`Error::Query`] for a quote left open.
 */
pub fn words(line: &str) -> Result<Vec<Vec<u8>>> {
    let mut words = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut word = Vec::new();
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            chars.next();
            match c {
                '"' => loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some('n') => word.push(b'\n'),
                            Some('t') => word.push(b'\t'),
                            Some('r') => word.push(b'\r'),
                            Some('x') => {
                                let hex: String = chars.by_ref().take(2).collect();
                                let byte = u8::from_str_radix(&hex, 16).map_err(|_| {
                                    Error::Query(format!("\\x{hex} is not a byte in hex"))
                                })?;
                                word.push(byte);
                            }
                            Some(other) => push_char(&mut word, other),
                            None => return Err(open_quote()),
                        },
                        Some(other) => push_char(&mut word, other),
                        None => return Err(open_quote()),
                    }
                },
                '\'' => loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(other) => push_char(&mut word, other),
                        None => return Err(open_quote()),
                    }
                },
                other => push_char(&mut word, other),
            }
        }
        words.push(word);
    }
    Ok(words)
}

fn push_char(word: &mut Vec<u8>, c: char) {
    let mut buffer = [0; 4];
    word.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
}

fn open_quote() -> Error {
    Error::Query("A quote is left open".into())
}

/// Each line's words; a line that can't be split doesn't run, so is left out.
pub(crate) fn split_lines(text: &str) -> impl Iterator<Item = Vec<Vec<u8>>> + '_ {
    lines(text).filter_map(|line| words(line).ok())
}

/// The command lines of `text`: its non-empty lines that aren't `#` comments.
pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

/**
 * The command publishing `payload` to `topic` (`PUBLISH "topic" "payload" QOS 1 RETAIN`), quoted so it
 * splits back as it was, bytes that aren't UTF-8 as `\xHH`.
 */
#[must_use]
pub fn publish_command(topic: &str, payload: &[u8], qos: u8, retain: bool) -> String {
    let mut command = format!("PUBLISH {} {}", quoted(topic), quoted_payload(payload));
    if qos > 0 {
        let _ = write!(command, " QOS {}", qos.min(2));
    }
    if retain {
        command.push_str(" RETAIN");
    }
    command
}

/// The command publishing `payload` through RabbitMQ's `exchange` (empty: the default one) with `routing_key`.
#[must_use]
pub fn exchange_publish_command(exchange: &str, routing_key: &str, payload: &[u8]) -> String {
    format!(
        "PUBLISH {} {} {}",
        quoted(exchange),
        quoted(routing_key),
        quoted_payload(payload)
    )
}

/// The command producing `payload` to Kafka's `topic`: `PRODUCE "topic" KEY "key" "payload"`, the key optional.
#[must_use]
pub fn produce_command(topic: &str, key: Option<&[u8]>, payload: &[u8]) -> String {
    let key = key.map_or_else(String::new, |key| format!(" KEY {}", quoted_payload(key)));
    format!("PRODUCE {}{key} {}", quoted(topic), quoted_payload(payload))
}

fn quoted_payload(payload: &[u8]) -> String {
    match std::str::from_utf8(payload) {
        Ok(text) => quoted(text),
        Err(_) => quoted_bytes(payload),
    }
}

fn quoted_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 4 + 2);
    out.push('"');
    for &byte in bytes {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7E => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "\\x{byte:02x}");
            }
        }
    }
    out.push('"');
    out
}

fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() && u32::from(c) < 0x80 => {
                let _ = write!(out, "\\x{:02x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(line: &str) -> Vec<String> {
        words(line)
            .unwrap()
            .into_iter()
            .map(|w| String::from_utf8(w).unwrap())
            .collect()
    }

    #[test]
    fn words_split_like_redis_cli() {
        assert_eq!(split("  SET  k  v "), ["SET", "k", "v"]);
        assert_eq!(
            split(r#"HSET user:1 name "Ana B""#),
            ["HSET", "user:1", "name", "Ana B"]
        );
        assert_eq!(split(r#"SET k "a\"b\nc""#), ["SET", "k", "a\"b\nc"]);
        assert_eq!(split("SET k 'it''s'"), ["SET", "k", "its"]);
        assert_eq!(words(r#"SET k "\x00\xff""#).unwrap()[2], [0, 255]);
        assert_eq!(split("SET k Zürich🐕"), ["SET", "k", "Zürich🐕"]);
        assert!(matches!(words(r#"SET k "open"#), Err(Error::Query(_))));
        assert_eq!(split(""), Vec::<String>::new());
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let found: Vec<_> = lines("# setup\nSET a 1\n\n  GET a  \n").collect();
        assert_eq!(found, ["SET a 1", "GET a"]);
    }

    #[test]
    fn a_publish_command_quotes_what_would_break_it() {
        let binary = [0xA1, b'"', 0x01, b'k'];
        let command = publish_command("s", &binary, 0, false);
        assert_eq!(command, r#"PUBLISH "s" "\xa1\"\x01k""#);
        let words = words(&command).unwrap();
        assert_eq!(words[2], binary);
        let text = publish_command("s", "café 🐕".as_bytes(), 0, false);
        assert_eq!(text, r#"PUBLISH "s" "café 🐕""#, "text stays readable");
        assert_eq!(
            publish_command("a b/c", b"{\"t\": 1}\n", 1, true),
            r#"PUBLISH "a b/c" "{\"t\": 1}\n" QOS 1 RETAIN"#
        );
        assert_eq!(publish_command("s", b"", 0, false), r#"PUBLISH "s" """#);
        assert_eq!(
            publish_command("s", "\u{1}\\".as_bytes(), 9, false),
            r#"PUBLISH "s" "\x01\\" QOS 2"#
        );
    }

    #[test]
    fn an_exchange_publish_names_the_exchange_then_the_key() {
        assert_eq!(
            exchange_publish_command("", "orders q", b"{\"a\":1}"),
            r#"PUBLISH "" "orders q" "{\"a\":1}""#
        );
        assert_eq!(
            exchange_publish_command("x", "", &[0xff]),
            r#"PUBLISH "x" "" "\xff""#
        );
    }

    #[test]
    fn a_produce_names_its_key_only_where_it_has_one() {
        assert_eq!(
            produce_command("orders", None, b"{}"),
            r#"PRODUCE "orders" "{}""#
        );
        let command = produce_command("orders", Some(&[0xff]), b"x y");
        assert_eq!(command, r#"PRODUCE "orders" KEY "\xff" "x y""#);
        assert_eq!(words(&command).unwrap()[3], [0xff]);
    }
}
