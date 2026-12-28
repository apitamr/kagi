//! `OpenAI`'s chat completions, which most AI services and local model servers also take.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{AssistantSettings, Error, Result};

/// The most of a server's own error text shown.
const REASON_CHARS: usize = 400;

/// A piece of an answer as it arrives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerPiece {
    /// More of its text.
    Text(String),
    /// It is by a model that read only part of what was asked: more than it has room for.
    Partial,
    /// What it took of the model's context.
    Tokens(TokenCount),
    /// It ended before it was whole: at the model's length limit, or as the service hung up.
    CutShort,
    /// It ended whole.
    End,
}

/// How an answer ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnswerEnd {
    /// It is whole.
    Whole,
    /// It ended before it was whole.
    CutShort,
    /// The user stopped it.
    Stopped,
    /// It failed: why.
    Failed(String),
}

/// Tells a connection's chats apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChatId(pub(super) u64);

/// A question and its answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exchange {
    /// The question, as the user wrote it.
    pub question: String,
    /// The [origin](crate::AssistantSettings::origin) of the service asked.
    #[serde(default)]
    pub service: String,
    /// The chat it is of.
    #[serde(default)]
    pub chat: ChatId,
    /// The answer so far.
    #[serde(default)]
    pub answer: String,
    /// Whether the model read only part of the schema, the chat and the query.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    /// How the answer ended; `None` while it arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<AnswerEnd>,
}

impl Exchange {
    /// `question` just asked of `service`.
    #[must_use]
    pub fn new(question: String, service: String) -> Self {
        Self {
            question,
            service,
            chat: ChatId::default(),
            answer: String::new(),
            partial: false,
            end: None,
        }
    }
}

/**
 * The newest of `chat` that fit in `room` bytes: a chat can go on forever, a request can't. Only
 * what `service` was asked: what was said to a model on this computer stays there.
 */
pub fn recent_chat<'a>(
    chat: impl DoubleEndedIterator<Item = &'a Exchange>,
    service: &str,
    room: usize,
) -> Vec<&'a Exchange> {
    let mut left = room;
    let mut recent: Vec<_> = chat
        .rev()
        .filter(|exchange| exchange.service == service)
        // One without an answer would leave two questions in a row, which some services refuse.
        .filter(|exchange| !exchange.answer.trim().is_empty())
        .map_while(|exchange| {
            left = left.checked_sub(exchange.question.len() + exchange.answer.len())?;
            Some(exchange)
        })
        .collect();
    recent.reverse();
    recent
}

/// The request asking `service`'s model the `question`, after the exchanges `earlier` in the chat; the answer streams.
#[must_use]
pub fn chat_request(
    service: &AssistantSettings,
    system: &str,
    earlier: &[&Exchange],
    question: &str,
) -> String {
    let message = |role: &str, content: &str| json!({"role": role, "content": content});
    let mut messages = vec![message("system", system)];
    for exchange in earlier {
        messages.push(message("user", &exchange.question));
        messages.push(message("assistant", &exchange.answer));
    }
    messages.push(message("user", question));
    let mut request = json!({"model": service.model.trim(), "stream": true, "messages": messages});
    if service.counts_tokens() {
        request["stream_options"] = json!({"include_usage": true});
    }
    request.to_string()
}

/// The tokens of an exchange, as the service counted them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenCount {
    /// Those of the request the model read.
    pub read: u64,
    /// Those and its answer's: what the chat takes of its context.
    pub total: u64,
}

/// The count in the streamed `line`, if it is the one with it.
#[must_use]
pub fn token_count(line: &str) -> Option<TokenCount> {
    let data = line
        .strip_prefix("data:")
        .filter(|data| data.contains("prompt_tokens"))?;
    let usage = &serde_json::from_str::<Value>(data).ok()?["usage"];
    let read = usage["prompt_tokens"].as_u64().filter(|read| *read > 0)?;
    let answered = usage["completion_tokens"].as_u64().unwrap_or_default();
    Some(TokenCount {
        read,
        total: read.saturating_add(answered),
    })
}

