/*!
 * The query tab's commands, a line each ([`USAGE`]), words split as `kagi_core::command_line`
 * splits them. An empty payload (`''`) with `RETAIN` clears the topic's retained message.
 */

use kagi_core::{Error, Result};

/// One command.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Publish {
        topic: String,
        payload: Vec<u8>,
        qos: u8,
        retain: bool,
    },
    Subscribe {
        filters: Vec<String>,
        qos: u8,
    },
    Unsubscribe {
        filters: Vec<String>,
    },
    Subscriptions,
    Series {
        filter: String,
        path: Option<String>,
    },
    Clear,
}

/// What to type, for an empty tab or an unknown command.
pub(super) const USAGE: &str = "Type a command: PUBLISH topic payload [QOS n] [RETAIN], \
     SUBSCRIBE filter [QOS n], UNSUBSCRIBE filter, SUBSCRIPTIONS, SERIES filter [path] or CLEAR";

/**
 * The command `words` (one line's) spell.
 *
 * # Errors
 * [`Error::Query`] for an unknown command, a missing word, a bad QoS, or a topic MQTT refuses.
 */
pub(super) fn parse(words: Vec<Vec<u8>>) -> Result<Command> {
    let mut words = words.into_iter();
    let name = words.next().map(text).transpose()?.unwrap_or_default();
    let rest: Vec<Vec<u8>> = words.collect();
    match name.to_ascii_uppercase().as_str() {
        "PUBLISH" => {
            let mut rest = rest.into_iter();
            let topic = rest
                .next()
                .map(text)
                .transpose()?
                .ok_or_else(|| Error::Query("PUBLISH needs a topic and a payload".into()))?;
            check_topic(&topic)?;
            let payload = rest
                .next()
                .ok_or_else(|| Error::Query("PUBLISH needs a payload after the topic".into()))?;
            let options = Options::read(rest)?;
            Ok(Command::Publish {
                topic,
                payload,
                qos: options.qos,
                retain: options.retain,
            })
        }
        "SUBSCRIBE" => {
            let (filters, options) = filters_then_options(rest)?;
            if options.retain {
                return Err(Error::Query("RETAIN goes with PUBLISH".into()));
            }
            Ok(Command::Subscribe {
                filters,
                qos: options.qos,
            })
        }
        "UNSUBSCRIBE" => {
            let (filters, options) = filters_then_options(rest)?;
            if options != Options::default() {
                return Err(Error::Query("UNSUBSCRIBE takes filters only".into()));
            }
            Ok(Command::Unsubscribe { filters })
        }
        "SUBSCRIPTIONS" if rest.is_empty() => Ok(Command::Subscriptions),
        "SERIES" => {
            let mut rest = rest.into_iter().map(text);
            let filter = rest.next().transpose()?.ok_or_else(|| {
                Error::Query("SERIES needs a topic filter, e.g. SERIES sensors/+/temp $.t".into())
            })?;
            check_filter(&filter)?;
            let path = rest.next().transpose()?;
            if rest.next().is_some() {
                return Err(Error::Query("SERIES takes a filter and a path".into()));
            }
            Ok(Command::Series { filter, path })
        }
        "CLEAR" if rest.is_empty() => Ok(Command::Clear),
        "SUBSCRIPTIONS" | "CLEAR" => Err(Error::Query(format!("{name} takes nothing after it"))),
        _ => Err(Error::Query(format!(
            "{name} isn't a command here. {USAGE}"
        ))),
    }
}

fn filters_then_options(words: Vec<Vec<u8>>) -> Result<(Vec<String>, Options)> {
    let split = words
        .iter()
        .position(|word| {
            let word = String::from_utf8_lossy(word);
            word.eq_ignore_ascii_case("QOS") || word.eq_ignore_ascii_case("RETAIN")
        })
        .unwrap_or(words.len());
    let mut words = words;
    let options = Options::read(words.split_off(split))?;
    let filters = words.into_iter().map(text).collect::<Result<Vec<_>>>()?;
    if filters.is_empty() {
        return Err(Error::Query("Name a topic filter, e.g. sensors/#".into()));
    }
    for filter in &filters {
        check_filter(filter)?;
    }
    Ok((filters, options))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    qos: u8,
    retain: bool,
}

