/*!
 * The query tab's commands, a line each as `kagi_core::command_line` splits them ([`USAGE`]).
 * `CONSUME` reads without joining a group, so no one's offsets move.
 */

use kagi_core::{Error, Result};

/// How the commands go, for a line that isn't one.
pub(super) const USAGE: &str = "Commands: TOPICS, GROUPS, BROKERS, LAG group, \
     CONSUME topic [PARTITION p] [FROM -n | offset | EARLIEST] [LIMIT n], \
     PRODUCE topic [KEY key] [PARTITION p] payload";

/// The messages a `CONSUME` gives when no `LIMIT` says.
pub(super) const CONSUME_DEFAULT: usize = 100;

/// Where a `CONSUME` starts on each partition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum From {
    /// This many back from the end.
    Last(i64),
    Offset(i64),
    /// The first kept.
    Earliest,
}

/// A command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Command {
    Topics,
    Groups,
    Brokers,
    Lag(String),
    Consume {
        topic: String,
        partition: Option<i32>,
        from: From,
        limit: usize,
    },
    Produce {
        topic: String,
        key: Option<Vec<u8>>,
        partition: Option<i32>,
        payload: Vec<u8>,
    },
}

/**
 * The command `words` say.
 *
 * # Errors
 * [`Error::Query`] with [`USAGE`] for anything else.
 */
pub(super) fn parse(words: Vec<Vec<u8>>) -> Result<Command> {
    let mut words = words.into_iter();
    let first = words.next().unwrap_or_default().to_ascii_uppercase();
    let command = match first.as_slice() {
        b"TOPICS" => Command::Topics,
        b"GROUPS" => Command::Groups,
        b"BROKERS" => Command::Brokers,
        b"LAG" => Command::Lag(text(words.next(), "LAG needs a consumer group")?),
        b"CONSUME" => {
            let topic = text(words.next(), "CONSUME needs a topic")?;
            let (mut partition, mut from, mut limit) = (None, From::Last(20), CONSUME_DEFAULT);
            while let Some(word) = words.next() {
                let value = text(words.next(), "Each option needs its value")?;
                match word.to_ascii_uppercase().as_slice() {
                    b"PARTITION" => partition = Some(number(&value)?),
                    b"FROM" => from = start(&value)?,
                    b"LIMIT" => {
                        limit = number::<usize>(&value)?.max(1);
                    }
                    _ => return Err(Error::Query(USAGE.into())),
                }
            }
            if matches!(from, From::Offset(_)) && partition.is_none() {
                return Err(Error::Query(
                    "An offset is one partition's: name it with PARTITION".into(),
                ));
            }
            Command::Consume {
                topic,
                partition,
                from,
                limit,
            }
        }
        b"PRODUCE" => {
            let topic = text(words.next(), "PRODUCE needs a topic")?;
            let (mut key, mut partition) = (None, None);
            // Options, then the payload as the last word.
            while words.len() > 1 {
                let word = words.next().unwrap_or_default();
                match word.to_ascii_uppercase().as_slice() {
                    b"KEY" => key = words.next(),
                    b"PARTITION" => {
                        partition = Some(number(&text(words.next(), "PARTITION needs a number")?)?);
                    }
                    _ => return Err(Error::Query(USAGE.into())),
                }
            }
            Command::Produce {
                topic,
                key,
                partition,
                payload: words.next().unwrap_or_default(),
            }
        }
        _ => return Err(Error::Query(USAGE.into())),
    };
    match words.next() {
        Some(extra) => Err(Error::Query(format!(
            "{} was one word too many: {USAGE}",
            String::from_utf8_lossy(&extra)
        ))),
        None => Ok(command),
    }
}

fn text(word: Option<Vec<u8>>, missing: &str) -> Result<String> {
    let word = word.ok_or_else(|| Error::Query(missing.into()))?;
    String::from_utf8(word).map_err(|_| Error::Query(format!("{missing}, as text")))
}

fn number<T: std::str::FromStr>(text: &str) -> Result<T> {
    text.parse()
        .map_err(|_| Error::Query(format!("{text} isn't a number")))
}

fn start(text: &str) -> Result<From> {
    if text.eq_ignore_ascii_case("earliest") {
        return Ok(From::Earliest);
    }
    let n: i64 = number(text)?;
    if n >= 0 {
        return Ok(From::Offset(n));
    }
    n.checked_neg()
        .map(From::Last)
        .ok_or_else(|| Error::Query(format!("{text} is too far back")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Command> {
        parse(kagi_core::command_line::words(line)?)
    }

    #[test]
    fn commands_read_their_words() {
        assert_eq!(read("topics").unwrap(), Command::Topics);
        assert_eq!(read("LAG billing").unwrap(), Command::Lag("billing".into()));
        assert_eq!(
            read("CONSUME orders").unwrap(),
            Command::Consume {
                topic: "orders".into(),
                partition: None,
                from: From::Last(20),
                limit: CONSUME_DEFAULT,
            }
        );
        assert_eq!(
            read("consume orders partition 2 from 1500 limit 5").unwrap(),
            Command::Consume {
                topic: "orders".into(),
                partition: Some(2),
                from: From::Offset(1500),
                limit: 5,
            }
        );
        assert_eq!(
            read("CONSUME orders FROM earliest").unwrap(),
            Command::Consume {
                topic: "orders".into(),
                partition: None,
                from: From::Earliest,
                limit: CONSUME_DEFAULT,
            }
        );
        assert_eq!(
            read(r#"PRODUCE orders KEY ord_9 "{\"id\":9}""#).unwrap(),
            Command::Produce {
                topic: "orders".into(),
                key: Some(b"ord_9".to_vec()),
                partition: None,
                payload: br#"{"id":9}"#.to_vec(),
            }
        );
        assert_eq!(
            read("PRODUCE orders PARTITION 1 hello").unwrap(),
            Command::Produce {
                topic: "orders".into(),
                key: None,
                partition: Some(1),
                payload: b"hello".to_vec(),
            }
        );
    }

    #[test]
    fn mistakes_say_how_commands_go() {
        assert!(read("LAG").is_err());
        assert!(
            read("CONSUME orders FROM 10").is_err(),
            "an offset needs its partition"
        );
        assert!(read("CONSUME orders PARTITION x").is_err());
        assert!(read("CONSUME orders SINCE 1").is_err());
        assert!(read("CONSUME orders FROM -9223372036854775808").is_err());
        assert!(read("PRODUCE").is_err());
        assert!(read("TOPICS now").is_err());
        assert!(matches!(read("SELECT 1"), Err(Error::Query(m)) if m == USAGE));
    }
}