/// Whether a model that `read` so many tokens left out some of `request`: Ollama cuts one longer than its context without a word.
#[must_use]
pub fn was_cut(request: &str, read: u64) -> bool {
    /// More than a token holds on average in any text, blanks aside.
    const TOKEN_BYTES: u64 = 6;
    /// Fewer than any model is left with that cuts. What isn't text weighs too much in a short request to tell.
    const MIN_READ: u64 = 1000;
    let sent = request.bytes().filter(|b| !b.is_ascii_whitespace()).count();
    read >= MIN_READ && sent as u64 > read.saturating_mul(TOKEN_BYTES)
}

/// `requests`, each asking the same with less, from the first that fits a context of `limit` tokens with room for an answer; the last always stays.
#[must_use]
pub fn that_fit(mut requests: Vec<String>, limit: u64) -> Vec<String> {
    /// Fewer than most text has, to be on the safe side.
    const TOKEN_BYTES: u64 = 3;
    let fits = |request: &String| request.len() as u64 / TOKEN_BYTES <= limit / 4 * 3;
    let first = requests
        .iter()
        .position(fits)
        .unwrap_or(requests.len().saturating_sub(1));
    requests.drain(..first);
    requests
}

/// How much of a context of `limit` tokens is `used`, in percent.
#[must_use]
pub fn context_percent(used: u64, limit: u64) -> u64 {
    (used.saturating_mul(100) / limit.max(1)).min(100)
}

/**
 * How many tokens `model` reads at once, if `body` says: a service's list of models, as
 * `OpenRouter`'s, or Ollama's of those running.
 */
#[must_use]
pub fn context_limit(body: &str, model: &str) -> Option<u64> {
    let body = serde_json::from_str::<Value>(body).ok()?;
    let listed = body["data"]
        .as_array()
        .or_else(|| body["models"].as_array())?;
    let model = model.trim();
    let is_it = |name: &str| name == model || name.strip_suffix(":latest") == Some(model);
    let found = listed.iter().find(|listed| {
        ["id", "name"]
            .iter()
            .any(|key| listed[key].as_str().is_some_and(is_it))
    })?;
    [
        "context_length",
        "max_context_length",
        "context_window",
        "max_model_len",
    ]
    .iter()
    .find_map(|key| found[key].as_u64())
    .filter(|limit| *limit > 0)
}

/// Whether the service failed with `error` as the request is longer than its model reads, in the words of the usual ones.
#[must_use]
pub fn is_too_long(error: &Error) -> bool {
    let error = error.to_string().to_lowercase();
    [
        "context length",
        "context size",
        "context window",
        "prompt is too long",
        "input is too long",
        "input token count",
        "request too large",
    ]
    .iter()
    .any(|said| error.contains(said))
}

/**
 * What one line of the streamed answer brings: nothing, more of it, its end, or both.
 *
 * # Errors
 * [`Error::Connection`] when the service says it failed midway, or sends what isn't an answer.
 */
pub fn answer_pieces(line: &str) -> Result<Vec<AnswerPiece>> {
    let data = match line.strip_prefix("data:").map(str::trim) {
        None | Some("") => return Ok(Vec::new()),
        Some("[DONE]") => return Ok(vec![AnswerPiece::End]),
        Some(data) => data,
    };
    let data: Value = serde_json::from_str(data).map_err(|_| {
        Error::Connection("The AI service sent an answer Kagi can't read".to_owned())
    })?;
    fail_with_reason(&data)?;
    let choice = &data["choices"][0];
    let text = choice["delta"]["content"]
        .as_str()
        .filter(|text| !text.is_empty())
        .map(|text| AnswerPiece::Text(text.to_owned()));
    let end = match choice["finish_reason"].as_str() {
        None | Some("") => None,
        Some(reason) => Some(ended(reason)),
    };
    Ok(text.into_iter().chain(end).collect())
}

/// How an answer finished for `reason` ended; one that left something out must not pass for whole.
fn ended(reason: &str) -> AnswerPiece {
    match reason {
        "length" | "content_filter" | "error" => AnswerPiece::CutShort,
        _ => AnswerPiece::End,
    }
}