impl Options {
    fn read(words: impl IntoIterator<Item = Vec<u8>>) -> Result<Self> {
        let mut options = Self::default();
        let mut words = words.into_iter().map(text);
        while let Some(word) = words.next().transpose()? {
            match word.to_ascii_uppercase().as_str() {
                "RETAIN" => options.retain = true,
                "QOS" => {
                    let level = words.next().transpose()?.unwrap_or_default();
                    options.qos = match level.as_str() {
                        "0" => 0,
                        "1" => 1,
                        "2" => 2,
                        _ => return Err(Error::Query("QOS is 0, 1 or 2".into())),
                    };
                }
                _ => {
                    return Err(Error::Query(format!(
                        "{word} is neither QOS nor RETAIN (quote a payload that has spaces)"
                    )));
                }
            }
        }
        Ok(options)
    }
}

fn check_topic(topic: &str) -> Result<()> {
    if topic.is_empty() {
        return Err(Error::Query("A topic can't be empty".into()));
    }
    if topic.contains(['+', '#']) {
        return Err(Error::Query(format!(
            "{topic}: wildcards go in a SUBSCRIBE filter, not a topic to publish to"
        )));
    }
    check_length(topic)
}

fn check_filter(filter: &str) -> Result<()> {
    if filter.is_empty() {
        return Err(Error::Query("A filter can't be empty".into()));
    }
    let levels: Vec<&str> = filter.split('/').collect();
    for (i, level) in levels.iter().enumerate() {
        let last = i + 1 == levels.len();
        let wild = level.contains(['+', '#']);
        if wild && !(*level == "+" || *level == "#" && last) {
            return Err(Error::Query(format!(
                "{filter}: + stands for a whole level, # for the whole last one"
            )));
        }
    }
    check_length(filter)
}

fn check_length(text: &str) -> Result<()> {
    if text.len() > usize::from(u16::MAX) {
        return Err(Error::Query("A topic is at most 65,535 bytes".into()));
    }
    Ok(())
}

fn text(word: Vec<u8>) -> Result<String> {
    String::from_utf8(word).map_err(|_| Error::Query("A topic must be UTF-8 text".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kagi_core::command_line::words;

    fn command(line: &str) -> Result<Command> {
        parse(words(line).unwrap())
    }

    #[test]
    fn publish_takes_a_payload_and_options() {
        assert_eq!(
            command(r#"PUBLISH factory/cmd '{"a": 1}' RETAIN qos 1"#).unwrap(),
            Command::Publish {
                topic: "factory/cmd".into(),
                payload: br#"{"a": 1}"#.to_vec(),
                qos: 1,
                retain: true,
            }
        );
        assert_eq!(
            command("publish s/1 ''").unwrap(),
            Command::Publish {
                topic: "s/1".into(),
                payload: Vec::new(),
                qos: 0,
                retain: false,
            }
        );
        assert!(command("PUBLISH s/1").is_err());
        assert!(command("PUBLISH s/# x").is_err());
        assert!(
            command("PUBLISH s/1 hello world").is_err(),
            "unquoted spaces"
        );
        assert!(command("PUBLISH s/1 x QOS 3").is_err());
    }

    #[test]
    fn subscribe_checks_its_filters() {
        assert_eq!(
            command("SUBSCRIBE a/+/temp b/# QOS 2").unwrap(),
            Command::Subscribe {
                filters: vec!["a/+/temp".into(), "b/#".into()],
                qos: 2,
            }
        );
        assert!(command("SUBSCRIBE a/#/b").is_err());
        assert!(command("SUBSCRIBE a/x+").is_err());
        assert!(command("SUBSCRIBE QOS 1").is_err());
        assert!(command("SUBSCRIBE a RETAIN").is_err());
        assert_eq!(
            command("unsubscribe a/#").unwrap(),
            Command::Unsubscribe {
                filters: vec!["a/#".into()]
            }
        );
        assert!(command("UNSUBSCRIBE a QOS 1").is_err());
    }

    #[test]
    fn the_rest() {
        assert_eq!(command("subscriptions").unwrap(), Command::Subscriptions);
        assert_eq!(command("CLEAR").unwrap(), Command::Clear);
        assert_eq!(
            command("series p/+/temp $.t").unwrap(),
            Command::Series {
                filter: "p/+/temp".into(),
                path: Some("$.t".into()),
            }
        );
        assert!(command("SERIES").is_err());
        assert!(command("SERIES a b c").is_err());
        assert!(command("CLEAR all").is_err());
        assert!(matches!(command("GET x"), Err(Error::Query(m)) if m.contains("PUBLISH")));
        assert!(command(r#"SUBSCRIBE "\xff""#).is_err());
    }
}
