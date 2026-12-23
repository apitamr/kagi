/*!
 * SSH tunnels through the system's `ssh`, which brings `~/.ssh/config`, the agent, keys and `known_hosts`.
 *
 * Key or agent only (`BatchMode`): no password prompt. A server's key is accepted once, then checked.
 */

use std::{
    io::Read as _,
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Child, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use kagi_core::{
    Activity, BrowseRequest, Canceller, Catalog, Databases, DbObject, DocumentChange, EditTarget,
    Error, Kill, QueryRequest, Result, ResultSet, RowChange, SchemaKey, Session, SshTunnel,
    TableStructure,
};

/// The program run for a tunnel.
pub(crate) const SSH: &str = "ssh";
/// How long a tunnel may take to start forwarding.
pub(crate) const READY_WITHIN: Duration = Duration::from_secs(20);
const POLL_EVERY: Duration = Duration::from_millis(100);

/// Where a tunnel's far end is, as the SSH server sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A host and port.
    Tcp(String, u16),
    /// A Unix socket file.
    Socket(String),
    /// `ssh -D`: a SOCKS5 proxy the driver names each address to (a Kafka cluster's brokers).
    Socks,
}

/// A running `ssh -L` (or `-D`): forwards `127.0.0.1:local_port` and stops ssh when dropped.
pub struct Tunnel {
    child: Child,
    local_port: u16,
}

impl Tunnel {
    /**
     * Opens a tunnel through `ssh` to `target` and waits until it forwards.
     *
     * # Errors
     * [`Error::Connection`] with ssh's own message when it can't log in or forward in time.
     */
    pub fn open(ssh: &SshTunnel, target: &Target) -> Result<Self> {
        Self::open_with(SSH, ssh, target, READY_WITHIN)
    }

    /// [`Self::open`] running `program` instead of `ssh`, waiting up to `within`.
    pub(crate) fn open_with(
        program: &str,
        ssh: &SshTunnel,
        target: &Target,
        within: Duration,
    ) -> Result<Self> {
        let local_port = free_port()?;
        let mut child = crate::background_command(program)
            .args(arguments(ssh, local_port, target))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                Error::Connection(format!(
                    "Could not start {program} for the SSH tunnel: {error}"
                ))
            })?;
        let local = SocketAddr::from(([127, 0, 0, 1], local_port));
        let deadline = Instant::now() + within;
        loop {
            if let Ok(Some(_)) = child.try_wait() {
                return Err(failed(&ssh.host, &mut child));
            }
            if TcpStream::connect_timeout(&local, POLL_EVERY).is_ok() {
                break;
            }
            if Instant::now() >= deadline {
                child.kill().ok();
                child.wait().ok();
                return Err(Error::Connection(format!(
                    "The SSH tunnel through {} did not start within {} seconds",
                    ssh.host,
                    within.as_secs()
                )));
            }
            thread::sleep(POLL_EVERY);
        }
        // Drain ssh's warnings so a full pipe can never stall it.
        if let Some(mut stderr) = child.stderr.take() {
            thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::sink()));
        }
        Ok(Self { child, local_port })
    }

    /// The local port the database is reached on.
    #[must_use]
    pub fn local_port(&self) -> u16 {
        self.local_port
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

fn arguments(tunnel: &SshTunnel, local_port: u16, target: &Target) -> Vec<String> {
    let forward = match target {
        // An IPv6 address needs brackets in a forward.
        Target::Tcp(host, port) if host.contains(':') => [
            "-L".into(),
            format!("127.0.0.1:{local_port}:[{host}]:{port}"),
        ],
        Target::Tcp(host, port) => ["-L".into(), format!("127.0.0.1:{local_port}:{host}:{port}")],
        Target::Socket(path) => ["-L".into(), format!("127.0.0.1:{local_port}:{path}")],
        Target::Socks => ["-D".into(), format!("127.0.0.1:{local_port}")],
    };
    let mut args: Vec<String> = ["-N", "-o", "ExitOnForwardFailure=yes"]
        .map(String::from)
        .into();
    args.extend(forward);
    args.extend(login(tunnel));
    args
}

/// Runs `command` on the server in place of a tunnel: no terminal, none of the config's forwards or commands.
#[cfg(feature = "sqlite")]
pub(crate) fn command_arguments(server: &SshTunnel, command: String) -> Vec<String> {
    let mut args: Vec<String> = [
        "-T",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "RemoteCommand=none",
    ]
    .map(String::from)
    .into();
    args.extend(login(server));
    args.push(command);
    args
}

/// How to sign in, ending with the server's name.
fn login(tunnel: &SshTunnel) -> Vec<String> {
    let mut args: Vec<String> = [
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=accept-new",
        "-o",
        "ConnectTimeout=15",
        "-o",
        "ServerAliveInterval=30",
    ]
    .map(String::from)
    .into();
    if let Some(jump) = &tunnel.jump {
        args.extend(["-J".into(), jump.clone()]);
    }
    if let Some(port) = tunnel.port {
        args.extend(["-p".into(), port.to_string()]);
    }
    if let Some(user) = &tunnel.user {
        args.extend(["-l".into(), user.clone()]);
    }
    if let Some(key) = &tunnel.key_file {
        let key = crate::home_path(key);
        args.extend([
            "-i".into(),
            key.to_string_lossy().into_owned(),
            // Only that key, not every one the agent holds.
            "-o".into(),
            "IdentitiesOnly=yes".into(),
        ]);
    }
    args.extend(["--".into(), tunnel.host.clone()]);
    args
}

/// Another program could take the port before ssh does; ssh then fails to forward and says so.
fn free_port() -> Result<u16> {
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .map(|addr| addr.port())
        .map_err(|error| Error::Connection(format!("No local port for the SSH tunnel: {error}")))
}

fn failed(server: &str, child: &mut Child) -> Error {
    let mut said = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        stderr.read_to_string(&mut said).ok();
    }
    refused(server, &said)
}

