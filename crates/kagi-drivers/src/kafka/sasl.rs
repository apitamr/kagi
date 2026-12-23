/*!
 * Signing in to a broker over SASL: `SaslHandshake` names the mechanism, then `SaslAuthenticate`
 * rounds carry it. A password signs in by the strongest the broker offers; an AWS access key with
 * a region by Amazon MSK's IAM.
 */

use bytes::Bytes;
use kafka_protocol::{
    error::ParseResponseErrorCode as _,
    messages::{SaslAuthenticateRequest, SaslHandshakeRequest},
    protocol::StrBytes,
};
use kagi_core::{Error, Result};

use super::conn::Conn;
use crate::net::scram::{Hash, Scram};

/// How long an IAM signature holds, in seconds.
const IAM_EXPIRES: u32 = 900;

const UNSUPPORTED_MECHANISM: i16 = 33;

/// Who signs in, and how. Not `Debug`: it holds a secret.
pub(super) enum SignIn {
    /// A user and password, by the mechanism the broker prefers.
    Password { user: String, password: String },
    /// Amazon MSK's IAM: an access key and its secret, for a region.
    Iam {
        access_key: String,
        secret: String,
        region: String,
    },
}

/// A SASL mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mechanism {
    Plain,
    Scram(Hash),
    Iam,
}

impl Mechanism {
    fn name(self) -> &'static str {
        match self {
            Self::Plain => "PLAIN",
            Self::Scram(hash) => hash.method(),
            Self::Iam => "AWS_MSK_IAM",
        }
    }

    /// The first mechanism `sign_in` tries: the strongest, whose refusal lists the others.
    pub(super) fn first(sign_in: &SignIn) -> Self {
        match sign_in {
            SignIn::Password { .. } => Self::Scram(Hash::Sha512),
            SignIn::Iam { .. } => Self::Iam,
        }
    }

    const BY_PASSWORD: [Self; 3] = [
        Self::Scram(Hash::Sha512),
        Self::Scram(Hash::Sha256),
        Self::Plain,
    ];

    fn best(offered: &[String]) -> Option<Self> {
        Self::BY_PASSWORD.into_iter().find(|m| m.is_in(offered))
    }

    /// SCRAM's credentials are kept per hash, so a user may have SHA-256's and not SHA-512's.
    fn weaker(self, offered: &[String]) -> Option<Self> {
        Self::BY_PASSWORD
            .into_iter()
            .skip_while(|m| *m != self)
            .skip(1)
            .find(|m| m.is_in(offered))
    }

    fn is_in(self, offered: &[String]) -> bool {
        offered.iter().any(|o| o.eq_ignore_ascii_case(self.name()))
    }
}

/// What a sign-in came to.
pub(super) enum Outcome {
    SignedIn,
    /**
     * The broker takes another mechanism: dial again and use it, as it
     * closes the connection after a refusal.
     */
    Retry(Mechanism),
}

/**
 * Signs `conn` (to `host`) in as `sign_in` says, by `mechanism`.
 *
 * # Errors
 * [`Error::Connection`] when the broker refuses the mechanism or the credentials.
 */
pub(super) fn sign_in(
    conn: &mut Conn,
    host: &str,
    sign_in: &SignIn,
    mechanism: Mechanism,
    encrypted: bool,
) -> Result<Outcome> {
    /*
     * PLAIN sends the password itself, IAM a signature good for minutes:
     * neither goes over a connection anyone on the way can read.
     */
    if !encrypted && matches!(mechanism, Mechanism::Plain | Mechanism::Iam) {
        return Err(Error::Connection(format!(
            "{} would send {} unencrypted: turn TLS on to sign in this way",
            conn.address,
            if mechanism == Mechanism::Iam {
                "an AWS signature"
            } else {
                "the password (PLAIN)"
            }
        )));
    }
    let handshake =
        SaslHandshakeRequest::default().with_mechanism(StrBytes::from_static_str(mechanism.name()));
    let answer = conn.call(&handshake)?;
    let offered: Vec<String> = answer.mechanisms.iter().map(ToString::to_string).collect();
    if answer.error_code == UNSUPPORTED_MECHANISM {
        return match (sign_in, Mechanism::best(&offered)) {
            (SignIn::Password { .. }, Some(other)) if other != mechanism => {
                Ok(Outcome::Retry(other))
            }
            _ => Err(Error::Connection(format!(
                "{} doesn't take {} sign-in; it takes {}",
                conn.address,
                mechanism.name(),
                offered.join(", ")
            ))),
        };
    }
    if let Some(error) = answer.error_code.err() {
        return Err(Error::Connection(format!("{}: {error}", conn.address)));
    }
    match (sign_in, mechanism) {
        (SignIn::Password { user, password }, Mechanism::Plain | Mechanism::Scram(_)) => {
            // A password SCRAM can't take is said, not tried another way.
            let scram = match mechanism {
                Mechanism::Scram(hash) => Some(Scram::new(hash, user, password)?),
                _ => None,
            };
            if let Err(refused) = by_password(conn, user, password, scram) {
                // A weaker way the broker offers may hold this password.
                return match mechanism.weaker(&offered) {
                    Some(weaker) => Ok(Outcome::Retry(weaker)),
                    None => Err(refused),
                };
            }
        }
        (
            SignIn::Iam {
                access_key,
                secret,
                region,
            },
            Mechanism::Iam,
        ) => {
            let now = jiff::Timestamp::now()
                .strftime("%Y%m%dT%H%M%SZ")
                .to_string();
            authenticate(
                conn,
                iam_payload(host, access_key, secret, region, &now).into_bytes(),
            )?;
        }
        _ => {
            return Err(Error::Connection(format!(
                "{} can't sign in this way",
                mechanism.name()
            )));
        }
    }
    Ok(Outcome::SignedIn)
}

