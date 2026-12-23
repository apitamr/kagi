/*!
 * A Schema Registry (Confluent's, Redpanda's, Karapace) and the payloads it describes. A payload
 * in its framing starts with a zero byte and its schema's id (4 bytes); a Protobuf one then names
 * its message by indexes into the schema's types. Each schema is fetched once and kept.
 */

use std::collections::HashMap;

use kagi_core::{Error, Result};
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor};
use protox::file::{ChainFileResolver, File, FileResolver, GoogleFileResolver};
use serde_json::Value as Json;
use ureq::Agent;

const MAX_ANSWER: u64 = 16 * 1024 * 1024;

const ROOT: &str = "registry.proto";

const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);

/**
 * The most schema ids a session looks up that the registry hasn't: a
 * payload that only happens to start with a zero byte names a random one.
 */
const UNKNOWN_IDS: usize = 32;

enum Schema {
    Avro(apache_avro::Schema),
    Protobuf(DescriptorPool),
    Json,
}

/// A registry and the schemas fetched from it.
pub(super) struct Registry {
    agent: Agent,
    base: String,
    authorization: Option<String>,
    /**
     * Each schema by id; one the registry refused or can't be read says
     * why. One that couldn't be reached isn't kept: it is asked again.
     */
    schemas: HashMap<u32, std::result::Result<Schema, String>>,
    unknown: usize,
    /**
     * Until when an unreachable registry isn't asked again, so a page of
     * messages doesn't wait on it once each.
     */
    unreachable_until: Option<std::time::Instant>,
}

impl Registry {
    /**
     * The registry at `base`, signed in to as `user` over HTTPS only, through `proxy` where given.
     *
     * # Errors
     * [`Error::Connection`] for a password over plain HTTP, unreadable TLS files, or a bad proxy.
     */
    pub(super) fn new(
        base: &str,
        user: Option<&str>,
        password: Option<&str>,
        tls: &kagi_core::TlsOptions,
        proxy: Option<std::net::SocketAddr>,
    ) -> Result<Self> {
        let user = user.filter(|u| !u.is_empty());
        if user.is_some() && !base.starts_with("https://") {
            return Err(Error::Connection(
                "The Schema Registry would get the password unencrypted: give its https:// URL"
                    .into(),
            ));
        }
        let authorization = user.map(|user| {
            crate::net::ureq_tls::basic_authorization(user, password.unwrap_or_default())
        });
        let verify = tls.mode != kagi_core::TlsMode::Require;
        let tls = crate::net::ureq_tls::tls_config(tls, verify)?;
        /*
         * Through an SSH tunnel, the registry is reached where the brokers
         * are, through its SOCKS proxy.
         */
        let proxy = proxy
            .map(|at| ureq::Proxy::new(&format!("socks5://{at}")))
            .transpose()
            .map_err(|error| Error::Connection(format!("The tunnel's proxy: {error}")))?;
        let config = crate::net::ureq_tls::client_config(tls)
            .timeout_global(Some(ANSWER_WITHIN))
            .proxy(proxy)
            .build();
        Ok(Self {
            agent: config.into(),
            base: base.trim_end_matches('/').to_owned(),
            authorization,
            schemas: HashMap::new(),
            unknown: 0,
            unreachable_until: None,
        })
    }

    /**
     * `payload` read by the schema its framing names, as JSON; `None` for one not in the framing.
     * A schema that can't be had or a payload it can't read gives `{"undecoded": why}`.
     */
    pub(super) fn decode(&mut self, payload: &[u8]) -> Option<Json> {
        let (id, body) = framed(payload)?;
        if !self.schemas.contains_key(&id) {
            if self.unknown >= UNKNOWN_IDS {
                return Some(undecoded(format!(
                    "Schema {id}: too many ids the registry hasn't"
                )));
            }
            if self
                .unreachable_until
                .is_some_and(|until| std::time::Instant::now() < until)
            {
                return Some(undecoded("The Schema Registry can't be reached just now"));
            }
            match self.fetch(id) {
                // Not reached: asked again in a while, not for each message.
                Err(Error::Connection(why)) => {
                    self.unreachable_until =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
                    return Some(undecoded(why));
                }
                Err(error) => {
                    self.unknown += 1;
                    self.schemas.insert(id, Err(error.to_string()));
                }
                Ok(schema) => {
                    self.schemas.insert(id, Ok(schema));
                }
            }
        }
        let read = match self.schemas.get(&id)? {
            Ok(schema) => read(schema, body),
            Err(why) => Err(why.clone()),
        };
        Some(read.unwrap_or_else(undecoded))
    }

