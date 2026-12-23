/*!
 * What the drivers that speak HTTP through ureq share: client settings and TLS from a connection's PEM files.
 * Whether a mode checks certificates stays each driver's to say: a cluster's own is often self-signed.
 */

use std::time::Duration;

use kagi_core::{Error, Result, TlsOptions};
use ureq::{
    Agent,
    config::ConfigBuilder,
    tls::{Certificate, ClientCert, PemItem, RootCerts, TlsConfig, parse_pem},
    typestate::AgentScope,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// A client's settings: a refusal is an answer to read, and it names Kagi.
pub(crate) fn client_config(tls: TlsConfig) -> ConfigBuilder<AgentScope> {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .user_agent(kagi_core::USER_AGENT)
        .tls_config(tls)
}

/// TLS for `options`: its CA alone when given, else Mozilla's roots; no checks unless `verify`.
pub(crate) fn tls_config(options: &TlsOptions, verify: bool) -> Result<TlsConfig> {
    let mut config = TlsConfig::builder().disable_verification(!verify);
    if let Some(ca) = &options.ca_file {
        config = config.root_certs(RootCerts::new_with_certs(&certificates(ca)?));
    }
    if options.client_cert.is_some() != options.client_key.is_some() {
        return Err(Error::Connection(
            "A client certificate needs its key, and a key its certificate".into(),
        ));
    }
    if let (Some(cert), Some(key)) = (&options.client_cert, &options.client_key) {
        let chain = certificates(cert)?;
        let key = pem_items(key)?
            .into_iter()
            .find_map(|item| match item {
                PemItem::PrivateKey(key) => Some(key),
                _ => None,
            })
            .ok_or_else(|| Error::Connection(format!("{key} holds no private key")))?;
        config = config.client_cert(Some(ClientCert::new_with_certs(&chain, key)));
    }
    Ok(config.build())
}

fn certificates(path: &str) -> Result<Vec<Certificate<'static>>> {
    Ok(pem_items(path)?
        .into_iter()
        .filter_map(|item| match item {
            PemItem::Certificate(cert) => Some(cert),
            _ => None,
        })
        .collect())
}

/// The certificates and keys in the PEM file at `path` (`~/` allowed).
fn pem_items(path: &str) -> Result<Vec<PemItem<'static>>> {
    let file = crate::home_path(path);
    let bytes = std::fs::read(&file).map_err(|error| {
        Error::Connection(format!("Could not read {}: {error}", file.display()))
    })?;
    parse_pem(&bytes)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| Error::Connection(format!("{} isn't PEM: {error}", file.display())))
}

/// Sends every request to an SSH tunnel's local end, whatever host its URL names, so TLS still checks that host.
#[cfg(any(
    feature = "s3",
    feature = "turso",
    feature = "rabbitmq",
    feature = "elastic"
))]
#[derive(Debug)]
pub(crate) struct Through(pub(crate) std::net::SocketAddr);

#[cfg(any(
    feature = "s3",
    feature = "turso",
    feature = "rabbitmq",
    feature = "elastic"
))]
impl ureq::unversioned::resolver::Resolver for Through {
    fn resolve(
        &self,
        _: &ureq::http::Uri,
        _: &ureq::config::Config,
        _: ureq::unversioned::transport::NextTimeout,
    ) -> std::result::Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut addresses = self.empty();
        addresses.push(self.0);
        Ok(addresses)
    }
}

/// A client that dials `via`, an SSH tunnel's local end, where there is one.
#[cfg(any(feature = "turso", feature = "rabbitmq", feature = "elastic"))]
pub(crate) fn tunnelled_agent(
    config: ureq::config::Config,
    via: Option<std::net::SocketAddr>,
) -> Agent {
    use ureq::unversioned::{resolver::DefaultResolver, transport::DefaultConnector};
    match via {
        Some(via) => Agent::with_parts(config, DefaultConnector::default(), Through(via)),
        None => Agent::with_parts(
            config,
            DefaultConnector::default(),
            DefaultResolver::default(),
        ),
    }
}

/**
 * A client of `profile`'s server: verify-ca's chain alone through a rustls of its own, the other modes through ureq's.
 *
 * # Errors
 * [`Error::Connection`] for TLS files that can't be read.
 */
#[cfg(any(feature = "elastic", feature = "rabbitmq"))]
pub(crate) fn agent_for(
    profile: &kagi_core::ConnectionProfile,
    secure: bool,
    adjust: impl FnOnce(ConfigBuilder<AgentScope>) -> ConfigBuilder<AgentScope>,
) -> Result<Agent> {
    use kagi_core::TlsMode;
    let mode = profile.tls.mode;
    let chain_only = secure && mode == TlsMode::VerifyCa;
    let tls = if secure && !chain_only {
        tls_config(&profile.tls, mode == TlsMode::VerifyFull)?
    } else {
        // The TLS files, unused here, aren't read.
        TlsConfig::default()
    };
    let config = adjust(client_config(tls)).build();
    let own = if chain_only {
        crate::net::rustls_config::config(&profile.tls)?
    } else {
        None
    };
    Ok(match own {
        Some(tls) => agent_with_rustls(config, tls, profile.via),
        None => tunnelled_agent(config, profile.via),
    })
}

/// HTTP basic authentication's header for `user` and `password`.
#[cfg(any(feature = "trino", feature = "rabbitmq", feature = "kafka"))]
pub(crate) fn basic_authorization(user: &str, password: &str) -> String {
    use base64::Engine as _;
    let pair = format!("{user}:{password}");
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(pair)
    )
}

