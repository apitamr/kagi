/*!
 * A made-up S3 endpoint for tests and snapshots: a thread answering on a local port as S3
 * does, so the real driver talks to it.
 */

use std::{
    fmt::Write as _,
    io::{BufRead as _, BufReader, Write as _},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex, PoisonError},
};

/// The bucket it holds.
pub const BUCKET: &str = "sandbox";

/// The folder whose objects it refuses to delete.
pub const LOCKED: &str = "locked/";

type Objects = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// Runs after each batch delete, before it is answered (a test's Stop pressed between batches).
type AfterDelete = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

/// A running endpoint; it answers until the process ends.
pub struct FakeS3 {
    url: String,
    #[cfg(test)]
    objects: Objects,
    #[cfg(test)]
    after_delete: AfterDelete,
}

impl FakeS3 {
    /// Starts an endpoint holding `objects` (key and bytes) in [`BUCKET`].
    pub fn serve(objects: Vec<(String, Vec<u8>)>) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);
        let objects: Objects = Arc::new(Mutex::new(objects));
        let after_delete = AfterDelete::default();
        let (held, then) = (objects.clone(), after_delete.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // A broken request is the client's: the next one is served.
                let _ = answer(stream, &held, &then);
            }
        });
        Ok(Self {
            url,
            #[cfg(test)]
            objects,
            #[cfg(test)]
            after_delete,
        })
    }

    /// Its URL, `http://127.0.0.1:<port>`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Runs `then` after each batch delete, before answering it.
    #[cfg(test)]
    pub fn after_delete(&self, then: impl Fn() + Send + 'static) {
        *self
            .after_delete
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Box::new(then));
    }

    /// The keys it holds now, in order.
    #[cfg(test)]
    pub fn keys(&self) -> Vec<String> {
        lock(&self.objects)
            .iter()
            .map(|(key, _)| key.clone())
            .collect()
    }
}

/// The objects, whatever a panicking test thread left.
fn lock(objects: &Objects) -> std::sync::MutexGuard<'_, Vec<(String, Vec<u8>)>> {
    objects.lock().unwrap_or_else(PoisonError::into_inner)
}

fn answer(
    mut stream: TcpStream,
    objects: &Objects,
    after_delete: &AfterDelete,
) -> std::io::Result<()> {
    let mut line = String::new();
    let mut reader = BufReader::new(stream.try_clone()?);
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
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or("GET");
    let target = words.next().unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    // A path's `+` is a `+`; only a query's is a space.
    let path = decode(&path.replace('+', "%2B"));
    if method == "PUT" {
        let mut body = vec![0; length];
        std::io::Read::read_exact(&mut reader, &mut body)?;
        let bucket_root = format!("/{BUCKET}/");
        if let Some(key) = path.strip_prefix(&bucket_root) {
            let mut objects = lock(objects);
            objects.retain(|(own, _)| own != key);
            objects.push((key.to_owned(), body));
            objects.sort_by(|a, b| a.0.cmp(&b.0));
        }
        return write!(
            stream,
            "HTTP/1.1 200 OK\r\nETag: \"0\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    }
    if method == "POST" && query.split('&').any(|pair| pair.starts_with("delete")) {
        let mut body = vec![0; length];
        std::io::Read::read_exact(&mut reader, &mut body)?;
        let body = String::from_utf8_lossy(&body);
        let keys: Vec<String> = body
            .split("<Key>")
            .skip(1)
            .filter_map(|rest| Some(unescape(rest.split_once("</Key>")?.0)))
            .collect();
        let (refused, gone): (Vec<String>, Vec<String>) =
            keys.into_iter().partition(|key| key.starts_with(LOCKED));
        lock(objects).retain(|(own, _)| !gone.contains(own));
        if let Some(then) = &*after_delete.lock().unwrap_or_else(PoisonError::into_inner) {
            then();
        }
        let mut answer =
            String::from(r#"<DeleteResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">"#);
        for key in refused {
            let _ = write!(
                answer,
                "<Error><Key>{key}</Key><Code>AccessDenied</Code>\
                 <Message>Access Denied</Message></Error>"
            );
        }
        answer.push_str("</DeleteResult>");
        return write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
            answer.len()
        );
    }
    let (kind, body) = respond(&path, query, &lock(objects));
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)
}

fn respond(path: &str, query: &str, objects: &[(String, Vec<u8>)]) -> (&'static str, Vec<u8>) {
    let xml = |body: String| ("application/xml", body.into_bytes());
    let key = path.trim_start_matches('/');
    if key.is_empty() {
        return xml(format!(
            "<ListAllMyBucketsResult><Buckets><Bucket><Name>{BUCKET}</Name></Bucket>\
             <Bucket><Name>logs</Name></Bucket></Buckets></ListAllMyBucketsResult>"
        ));
    }
    let bucket_root = format!("{BUCKET}/");
    match key.strip_prefix(&bucket_root) {
        Some("") | None => xml(listing(query, objects)),
        Some(object) => objects.iter().find(|(key, _)| key == object).map_or(
            ("text/plain", Vec::new()),
            |(key, bytes)| {
                let kind = if std::path::Path::new(key)
                    .extension()
                    .is_some_and(|extension| extension == "png")
                {
                    "image/png"
                } else {
                    "text/plain"
                };
                (kind, bytes.clone())
            },
        ),
    }
}

fn listing(query: &str, objects: &[(String, Vec<u8>)]) -> String {
    let param = |name: &str| {
        query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == name).then(|| decode(value))
        })
    };
    let prefix = param("prefix").unwrap_or_default();
    let delimiter = param("delimiter").is_some();
    let mut folders: Vec<String> = Vec::new();
    let mut body = String::from(
        "<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
         <EncodingType>url</EncodingType>",
    );
    for (key, bytes) in objects {
        let Some(rest) = key.strip_prefix(prefix.as_str()) else {
            continue;
        };
        match rest.find('/').filter(|_| delimiter) {
            Some(at) => {
                let folder = format!("{prefix}{}", &rest[..=at]);
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
            None => {
                let _ = write!(
                    body,
                    "<Contents><Key>{}</Key><LastModified>2026-10-21T08:30:00.000Z</LastModified>\
                     <Size>{}</Size><ETag>&quot;0&quot;</ETag></Contents>",
                    encode(key),
                    bytes.len()
                );
            }
        }
    }
    for folder in folders {
        let _ = write!(
            body,
            "<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>",
            encode(&folder)
        );
    }
    body.push_str("</ListBucketResult>");
    body
}

/// `text` as S3 URL-encodes a key: a space as `+`, `/` kept.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b' ' => "+".to_owned(),
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' => {
                char::from(byte).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match (byte, hex) {
            (b'%', Some(value)) => {
                out.push(value);
                at += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                at += 1;
            }
            (other, _) => {
                out.push(other);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