    fn fetch(&self, id: u32) -> Result<Schema> {
        let answer = self.get(&format!("/schemas/ids/{id}"))?;
        let text = answer
            .get("schema")
            .and_then(Json::as_str)
            .ok_or_else(|| Error::Query(format!("Schema {id} came without its text")))?;
        match answer.get("schemaType").and_then(Json::as_str) {
            Some("PROTOBUF") => {
                let mut sources = HashMap::from([(ROOT.to_owned(), text.to_owned())]);
                self.references(&answer, &mut sources, 0)?;
                Ok(Schema::Protobuf(compile(sources)?))
            }
            Some("JSON") => Ok(Schema::Json),
            /*
             * Avro's is the default, said by no type; the named types it
             * refers to come from the schemas it references.
             */
            _ => {
                let mut sources = HashMap::new();
                self.references(&answer, &mut sources, 0)?;
                apache_avro::Schema::parse_str_with_list(text, sources.values())
                    .map(|(schema, _)| Schema::Avro(schema))
                    .map_err(|error| Error::Query(format!("Schema {id} isn't Avro: {error}")))
            }
        }
    }

    fn references(
        &self,
        answer: &Json,
        sources: &mut HashMap<String, String>,
        depth: usize,
    ) -> Result<()> {
        let Some(references) = answer.get("references").and_then(Json::as_array) else {
            return Ok(());
        };
        if depth > 16 {
            return Err(Error::Query("Schema references nest too deep".into()));
        }
        for reference in references {
            let (Some(name), Some(subject), Some(version)) = (
                reference.get("name").and_then(Json::as_str),
                reference.get("subject").and_then(Json::as_str),
                reference.get("version").and_then(Json::as_i64),
            ) else {
                continue;
            };
            if sources.contains_key(name) {
                continue;
            }
            let path = format!(
                "/subjects/{}/versions/{version}",
                crate::net::percent::percent_encoded(subject, b"")
            );
            let referred = self.get(&path)?;
            let text = referred
                .get("schema")
                .and_then(Json::as_str)
                .ok_or_else(|| {
                    Error::Query(format!("{subject} version {version} came without its text"))
                })?;
            sources.insert(name.to_owned(), text.to_owned());
            self.references(&referred, sources, depth + 1)?;
        }
        Ok(())
    }

    fn get(&self, path: &str) -> Result<Json> {
        let mut request = self.agent.get(format!("{}{path}", self.base)).header(
            "Accept",
            "application/vnd.schemaregistry.v1+json, application/json",
        );
        if let Some(authorization) = &self.authorization {
            request = request.header("Authorization", authorization);
        }
        let unreachable = |error: ureq::Error| {
            Error::Connection(format!(
                "Could not reach the Schema Registry at {}: {error}",
                self.base
            ))
        };
        let mut response = request.call().map_err(unreachable)?;
        let status = response.status();
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_string()
            .map_err(unreachable)?;
        if !status.is_success() {
            let message = serde_json::from_str::<Json>(&text)
                .ok()
                .and_then(|j| j.get("message").and_then(Json::as_str).map(str::to_owned))
                .unwrap_or_else(|| format!("it answered {status}"));
            return Err(Error::Query(format!("The Schema Registry: {message}")));
        }
        serde_json::from_str(&text)
            .map_err(|error| Error::Query(format!("The Schema Registry's answer: {error}")))
    }
}

fn undecoded(why: impl std::fmt::Display) -> Json {
    serde_json::json!({ "undecoded": why.to_string() })
}

fn framed(payload: &[u8]) -> Option<(u32, &[u8])> {
    match payload {
        [0, a, b, c, d, body @ ..] => Some((u32::from_be_bytes([*a, *b, *c, *d]), body)),
        _ => None,
    }
}

fn read(schema: &Schema, body: &[u8]) -> std::result::Result<Json, String> {
    match schema {
        Schema::Avro(schema) => {
            let reader = apache_avro::reader::datum::GenericDatumReader::builder(schema)
                .build()
                .map_err(|error| error.to_string())?;
            let value = reader
                .read_value(&mut &body[..])
                .map_err(|error| format!("Not Avro of its schema: {error}"))?;
            Json::try_from(value).map_err(|error| error.to_string())
        }
        Schema::Protobuf(pool) => {
            let (descriptor, message) = protobuf_message(pool, body)?;
            let message = DynamicMessage::decode(descriptor, message)
                .map_err(|error| format!("Not Protobuf of its schema: {error}"))?;
            serde_json::to_value(&message).map_err(|error| error.to_string())
        }
        Schema::Json => serde_json::from_slice(body).map_err(|error| format!("Not JSON: {error}")),
    }
}

