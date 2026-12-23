//! The management API's JSON as rows of the tables in `tables`.

use base64::Engine as _;
use kagi_core::Value;
use serde_json::Value as Json;

use crate::shared::held_rows;

/// The default exchange's name in the API's paths; it lists it as "".
pub(super) const DEFAULT_EXCHANGE: &str = "amq.default";

/// An exchange's name as shown and sent again: the default one by the name its paths take.
pub(super) fn exchange_name(name: &str) -> &str {
    if name.is_empty() {
        DEFAULT_EXCHANGE
    } else {
        name
    }
}

/// A queue's row.
pub(super) fn queue(queue: &Json) -> Vec<Value> {
    let rate = |stat: &str| {
        queue
            .pointer(&format!("/message_stats/{stat}_details/rate"))
            .and_then(Json::as_f64)
            .map_or(Value::Null, Value::Float)
    };
    let arguments = queue.get("arguments");
    vec![
        text(queue.get("name")),
        // Classic queues before 3.8 say no type.
        queue
            .get("type")
            .and_then(Json::as_str)
            .map_or_else(|| Value::Text("classic".into()), |t| Value::Text(t.into())),
        text(queue.get("state")),
        int(queue.get("messages_ready")),
        int(queue.get("messages_unacknowledged")),
        int(queue.get("messages")),
        int(queue.get("consumers")),
        rate("publish"),
        rate("deliver_get"),
        text(arguments.and_then(|a| a.get("x-dead-letter-exchange"))),
        boolean(queue.get("durable")),
        boolean(queue.get("auto_delete")),
        json(arguments),
    ]
}

/// An exchange's row.
pub(super) fn exchange(exchange: &Json) -> Vec<Value> {
    let name = exchange.get("name").and_then(Json::as_str).unwrap_or("");
    vec![
        Value::Text(exchange_name(name).into()),
        text(exchange.get("type")),
        boolean(exchange.get("durable")),
        boolean(exchange.get("auto_delete")),
        boolean(exchange.get("internal")),
        json(exchange.get("arguments")),
    ]
}

/// A binding's row.
pub(super) fn binding(binding: &Json) -> Vec<Value> {
    let source = binding.get("source").and_then(Json::as_str).unwrap_or("");
    vec![
        Value::Text(exchange_name(source).into()),
        text(binding.get("destination")),
        text(binding.get("destination_type")),
        text(binding.get("routing_key")),
        json(binding.get("arguments")),
    ]
}

/// The `at`th message a peek took (from 1), its payload decoded as the API sent it.
pub(super) fn message(at: usize, message: &Json) -> Vec<Value> {
    let properties = message.get("properties");
    let payload = message.get("payload").and_then(Json::as_str).unwrap_or("");
    let payload = match message.get("payload_encoding").and_then(Json::as_str) {
        Some("base64") => base64::engine::general_purpose::STANDARD
            .decode(payload)
            .map_or_else(
                |_| Value::Text(payload.into()),
                |bytes| held_rows::payload(&bytes),
            ),
        _ => Value::Text(payload.into()),
    };
    let headers = properties.and_then(|p| p.get("headers"));
    let others = properties.and_then(Json::as_object).map(|p| {
        Json::Object(
            p.iter()
                .filter(|(key, _)| *key != "headers")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )
    });
    let exchange = message.get("exchange").and_then(Json::as_str).unwrap_or("");
    vec![
        held_rows::int(at as u64),
        Value::Text(exchange_name(exchange).into()),
        text(message.get("routing_key")),
        boolean(message.get("redelivered")),
        text(properties.and_then(|p| p.get("content_type"))),
        int(message.get("payload_bytes")),
        payload,
        json(headers),
        json(others.as_ref()),
    ]
}

fn text(value: Option<&Json>) -> Value {
    value
        .and_then(Json::as_str)
        .map_or(Value::Null, |text| Value::Text(text.into()))
}

fn int(value: Option<&Json>) -> Value {
    value.and_then(Json::as_i64).map_or(Value::Null, Value::Int)
}

fn boolean(value: Option<&Json>) -> Value {
    value
        .and_then(Json::as_bool)
        .map_or(Value::Null, Value::Bool)
}

fn json(value: Option<&Json>) -> Value {
    match value {
        Some(Json::Object(map)) if !map.is_empty() => {
            Value::Text(Json::Object(map.clone()).to_string())
        }
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::rabbitmq::tables::{
        BINDING_COLUMNS, EXCHANGE_COLUMNS, MESSAGE_COLUMNS, QUEUE_COLUMNS,
    };

    #[test]
    fn rows_have_their_tables_columns() {
        assert_eq!(queue(&json!({})).len(), QUEUE_COLUMNS.len());
        assert_eq!(exchange(&json!({})).len(), EXCHANGE_COLUMNS.len());
        assert_eq!(binding(&json!({})).len(), BINDING_COLUMNS.len());
        assert_eq!(message(1, &json!({})).len(), MESSAGE_COLUMNS.len());
    }

    #[test]
    fn a_queue_reads_its_counts_rates_and_dead_letters() {
        let row = queue(&json!({
            "name": "orders", "type": "quorum", "state": "running",
            "messages_ready": 12, "messages_unacknowledged": 2, "messages": 14,
            "consumers": 1, "durable": true, "auto_delete": false,
            "arguments": {"x-dead-letter-exchange": "dlx"},
            "message_stats": {"publish_details": {"rate": 4.5}},
        }));
        assert_eq!(row[0], Value::Text("orders".into()));
        assert_eq!(row[3], Value::Int(12));
        assert_eq!(row[7], Value::Float(4.5));
        assert_eq!(row[8], Value::Null, "nothing delivered yet");
        assert_eq!(row[9], Value::Text("dlx".into()));
        assert_eq!(queue(&json!({}))[1], Value::Text("classic".into()));
    }

    #[test]
    fn the_default_exchange_goes_by_its_paths_name() {
        assert_eq!(
            exchange(&json!({"name": ""}))[0],
            Value::Text(DEFAULT_EXCHANGE.into())
        );
        assert_eq!(
            binding(&json!({"source": ""}))[0],
            Value::Text(DEFAULT_EXCHANGE.into())
        );
        assert_eq!(exchange_name("orders"), "orders");
    }

    #[test]
    fn a_message_decodes_its_payload_and_splits_its_properties() {
        let row = message(
            2,
            &json!({
                "exchange": "", "routing_key": "orders", "redelivered": true,
                "payload": "AAEC", "payload_encoding": "base64", "payload_bytes": 3,
                "properties": {"content_type": "application/octet-stream",
                               "delivery_mode": 2, "headers": {"trace": "t1"}},
            }),
        );
        assert_eq!(row[0], Value::Int(2));
        assert_eq!(row[1], Value::Text(DEFAULT_EXCHANGE.into()));
        assert_eq!(row[3], Value::Bool(true));
        assert_eq!(row[6], Value::Bytes(vec![0, 1, 2]));
        assert_eq!(row[7], Value::Text(r#"{"trace":"t1"}"#.into()));
        assert_eq!(
            row[8],
            Value::Text(r#"{"content_type":"application/octet-stream","delivery_mode":2}"#.into())
        );
        let text = message(1, &json!({"payload": "hi", "payload_encoding": "string"}));
        assert_eq!(text[6], Value::Text("hi".into()));
        assert_eq!(text[7], Value::Null);
    }
}
