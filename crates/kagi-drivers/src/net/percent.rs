//! Percent-encoding as URLs and Amazon's signatures write it.

/// `text` for a URL: all but letters, digits, `-_.~` and `keep` percent-encoded.
pub(crate) fn percent_encoded(text: &str, keep: &[u8]) -> String {
    percent_encoded_bytes(text.as_bytes(), keep)
}

/// As [`percent_encoded`], for what may not be text.
pub(crate) fn percent_encoded_bytes(bytes: &[u8], keep: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) || keep.contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}
