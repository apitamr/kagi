/*!
 * Signing in with an `NKey`: a user's Ed25519 seed (`SU…`, base32 of its
 * prefix, the 32 seed bytes and a CRC-16); `CONNECT` signs the server's nonce.
 */

use base64::Engine as _;
use data_encoding::BASE32_NOPAD;
use kagi_core::{Error, Result};
use ring::signature::{Ed25519KeyPair, KeyPair as _};

/// The first five bits of a seed's first byte.
const SEED: u8 = 18 << 3;
/// A user key's type byte.
const USER: u8 = 20 << 3;

/// A user's key, with its JWT where a credentials file gave one.
pub(super) struct Signer {
    pair: Ed25519KeyPair,
    pub(super) jwt: Option<String>,
}

impl Signer {
    /**
     * The key a user seed (`SU…`) makes.
     *
     * # Errors
     * [`Error::Connection`] when it isn't one.
     */
    pub(super) fn from_seed(seed: &str) -> Result<Self> {
        let bad = || Error::Connection("That isn't a NATS user's NKey seed (SU…)".into());
        let bytes = BASE32_NOPAD
            .decode(seed.trim().as_bytes())
            .map_err(|_| bad())?;
        let (body, sum) = bytes.split_at_checked(34).ok_or_else(bad)?;
        if sum.len() != 2 || crc16(body).to_le_bytes() != sum {
            return Err(bad());
        }
        let kind = ((body[0] & 7) << 5) | ((body[1] & 0b1111_1000) >> 3);
        if body[0] & 0b1111_1000 != SEED || kind != USER {
            return Err(bad());
        }
        let pair = Ed25519KeyPair::from_seed_unchecked(&body[2..34]).map_err(|_| bad())?;
        Ok(Self { pair, jwt: None })
    }

    /**
     * The JWT and key a credentials file's text holds.
     *
     * # Errors
     * [`Error::Connection`] when it lacks either.
     */
    pub(super) fn from_creds(text: &str) -> Result<Self> {
        let jwt = framed(text, "NATS USER JWT")
            .ok_or_else(|| Error::Connection("The credentials file holds no user JWT".into()))?;
        let seed = framed(text, "USER NKEY SEED")
            .ok_or_else(|| Error::Connection("The credentials file holds no NKey seed".into()))?;
        Ok(Self {
            jwt: Some(jwt.to_owned()),
            ..Self::from_seed(seed)?
        })
    }

    /// The public key, `U…`.
    pub(super) fn public_key(&self) -> String {
        let mut bytes = vec![USER];
        bytes.extend_from_slice(self.pair.public_key().as_ref());
        let sum = crc16(&bytes);
        bytes.extend_from_slice(&sum.to_le_bytes());
        BASE32_NOPAD.encode(&bytes)
    }

    /// `nonce` signed, as `CONNECT`'s `sig` carries it.
    pub(super) fn sign(&self, nonce: &str) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(self.pair.sign(nonce.as_bytes()).as_ref())
    }
}

/// Whether the password field holds a user seed rather than a token.
pub(super) fn is_seed(text: &str) -> bool {
    text.trim().starts_with("SU") && Signer::from_seed(text).is_ok()
}

/// The first line inside the `-----BEGIN <what>-----` block of `text`.
fn framed<'a>(text: &'a str, what: &str) -> Option<&'a str> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|line| line.starts_with("-----BEGIN") && line.contains(what))?;
    lines
        .find(|line| !line.is_empty())
        .filter(|line| !line.starts_with("--"))
}

/// CRC-16/XMODEM, as `NKeys` check themselves with.
fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0_u16, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) << 8), |crc, _| {
            if crc & 0x8000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x1021
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pair `nsc generate nkey --user` made.
    const SEED_TEXT: &str = "SUAHRHW4IF4PWBYWYSADSBWRABY6PEAGCMY5RZBPFKHXKJFQILJMUT4JUU";
    const PUBLIC: &str = "UATCIGJEP6M5CRS3D45JCV2QYKDGAU7HVSL4TFBJ6GCR26BOKEKUXECF";

    #[test]
    fn a_seed_makes_its_public_key_and_signs() {
        let signer = Signer::from_seed(SEED_TEXT).unwrap();
        assert_eq!(signer.public_key(), PUBLIC);
        let sig = signer.sign("nonce");
        assert_eq!(sig.len(), 86, "64 bytes, URL-safe, unpadded");
        assert!(is_seed(SEED_TEXT));
        assert!(!is_seed("s3cret-token"));
        let mut broken = SEED_TEXT.to_owned();
        broken.replace_range(10..11, "Z");
        assert!(Signer::from_seed(&broken).is_err(), "its checksum fails");
        assert!(
            Signer::from_seed(PUBLIC).is_err(),
            "a public key isn't a seed"
        );
    }

    #[test]
    fn a_credentials_file_gives_its_jwt_and_seed() {
        let creds = format!(
            "-----BEGIN NATS USER JWT-----\neyJ0.abc.def\n------END NATS USER JWT------\n\n\
             ************************* IMPORTANT *************************\n\n\
             -----BEGIN USER NKEY SEED-----\n{SEED_TEXT}\n------END USER NKEY SEED------\n"
        );
        let signer = Signer::from_creds(&creds).unwrap();
        assert_eq!(signer.jwt.as_deref(), Some("eyJ0.abc.def"));
        assert_eq!(signer.public_key(), PUBLIC);
        assert!(Signer::from_creds("nothing here").is_err());
    }

    #[test]
    fn the_checksum_is_xmodem_s() {
        assert_eq!(crc16(b"123456789"), 0x31C3, "XMODEM's check value");
    }
}
