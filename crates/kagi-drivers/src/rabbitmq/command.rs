/*!
 * The query tab's commands, a line each as `kagi_core::command_line` splits them
 * (safe mode reads the same words).
 */

use kagi_core::{Error, Result};

/// How the commands go, for a line that isn't one.
pub(super) const USAGE: &str = "Commands: OVERVIEW, VHOSTS, QUEUES, EXCHANGES, BINDINGS [exchange], \
     PEEK queue [count], PUBLISH exchange routing-key payload, PURGE queue";

/// Messages a `PEEK` takes when it doesn't say.
pub(super) const PEEK_DEFAULT: usize = 50;

/// A command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Command {
    Overview,
    Vhosts,
    Queues,
    Exchanges,
    Bindings(Option<String>),
    Peek {
        queue: String,
        count: usize,
    },
    Publish {
        exchange: String,
        routing_key: String,
        payload: Vec<u8>,
    },
    Purge(String),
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
    let name = String::from_utf8_lossy(&first).into_owned();
    let command = match first.as_slice() {
        b"OVERVIEW" => Command::Overview,
        b"VHOSTS" => Command::Vhosts,
        b"QUEUES" => Command::Queues,
        b"EXCHANGES" => Command::Exchanges,
        b"BINDINGS" => match words.next() {
            Some(word) => Command::Bindings(Some(
                String::from_utf8(word)
                    .map_err(|_| Error::Query("an exchange isn't text".into()))?,
            )),
            None => Command::Bindings(None),
        },
        b"PEEK" => {
            let queue = next_text(&mut words, &name, "a queue")?;
            let count = match next_text(&mut words, &name, "a count") {
                Ok(count) => count
                    .parse()
                    .ok()
                    .filter(|&count| count > 0)
                    .ok_or_else(|| Error::Query(format!("{count} isn't a count of messages")))?,
                Err(_) => PEEK_DEFAULT,
            };
            Command::Peek { queue, count }
        }
        b"PUBLISH" => {
            let exchange = next_text(&mut words, &name, "an exchange")?;
            let routing_key = next_text(&mut words, &name, "a routing key")?;
            let payload = words.next().unwrap_or_default();
            Command::Publish {
                exchange,
                routing_key,
                payload,
            }
        }
        b"PURGE" => Command::Purge(next_text(&mut words, &name, "a queue")?),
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

fn next_text(
    words: &mut impl Iterator<Item = Vec<u8>>,
    command: &str,
    what: &str,
) -> Result<String> {
    let word = words
        .next()
        .ok_or_else(|| Error::Query(format!("{command} needs {what}")))?;
    String::from_utf8(word).map_err(|_| Error::Query(format!("{what} isn't text")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Command> {
        parse(kagi_core::command_line::words(line)?)
    }

    #[test]
    fn commands_read_their_words() {
        assert_eq!(read("queues").unwrap(), Command::Queues);
        assert_eq!(read("BINDINGS").unwrap(), Command::Bindings(None));
        assert_eq!(
            read("bindings orders").unwrap(),
            Command::Bindings(Some("orders".into()))
        );
        assert_eq!(
            read("PEEK orders.created").unwrap(),
            Command::Peek {
                queue: "orders.created".into(),
                count: PEEK_DEFAULT
            }
        );
        assert_eq!(
            read("peek q 5").unwrap(),
            Command::Peek {
                queue: "q".into(),
                count: 5
            }
        );
        assert_eq!(
            read(r#"PUBLISH "" orders "{\"id\":1}""#).unwrap(),
            Command::Publish {
                exchange: String::new(),
                routing_key: "orders".into(),
                payload: br#"{"id":1}"#.to_vec(),
            }
        );
        assert_eq!(
            read("PUBLISH orders order.eu").unwrap(),
            Command::Publish {
                exchange: "orders".into(),
                routing_key: "order.eu".into(),
                payload: Vec::new(),
            },
            "an empty message"
        );
        assert_eq!(read("purge dlq").unwrap(), Command::Purge("dlq".into()));
    }

    #[test]
    fn mistakes_say_how_commands_go() {
        assert!(read("peek").is_err());
        assert!(read("peek q 0").is_err());
        assert!(read("peek q many").is_err());
        assert!(read("purge").is_err());
        assert!(read("queues now").is_err());
        assert!(matches!(read("SELECT 1"), Err(Error::Query(m)) if m == USAGE));
    }
}
