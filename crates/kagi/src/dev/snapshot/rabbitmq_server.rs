//! A made-up RabbitMQ management API for the snapshot's `rabbitmq-*` scenes.

use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{SocketAddr, TcpListener, TcpStream},
};

use serde_json::{Value as Json, json};

/// Starts the server; returns where it listens.
pub fn serve() -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let address = listener.local_addr()?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // A broken request is the client's: the next one is served.
            let _ = answer(stream);
        }
    });
    Ok(address)
}

fn answer(mut stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut length = 0;
    let mut header = String::new();
    while reader.read_line(&mut header)? > 2 {
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
        header.clear();
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or("GET");
    let path = words.next().unwrap_or("/");
    let reply = reply(method, path, &body);
    let (status, text) = match reply {
        Some(json) => ("200 OK", json.to_string()),
        None => (
            "404 Not Found",
            json!({"error": "Object Not Found", "reason": "Not Found"}).to_string(),
        ),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )
}

fn reply(method: &str, path: &str, body: &[u8]) -> Option<Json> {
    let path = path.strip_prefix("/api")?;
    // Which columns to send is only asked to send less.
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method, segments.as_slice()) {
        ("GET", ["overview"]) => Some(json!({
            "rabbitmq_version": "4.1.0",
            "cluster_name": "rabbit@prod",
        })),
        ("GET", ["vhosts"]) => Some(json!([{"name": "/"}, {"name": "staging"}])),
        ("GET", ["vhosts", "%2F"]) => Some(json!({"name": "/"})),
        ("GET", ["queues", "%2F"]) => Some(Json::Array(queues())),
        ("GET", ["queues", "%2F", name]) => queues().into_iter().find(|q| q["name"] == *name),
        ("POST", ["queues", "%2F", "orders.created", "get"]) => {
            let count = serde_json::from_slice::<Json>(body)
                .ok()
                .and_then(|b| b["count"].as_u64())
                .unwrap_or(50);
            Some(Json::Array(messages(count)))
        }
        ("POST", ["queues", "%2F", _, "get"]) => Some(json!([])),
        ("GET", ["exchanges", "%2F"]) => Some(Json::Array(exchanges())),
        ("GET", ["bindings", "%2F"]) => Some(Json::Array(bindings())),
        ("GET", ["exchanges", "%2F", name, "bindings", "source"]) => {
            let source = if *name == "amq.default" { "" } else { name };
            Some(Json::Array(
                bindings()
                    .into_iter()
                    .filter(|b| b["source"] == source)
                    .collect(),
            ))
        }
        ("POST", ["exchanges", "%2F", _, "publish"]) => Some(json!({"routed": true})),
        _ => None,
    }
}

fn queues() -> Vec<Json> {
    let queue = |name: &str,
                 kind: &str,
                 ready: u64,
                 unacked: u64,
                 consumers: u64,
                 dlx: Option<&str>,
                 rates: Option<(f64, f64)>| {
        let mut queue = json!({
            "name": name, "type": kind, "state": "running",
            "messages_ready": ready, "messages_unacknowledged": unacked,
            "messages": ready + unacked, "consumers": consumers,
            "durable": true, "auto_delete": false,
            "arguments": dlx.map_or(json!({}), |dlx| json!({"x-dead-letter-exchange": dlx})),
        });
        if let Some((publish, deliver)) = rates {
            queue["message_stats"] = json!({
                "publish_details": {"rate": publish},
                "deliver_get_details": {"rate": deliver},
            });
        }
        queue
    };
    vec![
        queue("emails.outbox", "classic", 37, 0, 1, None, Some((2.0, 1.8))),
        queue(
            "orders.created",
            "quorum",
            1204,
            12,
            2,
            Some("orders.dlx"),
            Some((48.0, 41.0)),
        ),
        queue("orders.dlq", "classic", 18, 0, 0, None, None),
        queue(
            "orders.paid",
            "quorum",
            0,
            0,
            3,
            Some("orders.dlx"),
            Some((12.0, 12.0)),
        ),
    ]
}

fn exchanges() -> Vec<Json> {
    let exchange = |name: &str, kind: &str| json!({"name": name, "type": kind, "durable": true, "auto_delete": false, "internal": false, "arguments": {}});
    vec![
        exchange("", "direct"),
        exchange("emails", "direct"),
        exchange("orders", "topic"),
        exchange("orders.dlx", "fanout"),
    ]
}

fn bindings() -> Vec<Json> {
    let binding = |source: &str, queue: &str, key: &str| json!({"source": source, "destination": queue, "destination_type": "queue", "routing_key": key, "arguments": {}});
    vec![
        binding("", "emails.outbox", "emails.outbox"),
        binding("", "orders.created", "orders.created"),
        binding("", "orders.dlq", "orders.dlq"),
        binding("", "orders.paid", "orders.paid"),
        binding("emails", "emails.outbox", "send"),
        binding("orders", "orders.created", "order.created.*"),
        binding("orders", "orders.paid", "order.paid.*"),
        binding("orders.dlx", "orders.dlq", ""),
    ]
}

fn messages(count: u64) -> Vec<Json> {
    let orders = [
        ("eu", "ord_8f21", 129.5),
        ("us", "ord_8f1e", 42.0),
        ("ap", "ord_8f1a", 77.0),
        ("eu", "ord_8f19", 15.0),
        ("us", "ord_8f17", 18.75),
        ("ap", "ord_8f12", 64.0),
        ("eu", "ord_8f10", 12.0),
        ("us", "ord_8f0e", 88.2),
        ("eu", "ord_8f0b", 31.9),
        ("ap", "ord_8f09", 56.4),
        ("us", "ord_8f07", 20.0),
    ];
    let total = 1204_u64;
    let mut messages: Vec<Json> = orders
        .iter()
        .enumerate()
        .map(|(at, (region, id, sum))| {
            let payload = format!(r#"{{"id":"{id}","total":{sum}}}"#);
            json!({
                "payload_bytes": payload.len(),
                "redelivered": at == 2,
                "exchange": "orders",
                "routing_key": format!("order.created.{region}"),
                "message_count": total - at as u64 - 1,
                "properties": {
                    "content_type": "application/json",
                    "delivery_mode": 2,
                    "message_id": format!("m-{}", &id[4..]),
                    "headers": {"x-trace": "4bf92f35"},
                },
                "payload": payload,
                "payload_encoding": "string",
            })
        })
        .collect();
    // One sent again by hand through the default exchange, as plain text.
    messages.insert(
        5,
        json!({
            "payload_bytes": 16, "redelivered": false, "exchange": "",
            "routing_key": "orders.created", "message_count": 1198,
            "properties": {"content_type": "text/plain"},
            "payload": "replay ord_8f16", "payload_encoding": "string",
        }),
    );
    messages.truncate(usize::try_from(count).unwrap_or(usize::MAX));
    messages
}
