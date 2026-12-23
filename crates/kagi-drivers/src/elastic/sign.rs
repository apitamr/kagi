/*!
 * Amazon's Signature Version 4, for its `OpenSearch` domains (`es`) and serverless collections (`aoss`).
 * Only the host, the date and the body's hash are signed, which is what those services ask for.
 */

use crate::net::{
    aws::{ALGORITHM, sha256, signature},
    percent::{percent_encoded, percent_encoded_bytes},
};

const SIGNED_HEADERS: &str = "host;x-amz-content-sha256;x-amz-date";

/// Amazon's service behind a host.
#[derive(Clone, Copy)]
pub(super) enum Service {
    /// An `OpenSearch` domain.
    Domain,
    /// A serverless collection.
    Serverless,
}

impl Service {
    /// The service as a host names it.
    pub fn of(host: &str) -> Self {
        if host.contains(".aoss.") {
            Self::Serverless
        } else {
            Self::Domain
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Domain => "es",
            Self::Serverless => "aoss",
        }
    }
}

/// Who signs, and for where. Not `Debug`: it holds a secret.
pub(super) struct Signer {
    pub access_key: String,
    pub secret: String,
    pub region: String,
    pub service: Service,
}

/// The headers a signed request adds.
pub(super) struct Signed {
    pub authorization: String,
    pub date: String,
    pub body_hash: String,
}

fn decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut plain = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        // Digits looked at first: `from_str_radix` alone would take a sign.
        let code = bytes
            .get(at + 1..at + 3)
            .filter(|code| byte == b'%' && code.iter().all(u8::is_ascii_hexdigit))
            .and_then(|code| std::str::from_utf8(code).ok())
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        plain.push(code.unwrap_or(if byte == b'+' { b' ' } else { byte }));
        at += if code.is_some() { 3 } else { 1 };
    }
    plain
}

/// Encoded the one strict way, however it was written.
fn strict(part: &str) -> String {
    percent_encoded_bytes(&decoded(part), b"")
}

/// `query` as signing writes it: each name and value strict, then sorted.
fn canonical_query(query: &str) -> String {
    let mut pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (strict(name), strict(value))
        })
        .collect();
    pairs.sort();
    let pairs: Vec<String> = pairs
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    pairs.join("&")
}

impl Signer {
    /// Signs a request to `path` (with any query, as sent) of `host` (with its port unless the scheme's own) at `date` (`20150830T123600Z`).
    pub fn sign(&self, method: &str, host: &str, path: &str, body: &str, date: &str) -> Signed {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let body_hash = sha256(body.as_bytes());
        // A path is signed encoded once more than it is sent, but for S3.
        let request = format!(
            "{method}\n{}\n{}\nhost:{host}\nx-amz-content-sha256:{body_hash}\nx-amz-date:{date}\n\n{SIGNED_HEADERS}\n{body_hash}",
            percent_encoded(path, b"/"),
            canonical_query(query),
        );
        let day = date.get(..8).unwrap_or(date);
        let service = self.service.name();
        let scope = format!("{day}/{}/{service}/aws4_request", self.region);
        let to_sign = format!(
            "{ALGORITHM}\n{date}\n{scope}\n{}",
            sha256(request.as_bytes())
        );
        let signature = signature(&self.secret, day, &self.region, service, &to_sign);
        Signed {
            authorization: format!(
                "{ALGORITHM} Credential={}/{scope}, SignedHeaders={SIGNED_HEADERS}, Signature={signature}",
                self.access_key
            ),
            date: date.to_owned(),
            body_hash,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::aws::{hex, hmac_of};

    fn signer(service: Service) -> Signer {
        Signer {
            access_key: "AKIDEXAMPLE".into(),
            secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
            region: "us-east-1".into(),
            service,
        }
    }

    #[test]
    fn the_key_chain_is_amazons_worked_example() {
        // Amazon's documented signing key for this secret, day, region and service (`iam`, 20150830).
        let key = hmac_of(b"AWS4wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", "20150830");
        let key = hmac_of(key.as_ref(), "us-east-1");
        let key = hmac_of(key.as_ref(), "iam");
        let key = hmac_of(key.as_ref(), "aws4_request");
        assert_eq!(
            hex(key.as_ref()),
            "c4afb1cc5771d871763a393e44b703571b55cc28424d1a5e86da6ed3c154a4b9"
        );
    }

    /// Signatures botocore, the AWS SDK's own, gave for these requests.
    #[test]
    fn signatures_are_the_sdks() {
        let date = "20150830T123600Z";
        let es = "search-x.us-east-1.es.amazonaws.com";
        let signature = |signed: Signed| {
            let (_, signature) = signed.authorization.split_once("Signature=").unwrap();
            signature.to_owned()
        };
        assert_eq!(
            signature(signer(Service::Domain).sign(
                "POST",
                es,
                "/orders/_search?size=1&q=a%20b",
                r#"{"size":1}"#,
                date
            )),
            "6a08c8a4ca19aef46da852ea25cd880d0b5ad82ed7c45fecdb9e70b3d04518b3"
        );
        assert_eq!(
            signature(signer(Service::Domain).sign(
                "GET",
                es,
                "/logs-*,-.*/_mapping?expand_wildcards=open",
                "",
                date
            )),
            "7cf636fd679a92cf2421d4f37166330ceebbf0505e476a93db3b4927c39f6fca"
        );
        assert_eq!(
            signature(signer(Service::Serverless).sign(
                "PUT",
                "abc.us-east-1.aoss.amazonaws.com:8443",
                "/a%2Fb/_doc/1?if_seq_no=3&if_primary_term=1&routing=x",
                r#"{"n":1}"#,
                date
            )),
            "fc3ca5af569c4c0b89cc497740c1661833060e1c686c8a898a09bc87698beae1"
        );
    }

    #[test]
    fn a_query_is_strict_and_sorted() {
        assert_eq!(canonical_query("b=2&a=x%20y&c"), "a=x%20y&b=2&c=");
        assert_eq!(canonical_query("q=a,b*"), "q=a%2Cb%2A");
        assert_eq!(canonical_query(""), "");
    }

    #[test]
    fn a_path_is_encoded_again() {
        let signed =
            signer(Service::Domain).sign("GET", "h", "/a%20b/_search", "", "20150830T123600Z");
        let plain =
            signer(Service::Domain).sign("GET", "h", "/a b/_search", "", "20150830T123600Z");
        assert_ne!(signed.authorization, plain.authorization);
    }

    #[test]
    fn the_service_is_told_by_the_host() {
        assert_eq!(Service::of("x.us-east-1.es.amazonaws.com").name(), "es");
        assert_eq!(Service::of("x.us-east-1.aoss.amazonaws.com").name(), "aoss");
    }

    #[test]
    fn a_query_reads_as_the_server_reads_it() {
        assert_eq!(canonical_query("q=a+b"), "q=a%20b");
        assert_eq!(canonical_query("q=%+1"), "q=%25%201");
        assert_eq!(canonical_query("q=%FF"), "q=%FF");
    }

    #[test]
    fn an_empty_body_hashes_as_amazon_documents() {
        let signed = signer(Service::Domain).sign("GET", "h", "/", "", "20150830T123600Z");
        assert_eq!(
            signed.body_hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
