//! Amazon Signature Version 4's parts, shared by the drivers that sign for it.

use ring::{digest, hmac};

/// The algorithm a signature names.
pub(crate) const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// `bytes` as lowercase hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// `bytes`' SHA-256, in hex.
pub(crate) fn sha256(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}

/// `text` signed with `key` by HMAC-SHA256.
pub(crate) fn hmac_of(key: &[u8], text: &str) -> hmac::Tag {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), text.as_bytes())
}

/// The hex signature of `to_sign` by `secret` for `day` (`20150830`), `region` and `service`.
pub(crate) fn signature(
    secret: &str,
    day: &str,
    region: &str,
    service: &str,
    to_sign: &str,
) -> String {
    let key = hmac_of(format!("AWS4{secret}").as_bytes(), day);
    let key = hmac_of(key.as_ref(), region);
    let key = hmac_of(key.as_ref(), service);
    let key = hmac_of(key.as_ref(), "aws4_request");
    hex(hmac_of(key.as_ref(), to_sign).as_ref())
}