/**
 * The answer in a `body` that didn't stream, as some services and proxies send it.
 *
 * # Errors
 * [`Error::Connection`] with the failure it holds, or saying that no AI service sent it.
 */
pub fn unstreamed_answer(body: &str) -> Result<Vec<AnswerPiece>> {
    let body: Value = serde_json::from_str(body).unwrap_or_default();
    fail_with_reason(&body)?;
    let choice = &body["choices"][0];
    let Some(text) = choice["message"]["content"].as_str() else {
        return Err(Error::Connection(
            "The address answered, but not as an AI service does; check it in the settings"
                .to_owned(),
        ));
    };
    let end = ended(choice["finish_reason"].as_str().unwrap_or_default());
    Ok(vec![AnswerPiece::Text(text.to_owned()), end])
}

/**
 * The names of a service's models, from its list's `body`, in order.
 *
 * # Errors
 * [`Error::Connection`] when it isn't such a list.
 */
pub fn listed_models(body: &str) -> Result<Vec<String>> {
    let body = serde_json::from_str::<Value>(body).unwrap_or_default();
    let Some(listed) = body["data"].as_array() else {
        return Err(Error::Connection(
            "The AI service gave no list of its models".to_owned(),
        ));
    };
    let mut models: Vec<String> = listed
        .iter()
        .filter_map(|model| model["id"].as_str())
        .map(str::to_owned)
        .collect();
    models.sort_unstable();
    models.dedup();
    Ok(models)
}

/// Why the service refused with `status`, from its answer's `body`.
#[must_use]
pub fn chat_refusal(status: u16, body: &str) -> Error {
    let said = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|body| reason(&body))
        .map_or_else(String::new, |reason| format!(": {reason}"));
    Error::Connection(match status {
        300..=399 => format!("The AI service's address leads to another one ({status}){said}"),
        401 | 403 => format!("The AI service refused the API key ({status}){said}"),
        404 => format!("The AI service has no such address or model (404){said}"),
        429 => format!("The AI service's limit is reached (429){said}"),
        _ => format!("The AI service answered {status}{said}"),
    })
}

fn fail_with_reason(data: &Value) -> Result<()> {
    match reason(data) {
        Some(reason) => Err(Error::Connection(format!(
            "The AI service failed: {reason}"
        ))),
        None => Ok(()),
    }
}