fn by_password(conn: &mut Conn, user: &str, password: &str, scram: Option<Scram>) -> Result<()> {
    match scram {
        Some(mut scram) => {
            let challenge = authenticate(conn, scram.first())?;
            let proof = scram.answer(&challenge)?;
            let signature = authenticate(conn, proof)?;
            scram.verify(&signature)
        }
        None => authenticate(conn, format!("\0{user}\0{password}").into_bytes()).map(drop),
    }
}

fn authenticate(conn: &mut Conn, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let request = SaslAuthenticateRequest::default().with_auth_bytes(Bytes::from(bytes));
    let answer = conn.call(&request)?;
    if let Some(error) = answer.error_code.err() {
        let message = answer
            .error_message
            .as_ref()
            .map_or_else(|| error.to_string(), ToString::to_string);
        return Err(Error::Connection(format!(
            "{} refused the sign-in: {message}",
            conn.address
        )));
    }
    Ok(answer.auth_bytes.to_vec())
}

/**
 * Amazon MSK's IAM sign-in at `now` (`20150830T123600Z`): a `kafka-cluster:Connect` request
 * presigned by Signature Version 4, its parts as JSON, as Amazon's own clients send it.
 */
fn iam_payload(host: &str, access_key: &str, secret: &str, region: &str, now: &str) -> String {
    use crate::net::aws::{ALGORITHM, sha256, signature};
    let day = now.get(..8).unwrap_or(now);
    let credential = format!("{access_key}/{day}/{region}/kafka-cluster/aws4_request");
    let encode = |text: &str| crate::net::percent::percent_encoded(text, b"");
    // Sorted by name, as signing writes a query.
    let query = format!(
        "Action={}&X-Amz-Algorithm={ALGORITHM}&X-Amz-Credential={}&X-Amz-Date={now}\
         &X-Amz-Expires={IAM_EXPIRES}&X-Amz-SignedHeaders=host",
        encode("kafka-cluster:Connect"),
        encode(&credential),
    );
    let request = format!("GET\n/\n{query}\nhost:{host}\n\nhost\n{}", sha256(b""));
    let scope = format!("{day}/{region}/kafka-cluster/aws4_request");
    let to_sign = format!(
        "{ALGORITHM}\n{now}\n{scope}\n{}",
        sha256(request.as_bytes())
    );
    let signature = signature(secret, day, region, "kafka-cluster", &to_sign);
    serde_json::json!({
        "version": "2020_10_22",
        "host": host,
        "user-agent": kagi_core::USER_AGENT,
        "action": "kafka-cluster:Connect",
        "x-amz-algorithm": ALGORITHM,
        "x-amz-credential": credential,
        "x-amz-date": now,
        "x-amz-signedheaders": "host",
        "x-amz-expires": IAM_EXPIRES.to_string(),
        "x-amz-signature": signature,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_signs_in_by_the_strongest_offered() {
        let offered = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            Mechanism::best(&offered(&["PLAIN", "SCRAM-SHA-256"])),
            Some(Mechanism::Scram(Hash::Sha256))
        );
        assert_eq!(
            Mechanism::best(&offered(&["PLAIN", "OAUTHBEARER"])),
            Some(Mechanism::Plain)
        );
        assert_eq!(Mechanism::best(&offered(&["GSSAPI"])), None);
        let all = offered(&["SCRAM-SHA-512", "SCRAM-SHA-256", "PLAIN"]);
        let sha512 = Mechanism::Scram(Hash::Sha512);
        assert_eq!(sha512.weaker(&all), Some(Mechanism::Scram(Hash::Sha256)));
        assert_eq!(
            sha512.weaker(&offered(&["SCRAM-SHA-512", "PLAIN"])),
            Some(Mechanism::Plain)
        );
        assert_eq!(Mechanism::Plain.weaker(&all), None);
    }

    #[test]
    fn an_iam_payload_is_a_presigned_connect() {
        let payload = iam_payload(
            "b-1.msk.example:9098",
            "AKIDEXAMPLE",
            "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            "20240115T120000Z",
        );
        let json: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(json["action"], "kafka-cluster:Connect");
        assert_eq!(
            json["x-amz-credential"],
            "AKIDEXAMPLE/20240115/us-east-1/kafka-cluster/aws4_request"
        );
        assert_eq!(json["x-amz-signature"].as_str().unwrap().len(), 64);
        let again = iam_payload(
            "b-1.msk.example:9098",
            "AKIDEXAMPLE",
            "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            "20240115T120001Z",
        );
        assert_ne!(
            json["x-amz-signature"],
            serde_json::from_str::<serde_json::Value>(&again).unwrap()["x-amz-signature"]
        );
    }
}
