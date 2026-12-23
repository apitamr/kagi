/*!
 * The query tab's commands, a line each, split as [`kagi_core::command_line`]
 * splits them; [`USAGE`] lists them.
 */

use kagi_core::{Error, Result};

use super::proto::subject_problem;

/// Most messages `STREAM` shows when `LAST` isn't given.
pub(super) const STREAM_LAST: usize = 100;
/// Most messages `LAST` may ask for.
pub(super) const STREAM_LAST_MAX: usize = 10_000;

/// One command.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Publish {
        subject: String,
        payload: Vec<u8>,
    },
    Request {
        subject: String,
        payload: Vec<u8>,
    },
    Subscribe {
        subject: String,
        queue: Option<String>,
    },
    Unsubscribe {
        subject: String,
    },
    Subscriptions,
    Clear,
    Streams,
    Stream {
        name: String,
        subject: Option<String>,
        last: usize,
    },
    Kv(Kv),
    Info,
}

/// A key-value command.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kv {
    Buckets,
    Keys {
        bucket: String,
    },
    Get {
        bucket: String,
        key: String,
    },
    History {
        bucket: String,
        key: String,
    },
    Put {
        bucket: String,
        key: String,
        value: Vec<u8>,
        create: bool,
    },
    Delete {
        bucket: String,
        key: String,
        purge: bool,
    },
}

/// What to type, for an empty tab or an unknown command.
pub(super) const USAGE: &str = "Type a command: PUB subject payload, REQ subject payload, \
     SUB subject, UNSUB subject, SUBSCRIPTIONS, CLEAR, STREAMS, STREAM name [subject] [LAST n], \
     KV BUCKETS|KEYS|GET|HISTORY|PUT|CREATE|DEL|PURGE … or INFO";

/**
 * The command `words` (one line's) spell.
 *
 * # Errors
 * [`Error::Query`] for an unknown command, a word missing or extra, or a bad subject.
 */
pub(super) fn parse(words: Vec<Vec<u8>>) -> Result<Command> {
    let mut words = words.into_iter();
    let name = words.next().map(text).transpose()?.unwrap_or_default();
    let mut rest: Vec<Vec<u8>> = words.collect();
    let upper = name.to_ascii_uppercase();
    match upper.as_str() {
        "PUB" | "PUBLISH" | "REQ" | "REQUEST" => {
            if rest.len() > 2 {
                return Err(Error::Query(format!(
                    "{name} takes a subject and a payload: quote a payload with spaces"
                )));
            }
            let mut rest = rest.into_iter();
            let subject = rest
                .next()
                .map(text)
                .transpose()?
                .ok_or_else(|| Error::Query(format!("{name} needs a subject")))?;
            check(&subject, false)?;
            let payload = rest.next().unwrap_or_default();
            Ok(if upper.starts_with("PUB") {
                Command::Publish { subject, payload }
            } else {
                Command::Request { subject, payload }
            })
        }
        "SUB" | "SUBSCRIBE" => {
            let queue = match rest.len() {
                1 => None,
                3 if text(rest[1].clone())?.eq_ignore_ascii_case("QUEUE") => {
                    Some(text(rest.remove(2))?)
                }
                _ => return Err(Error::Query("SUB takes a subject, then QUEUE group".into())),
            };
            let subject = text(rest.remove(0))?;
            check(&subject, true)?;
            Ok(Command::Subscribe { subject, queue })
        }
        "UNSUB" | "UNSUBSCRIBE" => {
            let [subject] = one_word(&name, rest)?;
            Ok(Command::Unsubscribe { subject })
        }
        "SUBSCRIPTIONS" if rest.is_empty() => Ok(Command::Subscriptions),
        "CLEAR" if rest.is_empty() => Ok(Command::Clear),
        "STREAMS" if rest.is_empty() => Ok(Command::Streams),
        "INFO" if rest.is_empty() => Ok(Command::Info),
        "SUBSCRIPTIONS" | "CLEAR" | "STREAMS" | "INFO" => {
            Err(Error::Query(format!("{name} takes nothing after it")))
        }
        "STREAM" => stream(rest),
        "KV" => kv(rest).map(Command::Kv),
        _ => Err(Error::Query(format!(
            "{name} isn't a command here. {USAGE}"
        ))),
    }
}

fn stream(words: Vec<Vec<u8>>) -> Result<Command> {
    let mut words = words.into_iter().map(text);
    let name = words
        .next()
        .transpose()?
        .ok_or_else(|| Error::Query("STREAM needs a stream's name".into()))?;
    let mut subject = None;
    let mut last = STREAM_LAST;
    while let Some(word) = words.next().transpose()? {
        if word.eq_ignore_ascii_case("LAST") {
            let n = words
                .next()
                .transpose()?
                .ok_or_else(|| Error::Query("LAST needs a number".into()))?;
            last = n
                .parse()
                .ok()
                .filter(|n| (1..=STREAM_LAST_MAX).contains(n))
                .ok_or_else(|| {
                    Error::Query(format!(
                        "LAST {n}: give a number from 1 to {STREAM_LAST_MAX}"
                    ))
                })?;
        } else if subject.is_none() {
            check(&word, true)?;
            subject = Some(word);
        } else {
            return Err(Error::Query(
                "STREAM takes a name, a subject and LAST n".into(),
            ));
        }
    }
    Ok(Command::Stream {
        name,
        subject,
        last,
    })
}

