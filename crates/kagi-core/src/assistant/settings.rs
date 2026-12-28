//! Which AI service answers, as the user set it up.

use serde::{Deserialize, Serialize};

use crate::{Error, Result, SecretRef, endpoint_address, endpoint_host};

/// The services offered by name, so nobody has to look up an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssistantService {
    /// None: the assistant is off.
    Off,
    /// `OpenAI`'s own.
    OpenAi,
    /// `OpenRouter`, which passes questions on to many makers' models.
    OpenRouter,
    /// Ollama, on this computer.
    Ollama,
    /// Any other with `OpenAI`'s API, by its address.
    Other,
}

impl AssistantService {
    /// All, in the order they are offered.
    pub const ALL: [Self; 5] = [
        Self::Off,
        Self::OpenAi,
        Self::OpenRouter,
        Self::Ollama,
        Self::Other,
    ];

    /// The name shown.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::OpenAi => "OpenAI",
            Self::OpenRouter => "OpenRouter",
            Self::Ollama => "Ollama, on this computer",
            Self::Other => "Other",
        }
    }

    /// Its base URL; `None` for [`Self::Other`], whose address the user gives.
    #[must_use]
    pub const fn url(self) -> Option<&'static str> {
        match self {
            Self::Off => Some(""),
            Self::OpenAi => Some("https://api.openai.com/v1"),
            Self::OpenRouter => Some("https://openrouter.ai/api/v1"),
            Self::Ollama => Some("http://localhost:11434/v1"),
            Self::Other => None,
        }
    }

    /// The one at `url`, as typed.
    #[must_use]
    pub fn at(url: &str) -> Self {
        let url = url.trim().trim_end_matches('/');
        Self::ALL
            .into_iter()
            .find(|service| {
                service
                    .url()
                    .is_some_and(|known| known.eq_ignore_ascii_case(url))
            })
            .unwrap_or(Self::Other)
    }
}

/// The service the assistant asks. Empty, as it starts, the assistant is off and nothing is sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantSettings {
    /// The base URL of an API that takes `OpenAI`'s chat completions, as typed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// The model's name there, as typed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
}

impl AssistantSettings {
    /// Whether there is a service and a model to ask.
    #[must_use]
    pub fn is_set_up(&self) -> bool {
        self.origin().is_ok() && !self.model.trim().is_empty()
    }

    /**
     * Where questions are posted.
     *
     * # Errors
     * [`Error::Invalid`] when the URL can't be used.
     */
    pub fn chat_url(&self) -> Result<String> {
        self.under("chat/completions")
    }

    /**
     * Where the service lists its models.
     *
     * # Errors
     * [`Error::Invalid`] when the URL can't be used.
     */
    pub fn models_url(&self) -> Result<String> {
        self.under("models")
    }

    fn under(&self, path: &str) -> Result<String> {
        self.origin()?;
        let base = self.url.trim().trim_end_matches('/');
        let base = base.strip_suffix("/chat/completions").unwrap_or(base);
        Ok(format!("{base}/{path}"))
    }

    /// The host asked, with its port, to tell the user where questions go.
    #[must_use]
    pub fn host(&self) -> Option<String> {
        let origin = self.origin().ok()?;
        origin.split_once("://").map(|(_, host)| host.to_owned())
    }

    /// Where the service's key is kept: one per origin, so a key never goes to another server than the one it was saved for.
    #[must_use]
    pub fn key_entry(&self) -> Option<SecretRef> {
        let origin = self.origin().ok()?;
        Some(SecretRef(format!("assistant:{origin}")))
    }

    /// Whether the service is on this computer, so what is sent never leaves it.
    #[must_use]
    pub fn is_local(&self) -> bool {
        self.origin()
            .ok()
            .and_then(|origin| endpoint_address(&origin).ok())
            .is_some_and(|(host, _)| {
                host == "localhost"
                    || host
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
            })
    }

    /**
     * How much of the schema fits a question, in bytes. The models people run themselves read
     * some tens of thousands of tokens at most, the hosted ones over a hundred thousand.
     */
    #[must_use]
    pub fn room(&self) -> usize {
        if self.is_own() { 32_000 } else { 120_000 }
    }

    /// Whether a model of the user's own answers, by its address: on this computer or their network.
    fn is_own(&self) -> bool {
        self.is_local() || self.is_exposed()
    }

    /// Whether to ask the service for its count of the tokens. Not one unknown: a few refuse what they don't know.
    #[must_use]
    pub fn counts_tokens(&self) -> bool {
        self.is_own() || AssistantService::at(&self.url) != AssistantService::Other
    }

    /**
     * Where to look for how much the model reads at once, best first: Ollama tells it of a model
     * once it runs, others in their list.
     *
     * # Errors
     * [`Error::Invalid`] when the URL can't be used.
     */
    pub fn context_urls(&self) -> Result<Vec<String>> {
        let running = self
            .is_own()
            .then(|| self.origin().map(|origin| format!("{origin}/api/ps")));
        running.into_iter().chain([self.models_url()]).collect()
    }

    /// Whether what is sent, the key included, could be read on its way: plain HTTP to another computer.
    #[must_use]
    pub fn is_exposed(&self) -> bool {
        !self.is_local()
            && self
                .origin()
                .is_ok_and(|origin| origin.starts_with("http://"))
    }

