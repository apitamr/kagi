//! Asks the AI service the user set up, reading its answer as it streams in.

use std::{
    io::{BufRead as _, BufReader},
    time::Duration,
};

use kagi_core::{
    AnswerPiece, AssistantSettings, Error, Result, answer_pieces, chat_refusal, context_limit,
    is_too_long, listed_models, token_count, unstreamed_answer, was_cut,
};

use ureq::{Agent, Body, RequestBuilder, http::Response};

use super::http;

/// Far apart: a model on the user's own computer can take minutes to load and think, and Stop ends any of it.
const TIMEOUTS: http::Timeouts = http::Timeouts {
    connect: Duration::from_secs(15),
    answer: Duration::from_mins(30),
    body: Duration::from_hours(2),
};
const LIST_TIMEOUTS: http::Timeouts = http::Timeouts {
    connect: Duration::from_secs(10),
    answer: Duration::from_secs(20),
    body: Duration::from_secs(30),
};
const ANSWER_CAP: u64 = 16 << 20;
const REFUSAL_CAP: u64 = 64 << 10;

/**
 * Posts the first of `requests` and hands `say` each piece of the answer, until it ends or
 * `stopped` turns true. The others ask the same with less: each is only sent if the one before is
 * longer than the model reads. Blocks.
 */
pub fn ask(
    service: &AssistantSettings,
    key: Option<&str>,
    requests: &[String],
    stopped: impl Fn() -> bool + Send + Sync + 'static,
    mut say: impl FnMut(AnswerPiece),
) -> Result<()> {
    let agent = http::stoppable_agent(TIMEOUTS, stopped);
    for request in requests {
        let mut said = false;
        let asked = ask_once(&agent, service, key, request, |piece| {
            said = true;
            say(piece);
        });
        match asked {
            Err(error) if !said && is_too_long(&error) => say(AnswerPiece::Partial),
            asked => return asked,
        }
    }
    Err(Error::Invalid(
        "This is more than the model reads at once, even with little of the schema and the chat. \
         Ask about a shorter query, or pick another model"
            .to_owned(),
    ))
}

fn ask_once(
    agent: &Agent,
    service: &AssistantSettings,
    key: Option<&str>,
    request: &str,
    mut say: impl FnMut(AnswerPiece),
) -> Result<()> {
    let answer = to_service(agent.post(service.chat_url()?), service, key)
        .header("Content-Type", "application/json")
        .send(request)
        .map_err(|error| unreachable(&error))?;
    let body = accepted(answer)?
        .into_body()
        .into_with_config()
        .limit(ANSWER_CAP);
    let mut streams = false;
    let mut unstreamed = String::new();
    let mut end = None;
    for line in BufReader::new(body.reader()).lines() {
        let line = match line {
            Ok(line) => line,
            Err(_) if end.is_some() => break,
            Err(error) => return Err(unreachable(&error)),
        };
        streams |= line.starts_with("data:");
        if !streams {
            unstreamed.push_str(&line);
            unstreamed.push('\n');
        }
        if let Some(count) = token_count(&line) {
            say(AnswerPiece::Tokens(count));
            if was_cut(request, count.read) {
                say(AnswerPiece::Partial);
            }
        }
        for piece in answer_pieces(&line)? {
            match piece {
                // The first says how it ended; "[DONE]" always follows.
                AnswerPiece::End | AnswerPiece::CutShort => _ = end.get_or_insert(piece),
                piece => say(piece),
            }
        }
        // The count of the tokens comes after the end.
        if end.is_some() && (!service.counts_tokens() || line.ends_with("[DONE]")) {
            break;
        }
    }
    if streams {
        say(end.unwrap_or(AnswerPiece::CutShort));
    } else {
        for piece in unstreamed_answer(&unstreamed)? {
            say(piece);
        }
    }
    Ok(())
}

/// The names of the models `service` lists. Blocks.
pub fn models(service: &AssistantSettings, key: Option<&str>) -> Result<Vec<String>> {
    listed_models(&get(service, service.models_url()?, key)?)
}

/// How many tokens `service`'s model reads at once, if it says. Blocks.
pub fn context_length(service: &AssistantSettings, key: Option<&str>) -> Option<u64> {
    let urls = service.context_urls().ok()?;
    urls.into_iter().find_map(|url| {
        let body = get(service, url, key).ok()?;
        context_limit(&body, &service.model)
    })
}

fn get(service: &AssistantSettings, url: String, key: Option<&str>) -> Result<String> {
    let answer = to_service(http::agent(LIST_TIMEOUTS).get(url), service, key)
        .call()
        .map_err(|error| unreachable(&error))?;
    accepted(answer)?
        .into_body()
        .into_with_config()
        .limit(ANSWER_CAP)
        .read_to_string()
        .map_err(|error| unreachable(&error))
}

