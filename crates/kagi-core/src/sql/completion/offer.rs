//! Something a completer offers, and how it is inserted.

use crate::{Completion, CompletionKind};

/// A name or word to offer.
pub(super) struct Offer {
    pub(super) label: String,
    pub(super) detail: Option<String>,
    pub(super) kind: CompletionKind,
}

impl Offer {
    /// A name of the schema's (a collection, a field).
    pub(super) fn name(label: &str, detail: Option<&str>, kind: CompletionKind) -> Self {
        Self {
            label: label.to_owned(),
            detail: detail.filter(|d| !d.is_empty()).map(str::to_owned),
            kind,
        }
    }

    /// A word of the language, with a hint.
    pub(super) fn word(label: &str, detail: &str, kind: CompletionKind) -> Self {
        Self::name(label, Some(detail), kind)
    }

    /// A table of words and their hints, as offers of `kind`.
    pub(super) fn words(list: &[(&str, &str)], kind: CompletionKind) -> Vec<Self> {
        list.iter()
            .map(|(word, hint)| Self::word(word, hint, kind))
            .collect()
    }

    /// As inserted: the label as it is.
    pub(super) fn completion(self) -> Completion {
        let label = self.label.clone();
        self.inserting(label)
    }

    /// As a JSON string: escaped inside one being typed, quoted whole outside.
    pub(super) fn in_json(self, in_string: bool) -> Completion {
        let quoted = json_string(&self.label);
        let insert = if in_string {
            quoted
                .get(1..quoted.len() - 1)
                .unwrap_or_default()
                .to_owned()
        } else {
            quoted
        };
        self.inserting(insert)
    }

    fn inserting(self, insert: String) -> Completion {
        Completion {
            insert_text: (insert != self.label).then_some(insert),
            label: self.label,
            detail: self.detail,
            kind: self.kind,
        }
    }
}

fn json_string(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_quotes_or_backslashes_goes_in_as_valid_json() {
        let offer = || Offer::name(r#"a"b\c"#, None, CompletionKind::Column);
        let outside = offer().in_json(false);
        assert_eq!(outside.insert_text.as_deref(), Some(r#""a\"b\\c""#));
        let inside = offer().in_json(true);
        assert_eq!(inside.insert_text.as_deref(), Some(r#"a\"b\\c"#));
        let plain = Offer::name("name", None, CompletionKind::Column).in_json(true);
        assert_eq!(plain.insert_text, None, "nothing to escape");
    }
}
