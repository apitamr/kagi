//! An answer taken apart into its words and its code.

/// A part of an answer, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerPart {
    /// Words.
    Text(String),
    /// What stood between code fences, without them.
    Code {
        /// The code.
        text: String,
        /// Whether its closing fence came: without it the code may be cut anywhere.
        closed: bool,
    },
}

/// Takes `answer` apart. A fence not closed yet, as while the answer arrives, holds the rest.
#[must_use]
pub fn answer_parts(answer: &str) -> Vec<AnswerPart> {
    let mut parts = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    // How many backticks opened the code being read.
    let mut fence: Option<usize> = None;
    let mut end = |lines: &mut Vec<&str>, code: Option<bool>| {
        let text = std::mem::take(lines).join("\n");
        let text = text.trim_matches('\n');
        if !text.trim().is_empty() {
            let text = text.trim_end().to_owned();
            parts.push(match code {
                Some(closed) => AnswerPart::Code { text, closed },
                None => AnswerPart::Text(text),
            });
        }
    };
    for line in answer.lines() {
        let trimmed = line.trim();
        let ticks = trimmed.bytes().take_while(|b| *b == b'`').count();
        match fence {
            None if ticks >= 3 && !trimmed[ticks..].contains('`') => {
                end(&mut lines, None);
                fence = Some(ticks);
            }
            Some(opened) if ticks >= opened && ticks == trimmed.len() => {
                end(&mut lines, Some(true));
                fence = None;
            }
            _ => lines.push(line),
        }
    }
    end(&mut lines, fence.map(|_| false));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> AnswerPart {
        AnswerPart::Text(text.into())
    }

    fn code(text: &str) -> AnswerPart {
        AnswerPart::Code {
            text: text.into(),
            closed: true,
        }
    }

    #[test]
    fn words_and_code_come_apart_in_order() {
        assert_eq!(
            answer_parts("Try this:\n\n```sql\nSELECT 1\n  AS é;\n```\n\nOr:\n```\nSELECT 2\n```"),
            [
                text("Try this:"),
                code("SELECT 1\n  AS é;"),
                text("Or:"),
                code("SELECT 2"),
            ]
        );
        assert_eq!(answer_parts(""), []);
        assert_eq!(answer_parts("\n \n"), []);
        assert_eq!(answer_parts("```sql\n```"), []);
    }

    #[test]
    fn code_still_arriving_is_known_as_such() {
        assert_eq!(
            answer_parts("Here:\n```sql\nSELECT"),
            [
                text("Here:"),
                AnswerPart::Code {
                    text: "SELECT".into(),
                    closed: false
                }
            ]
        );
    }

    #[test]
    fn only_a_fence_starts_or_ends_code() {
        assert_eq!(
            answer_parts("Use ```x``` here\n```inline``` too"),
            [text("Use ```x``` here\n```inline``` too")]
        );
        assert_eq!(
            answer_parts("````\n```\nSELECT 1\n```\n````"),
            [code("```\nSELECT 1\n```")],
            "a longer fence holds a shorter one"
        );
        assert_eq!(
            answer_parts("  ```sql\n  SELECT 1\n  ```"),
            [code("  SELECT 1")],
            "indented, as in a list"
        );
    }
}