fn unreachable(error: &dyn std::fmt::Display) -> Error {
    Error::Connection(format!("The AI service: {error}"))
}

/// `request` with the key, going to `service` and nowhere else.
fn to_service<B>(
    request: RequestBuilder<B>,
    service: &AssistantSettings,
    key: Option<&str>,
) -> RequestBuilder<B> {
    let mut config = request
        .config()
        // A refusal's body says why.
        .http_status_as_error(false)
        // To the address the user gave and no other.
        .max_redirects(0);
    if service.is_local() {
        // A proxy named by the environment would take it off this computer.
        config = config.proxy(None);
    }
    let request = config.build();
    match key {
        Some(key) => request.header("Authorization", format!("Bearer {key}")),
        None => request,
    }
}

/// `answer`, or why the service refused.
fn accepted(mut answer: Response<Body>) -> Result<Response<Body>> {
    let status = answer.status();
    if status.is_success() {
        return Ok(answer);
    }
    let body = answer
        .body_mut()
        .with_config()
        .limit(REFUSAL_CAP)
        .read_to_string()
        .unwrap_or_default();
    Err(chat_refusal(status.as_u16(), &body))
}

/// A made-up service on this computer, answering one request.
#[cfg(test)]
pub(crate) mod fake {
    use std::{
        io::{BufRead as _, BufReader, Read as _, Write as _},
        net::TcpListener,
        thread::{self, JoinHandle},
    };

    /// What was asked: the request's head and body.
    pub type Asked = (String, String);

    /// Answers with `status` and `body`; gives its base URL, and what was asked once it was.
    pub fn answering(status: &'static str, body: &'static str) -> (String, JoinHandle<Asked>) {
        let (url, served) = answering_each(vec![(status, body)]);
        let first = move || served.join().expect("it served").remove(0);
        (url, thread::spawn(first))
    }