/// `host` as a URL writes it: an IPv6 address in brackets, whether or not it came in them.
#[cfg(any(
    feature = "clickhouse",
    feature = "turso",
    feature = "trino",
    feature = "rabbitmq",
    feature = "elastic"
))]
pub(crate) fn url_host(host: &str) -> String {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.contains(':') {
        format!("[{bare}]")
    } else {
        bare.to_owned()
    }
}

/// A tag telling a session from others on the server: what a driver's Stop finds its work by.
#[cfg(any(feature = "clickhouse", feature = "trino", feature = "elastic"))]
pub(crate) fn session_tag() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SESSIONS: AtomicU64 = AtomicU64::new(0);
    format!(
        "kagi-{}-{}",
        std::process::id(),
        SESSIONS.fetch_add(1, Ordering::Relaxed)
    )
}

/// How waiting for a request on its own thread ended.
#[cfg(any(feature = "turso", feature = "elastic"))]
pub(crate) enum Waited<T> {
    Answered(T),
    /// `give_up` said to stop waiting.
    GaveUp,
    /// The thread ended without an answer.
    Lost,
}

/// Waits for `answer`, asking `give_up` every so often, so a silent server can be left.
#[cfg(any(feature = "turso", feature = "elastic"))]
pub(crate) fn wait_for<T>(
    answer: &std::sync::mpsc::Receiver<T>,
    every: Duration,
    mut give_up: impl FnMut() -> bool,
) -> Waited<T> {
    use std::sync::mpsc::RecvTimeoutError;
    loop {
        match answer.recv_timeout(every) {
            Ok(answer) => return Waited::Answered(answer),
            Err(RecvTimeoutError::Disconnected) => return Waited::Lost,
            Err(RecvTimeoutError::Timeout) if give_up() => return Waited::GaveUp,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(any(feature = "elastic", feature = "rabbitmq"))]
pub(crate) use own_rustls::agent_with_rustls;

/**
 * `ureq` checks a certificate wholly or not at all; this takes a rustls
 * configuration of our own, for verify-ca's chain without the name.
 */
#[cfg(any(feature = "elastic", feature = "rabbitmq"))]
mod own_rustls {
    use std::{
        fmt,
        io::{Read as _, Write as _},
        net::SocketAddr,
        sync::Arc,
    };

    use rustls::{ClientConfig, ClientConnection, StreamOwned};
    use ureq::{
        Agent,
        config::Config,
        unversioned::{
            resolver::DefaultResolver,
            transport::{
                Buffers, ConnectProxyConnector, ConnectionDetails, Connector, Either, LazyBuffers,
                NextTimeout, TcpConnector, Transport, TransportAdapter,
            },
        },
    };

    use super::Through;

    /// A client for `config` whose TLS is `tls`, dialling `via` where set.
    pub(crate) fn agent_with_rustls(
        config: Config,
        tls: Arc<ClientConfig>,
        via: Option<SocketAddr>,
    ) -> Agent {
        // As `ureq`'s own chain, a proxy in the environment included.
        let connector = ConnectProxyConnector::default()
            .chain(TcpConnector::default())
            .chain(OwnRustls(tls));
        match via {
            Some(via) => Agent::with_parts(config, connector, Through(via)),
            None => Agent::with_parts(config, connector, DefaultResolver::default()),
        }
    }

    #[derive(Debug)]
    struct OwnRustls(Arc<ClientConfig>);

    impl<In: Transport> Connector<In> for OwnRustls {
        type Out = Either<In, OwnTransport>;

        fn connect(
            &self,
            details: &ConnectionDetails,
            chained: Option<In>,
        ) -> Result<Option<Self::Out>, ureq::Error> {
            let Some(transport) = chained else {
                return Ok(None);
            };
            if !details.needs_tls() || transport.is_tls() {
                return Ok(Some(Either::A(transport)));
            }
            let host = details.uri.host().unwrap_or_default();
            let host = host.trim_start_matches('[').trim_end_matches(']');
            let name = crate::net::rustls_config::server_name(host)
                .map_err(|_| ureq::Error::Tls("The host isn't a name TLS can check"))?;
            let mut connection = ClientConnection::new(self.0.clone(), name)?;
            let mut socket = TransportAdapter::new(transport.boxed());
            socket.set_timeout(details.timeout);
            connection.complete_io(&mut socket)?;
            Ok(Some(Either::B(OwnTransport {
                buffers: LazyBuffers::new(
                    details.config.input_buffer_size(),
                    details.config.output_buffer_size(),
                ),
                stream: StreamOwned::new(connection, socket),
            })))
        }
    }

    struct OwnTransport {
        buffers: LazyBuffers,
        stream: StreamOwned<ClientConnection, TransportAdapter>,
    }

    impl fmt::Debug for OwnTransport {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("OwnTransport").finish_non_exhaustive()
        }
    }

    impl Transport for OwnTransport {
        fn buffers(&mut self) -> &mut dyn Buffers {
            &mut self.buffers
        }

        fn transmit_output(
            &mut self,
            amount: usize,
            timeout: NextTimeout,
        ) -> Result<(), ureq::Error> {
            self.stream.get_mut().set_timeout(timeout);
            let output = self
                .buffers
                .output()
                .get(..amount)
                .ok_or(ureq::Error::Tls("More to send than was buffered"))?;
            self.stream.write_all(output)?;
            self.stream.flush()?;
            Ok(())
        }

        fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
            self.stream.get_mut().set_timeout(timeout);
            let input = self.buffers.input_append_buf();
            let amount = self.stream.read(input)?;
            self.buffers.input_appended(amount);
            Ok(amount > 0)
        }

        fn is_open(&mut self) -> bool {
            self.stream.get_mut().get_mut().is_open()
        }

        fn is_tls(&self) -> bool {
            true
        }
    }
}
