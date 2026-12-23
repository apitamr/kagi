//! A NATS connection's own options: a credentials file and the `JetStream` domain to reach.

use serde::{Deserialize, Serialize};

/// What a NATS profile adds to the common fields; `None` fields are the defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NatsOptions {
    /// A `.creds` file (a user's JWT and `NKey` seed); only its path is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<String>,
    /// The `JetStream` domain whose API is called (`$JS.<domain>.API`), a hub's from a leaf node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

impl NatsOptions {
    /// The options typed as `credentials` and `domain`, blanks left out; `None` when both are.
    #[must_use]
    pub fn from_typed(credentials: &str, domain: &str) -> Option<Self> {
        let given = |text: &str| Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        let options = Self {
            credentials: given(credentials),
            domain: given(domain),
        };
        (options != Self::default()).then_some(options)
    }

    /// Why `domain` can't name a `JetStream` domain: it is one token of a subject.
    #[must_use]
    pub fn domain_problem(domain: &str) -> Option<&'static str> {
        let bad = domain.is_empty()
            || domain
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '.' | '*' | '>'));
        bad.then_some("A JetStream domain is one word: no spaces, dots, * or >")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blanks_are_the_defaults_and_domains_are_one_token() {
        assert_eq!(NatsOptions::from_typed(" ", ""), None);
        let options = NatsOptions::from_typed("~/kagi.creds", " hub ").unwrap();
        assert_eq!(options.credentials.as_deref(), Some("~/kagi.creds"));
        assert_eq!(options.domain.as_deref(), Some("hub"));
        assert_eq!(NatsOptions::domain_problem("hub"), None);
        assert!(NatsOptions::domain_problem("a.b").is_some());
        assert!(NatsOptions::domain_problem("a b").is_some());
    }
}