    /// Answers a request with each of `answers`, a status and a body, in turn.
    pub fn answering_each(
        answers: Vec<(&'static str, &'static str)>,
    ) -> (String, JoinHandle<Vec<Asked>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let url = format!("http://{}/v1", listener.local_addr().expect("its address"));
        let serve = move |(status, body): (&str, &str)| {
            let (mut stream, _) = listener.accept().expect("a request");
            let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut head).expect("its head"), 0);
            }
            let length = head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, length)| length.trim().parse().ok())
                // A GET has none.
                .unwrap_or(0);
            let mut asked = vec![0; length];
            reader.read_exact(&mut asked).expect("its body");
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .expect("the answer sent");
            (head, String::from_utf8(asked).expect("text"))
        };
        let served = thread::spawn(move || answers.into_iter().map(serve).collect());
        (url, served)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Instant,
    };

    use kagi_core::TokenCount;

    use super::*;

    fn text_of(piece: &AnswerPiece) -> Option<&str> {
        match piece {
            AnswerPiece::Text(text) => Some(text),
            _ => None,
        }
    }

    fn never() -> bool {
        false
    }

    /**
     * With a model of Ollama's, for one:
     *
     * ```sh
     * KAGI_TEST_ASSISTANT=http://localhost:11434/v1 KAGI_TEST_ASSISTANT_MODEL=qwen2.5-coder:1.5b \
     *     cargo test -p kagi a_real_service -- --ignored
     * ```
     */
    #[test]
    #[ignore = "needs an AI service: KAGI_TEST_ASSISTANT and KAGI_TEST_ASSISTANT_MODEL"]
    fn a_real_service_answers_and_can_be_stopped() {
        use kagi_core::{
            Catalog, ColumnDef, Engine, FailedRun, Namespace, TableDef, TableKind,
            assistant_question, assistant_rules, chat_request,
        };
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let service = AssistantSettings {
            url: var("KAGI_TEST_ASSISTANT"),
            model: var("KAGI_TEST_ASSISTANT_MODEL"),
        };
        let key = std::env::var("KAGI_TEST_ASSISTANT_KEY").ok();
        let column = |name: &str, data_type: &str| ColumnDef {
            name: name.into(),
            data_type: data_type.into(),
            nullable: false,
            primary_key: false,
        };
        let invoices = TableDef {
            name: "invoices".into(),
            kind: TableKind::Table,
            columns: vec![column("id", "integer"), column("total_cents", "bigint")],
            publish: None,
            caution: None,
        };
        let catalog = Catalog {
            namespaces: vec![Namespace {
                name: "public".into(),
                tables: vec![invoices],
                ..Namespace::default()
            }],
            ..Catalog::default()
        };
        let query = "SELECT sum(total) FROM invoices";
        let error = Error::Query("column \"total\" does not exist".into());
        let failed = FailedRun::new(query.into(), &error);
        let room = service.room();
        let sent = assistant_question("Fix my query.", query, failed.as_ref(), &catalog, &[], room);
        let grammar = Engine::Postgres.query_grammar();
        let rules = assistant_rules("PostgreSQL", grammar, &catalog, &sent, room);
        let request = chat_request(&service, &rules, &[], &sent);

        let mut said = Vec::new();
        ask(&service, key.as_deref(), &[request], never, |piece| {
            said.push(piece);
        })
        .unwrap();
        assert_eq!(said.last(), Some(&AnswerPiece::End));
        let answer: String = said.iter().filter_map(text_of).collect();
        println!("{answer}");
        // Whether it is right is the model's affair.
        assert!(!answer.trim().is_empty());

        let long = "Write the numbers from 1 to 500, one a line.";
        let long = chat_request(&service, "", &[], long);
        let heard = Arc::new(AtomicBool::new(false));
        let stopped = heard.clone();
        let stopped = move || stopped.load(Ordering::Relaxed);
        let asked = ask(&service, key.as_deref(), &[long], stopped, |_| {
            heard.store(true, Ordering::Relaxed);
        });
        asked.expect_err("stopped after its first word");
    }

    fn service(url: String) -> AssistantSettings {
        AssistantSettings {
            url,
            model: "m".into(),
        }
    }

    const STREAM: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"one\"}}]}\n\n\
                          data: {\"choices\":[{\"delta\":{\"content\":\" two\"}}]}\n\ndata: [DONE]\n\n";

    #[test]
    fn an_answer_streams_in_and_the_key_goes_along() {
        let (url, served) = fake::answering("200 OK", STREAM);
        let mut said = Vec::new();
        ask(
            &service(url),
            Some("k3y"),
            &["{\"q\":1}".into()],
            never,
            |piece| {
                said.push(piece);
            },
        )
        .unwrap();
        assert_eq!(
            said,
            [
                AnswerPiece::Text("one".into()),
                AnswerPiece::Text(" two".into()),
                AnswerPiece::End
            ]
        );
        let (head, body) = served.join().unwrap();
        assert!(head.starts_with("POST /v1/chat/completions "), "{head}");
        assert!(
            head.to_lowercase().contains("authorization: bearer k3y"),
            "{head}"
        );
        assert_eq!(body, "{\"q\":1}");
    }

    #[test]
    fn the_models_are_asked_for_with_the_key() {
        let (url, served) = fake::answering("200 OK", "{\"data\":[{\"id\":\"b\"},{\"id\":\"a\"}]}");
        assert_eq!(models(&service(url), Some("k3y")).unwrap(), ["a", "b"]);
        let (head, _) = served.join().unwrap();
        assert!(head.starts_with("GET /v1/models "), "{head}");
        assert!(
            head.to_lowercase().contains("authorization: bearer k3y"),
            "{head}"
        );
        let (url, _served) = fake::answering("401 Unauthorized", "{}");
        let error = models(&service(url), None).unwrap_err();
        assert!(error.to_string().contains("refused the API key"), "{error}");
    }

    #[test]
    fn a_context_is_looked_up_where_ollama_tells_it_then_in_the_list() {
        let list = "{\"data\":[{\"id\":\"m\",\"max_model_len\":2048}]}";
        let (url, served) = fake::answering_each(vec![("404 Not Found", ""), ("200 OK", list)]);
        assert_eq!(context_length(&service(url), None), Some(2048));
        let asked = served.join().unwrap();
        assert!(asked[0].0.starts_with("GET /api/ps "), "{asked:?}");
        assert!(asked[1].0.starts_with("GET /v1/models "), "{asked:?}");
    }

    /// Ollama with its own context, of 4,096 tokens, as for the test above.
    #[test]
    #[ignore = "needs Ollama: KAGI_TEST_ASSISTANT and KAGI_TEST_ASSISTANT_MODEL"]
    fn a_real_ollama_that_cuts_a_question_is_caught() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let service = AssistantSettings {
            url: var("KAGI_TEST_ASSISTANT"),
            model: var("KAGI_TEST_ASSISTANT_MODEL"),
        };
        let tables = |count| "public.orders(id integer, total numeric)\n".repeat(count);
        for (schema, cut) in [(tables(10), false), (tables(1500), true)] {
            let request = kagi_core::chat_request(&service, &schema, &[], "Say yes.");
            let mut said = Vec::new();
            ask(&service, None, &[request], never, |piece| said.push(piece)).unwrap();
            assert_eq!(said.contains(&AnswerPiece::Partial), cut, "{said:?}");
            let counted = |piece: &AnswerPiece| matches!(piece, AnswerPiece::Tokens(_));
            assert_eq!(said.iter().filter(|piece| counted(piece)).count(), 1);
        }
        let limit = context_length(&service, None).expect("told of a model that runs");
        println!("reads {limit} tokens at once");
    }

    /// `OpenRouter`'s list is open to all: `KAGI_TEST_ASSISTANT=https://openrouter.ai/api/v1`.
    #[test]
    #[ignore = "needs an AI service: KAGI_TEST_ASSISTANT"]
    fn a_real_service_lists_its_models() {
        let url = std::env::var("KAGI_TEST_ASSISTANT").expect("set KAGI_TEST_ASSISTANT");
        let key = std::env::var("KAGI_TEST_ASSISTANT_KEY").ok();
        let listed = models(&service(url), key.as_deref()).unwrap();
        println!("{} models, as {:?}", listed.len(), listed.first());
        assert!(!listed.is_empty());
    }

    #[test]
    fn a_local_model_gets_no_key() {
        let (url, served) = fake::answering("200 OK", STREAM);
        ask(&service(url), None, &["{}".into()], never, |_| {}).unwrap();
        let (head, _) = served.join().unwrap();
        assert!(!head.to_lowercase().contains("authorization"), "{head}");
    }

    #[test]
    fn a_stop_ends_the_wait_for_a_silent_service() {
        // Takes the connection and never says a word.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let started = Instant::now();
        let stop_at = started + Duration::from_millis(300);
        let asked = ask(
            &service(url),
            None,
            &["{}".into()],
            move || Instant::now() > stop_at,
            |_| {},
        );
        assert!(asked.is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_answer_ended_early_or_not_streamed_is_told_apart() {
        let said = |body| {
            let (url, _served) = fake::answering("200 OK", body);
            let mut said = Vec::new();
            ask(&service(url), None, &["{}".into()], never, |piece| {
                said.push(piece);
            })
            .map(|()| said)
        };
        let one = || AnswerPiece::Text("one".into());
        assert_eq!(
            said("data: {\"choices\":[{\"delta\":{\"content\":\"one\"}}]}\n\n"),
            Ok(vec![one(), AnswerPiece::CutShort])
        );
        assert_eq!(
            said("{\"choices\":[{\"message\":\n{\"content\":\"one\"}}]}"),
            Ok(vec![one(), AnswerPiece::End])
        );
        assert!(said("<html>").is_err());
    }

    const TOO_LONG: (&str, &str) = (
        "400 Bad Request",
        "{\"error\":{\"message\":\"This model's maximum context length is 4096 tokens\"}}",
    );

    #[test]
    fn a_question_too_long_is_asked_again_with_less() {
        let (url, served) = fake::answering_each(vec![TOO_LONG, ("200 OK", STREAM)]);
        let requests = ["{\"q\":\"all\"}", "{\"q\":\"less\"}", "{}"].map(String::from);
        let mut said = Vec::new();
        ask(&service(url), None, &requests, never, |piece| {
            said.push(piece);
        })
        .unwrap();
        assert_eq!(said.first(), Some(&AnswerPiece::Partial));
        assert_eq!(said.last(), Some(&AnswerPiece::End));
        let asked = served.join().unwrap();
        assert_eq!(asked[1].1, requests[1]);

        let (url, _served) = fake::answering_each(vec![TOO_LONG]);
        let error = ask(&service(url), None, &requests[..1], never, |_| {}).unwrap_err();
        assert!(error.to_string().contains("more than the model reads"));
    }

    #[test]
    fn a_local_model_that_cut_the_question_is_caught_after_its_end() {
        let answer = "data: {\"choices\":[{\"delta\":{\"content\":\"one\"},\"finish_reason\":\"stop\"}]}\n\n\
                      data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1000}}\n\ndata: [DONE]\n\n";
        let (url, _served) = fake::answering("200 OK", answer);
        let mut said = Vec::new();
        ask(&service(url), None, &["x".repeat(9000)], never, |piece| {
            said.push(piece);
        })
        .unwrap();
        let one = AnswerPiece::Text("one".into());
        let count = AnswerPiece::Tokens(TokenCount {
            read: 1000,
            total: 1000,
        });
        assert_eq!(said, [one, count, AnswerPiece::Partial, AnswerPiece::End]);
    }

    #[test]
    fn a_redirect_is_not_followed() {
        let (url, _served) = fake::answering("307 Temporary Redirect", "");
        let error = ask(&service(url), None, &["{}".into()], never, |_| {}).unwrap_err();
        assert!(error.to_string().contains("another one (307)"), "{error}");
    }

    #[test]
    fn a_refusal_says_why_and_never_the_key() {
        let (url, _served) =
            fake::answering("401 Unauthorized", "{\"error\":{\"message\":\"Bad key\"}}");
        let error = ask(&service(url), Some("k3y"), &["{}".into()], never, |_| {}).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The AI service refused the API key (401): Bad key"
        );
    }
}
