//! A Kafka connection's own options: its Schema Registry and the key it signs in with.

use serde::{Deserialize, Serialize};

/// What a Kafka profile adds to the common fields; no registry shows payloads as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KafkaOptions {
    /// The Schema Registry's URL, signed in with the connection's user and password where it asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_registry: Option<String>,
    /// The registry's own user (an API key), where it doesn't take the connection's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_user: Option<String>,
    /// The keychain entry holding the registry's secret, never the secret.
    #[serde(
        default,
        rename = "registry_keychain_entry",
        skip_serializing_if = "Option::is_none"
    )]
    pub registry_secret: Option<crate::SecretRef>,
}

impl KafkaOptions {
    /// The options typed as `registry` and its `user`, blanks left out; `None` with no registry.
    #[must_use]
    pub fn from_typed(registry: &str, user: &str) -> Option<Self> {
        let registry = registry.trim().trim_end_matches('/');
        let user = user.trim();
        (!registry.is_empty()).then(|| Self {
            schema_registry: Some(registry.to_owned()),
            registry_user: (!user.is_empty()).then(|| user.to_owned()),
            registry_secret: None,
        })
    }

    /// Why `registry` can't be a Schema Registry's URL.
    #[must_use]
    pub fn registry_problem(registry: &str) -> Option<&'static str> {
        let url = registry.trim();
        let web = url.starts_with("http://") || url.starts_with("https://");
        (!web || url.contains(char::is_whitespace))
            .then_some("A Schema Registry's URL, e.g. https://registry.example:8081")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_is_none_and_a_registry_is_a_web_url() {
        assert_eq!(KafkaOptions::from_typed("  ", "key"), None);
        let keyed = KafkaOptions::from_typed("https://psrc.confluent.cloud", "SRKEY").unwrap();
        assert_eq!(keyed.registry_user.as_deref(), Some("SRKEY"));
        let options = KafkaOptions::from_typed(" http://localhost:8081/ ", " ").unwrap();
        assert_eq!(options.registry_user, None);
        assert_eq!(
            options.schema_registry.as_deref(),
            Some("http://localhost:8081")
        );
        assert_eq!(KafkaOptions::registry_problem("https://r.example"), None);
        assert!(KafkaOptions::registry_problem("localhost:8081").is_some());
    }
}