    /**
     * The URL's scheme, host and port.
     *
     * # Errors
     * [`Error::Invalid`] saying what is wrong with the URL.
     */
    pub fn origin(&self) -> Result<String> {
        let invalid = |why: &str| Err(Error::Invalid(why.to_owned()));
        let url = self.url.trim();
        let Some((scheme, rest)) = url.split_once("://").filter(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
        }) else {
            return invalid("Start the address with https:// or http://");
        };
        if url.contains(['?', '#']) || url.contains(char::is_whitespace) {
            return invalid("The address can't have a query, a # or spaces");
        }
        let host = rest.split('/').next().unwrap_or_default();
        // It is saved as plain text: a password has no place in it.
        if host.contains(['@', '\\']) {
            return invalid("The address can't have a user name or password; use the API key");
        }
        let origin = format!("{scheme}://{host}").to_ascii_lowercase();
        if endpoint_host(&origin).is_none() {
            return invalid("The address has no host, or a port that can't be");
        }
        Ok(origin)
    }
}

/**
 * `key`'s first characters and stars, as in `ky123*****`, to know it by. Never more than a
 * quarter of it, and always as many stars, so a short one isn't given away.
 */
#[must_use]
pub fn key_hint(key: &str) -> String {
    let shown = (key.chars().count() / 4).min(5);
    key.chars().take(shown).chain("*****".chars()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(url: &str) -> AssistantSettings {
        AssistantSettings {
            url: url.into(),
            model: "m".into(),
        }
    }

    #[test]
    fn questions_go_to_the_chat_endpoint_under_the_url() {
        for url in [
            "https://api.example.com/v1",
            " https://api.example.com/v1/ ",
            "https://api.example.com/v1/chat/completions",
        ] {
            assert_eq!(
                at(url).chat_url().as_deref(),
                Ok("https://api.example.com/v1/chat/completions"),
                "{url}"
            );
            assert_eq!(
                at(url).models_url().as_deref(),
                Ok("https://api.example.com/v1/models"),
                "{url}"
            );
        }
    }

    #[test]
    fn it_is_off_until_it_has_a_usable_url_and_a_model() {
        assert!(!AssistantSettings::default().is_set_up());
        assert!(at("https://api.example.com/v1").is_set_up());
        let no_model = AssistantSettings {
            model: "  ".into(),
            ..at("https://api.example.com/v1")
        };
        assert!(!no_model.is_set_up());
        for url in [
            "",
            "api.example.com",
            "ftp://example.com",
            "https://",
            "https://:443/v1",
            "https://example.com:port/v1",
            "http://localhost:99999/v1",
            "https://user:secret@example.com/v1",
            "https://good.com\\@evil.com/v1",
            "https://example.com/v1?key=secret",
            "https://exa mple.com",
        ] {
            assert!(!at(url).is_set_up(), "{url}");
            assert!(at(url).chat_url().is_err(), "{url}");
            assert_eq!(at(url).key_entry(), None, "{url}");
        }
    }

    #[test]
    fn a_key_belongs_to_the_server_it_was_saved_for() {
        let entry = |url: &str| at(url).key_entry().map(|entry| entry.0);
        assert_eq!(
            entry("https://API.example.com/v1").as_deref(),
            Some("assistant:https://api.example.com")
        );
        assert_eq!(
            entry("https://api.example.com/v1"),
            entry("https://api.example.com/v2")
        );
        for other in [
            "http://api.example.com/v1",
            "https://api.example.com:8443/v1",
            "https://api.example.com.evil.com/v1",
        ] {
            assert_ne!(entry("https://api.example.com/v1"), entry(other), "{other}");
        }
    }

    #[test]
    fn a_service_is_known_by_its_address() {
        for service in AssistantService::ALL {
            if let Some(url) = service.url() {
                assert_eq!(AssistantService::at(url), service);
                assert_eq!(at(url).is_set_up(), service != AssistantService::Off);
            }
        }
        for (url, service) in [
            (
                " https://OpenRouter.ai/api/v1/ ",
                AssistantService::OpenRouter,
            ),
            (
                "https://openrouter.ai.evil.com/api/v1",
                AssistantService::Other,
            ),
            ("http://localhost:1234/v1", AssistantService::Other),
        ] {
            assert_eq!(AssistantService::at(url), service, "{url}");
        }
    }

    #[test]
    fn a_hint_shows_a_keys_start_and_little_of_a_short_one() {
        for (key, hint) in [
            ("ky123456789012345678901234567890", "ky123*****"),
            ("12345678", "12*****"),
            ("abc", "*****"),
            ("", "*****"),
            ("ключ-ключ-ключ-ключ-", "ключ-*****"),
        ] {
            assert_eq!(key_hint(key), hint);
        }
    }

    #[test]
    fn plain_http_is_exposed_unless_it_stays_on_this_computer() {
        for url in ["http://10.0.0.5:11434/v1", "http://localhost.evil.com/v1"] {
            assert!(at(url).is_exposed(), "{url}");
            assert!(!at(url).is_local(), "{url}");
        }
        assert!(at("https://localhost/v1").is_local());
        assert!(at("https://api.example.com").room() > at("http://10.0.0.5:11434/v1").room());
        assert!(!at("https://api.example.com/v1").is_local());
        assert!(!at("https://api.example.com/v1").counts_tokens());
        assert!(at("https://openrouter.ai/api/v1").counts_tokens());
        assert_eq!(
            at("http://localhost:11434/v1").context_urls().unwrap(),
            [
                "http://localhost:11434/api/ps",
                "http://localhost:11434/v1/models"
            ]
        );
        assert_eq!(
            at("https://openrouter.ai/api/v1").context_urls().unwrap(),
            ["https://openrouter.ai/api/v1/models"]
        );
        for url in [
            "https://api.example.com/v1",
            "http://localhost:11434/v1",
            "http://127.0.0.1:1234/v1",
            "http://[::1]:1234/v1",
            "",
        ] {
            assert!(!at(url).is_exposed(), "{url}");
        }
    }
}