/// The indexes are a zigzag varint count then each index; a lone 0 is the first type.
fn protobuf_message<'a>(
    pool: &DescriptorPool,
    body: &'a [u8],
) -> std::result::Result<(MessageDescriptor, &'a [u8]), String> {
    let mut rest = body;
    let count = zigzag(&mut rest)?;
    let indexes = if count == 0 {
        vec![0]
    } else {
        (0..count)
            .map(|_| zigzag(&mut rest))
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    let file = pool
        .get_file_by_name(ROOT)
        .ok_or("The schema compiled to nothing")?;
    let mut types: Vec<MessageDescriptor> = file.messages().collect();
    let mut found = None;
    for index in indexes {
        let descriptor = usize::try_from(index)
            .ok()
            .and_then(|i| types.get(i).cloned())
            .ok_or("The payload names a message its schema hasn't")?;
        types = descriptor.child_messages().collect();
        found = Some(descriptor);
    }
    Ok((found.ok_or("The payload names no message")?, rest))
}

fn zigzag(bytes: &mut &[u8]) -> std::result::Result<i64, String> {
    let mut value: u64 = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = bytes.split_first().ok_or("A Protobuf payload cut short")?;
        *bytes = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok((value >> 1).cast_signed() ^ -(value & 1).cast_signed());
        }
    }
    Err("A varint too long".into())
}

fn compile(sources: HashMap<String, String>) -> Result<DescriptorPool> {
    struct Sources(HashMap<String, String>);
    impl FileResolver for Sources {
        fn open_file(&self, name: &str) -> std::result::Result<File, protox::Error> {
            match self.0.get(name) {
                Some(source) => File::from_source(name, source),
                None => Err(protox::Error::file_not_found(name)),
            }
        }
    }
    let mut resolver = ChainFileResolver::new();
    resolver.add(Sources(sources));
    resolver.add(GoogleFileResolver::new());
    let mut compiler = protox::Compiler::with_file_resolver(resolver);
    compiler.include_imports(true);
    compiler
        .open_file(ROOT)
        .map_err(|error| Error::Query(format!("The Protobuf schema: {error}")))?;
    Ok(compiler.descriptor_pool())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_framing_names_a_schema_or_isnt_there() {
        assert_eq!(framed(&[0, 0, 0, 1, 7, b'x']), Some((263, &b"x"[..])));
        assert_eq!(framed(b"{\"id\":1}"), None);
        assert_eq!(framed(&[0, 0, 1]), None, "cut short");
    }

    #[test]
    fn avro_reads_by_its_schema() {
        let schema = apache_avro::Schema::parse_str(
            r#"{"type":"record","name":"Order","fields":[
                {"name":"id","type":"string"},{"name":"total","type":"double"}]}"#,
        )
        .unwrap();
        // "ord_1" (length 5, zigzag 10), then 12.5 as a little-endian double.
        let mut body = vec![10];
        body.extend_from_slice(b"ord_1");
        body.extend_from_slice(&12.5_f64.to_le_bytes());
        let json = read(&Schema::Avro(schema), &body).unwrap();
        assert_eq!(json, serde_json::json!({"id": "ord_1", "total": 12.5}));
    }

    #[test]
    fn protobuf_reads_the_message_its_indexes_name() {
        let pool = compile(HashMap::from([(
            ROOT.to_owned(),
            "syntax = \"proto3\";\nmessage Other { int32 n = 1; }\n\
             message Order { string id = 1; message Line { int32 qty = 1; } }"
                .to_owned(),
        )]))
        .unwrap();
        // Indexes [1] (count 1, index 1, both zigzag), then id = "a".
        let body = [2, 2, 0x0a, 1, b'a'];
        let json = read(&Schema::Protobuf(pool.clone()), &body).unwrap();
        assert_eq!(json, serde_json::json!({"id": "a"}));
        // Indexes [1, 0]: Order's nested Line; qty = 3.
        let body = [4, 2, 0, 0x08, 3];
        let json = read(&Schema::Protobuf(pool.clone()), &body).unwrap();
        assert_eq!(json, serde_json::json!({"qty": 3}));
        // A lone 0: the first message.
        let json = read(&Schema::Protobuf(pool), &[0, 0x08, 5]).unwrap();
        assert_eq!(json, serde_json::json!({"n": 5}));
    }

    #[test]
    fn a_payload_its_schema_cant_read_says_why() {
        assert!(read(&Schema::Json, b"not json").is_err());
        assert_eq!(zigzag(&mut &[3][..]), Ok(-2));
        assert!(zigzag(&mut &[0x80][..]).is_err());
    }
}
