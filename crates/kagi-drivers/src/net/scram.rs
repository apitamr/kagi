/*!
 * SCRAM (RFC 5802, SHA-256 and SHA-512 as RFC 7677 has them), the client's
 * side, for MQTT 5.0's enhanced authentication and Kafka's SASL. User names
 * are escaped as SCRAM says; passwords go through `SASLprep` (RFC 4013), as
 * servers store them.
 */

use base64::{Engine as _, engine::general_purpose::STANDARD};
use kagi_core::{Error, Result};
use ring::{digest, hmac, pbkdf2, rand::SecureRandom as _};

/// A SCRAM hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hash {
    Sha256,
    Sha512,
}

impl Hash {
    /// Its name as MQTT's authentication method and Kafka's SASL mechanism.
    pub(crate) const fn method(self) -> &'static str {
        match self {
            Self::Sha256 => "SCRAM-SHA-256",
            Self::Sha512 => "SCRAM-SHA-512",
        }
    }

    const fn hmac(self) -> hmac::Algorithm {
        match self {
            Self::Sha256 => hmac::HMAC_SHA256,
            Self::Sha512 => hmac::HMAC_SHA512,
        }
    }

    const fn pbkdf2(self) -> pbkdf2::Algorithm {
        match self {
            Self::Sha256 => pbkdf2::PBKDF2_HMAC_SHA256,
            Self::Sha512 => pbkdf2::PBKDF2_HMAC_SHA512,
        }
    }

    const fn digest(self) -> &'static digest::Algorithm {
        match self {
            Self::Sha256 => &digest::SHA256,
            Self::Sha512 => &digest::SHA512,
        }
    }

    const fn len(self) -> usize {
        match self {
            Self::Sha256 => 32,
            Self::Sha512 => 64,
        }
    }
}

/// One sign-in's state.
pub(crate) struct Scram {
    hash: Hash,
    password: String,
    nonce: String,
    /// The first message without its GS2 header (`n=user,r=nonce`).
    first_bare: String,
    /// The signature the broker must answer with, once the proof is made.
    server_signature: Option<Vec<u8>>,
}