/// Why ssh gave up on `server`, from what it `said`.
pub(crate) fn refused(server: &str, said: &str) -> Error {
    let reason = said
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty() && !line.starts_with("Warning: Permanently added"))
        .unwrap_or("ssh exited");
    let hint = crate::programs::snap::missing_plug_hint(crate::programs::snap::SSH_KEYS)
        .map_or_default(|hint| format!(" {hint}"));
    Error::Connection(format!("SSH to {server} failed: {reason}{hint}"))
}

/// A session reached through a tunnel; dropping closes the connection, then stops ssh.
pub struct TunneledSession {
    // Field order is drop order: the connection goes before its tunnel.
    inner: Box<dyn Session>,
    _tunnel: Tunnel,
}

impl TunneledSession {
    /// `inner`, connected through `tunnel`.
    #[must_use]
    pub fn new(inner: Box<dyn Session>, tunnel: Tunnel) -> Self {
        Self {
            inner,
            _tunnel: tunnel,
        }
    }
}

impl Session for TunneledSession {
    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        self.inner.set_read_only(read_only)
    }

    fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
        self.inner.activity()
    }

    fn kill(&mut self, id: &str, kill: Kill) -> Result<()> {
        self.inner.kill(id, kill)
    }

    fn canceller(&self) -> Arc<dyn Canceller> {
        self.inner.canceller()
    }

    fn files(&self) -> Option<Arc<dyn kagi_core::Files>> {
        self.inner.files()
    }

    fn arrivals(&self) -> Option<Arc<dyn kagi_core::Arrivals>> {
        self.inner.arrivals()
    }

    fn catalog(&mut self) -> Result<Catalog> {
        self.inner.catalog()
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        self.inner.structure(namespace, table)
    }

    fn foreign_keys(&mut self, namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        self.inner.foreign_keys(namespace)
    }

    fn server_version(&mut self) -> Option<String> {
        self.inner.server_version()
    }

    fn database_type(&self) -> Option<&'static str> {
        self.inner.database_type()
    }

    fn databases(&mut self) -> Result<Option<Databases>> {
        self.inner.databases()
    }

    fn definition(&mut self, object: &DbObject) -> Result<String> {
        self.inner.definition(object)
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        self.inner.execute(request)
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        self.inner.browse(request)
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        self.inner.count(request)
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        self.inner.apply(target, changes)
    }

    fn apply_documents(&mut self, target: &EditTarget, changes: &[DocumentChange]) -> Result<u64> {
        self.inner.apply_documents(target, changes)
    }

    fn apply_in_transaction(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        self.inner.apply_in_transaction(target, changes)
    }

    fn in_transaction(&self) -> Option<bool> {
        self.inner.in_transaction()
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::path::Path;

    use super::*;

    /// Held by tests that open a tunnel or listen: one could be handed a tunnel's free port and answer.
    #[cfg(unix)]
    static PORTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(unix)]
    fn ports() -> std::sync::MutexGuard<'static, ()> {
        PORTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn tunnel(port: Option<u16>, user: Option<&str>, key: Option<&str>) -> SshTunnel {
        SshTunnel {
            host: "bastion".into(),
            port,
            user: user.map(Into::into),
            key_file: key.map(Into::into),
            jump: None,
        }
    }

    fn tcp(host: &str, port: u16) -> Target {
        Target::Tcp(host.into(), port)
    }

    #[test]
    fn arguments_forward_the_local_port_and_pass_only_what_was_given() {
        let plain = arguments(&tunnel(None, None, None), 40000, &tcp("db.internal", 5432));
        assert!(plain.contains(&"127.0.0.1:40000:db.internal:5432".to_owned()));
        assert!(plain.contains(&"BatchMode=yes".to_owned()));
        assert_eq!(plain[plain.len() - 2..], ["--", "bastion"]);
        assert!(!plain.contains(&"-p".to_owned()));
        assert!(!plain.contains(&"-i".to_owned()));
        assert!(!plain.contains(&"-J".to_owned()));

        let full = arguments(
            &tunnel(Some(2222), Some("ops"), Some("/k/id")),
            1,
            &tcp("::1", 5432),
        );
        assert!(
            full.contains(&"127.0.0.1:1:[::1]:5432".to_owned()),
            "{full:?}"
        );
        let after = |flag: &str| {
            let at = full.iter().position(|a| a == flag).expect(flag);
            full[at + 1].clone()
        };
        assert_eq!(after("-p"), "2222");
        assert_eq!(after("-l"), "ops");
        assert_eq!(after("-i"), "/k/id");
    }

    #[test]
    fn a_socks_tunnel_forwards_anywhere() {
        let args = arguments(&tunnel(None, None, None), 40001, &Target::Socks);
        let at = args.iter().position(|a| a == "-D").expect("-D");
        assert_eq!(args[at + 1], "127.0.0.1:40001");
        assert!(!args.contains(&"-L".to_owned()));
    }

    #[test]
    fn a_socket_is_forwarded_and_jump_hosts_go_first() {
        let tunnel = SshTunnel {
            jump: Some("edge,ops@inner:2222".into()),
            ..tunnel(None, None, None)
        };
        let args = arguments(&tunnel, 40000, &Target::Socket("/tmp/.s.PGSQL.5432".into()));
        assert!(args.contains(&"127.0.0.1:40000:/tmp/.s.PGSQL.5432".to_owned()));
        let jump = args.iter().position(|a| a == "-J").expect("-J");
        assert_eq!(args[jump + 1], "edge,ops@inner:2222");
        assert_eq!(args[args.len() - 2..], ["--", "bastion"]);
    }

    #[cfg(unix)]
    fn fake_ssh(dir: &Path, script: &str) -> String {
        use std::os::unix::fs::PermissionsExt as _;

        let path = dir.join("ssh");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_ssh_says_why() {
        let _ports = ports();
        let dir = tempfile::tempdir().unwrap();
        let ssh = fake_ssh(
            dir.path(),
            "echo \"Warning: Permanently added 'bastion' to the list of known hosts.\" >&2\n\
             echo 'ops@bastion: Permission denied (publickey).' >&2\nexit 255",
        );
        let error = Tunnel::open_with(
            &ssh,
            &tunnel(None, None, None),
            &tcp("db", 5432),
            READY_WITHIN,
        )
        .err()
        .expect("it fails");
        assert_eq!(
            error,
            Error::Connection(
                "SSH to bastion failed: ops@bastion: Permission denied (publickey).".into()
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_tunnel_that_never_forwards_gives_up_in_time() {
        let _ports = ports();
        let dir = tempfile::tempdir().unwrap();
        let ssh = fake_ssh(dir.path(), "sleep 30");
        let started = Instant::now();
        let error = Tunnel::open_with(
            &ssh,
            &tunnel(None, None, None),
            &tcp("db", 5432),
            Duration::from_millis(300),
        )
        .err()
        .expect("it gives up");
        assert!(matches!(error, Error::Connection(m) if m.contains("did not start")));
        assert!(started.elapsed() < Duration::from_secs(5), "and stops ssh");
    }

    #[cfg(unix)]
    #[test]
    fn a_tunnel_forwards_until_dropped() {
        use std::io::{Read as _, Write as _};

        let _ports = ports();
        let target = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let target_port = target.local_addr().unwrap().port();
        thread::spawn(move || {
            for stream in target.incoming().flatten() {
                let mut stream = stream;
                stream.write_all(b"pong").ok();
            }
        });
        // ssh, played by Python: forwards the `-L` it is given, as ssh does.
        let dir = tempfile::tempdir().unwrap();
        let forwarder = dir.path().join("forward.py");
        std::fs::write(
            &forwarder,
            r#"import socket, sys, threading
spec = sys.argv[sys.argv.index("-L") + 1]
bind, port, host, to = spec.rsplit(":", 3)
server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind((bind, int(port)))
server.listen()
def pipe(a, b):
    while data := a.recv(4096):
        b.sendall(data)
    b.shutdown(socket.SHUT_WR)
while True:
    client, _ = server.accept()
    upstream = socket.create_connection((host, int(to)))
    threading.Thread(target=pipe, args=(client, upstream)).start()
    threading.Thread(target=pipe, args=(upstream, client)).start()
"#,
        )
        .unwrap();
        let ssh = fake_ssh(
            dir.path(),
            &format!("exec python3 {} \"$@\"", forwarder.display()),
        );

        let tunnel = Tunnel::open_with(
            &ssh,
            &tunnel(None, None, None),
            &tcp("127.0.0.1", target_port),
            READY_WITHIN,
        )
        .unwrap();
        let local = SocketAddr::from(([127, 0, 0, 1], tunnel.local_port()));
        let mut answer = String::new();
        TcpStream::connect(local)
            .unwrap()
            .read_to_string(&mut answer)
            .unwrap();
        assert_eq!(answer, "pong");

        drop(tunnel);
        assert!(
            TcpStream::connect(local).is_err(),
            "ssh stopped with the tunnel"
        );
    }
}
