/*!
 * Completion for the query tabs whose commands are a line each (Redis, Kafka, RabbitMQ, MQTT and NATS):
 * the command's name, then what each argument names or the options left to give.
 */

mod grammars;

use super::Completions;
use super::offer::Offer;
use crate::{Catalog, CompletionKind};
use grammars::{Arg, Command, Opt, Value, commands};

/// A query tab whose commands are a line each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineGrammar {
    /// Redis's commands, as `redis-cli` takes them.
    Redis,
    /// Kagi's Kafka commands (`CONSUME`, `PRODUCE`, `LAG`…).
    Kafka,
    /// Kagi's RabbitMQ commands (`PEEK`, `PUBLISH`, `PURGE`…).
    Rabbitmq,
    /// Kagi's MQTT commands (`PUBLISH`, `SUBSCRIBE`…).
    Mqtt,
    /// Kagi's NATS commands (`PUB`, `REQ`, `STREAM`, `KV GET`…).
    Nats,
}

/// Every command of `grammar`, one a line with its arguments, for a reader who doesn't know them.
pub(crate) fn line_commands(grammar: LineGrammar) -> String {
    let mut text = String::new();
    for command in commands(grammar) {
        text.push_str(command.name);
        text.push_str(if command.args.is_empty() { ": " } else { " " });
        text.push_str(command.hint);
        for option in command.options {
            text.push_str("; ");
            text.push_str(option.word);
            text.push_str(" is ");
            text.push_str(option.hint);
        }
        text.push('\n');
    }
    text
}

/// Completions at the end of `before`, whose last line is the command being written.
#[must_use]
pub fn complete_line(catalog: &Catalog, grammar: LineGrammar, before: &str) -> Completions {
    let line = before.rsplit('\n').next().unwrap_or_default();
    let mut words: Vec<&str> = line.split_whitespace().collect();
    let typing = if line.ends_with(char::is_whitespace) || line.is_empty() {
        ""
    } else {
        words.pop().unwrap_or_default()
    };
    let list = commands(grammar);
    let offers = match matched(list, &words) {
        Matched::Name(next) => name_words(list, &words, next),
        Matched::Command(command, rest) => arguments(catalog, command, rest),
    };
    let items = offers.into_iter().map(Offer::completion).collect();
    Completions::replacing(items, before, typing)
}

enum Matched<'a> {
    /// Still in a name: its word at this index is being typed.
    Name(usize),
    /// A whole command's name, then these words.
    Command(&'static Command, &'a [&'a str]),
}

/// Which command `words` name, the longest name first (`KV GET` before `KV`).
fn matched<'a>(list: &'static [Command], words: &'a [&'a str]) -> Matched<'a> {
    let named = list
        .iter()
        .filter(|command| leads(command.name, words.iter().copied()))
        .max_by_key(|command| command.name.split(' ').count());
    match named {
        Some(command) => {
            let length = command.name.split(' ').count();
            // A longer name may still be typed after it (`KV` then `GET`).
            let longer = list.iter().any(|other| {
                other.name.split(' ').count() > length && leads(command.name, other.name.split(' '))
            });
            if longer && words.len() == length {
                Matched::Name(length)
            } else {
                Matched::Command(command, words.get(length..).unwrap_or_default())
            }
        }
        None => Matched::Name(words.len()),
    }
}

fn leads<'a>(name: &str, mut words: impl Iterator<Item = &'a str>) -> bool {
    name.split(' ').all(|want| {
        words
            .next()
            .is_some_and(|got| want.eq_ignore_ascii_case(got))
    })
}

fn name_words(list: &[Command], words: &[&str], index: usize) -> Vec<Offer> {
    let mut offers: Vec<Offer> = Vec::new();
    for command in list {
        let name: Vec<&str> = command.name.split(' ').collect();
        let leads = name
            .iter()
            .zip(words)
            .take(index)
            .all(|(want, got)| want.eq_ignore_ascii_case(got));
        let Some(word) = name.get(index).filter(|_| leads && words.len() == index) else {
            continue;
        };
        if offers.iter().any(|offer| offer.label == *word) {
            continue;
        }
        // A word that starts longer names hints at what comes after it.
        let detail = if name.len() > index + 1 {
            let next: Vec<&str> = list
                .iter()
                .filter(|c| c.name.split(' ').nth(index) == Some(*word))
                .filter_map(|c| c.name.split(' ').nth(index + 1))
                .collect();
            format!("{}…", next.join(", "))
        } else {
            command.hint.to_owned()
        };
        offers.push(keyword(word, detail));
    }
    offers
}

fn arguments(catalog: &Catalog, command: &Command, rest: &[&str]) -> Vec<Offer> {
    let mut positional = 0;
    let mut used: Vec<&str> = Vec::new();
    let mut awaiting: Option<&Opt> = None;
    for word in rest {
        if awaiting.take().is_some() {
            continue;
        }
        match command
            .options
            .iter()
            .find(|opt| opt.word.eq_ignore_ascii_case(word))
        {
            Some(opt) => {
                used.push(opt.word);
                if !matches!(opt.value, Value::None) {
                    awaiting = Some(opt);
                }
            }
            None => positional += 1,
        }
    }
    if let Some(opt) = awaiting {
        return match opt.value {
            Value::Words(words) => words
                .iter()
                .map(|word| keyword(word, opt.hint.to_owned()))
                .collect(),
            Value::None | Value::Free => Vec::new(),
        };
    }
    let mut offers = match command.args.get(positional) {
        Some(Arg::Names(namespace, noun)) => names(catalog, namespace, noun),
        Some(Arg::Words(words)) => words
            .iter()
            .map(|word| keyword(word, String::new()))
            .collect(),
        Some(Arg::Free) | None => Vec::new(),
    };
    /*
     * Options come once its first argument is given, as most name one
     * thing first; a command with none takes them at once.
     */
    if positional > 0 || command.args.is_empty() {
        offers.extend(
            command
                .options
                .iter()
                .filter(|opt| !used.contains(&opt.word))
                .map(|opt| keyword(opt.word, opt.hint.to_owned())),
        );
    }
    offers
}

fn names(catalog: &Catalog, namespace: &str, noun: &str) -> Vec<Offer> {
    catalog
        .namespaces
        .iter()
        .filter(|ns| ns.name == namespace)
        .flat_map(|ns| &ns.tables)
        .map(|table| Offer::name(&table.name, Some(noun), CompletionKind::Table))
        .collect()
}

fn keyword(word: &str, detail: String) -> Offer {
    Offer::word(word, &detail, CompletionKind::Keyword)
}

#[cfg(test)]
mod tests;