impl Scram {
    /**
     * A sign-in of `user` with `password`, under a fresh random nonce.
     *
     * # Errors
     * [`Error::Connection`] when the system gives no randomness, or for a
     * password `SASLprep` refuses.
     */
    pub(crate) fn new(hash: Hash, user: &str, password: &str) -> Result<Self> {
        let password = stringprep::saslprep(password).map_err(|_| {
            Error::Connection(
                "The password has characters SCRAM can't take (control or private-use ones)".into(),
            )
        })?;
        let mut bytes = [0u8; 18];
        ring::rand::SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| Error::Connection("No randomness for SCRAM's nonce".into()))?;
        Ok(Self::with_nonce(
            hash,
            user,
            &password,
            STANDARD.encode(bytes),
        ))
    }

    fn with_nonce(hash: Hash, user: &str, password: &str, nonce: String) -> Self {
        let user = user.replace('=', "=3D").replace(',', "=2C");
        Self {
            hash,
            password: password.to_owned(),
            first_bare: format!("n={user},r={nonce}"),
            nonce,
            server_signature: None,
        }
    }

    /// Its method's name, as AUTH packets carry it.
    #[cfg(feature = "mqtt")]
    pub(crate) const fn method(&self) -> &'static str {
        self.hash.method()
    }

    /// The first message, for CONNECT's authentication data.
    pub(crate) fn first(&self) -> Vec<u8> {
        format!("n,,{}", self.first_bare).into_bytes()
    }

    /**
     * The proof answering the broker's challenge `server_first`.
     *
     * # Errors
     * [`Error::Connection`] for a challenge that isn't SCRAM's, or whose nonce
     * doesn't start with ours.
     */
    pub(crate) fn answer(&mut self, server_first: &[u8]) -> Result<Vec<u8>> {
        let bad = |why: &str| Error::Connection(format!("The broker's SCRAM challenge {why}"));
        let server_first = std::str::from_utf8(server_first).map_err(|_| bad("isn't text"))?;
        let field = |name: &str| {
            server_first
                .split(',')
                .find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
        };
        let nonce = field("r").ok_or_else(|| bad("has no nonce"))?;
        if !nonce.starts_with(&self.nonce) || nonce.len() == self.nonce.len() {
            return Err(bad("answers another nonce"));
        }
        let salt = field("s")
            .and_then(|salt| STANDARD.decode(salt).ok())
            .ok_or_else(|| bad("has no salt"))?;
        let iterations = field("i")
            .and_then(|i| i.parse::<u32>().ok())
            .and_then(std::num::NonZeroU32::new)
            .ok_or_else(|| bad("has no iteration count"))?;
        let mut salted = vec![0; self.hash.len()];
        pbkdf2::derive(
            self.hash.pbkdf2(),
            iterations,
            &salt,
            self.password.as_bytes(),
            &mut salted,
        );
        let sign = |key: &[u8], text: &[u8]| {
            hmac::sign(&hmac::Key::new(self.hash.hmac(), key), text)
                .as_ref()
                .to_vec()
        };
        let client_key = sign(&salted, b"Client Key");
        let stored_key = digest::digest(self.hash.digest(), &client_key);
        // `biws`: the GS2 header `n,,` in base64, no channel binding.
        let without_proof = format!("c=biws,r={nonce}");
        let auth_message = format!("{},{server_first},{without_proof}", self.first_bare);
        let signature = sign(stored_key.as_ref(), auth_message.as_bytes());
        let proof: Vec<u8> = client_key
            .iter()
            .zip(&signature)
            .map(|(key, sign)| key ^ sign)
            .collect();
        let server_key = sign(&salted, b"Server Key");
        self.server_signature = Some(sign(&server_key, auth_message.as_bytes()));
        Ok(format!("{without_proof},p={}", STANDARD.encode(proof)).into_bytes())
    }

    /**
     * Checks the broker's last message proves it knows the password.
     *
     * # Errors
     * [`Error::Connection`] when it says otherwise, or isn't the signature
     * expected.
     */
    pub(crate) fn verify(&self, server_final: &[u8]) -> Result<()> {
        let text = String::from_utf8_lossy(server_final);
        if let Some(why) = text.strip_prefix("e=") {
            return Err(Error::Connection(format!(
                "The broker refused the sign-in: {why}"
            )));
        }
        let signature = text
            .strip_prefix("v=")
            .and_then(|v| STANDARD.decode(v).ok());
        match (&self.server_signature, signature) {
            (Some(expected), Some(got)) if *expected == got => Ok(()),
            _ => Err(Error::Connection(
                "The broker couldn't prove it knows the password: not signed in".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 7677's example exchange.
    #[test]
    fn sha256_proves_as_rfc_7677_shows() {
        let mut scram = Scram::with_nonce(
            Hash::Sha256,
            "user",
            "pencil",
            "rOprNGfwEbeRWgbNEkqO".into(),
        );
        assert_eq!(scram.first(), b"n,,n=user,r=rOprNGfwEbeRWgbNEkqO");
        let server_first = b"r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,\
            s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096";
        let answer = scram.answer(server_first).unwrap();
        assert_eq!(
            String::from_utf8(answer).unwrap(),
            "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,\
             p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ="
        );
        assert!(
            scram
                .verify(b"v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")
                .is_ok()
        );
        assert!(scram.verify(b"v=AAAA").is_err());
        assert!(scram.verify(b"e=invalid-proof").is_err());
    }

    #[test]
    fn a_challenge_for_another_nonce_or_without_parts_is_refused() {
        let mut scram = Scram::with_nonce(Hash::Sha512, "a,b=c", "pw", "abc".into());
        assert_eq!(scram.first(), b"n,,n=a=2Cb=3Dc,r=abc");
        assert!(scram.answer(b"r=xyz123,s=c2FsdA==,i=10").is_err());
        assert!(
            scram.answer(b"r=abc,s=c2FsdA==,i=10").is_err(),
            "no server nonce"
        );
        assert!(scram.answer(b"r=abcdef,i=10").is_err());
        assert!(scram.answer(b"r=abcdef,s=c2FsdA==,i=0").is_err());
        let answer = scram.answer(b"r=abcdef,s=c2FsdA==,i=10").unwrap();
        let proof = String::from_utf8(answer).unwrap();
        assert_eq!(proof.split(",p=").nth(1).map(str::len), Some(88));
        assert!(Scram::new(Hash::Sha256, "u", "p").is_ok());
    }

    #[test]
    fn passwords_go_through_saslprep() {
        /*
         * A no-break space is a space; a soft hyphen maps to nothing; the
         * ligature ﬁ is f and i; a control character is refused.
         */
        let prepared = |password: &str| Scram::new(Hash::Sha256, "u", password).map(|s| s.password);
        assert_eq!(prepared("a\u{a0}b").unwrap(), "a b");
        assert_eq!(prepared("pa\u{ad}ss").unwrap(), "pass");
        assert_eq!(prepared("\u{fb01}x").unwrap(), "fix");
        assert_eq!(prepared("café").unwrap(), "café");
        assert!(prepared("a\u{7}b").is_err());
    }
}
