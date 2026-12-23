//! Rules that check a field's text: pure, no GPUI.

use std::rc::Rc;

use gpui::SharedString;

/**
 * A check on a field's text with the message to show when it fails.
 *
 * Blank text passes every rule but [`Rule::required`], so an optional field is only checked
 * once something is typed. Messages are English; replace them with [`Self::message`].
 */
#[derive(Clone)]
pub struct Rule {
    passes: Rc<dyn Fn(&str) -> bool>,
    message: SharedString,
}

impl std::fmt::Debug for Rule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rule")
            .field("message", &self.message)
            .finish_non_exhaustive()
    }
}

impl Rule {
    /// A rule from your own check: it fails when `passes` returns false.
    #[must_use]
    pub fn custom(
        message: impl Into<SharedString>,
        passes: impl Fn(&str) -> bool + 'static,
    ) -> Self {
        Self {
            passes: Rc::new(passes),
            message: message.into(),
        }
    }

    /// The text must not be empty (spaces alone count as empty).
    #[must_use]
    pub fn required() -> Self {
        Self::custom("Required", |text| !text.trim().is_empty())
    }

    /// At least `n` characters.
    #[must_use]
    pub fn min_length(n: usize) -> Self {
        Self::custom(format!("Use at least {n} characters"), move |text| {
            text.trim().is_empty() || text.chars().count() >= n
        })
    }

    /// At most `n` characters.
    #[must_use]
    pub fn max_length(n: usize) -> Self {
        Self::custom(format!("Use at most {n} characters"), move |text| {
            text.chars().count() <= n
        })
    }

    /// A finite number.
    #[must_use]
    pub fn number() -> Self {
        Self::custom("Enter a number", |text| {
            text.trim().is_empty() || number(text).is_some()
        })
    }

    /// A number no smaller than `min`; text that is not a number is left to [`Self::number`].
    #[must_use]
    pub fn at_least(min: f64) -> Self {
        Self::custom(format!("Must be at least {min}"), move |text| {
            number(text).is_none_or(|v| v >= min)
        })
    }

    /// A number no larger than `max`.
    #[must_use]
    pub fn at_most(max: f64) -> Self {
        Self::custom(format!("Must be at most {max}"), move |text| {
            number(text).is_none_or(|v| v <= max)
        })
    }

    /// Replaces the message shown when the rule fails.
    #[must_use]
    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = message.into();
        self
    }

    /// The message of the first rule `text` fails, or `None` when it passes them all.
    #[must_use]
    pub fn first_error(rules: &[Rule], text: &str) -> Option<SharedString> {
        rules
            .iter()
            .find(|rule| !(rule.passes)(text))
            .map(|rule| rule.message.clone())
    }
}

fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(rules: &[Rule], text: &str) -> Option<String> {
        Rule::first_error(rules, text).map(|m| m.to_string())
    }

    #[test]
    fn required_rejects_empty_and_blank_text() {
        let rules = [Rule::required()];
        assert_eq!(error(&rules, ""), Some("Required".into()));
        assert_eq!(error(&rules, "   "), Some("Required".into()));
        assert_eq!(error(&rules, "x"), None);
    }

    #[test]
    fn optional_fields_pass_when_empty() {
        let rules = [
            Rule::min_length(3),
            Rule::number(),
            Rule::at_least(1.),
            Rule::at_most(5.),
        ];
        assert_eq!(error(&rules, ""), None);
        assert_eq!(error(&rules, "  "), None);
    }

    #[test]
    fn lengths_count_characters_not_bytes() {
        assert_eq!(
            error(&[Rule::min_length(3)], "éé"),
            Some("Use at least 3 characters".into())
        );
        assert_eq!(error(&[Rule::min_length(3)], "ééé"), None);
        assert_eq!(
            error(&[Rule::max_length(2)], "ééé"),
            Some("Use at most 2 characters".into())
        );
        assert_eq!(error(&[Rule::max_length(2)], "éé"), None);
    }

    #[test]
    fn numbers_and_ranges() {
        let rules = [Rule::number(), Rule::at_least(1.), Rule::at_most(100.)];
        assert_eq!(error(&rules, "abc"), Some("Enter a number".into()));
        assert_eq!(error(&rules, "NaN"), Some("Enter a number".into()));
        assert_eq!(error(&rules, "inf"), Some("Enter a number".into()));
        assert_eq!(error(&rules, "0.5"), Some("Must be at least 1".into()));
        assert_eq!(error(&rules, "100.5"), Some("Must be at most 100".into()));
        assert_eq!(error(&rules, " 42 "), None);
        assert_eq!(error(&rules, "1"), None, "the ends are allowed");
        assert_eq!(error(&rules, "100"), None);
    }

    #[test]
    fn range_rules_alone_ignore_text_that_is_not_a_number() {
        assert_eq!(error(&[Rule::at_least(1.)], "abc"), None);
    }

    #[test]
    fn the_first_failing_rule_wins() {
        let rules = [Rule::required(), Rule::min_length(5)];
        assert_eq!(error(&rules, ""), Some("Required".into()));
        assert_eq!(
            error(&rules, "ab"),
            Some("Use at least 5 characters".into())
        );
        assert_eq!(error(&[], "anything"), None);
    }

    #[test]
    fn custom_rules_and_messages() {
        let at = Rule::custom("Enter an email", |t| t.is_empty() || t.contains('@'));
        assert_eq!(
            error(std::slice::from_ref(&at), "nope"),
            Some("Enter an email".into())
        );
        assert_eq!(error(std::slice::from_ref(&at), "a@b"), None);
        let translated = at.message("Masukkan email");
        assert_eq!(error(&[translated], "nope"), Some("Masukkan email".into()));
    }
}