/// The message of an `error`, an object at most services and a plain string at some.
fn reason(body: &Value) -> Option<String> {
    let error = body.get("error").filter(|error| !error.is_null())?;
    let text = error["message"].as_str().or_else(|| error.as_str());
    Some(match text {
        Some(text) => text.chars().take(REASON_CHARS).collect(),
        None => "it didn't say why".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_are_listed_by_name() {
        let body =
            r#"{"data":[{"id":"b/two","x":1},{"id":"a/one"},{"name":"no id"},{"id":"b/two"}]}"#;
        assert_eq!(listed_models(body).unwrap(), ["a/one", "b/two"]);
        assert_eq!(listed_models(r#"{"data":[]}"#).unwrap(), [""; 0]);
        for body in ["", "<html>", "[]", r#"{"data":null}"#] {
            assert!(listed_models(body).is_err(), "{body}");
        }
    }

    fn exchange(question: &str, answer: &str) -> Exchange {
        Exchange {
            answer: answer.into(),
            end: Some(AnswerEnd::Whole),
            ..Exchange::new(question.into(), "https://a".into())
        }
    }

    #[test]
    fn a_long_chat_sends_its_newest_answered_questions() {
        let chat = [
            exchange("old", "12345"),
            exchange("a", "123"),
            exchange("unanswered", " "),
            exchange("b", "12"),
            Exchange {
                service: "http://localhost:11434".into(),
                ..exchange("private", "1")
            },
        ];
        let asked = |room| -> Vec<&str> {
            recent_chat(chat.iter(), "https://a", room)
                .iter()
                .map(|exchange| exchange.question.as_str())
                .collect()
        };
        assert_eq!(asked(100), ["old", "a", "b"]);
        assert_eq!(asked(14), ["a", "b"]);
        assert_eq!(asked(2), Vec::<&str>::new());
    }

    fn service(url: &str) -> AssistantSettings {
        AssistantSettings {
            url: url.into(),
            model: " m ".into(),
        }
    }

    #[test]
    fn a_prompt_cut_without_a_word_is_noticed() {
        let request = "public.orders(id integer, total numeric)\n".repeat(800);
        assert!(was_cut(&request, 2050));
        assert!(!was_cut(&request, request.len() as u64 / 4));
        assert!(!was_cut(&" ".repeat(50_000), 1000), "blanks take few");
        assert!(!was_cut(&request[..600], 90), "mostly what isn't text");
    }

    #[test]
    fn tokens_are_counted_by_the_service() {
        let line = r#"data: {"choices":[],"usage":{"prompt_tokens":7,"completion_tokens":2}}"#;
        assert_eq!(token_count(line), Some(TokenCount { read: 7, total: 9 }));
        for other in [
            "",
            "data: [DONE]",
            r#"data: {"usage":null}"#,
            r#"data: {"usage":{"prompt_tokens":0}}"#,
            r#"data: {"choices":[{"delta":{"content":"prompt_tokens"}}]}"#,
        ] {
            assert_eq!(token_count(other), None, "{other}");
        }
        assert_eq!(context_percent(50, 200), 25);
        assert_eq!(context_percent(1, 200), 0);
        assert_eq!(context_percent(300, 200), 100);
        assert_eq!(context_percent(1, 0), 100);
    }

    #[test]
    fn a_request_is_picked_that_the_model_can_read() {
        let requests = || vec!["x".repeat(9000), "x".repeat(3000), "x".repeat(900)];
        let sizes = |limit| {
            let left = that_fit(requests(), limit);
            left.iter().map(String::len).collect::<Vec<_>>()
        };
        assert_eq!(sizes(100_000), [9000, 3000, 900]);
        assert_eq!(sizes(2000), [3000, 900]);
        assert_eq!(sizes(10), [900], "the least there is");
        assert!(that_fit(Vec::new(), 10).is_empty());
    }

    #[test]
    fn a_models_context_is_read_from_either_list() {
        let router =
            r#"{"data":[{"id":"a/b","context_length":8},{"id":"a/c","context_length":9}]}"#;
        assert_eq!(context_limit(router, " a/c "), Some(9));
        assert_eq!(context_limit(router, "a/d"), None);
        let ollama = r#"{"models":[{"name":"qwen3:latest","context_length":4096}]}"#;
        assert_eq!(context_limit(ollama, "qwen3"), Some(4096));
        for other in ["", "[]", r#"{"data":[{"id":"m"}]}"#] {
            assert_eq!(context_limit(other, "m"), None, "{other}");
        }
    }

    #[test]
    fn a_question_too_long_is_told_from_other_failures() {
        for said in [
            "This model's maximum context length is 128000 tokens. However, you requested 130000",
            "prompt is too long: 210000 tokens > 200000 maximum",
            "the request exceeds the available context size, try increasing it",
            "The input token count (1200000) exceeds the maximum number of tokens allowed",
        ] {
            let body = json!({"error": {"message": said}}).to_string();
            assert!(is_too_long(&chat_refusal(400, &body)), "{said}");
        }
        for said in [
            "Bad key",
            "The upstream took too long",
            "You are out of credits",
        ] {
            let body = json!({"error": said}).to_string();
            assert!(!is_too_long(&chat_refusal(400, &body)), "{said}");
        }
    }

    #[test]
    fn a_request_holds_the_chat_in_order() {
        let earlier = exchange("q1", "a1");
        let local = chat_request(&service("http://localhost:11434/v1"), "", &[], "q");
        assert!(local.contains("include_usage"));
        let request = chat_request(
            &service("https://api.example.com/v1"),
            "rules",
            &[&earlier],
            "q\"2\n🐕",
        );
        let request: Value = serde_json::from_str(&request).unwrap();
        assert_eq!(request["model"], "m");
        assert_eq!(request["stream"], true);
        assert_eq!(request["stream_options"], Value::Null);
        let said: Vec<_> = request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap()))
            .collect();
        assert_eq!(
            said,
            [
                ("system", "rules"),
                ("user", "q1"),
                ("assistant", "a1"),
                ("user", "q\"2\n🐕"),
            ]
        );
    }

    #[test]
    fn an_answer_is_read_a_line_at_a_time() {
        let text = |text: &str| Ok(vec![AnswerPiece::Text(text.into())]);
        assert_eq!(
            answer_pieces(r#"data: {"choices":[{"delta":{"content":"Hé"}}]}"#),
            text("Hé")
        );
        assert_eq!(
            answer_pieces(r#"data:{"choices":[{"delta":{"content":" x"}}]}"#),
            text(" x"),
            "without the space, and the text's own kept"
        );
        assert_eq!(
            answer_pieces(r#"data: {"choices":[{"delta":{},"finish_reason":"length"}]}"#),
            Ok(vec![AnswerPiece::CutShort])
        );
        assert_eq!(
            answer_pieces(r#"data: {"choices":[{"delta":{},"finish_reason":"content_filter"}]}"#),
            Ok(vec![AnswerPiece::CutShort])
        );
        assert_eq!(
            answer_pieces(
                r#"data: {"choices":[{"delta":{"content":" WHERE id"},"finish_reason":"length"}]}"#
            ),
            Ok(vec![
                AnswerPiece::Text(" WHERE id".into()),
                AnswerPiece::CutShort
            ]),
            "its last words and its end in one"
        );
        for end in [
            "data: [DONE]",
            r#"data: {"error":null,"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
        ] {
            assert_eq!(answer_pieces(end), Ok(vec![AnswerPiece::End]), "{end}");
        }
        for nothing in [
            "",
            ": keep-alive",
            "event: message",
            "data:",
            r#"data: {"choices":[]}"#,
            r#"data: {"choices":[{"delta":{"role":"assistant","content":null}}]}"#,
            r#"data: {"choices":[{"delta":{"reasoning_content":"hm"},"finish_reason":""}]}"#,
        ] {
            assert_eq!(answer_pieces(nothing), Ok(Vec::new()), "{nothing}");
        }
    }

    #[test]
    fn a_failure_midway_says_why() {
        for line in [
            r#"data: {"error":{"message":"overloaded"}}"#,
            r#"data: {"error":"overloaded"}"#,
        ] {
            let error = answer_pieces(line).unwrap_err().to_string();
            assert_eq!(error, "The AI service failed: overloaded");
        }
        assert!(answer_pieces("data: <html>").is_err());
    }

    #[test]
    fn an_answer_that_didnt_stream_is_read_whole() {
        assert_eq!(
            unstreamed_answer(
                r#"{"choices":[{"message":{"content":"Hé"},"finish_reason":"length"}]}"#
            ),
            Ok(vec![AnswerPiece::Text("Hé".into()), AnswerPiece::CutShort])
        );
        let failed = unstreamed_answer(r#"{"error":{"message":"overloaded"}}"#).unwrap_err();
        assert_eq!(failed.to_string(), "The AI service failed: overloaded");
        for other in ["", "<html>", "[]", "{}"] {
            let error = unstreamed_answer(other).unwrap_err().to_string();
            assert!(error.contains("not as an AI service"), "{other}: {error}");
        }
    }

    #[test]
    fn a_refusal_names_what_to_fix() {
        let refusal = |status, body: &str| chat_refusal(status, body).to_string();
        assert_eq!(
            refusal(401, r#"{"error":{"message":"Bad key"}}"#),
            "The AI service refused the API key (401): Bad key"
        );
        assert_eq!(
            refusal(404, r#"{"error":"model not found"}"#),
            "The AI service has no such address or model (404): model not found"
        );
        assert_eq!(refusal(502, "<html>"), "The AI service answered 502");
        let long = format!(r#"{{"error":"{}"}}"#, "é".repeat(5000));
        assert!(refusal(500, &long).chars().count() < 500);
    }
}
