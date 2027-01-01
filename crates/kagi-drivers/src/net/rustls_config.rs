/*!
 * TLS through rustls on ring for what needs more than `ureq` offers; the mode
 * says how much is checked (require nothing, verify-ca the chain, verify-full
 * the chain and the host name).
 */

use std::sync::Arc;

use kagi_core::{Error, Result, TlsMode, TlsOptions};
use rustls::{
    ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject as _},
};

/// The client configuration for `options`; `None` when it says no TLS.
pub(crate) fn config(options: &TlsOptions) -> Result<Option<Arc<ClientConfig>>> {
    if matches!(options.mode, TlsMode::Disable | TlsMode::Prefer) {
        return Ok(None);
    }
    crate::rustls_ready();
    #[expect(
        deprecated,
        reason = "ring has no post-quantum key exchange; every client here is on it"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = RootCertStore::empty();
    match &options.ca_file {
        Some(ca) => {
            for cert in certificates(ca)? {
                roots
                    .add(cert)
                    .map_err(|error| Error::Connection(format!("{ca}: {error}")))?;
            }
        }
        None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
    }
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(tls_error)?;
    let builder = if options.mode == TlsMode::VerifyFull {
        builder.with_root_certificates(roots)
    } else {
        let checked = (options.mode == TlsMode::VerifyCa)
            .then(|| WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone()))
            .map(|builder| {
                builder
                    .build()
                    .map_err(|error| Error::Connection(format!("TLS: {error}")))
            })
            .transpose()?;
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Lenient { checked, provider }))
    };
    let config = match (&options.client_cert, &options.client_key) {
        (Some(cert), Some(key)) => builder
            .with_client_auth_cert(certificates(cert)?, private_key(key)?)
            .map_err(tls_error)?,
        (None, None) => builder.with_no_client_auth(),
        _ => {
            return Err(Error::Connection(
                "A client certificate needs its key, and a key its certificate".into(),
            ));
        }
    };
    Ok(Some(Arc::new(config)))
}

/// The server name TLS checks: `host` as a DNS name or an IP address.
pub(crate) fn server_name(host: &str) -> Result<ServerName<'static>> {
    ServerName::try_from(host.to_owned())
        .map_err(|_| Error::Connection(format!("{host} isn't a host name TLS can check")))
}

/**
 * Checks the chain without the name (verify-ca) or nothing (require).
 * Signatures are still checked, so the handshake proves the key.
 */
#[derive(Debug)]
struct Lenient {
    checked: Option<Arc<WebPkiServerVerifier>>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for Lenient {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let Some(checked) = &self.checked else {
            return Ok(ServerCertVerified::assertion());
        };
        match checked.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
        {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::NotValidForName
                | rustls::CertificateError::NotValidForNameContext { .. },
            )) => Ok(ServerCertVerified::assertion()),
            other => other,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn certificates(path: &str) -> Result<Vec<CertificateDer<'static>>> {
    let bytes = read(path)?;
    let certs = CertificateDer::pem_slice_iter(&bytes)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| Error::Connection(format!("{path} isn't PEM: {error}")))?;
    if certs.is_empty() {
        return Err(Error::Connection(format!("{path} holds no certificate")));
    }
    Ok(certs)
}

fn private_key(path: &str) -> Result<PrivateKeyDer<'static>> {
    PrivateKeyDer::from_pem_slice(&read(path)?)
        .map_err(|_| Error::Connection(format!("{path} holds no private key")))
}

fn read(path: &str) -> Result<Vec<u8>> {
    let file = crate::home_path(path);
    std::fs::read(&file)
        .map_err(|error| Error::Connection(format!("Could not read {}: {error}", file.display())))
}

fn tls_error(error: rustls::Error) -> Error {
    Error::Connection(format!("TLS: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_without_tls_build_nothing_and_the_others_build() {
        let mut options = TlsOptions::default();
        for mode in [TlsMode::Disable, TlsMode::Prefer] {
            options.mode = mode;
            assert!(config(&options).unwrap().is_none(), "{mode:?}");
        }
        for mode in [TlsMode::Require, TlsMode::VerifyCa, TlsMode::VerifyFull] {
            options.mode = mode;
            assert!(config(&options).unwrap().is_some(), "{mode:?}");
        }
    }

    #[test]
    fn missing_files_and_half_a_client_certificate_are_refused() {
        let options = TlsOptions {
            mode: TlsMode::VerifyFull,
            ca_file: Some("/nowhere/ca.pem".into()),
            ..TlsOptions::default()
        };
        assert!(matches!(config(&options), Err(Error::Connection(m)) if m.contains("/nowhere")));
        let options = TlsOptions {
            mode: TlsMode::Require,
            client_cert: Some("/nowhere/c.pem".into()),
            ..TlsOptions::default()
        };
        assert!(matches!(config(&options), Err(Error::Connection(m)) if m.contains("its key")));
        assert!(server_name("broker.local").is_ok());
        assert!(server_name("10.0.0.2").is_ok());
        assert!(server_name("bad host").is_err());
    }
}