fn kv(words: Vec<Vec<u8>>) -> Result<Kv> {
    let mut words = words.into_iter();
    let what = words.next().map(text).transpose()?.unwrap_or_default();
    let rest: Vec<Vec<u8>> = words.collect();
    let upper = what.to_ascii_uppercase();
    match upper.as_str() {
        "BUCKETS" if rest.is_empty() => Ok(Kv::Buckets),
        "KEYS" => {
            let [bucket] = one_word("KV KEYS", rest)?;
            Ok(Kv::Keys { bucket })
        }
        "GET" | "HISTORY" | "DEL" | "DELETE" | "PURGE" => {
            let [bucket, key] = two_words(&format!("KV {upper}"), rest)?;
            Ok(match upper.as_str() {
                "GET" => Kv::Get { bucket, key },
                "HISTORY" => Kv::History { bucket, key },
                _ => Kv::Delete {
                    bucket,
                    key,
                    purge: upper == "PURGE",
                },
            })
        }
        "PUT" | "CREATE" => {
            if rest.len() != 3 {
                return Err(Error::Query(format!(
                    "KV {upper} takes a bucket, a key and a value"
                )));
            }
            let mut rest = rest.into_iter();
            let bucket = rest.next().map(text).transpose()?.unwrap_or_default();
            let key = rest.next().map(text).transpose()?.unwrap_or_default();
            Ok(Kv::Put {
                bucket,
                key,
                value: rest.next().unwrap_or_default(),
                create: upper == "CREATE",
            })
        }
        _ => Err(Error::Query(
            "KV takes BUCKETS, KEYS, GET, HISTORY, PUT, CREATE, DEL or PURGE".into(),
        )),
    }
}

fn one_word(name: &str, words: Vec<Vec<u8>>) -> Result<[String; 1]> {
    match <[Vec<u8>; 1]>::try_from(words) {
        Ok([a]) => Ok([text(a)?]),
        Err(_) => Err(Error::Query(format!("{name} takes one word"))),
    }
}

fn two_words(name: &str, words: Vec<Vec<u8>>) -> Result<[String; 2]> {
    match <[Vec<u8>; 2]>::try_from(words) {
        Ok([a, b]) => Ok([text(a)?, text(b)?]),
        Err(_) => Err(Error::Query(format!("{name} takes a bucket and a key"))),
    }
}

fn check(subject: &str, wildcards: bool) -> Result<()> {
    match subject_problem(subject, wildcards) {
        Some(problem) => Err(Error::Query(problem)),
        None => Ok(()),
    }
}

fn text(word: Vec<u8>) -> Result<String> {
    String::from_utf8(word).map_err(|_| Error::Query("A name must be UTF-8 text".into()))
}

#[cfg(test)]
mod tests {
    use kagi_core::command_line::words;

    use super::*;

    fn read(line: &str) -> Result<Command> {
        parse(words(line).unwrap())
    }

    #[test]
    fn publishing_and_requests() {
        assert_eq!(
            read("pub orders.eu '{\"id\": 1}'").unwrap(),
            Command::Publish {
                subject: "orders.eu".into(),
                payload: b"{\"id\": 1}".to_vec()
            }
        );
        assert_eq!(
            read("REQ time.now").unwrap(),
            Command::Request {
                subject: "time.now".into(),
                payload: Vec::new()
            }
        );
        assert!(read("PUB orders.* x").is_err());
        assert!(read("PUB a b c").is_err());
        assert!(read("PUB").is_err());
    }

    #[test]
    fn subscriptions() {
        assert_eq!(
            read("SUB orders.> QUEUE workers").unwrap(),
            Command::Subscribe {
                subject: "orders.>".into(),
                queue: Some("workers".into())
            }
        );
        assert!(read("SUB a b").is_err());
        assert_eq!(read("subscriptions").unwrap(), Command::Subscriptions);
        assert!(read("CLEAR now").is_err());
    }

    #[test]
    fn streams_and_buckets() {
        assert_eq!(
            read("STREAM ORDERS orders.eu.* LAST 5").unwrap(),
            Command::Stream {
                name: "ORDERS".into(),
                subject: Some("orders.eu.*".into()),
                last: 5
            }
        );
        assert!(read("STREAM ORDERS LAST 0").is_err());
        assert!(read("STREAM ORDERS LAST 50000000").is_err());
        assert_eq!(
            read("KV PUT config app.theme dark").unwrap(),
            Command::Kv(Kv::Put {
                bucket: "config".into(),
                key: "app.theme".into(),
                value: b"dark".to_vec(),
                create: false
            })
        );
        assert_eq!(
            read("kv purge config a").unwrap(),
            Command::Kv(Kv::Delete {
                bucket: "config".into(),
                key: "a".into(),
                purge: true
            })
        );
        assert!(read("KV GET config").is_err());
        assert!(read("KV DROP x").is_err());
        assert!(read("NOPE").is_err());
    }
}
