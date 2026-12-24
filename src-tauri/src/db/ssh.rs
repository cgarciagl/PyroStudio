use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout, Instant};

use super::error::PyroError;
use super::models::{SshAuthentication, SshTunnelConfig};
use super::ssh_link;

/// Marks "this server is not in known_hosts yet" for the frontend, which then
/// shows the fingerprint and offers to trust it (`src/utils/sshHostTrust.ts`).
const UNKNOWN_HOST_CODE: &str = "[ssh-unknown-host]";
/// `ssh` prints little; the rest of a noisy server banner is dropped.
const MAX_STDERR_BYTES: u64 = 16 * 1024;

/// Key presented by an SSH server that is not in `known_hosts`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SshHostKey {
    pub host: String,
    pub key_type: String,
    /// Same format as `ssh-keygen -l`: `SHA256:…`.
    pub fingerprint: String,
}

/// How often the tunnel process is checked. A cut network takes longer to
/// notice: `ssh` itself gives up after `ServerAliveInterval` × `ServerAliveCountMax`.
const WATCH_INTERVAL: Duration = Duration::from_millis(250);
/// Waits between attempts to reopen a tunnel; the last one repeats.
const REOPEN_DELAYS_SECS: [u64; 6] = [1, 2, 4, 8, 15, 30];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelState {
    Up,
    Reconnecting,
    /// Reopening it needs the user (changed host key, rejected login).
    Failed(String),
}

type SpawnSsh = Box<dyn Fn() -> Result<Child, PyroError> + Send + Sync>;
type OnCut = Box<dyn Fn() + Send + Sync>;

/// Tunnel process and its state, shared by the session and the task watching it.
pub struct TunnelCore {
    local_port: u16,
    ssh_host: String,
    spawn: SpawnSsh,
    child: Mutex<Child>,
    state: Mutex<TunnelState>,
    /// Times the tunnel has gone down by itself.
    cuts: AtomicU64,
    closed: AtomicBool,
    /// Belongs to the session on screen, so the UI is told about its state.
    announced: AtomicBool,
    on_cut: Mutex<Vec<OnCut>>,
}

impl TunnelCore {
    fn exited(&self) -> bool {
        self.child
            .lock()
            .map(|mut child| !matches!(child.try_wait(), Ok(None)))
            .unwrap_or(true)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Current state. A process that just ended counts as reconnecting even
    /// if the watcher has not noticed yet.
    pub fn state(&self) -> TunnelState {
        let state = self
            .state
            .lock()
            .map(|state| state.clone())
            .unwrap_or(TunnelState::Reconnecting);
        if state == TunnelState::Up && self.exited() {
            return TunnelState::Reconnecting;
        }
        state
    }

    /// Identifies the present stretch of the tunnel: it changes with every cut,
    /// so connections opened in an earlier one are known to be dead.
    pub fn stretch(&self) -> u64 {
        self.cuts.load(Ordering::SeqCst)
    }

    pub fn cut_since(&self, stretch: u64) -> bool {
        !self.is_closed() && (self.stretch() != stretch || self.state() != TunnelState::Up)
    }

    fn set_state(&self, state: TunnelState) {
        if let Ok(mut current) = self.state.lock() {
            *current = state.clone();
        }
        if self.announced.load(Ordering::SeqCst) && !self.is_closed() {
            ssh_link::announce(&state);
        }
    }

    fn notify_cut(&self) {
        if let Ok(callbacks) = self.on_cut.lock() {
            callbacks.iter().for_each(|callback| callback());
        }
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.kill();
        if let Ok(mut callbacks) = self.on_cut.lock() {
            callbacks.clear();
        }
    }

    fn kill(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Waits until the forwarded port accepts connections.
    async fn wait_until_open(
        &self,
        stderr: Option<mpsc::Receiver<String>>,
    ) -> Result<(), OpenFailure> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if TcpStream::connect(("127.0.0.1", self.local_port))
                .await
                .is_ok()
            {
                return Ok(());
            }
            if self.exited() {
                let output = stderr
                    .and_then(|output| output.recv_timeout(Duration::from_secs(1)).ok())
                    .unwrap_or_default();
                return Err(OpenFailure {
                    error: exit_error(&output, &self.ssh_host),
                    needs_user: needs_user(&output),
                });
            }
            if Instant::now() >= deadline {
                return Err(PyroError::Connection(crate::tr!("db.ssh.__3").into()).into());
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    /// Starts `ssh` again on the same local port, so the connection pools
    /// recover without rebuilding the session.
    async fn reopen(&self) -> Result<(), OpenFailure> {
        // Another program may have taken the port meanwhile: the credentials
        // of the database must not be sent to it.
        drop(
            TcpListener::bind(("127.0.0.1", self.local_port)).map_err(|error| {
                PyroError::Connection(crate::tr!("db.ssh.__5", error = error).to_string())
            })?,
        );
        let mut child = (self.spawn)()?;
        let stderr = child.stderr.take().map(collect_stderr);
        {
            let mut slot = self.child.lock().map_err(|_| {
                PyroError::Connection(crate::tr!("db.ssh.statusUnavailable").into())
            })?;
            *slot = child;
        }
        // `close` may have run while the process was starting.
        if self.is_closed() {
            self.kill();
            return Ok(());
        }
        let result = self.wait_until_open(stderr).await;
        if result.is_err() {
            self.kill();
        }
        result
    }
}

struct OpenFailure {
    error: PyroError,
    needs_user: bool,
}

impl From<PyroError> for OpenFailure {
    fn from(error: PyroError) -> Self {
        Self {
            error,
            needs_user: false,
        }
    }
}

/// Trying again would not help (and repeated rejected logins can get the
/// address banned).
fn needs_user(stderr: &str) -> bool {
    [
        "Host key verification failed",
        "Permission denied",
        "Too many authentication failures",
    ]
    .iter()
    .any(|reason| stderr.contains(reason))
}

/// Reopens the tunnel every time it goes down, until it is closed.
async fn watch(core: Arc<TunnelCore>) {
    loop {
        sleep(WATCH_INTERVAL).await;
        if core.is_closed() {
            return;
        }
        if !core.exited() {
            continue;
        }
        core.cuts.fetch_add(1, Ordering::SeqCst);
        core.set_state(TunnelState::Reconnecting);
        core.notify_cut();
        tracing::warn!("SSH tunnel to {} went down; reopening it", core.ssh_host);

        let mut attempt = 0;
        loop {
            match core.reopen().await {
                Ok(()) => break,
                Err(failure) if failure.needs_user => {
                    tracing::warn!("SSH tunnel not reopened: {}", failure.error);
                    core.set_state(TunnelState::Failed(failure.error.to_string()));
                    return;
                }
                Err(failure) => tracing::warn!("SSH tunnel still down: {}", failure.error),
            }
            let delay = REOPEN_DELAYS_SECS[attempt.min(REOPEN_DELAYS_SECS.len() - 1)];
            attempt += 1;
            sleep(Duration::from_secs(delay)).await;
            if core.is_closed() {
                return;
            }
        }
        if core.is_closed() {
            return;
        }
        core.set_state(TunnelState::Up);
    }
}

/// Closes the tunnel when the last clone of [`SshTunnel`] goes away; the
/// watcher only holds the core, so it does not keep the tunnel open.
struct TunnelOwner(Arc<TunnelCore>);

impl Drop for TunnelOwner {
    fn drop(&mut self) {
        self.0.close();
    }
}

#[derive(Clone)]
pub struct SshTunnel(Arc<TunnelOwner>);

impl SshTunnel {
    /// Starts the process, waits for the port and keeps the tunnel open.
    async fn start(local_port: u16, ssh_host: String, spawn: SpawnSsh) -> Result<Self, PyroError> {
        let mut child = spawn()?;
        let stderr = child.stderr.take().map(collect_stderr);
        let core = Arc::new(TunnelCore {
            local_port,
            ssh_host,
            spawn,
            child: Mutex::new(child),
            state: Mutex::new(TunnelState::Up),
            cuts: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            announced: AtomicBool::new(false),
            on_cut: Mutex::new(Vec::new()),
        });
        let tunnel = Self(Arc::new(TunnelOwner(core.clone())));
        core.wait_until_open(stderr)
            .await
            .map_err(|failure| failure.error)?;
        tokio::spawn(watch(core));
        Ok(tunnel)
    }

    pub fn local_port(&self) -> u16 {
        self.core().local_port
    }

    pub fn core(&self) -> &Arc<TunnelCore> {
        &self.0 .0
    }

    /// Runs `callback` every time the tunnel goes down by itself.
    pub fn on_cut(&self, callback: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut callbacks) = self.core().on_cut.lock() {
            callbacks.push(Box::new(callback));
        }
    }

    /// From now on the UI is told when the tunnel goes down and comes back.
    pub fn announce_changes(&self) {
        let core = self.core();
        core.announced.store(true, Ordering::SeqCst);
        ssh_link::announce(&core.state());
    }

    pub fn close(&self) {
        self.core().close();
    }
}

pub async fn open_tunnel(config: &SshTunnelConfig) -> Result<SshTunnel, PyroError> {
    validate_config(config)?;
    let local_port = reserve_local_port()?;
    let ssh_host = config.ssh_host.clone();
    let config = config.clone();
    let spawn = move || {
        let mut command = ssh_command(&config)?;
        command
            .arg("-o")
            .arg("ExitOnForwardFailure=yes")
            // Notices a cut network or a suspended computer in about 30 s.
            .arg("-o")
            .arg("ServerAliveInterval=10")
            .arg("-o")
            .arg("ServerAliveCountMax=3")
            .arg("-L")
            .arg(format!(
                "127.0.0.1:{local_port}:{}:{}",
                format_remote_host(&config.remote_host),
                config.remote_port
            ))
            .arg(&config.ssh_host)
            .stderr(Stdio::piped());
        command
            .spawn()
            .map_err(|error| PyroError::Connection(crate::tr!("db.ssh.startError", error = error)))
    };
    SshTunnel::start(local_port, ssh_host, Box::new(spawn)).await
}

/// `ssh` with the options shared by the tunnel and the host key probe. The
/// caller adds its own options and then the host.
fn ssh_command(config: &SshTunnelConfig) -> Result<Command, PyroError> {
    let mut command = Command::new("ssh");
    command
        .arg("-N")
        .arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg("ConnectTimeout=8")
        .arg("-p")
        .arg(config.ssh_port.to_string())
        .arg("-l")
        .arg(&config.ssh_user);
    match &config.authentication {
        SshAuthentication::Agent => {}
        SshAuthentication::PrivateKey => {
            let key_path = config
                .private_key_path
                .as_deref()
                .filter(|path| !path.trim().is_empty())
                .ok_or_else(|| PyroError::Connection(crate::tr!("db.ssh.__1").into()))?;
            command
                .arg("-i")
                .arg(key_path)
                .arg("-o")
                .arg("IdentitiesOnly=yes");
        }
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flashes over the app.
        command.creation_flags(0x0800_0000);
    }
    Ok(command)
}

/// Drains stderr on a thread, so a long-lived tunnel never blocks on a full pipe.
fn collect_stderr(mut stderr: ChildStderr) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stderr
            .by_ref()
            .take(MAX_STDERR_BYTES)
            .read_to_end(&mut output);
        if output.len() as u64 == MAX_STDERR_BYTES {
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        }
        let _ = sender.send(String::from_utf8_lossy(&output).into_owned());
    });
    receiver
}

/// Explains why `ssh` ended, from its (never localized) messages.
fn exit_error(stderr: &str, host: &str) -> PyroError {
    let message = if stderr.contains("Host key verification failed") {
        if stderr.contains("WARNING") {
            crate::tr!("db.ssh.hostKeyChanged", host = host)
        } else {
            format!(
                "{} {UNKNOWN_HOST_CODE}",
                crate::tr!("db.ssh.hostKeyUnknown", host = host)
            )
        }
    } else {
        let message = crate::tr!("db.ssh.__2").to_string();
        match stderr.lines().map(str::trim).rfind(|line| !line.is_empty()) {
            Some(detail) => format!("{message} ({detail})"),
            None => message,
        }
    };
    PyroError::Connection(message)
}

/// Key that the server presents now, without logging in or trusting it.
pub async fn probe_host_key(config: &SshTunnelConfig) -> Result<SshHostKey, PyroError> {
    Ok(probe(config).await?.0)
}

/// Adds the server to `~/.ssh/known_hosts` if it still presents the key whose
/// fingerprint the user accepted.
pub async fn trust_host_key(config: &SshTunnelConfig, fingerprint: &str) -> Result<(), PyroError> {
    let (key, line) = probe(config).await?;
    if key.fingerprint != fingerprint {
        return Err(PyroError::Connection(crate::tr!(
            "db.ssh.hostKeyChanged",
            host = config.ssh_host
        )));
    }
    let known_hosts = dirs::home_dir()
        .map(|home| home.join(".ssh").join("known_hosts"))
        .ok_or_else(|| save_error("$HOME"))?;
    append_known_host(&known_hosts, &line).map_err(save_error)
}

fn save_error(error: impl std::fmt::Display) -> PyroError {
    PyroError::Connection(crate::tr!("db.ssh.hostKeySaveError", error = error))
}

/// Lets `ssh` itself connect (so `~/.ssh/config` aliases and jump hosts work)
/// with an empty, temporary known_hosts file, and reads the key it stored there.
/// No authentication method is offered, so the session ends right after.
async fn probe(config: &SshTunnelConfig) -> Result<(SshHostKey, String), PyroError> {
    validate_config(config)?;
    let dir = TempDir::create().map_err(save_error)?;
    let file = dir.0.join("known_hosts");
    let mut command = ssh_command(config)?;
    command
        .arg("-o")
        .arg(format!("UserKnownHostsFile={}", ssh_quoted_path(&file)))
        .arg("-o")
        .arg(format!(
            "GlobalKnownHostsFile={}",
            ssh_quoted_path(&dir.0.join("none"))
        ))
        .arg("-o")
        .arg("StrictHostKeyChecking=accept-new")
        .arg("-o")
        .arg("HashKnownHosts=no")
        .arg("-o")
        .arg("PreferredAuthentications=none")
        .arg(&config.ssh_host)
        .stderr(Stdio::piped());
    let mut command = tokio::process::Command::from(command);
    command.kill_on_drop(true);
    let output = timeout(Duration::from_secs(20), command.output())
        .await
        .map_err(|_| PyroError::Connection(crate::tr!("db.ssh.__3").into()))?
        .map_err(|error| PyroError::Connection(crate::tr!("db.ssh.startError", error = error)))?;
    std::fs::read_to_string(&file)
        .unwrap_or_default()
        .lines()
        .find_map(|line| Some((parse_known_host(line)?, line.to_string())))
        .ok_or_else(|| exit_error(&String::from_utf8_lossy(&output.stderr), &config.ssh_host))
}

/// Reads a `host type base64-key` line.
fn parse_known_host(line: &str) -> Option<SshHostKey> {
    let mut parts = line.split_whitespace();
    let (host, key_type, key) = (parts.next()?, parts.next()?, parts.next()?);
    let key = base64::engine::general_purpose::STANDARD.decode(key).ok()?;
    let digest = base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(&key));
    Some(SshHostKey {
        host: host.to_string(),
        key_type: key_type.to_string(),
        fingerprint: format!("SHA256:{digest}"),
    })
}

fn append_known_host(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|parent| !parent.exists()) {
        create_private_dir(parent)?;
    }
    let ends_with_newline = std::fs::read(path)
        .map(|content| content.last().is_none_or(|byte| *byte == b'\n'))
        .unwrap_or(true);
    let separator = if ends_with_newline { "" } else { "\n" };
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(format!("{separator}{line}\n").as_bytes())
}

/// `ssh -o` splits file lists on spaces and treats `\` as an escape.
fn ssh_quoted_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        format!("\"{}\"", path.replace('\\', "/"))
    } else {
        format!("\"{path}\"")
    }
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// Private directory removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn create() -> std::io::Result<Self> {
        let mut random = [0_u8; 8];
        getrandom::fill(&mut random).map_err(|error| std::io::Error::other(error.to_string()))?;
        let path =
            std::env::temp_dir().join(format!("pyro-ssh-{:016x}", u64::from_ne_bytes(random)));
        create_private_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn validate_config(config: &SshTunnelConfig) -> Result<(), PyroError> {
    if !config.enabled
        || !is_safe_host(&config.ssh_host)
        || !is_safe_host(&config.remote_host)
        || config.ssh_user.is_empty()
        || !config
            .ssh_user
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch))
        || config.ssh_port == 0
        || config.remote_port == 0
    {
        return Err(PyroError::Connection(crate::tr!("db.ssh.__4").into()));
    }
    Ok(())
}

fn is_safe_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host.len() <= 253
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ".-:[]".contains(ch))
}

fn format_remote_host(host: &str) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

fn reserve_local_port() -> Result<u16, PyroError> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| PyroError::Connection(crate::tr!("db.ssh.__5", error = error)))?;
    let port = listener
        .local_addr()
        .map_err(|error| PyroError::Connection(crate::tr!("db.ssh.__6", error = error)))?
        .port();
    drop(listener);
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::backend::PinnedSession;
    use crate::db::models::QueryExecutionResult;
    use futures_util::future::BoxFuture;

    fn config() -> SshTunnelConfig {
        SshTunnelConfig {
            enabled: true,
            ssh_host: "gateway.example.com".into(),
            ssh_port: 22,
            ssh_user: "db-user".into(),
            remote_host: "db.internal".into(),
            remote_port: 3306,
            authentication: SshAuthentication::Agent,
            private_key_path: None,
        }
    }

    #[test]
    fn validates_hosts_users_and_ports_before_spawning() {
        let mut invalid = config();
        invalid.ssh_host = "-oProxyCommand=bad".into();
        assert!(validate_config(&invalid).is_err());
        invalid = config();
        invalid.ssh_user = "user;command".into();
        assert!(validate_config(&invalid).is_err());
        invalid = config();
        invalid.remote_port = 0;
        assert!(validate_config(&invalid).is_err());
    }

    #[test]
    fn brackets_ipv6_forwarding_targets() {
        assert_eq!(format_remote_host("::1"), "[::1]");
        assert_eq!(format_remote_host("db.internal"), "db.internal");
    }

    #[tokio::test]
    async fn rejects_missing_private_key_without_starting_ssh() {
        let mut config = config();
        config.authentication = SshAuthentication::PrivateKey;
        assert!(open_tunnel(&config).await.is_err());
    }

    #[test]
    fn explains_why_ssh_ended() {
        let unknown = exit_error("Host key verification failed.\r\n", "gw").to_string();
        assert!(unknown.contains(UNKNOWN_HOST_CODE));
        // A changed key may be an attack: never offered as "trust this server".
        let changed = exit_error(
            "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key verification failed.",
            "gw",
        )
        .to_string();
        assert!(!changed.contains(UNKNOWN_HOST_CODE));
        let denied = exit_error("x@gw: Permission denied (publickey).\n", "gw").to_string();
        assert!(denied.contains("Permission denied (publickey)."));
    }

    #[test]
    fn known_host_fingerprint_matches_ssh_keygen() {
        let key = parse_known_host(
            "[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAICjfXyA9I7dfriKxz0vPuKnY4s2FdmqK3JE6JJBEHYL2",
        )
        .unwrap();
        assert_eq!(key.host, "[127.0.0.1]:2222");
        assert_eq!(
            key.fingerprint,
            "SHA256:2/Re3DT+ZYxoVm9qka62yq7xicZWmB5YhLd6LCzGkdI"
        );
        assert!(parse_known_host("# comment").is_none());
    }

    #[test]
    fn known_hosts_keeps_its_previous_lines() {
        let dir = TempDir::create().unwrap();
        let file = dir.0.join("ssh").join("known_hosts");
        append_known_host(&file, "a ssh-ed25519 AAAA").unwrap();
        std::fs::write(&file, "a ssh-ed25519 AAAA").unwrap();
        append_known_host(&file, "b ssh-ed25519 BBBB").unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "a ssh-ed25519 AAAA\nb ssh-ed25519 BBBB\n"
        );
    }

    /// A process that another test is starting holds a copy of the listener just
    /// closed until its `exec`, so the port may take a moment to be free.
    #[cfg(unix)]
    fn bind_again(port: u16) -> TcpListener {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match TcpListener::bind(("127.0.0.1", port)) {
                Ok(listener) => return listener,
                Err(error) if Instant::now() >= deadline => panic!("port {port}: {error}"),
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    /// Tunnel whose "ssh" is a sleeping process and whose port is opened by the
    /// test, which can take the listener to close it.
    #[cfg(unix)]
    async fn fake_tunnel() -> (SshTunnel, Arc<Mutex<Option<TcpListener>>>, Arc<AtomicU64>) {
        // Kept from the start: a port that is let go can be taken by any other
        // connection of the machine before the "ssh" binds it.
        let reserved = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = reserved.local_addr().unwrap().port();
        let first = Mutex::new(Some(reserved));
        let listener = Arc::new(Mutex::new(None));
        let starts = Arc::new(AtomicU64::new(0));
        let (slot, count) = (listener.clone(), starts.clone());
        let spawn = move || {
            let opened = match first.lock().unwrap().take() {
                Some(reserved) => reserved,
                None => bind_again(port),
            };
            count.fetch_add(1, Ordering::SeqCst);
            *slot.lock().unwrap() = Some(opened);
            Ok(Command::new("sleep").arg("60").spawn().unwrap())
        };
        let tunnel = SshTunnel::start(port, "gw".into(), Box::new(spawn))
            .await
            .unwrap();
        (tunnel, listener, starts)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_cut_tunnel_is_reopened_on_the_same_port() {
        let (tunnel, listener, starts) = fake_tunnel().await;
        let cuts = Arc::new(AtomicU64::new(0));
        let seen = cuts.clone();
        tunnel.on_cut(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        });
        let mark = ssh_link::ready(Some(&tunnel)).await.unwrap().unwrap();
        assert!(!mark.is_cut());

        listener.lock().unwrap().take();
        tunnel.core().kill();
        assert_eq!(tunnel.core().state(), TunnelState::Reconnecting);
        assert!(mark.is_cut());

        // A new operation waits for the tunnel instead of failing.
        let again = ssh_link::ready(Some(&tunnel)).await.unwrap().unwrap();
        assert!(!again.is_cut());
        assert!(mark.is_cut(), "older connections stay dead");
        assert_eq!(starts.load(Ordering::SeqCst), 2);
        assert_eq!(cuts.load(Ordering::SeqCst), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_interrupted_operation_runs_once_and_says_so() {
        let (tunnel, listener, _) = fake_tunnel().await;
        let runs = AtomicU64::new(0);
        let operation = async {
            runs.fetch_add(1, Ordering::SeqCst);
            listener.lock().unwrap().take();
            tunnel.core().kill();
            Err::<(), _>(PyroError::Database("expected to read 4 bytes".into()))
        };
        let what = ssh_link::Interrupted::Write;
        let error = ssh_link::guarded(Some(&tunnel), what, Box::pin(operation))
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), what.error().to_string());
        assert_eq!(runs.load(Ordering::SeqCst), 1);

        // An error of the server itself is left as it is.
        ssh_link::ready(Some(&tunnel)).await.unwrap();
        let operation = async { Err::<(), _>(PyroError::Database("syntax error".into())) };
        let error = ssh_link::guarded(Some(&tunnel), what, Box::pin(operation))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("syntax error"));
    }

    /// Connection that notes what it is asked to do.
    struct RecordingSession(Arc<Mutex<Vec<String>>>);

    impl PinnedSession for RecordingSession {
        fn query<'a>(
            &'a mut self,
            sql: &'a str,
            _database: Option<&'a str>,
        ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
            self.0.lock().unwrap().push(sql.to_string());
            Box::pin(async { Err(PyroError::Database("table not found".into())) })
        }

        fn release(self: Box<Self>) -> BoxFuture<'static, ()> {
            self.0.lock().unwrap().push("release".into());
            Box::pin(async {})
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn nothing_else_runs_on_the_connection_of_a_lost_transaction() {
        let (tunnel, listener, _) = fake_tunnel().await;
        let log = Arc::new(Mutex::new(Vec::new()));
        let inner: Box<dyn PinnedSession> = Box::new(RecordingSession(log.clone()));
        let mut session =
            ssh_link::reserve(Some(&tunnel), true, Box::pin(async move { Ok(inner) }))
                .await
                .unwrap();
        let error = session.query("INSERT 1", None).await.unwrap_err();
        assert!(error.to_string().contains("table not found"));

        listener.lock().unwrap().take();
        tunnel.core().kill();
        // Even once the tunnel is back: a driver could reconnect by itself.
        ssh_link::ready(Some(&tunnel)).await.unwrap();
        let error = session.query("INSERT 2", None).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            ssh_link::Interrupted::InTransaction.error().to_string()
        );
        session.release().await;
        assert_eq!(*log.lock().unwrap(), ["INSERT 1"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_closed_tunnel_stays_closed() {
        let (tunnel, listener, starts) = fake_tunnel().await;
        let core = tunnel.core().clone();
        let clone = tunnel.clone();
        drop(tunnel);
        assert!(!core.is_closed(), "still used by the clone");
        listener.lock().unwrap().take();
        drop(clone);
        assert!(core.is_closed() && core.exited());
        sleep(WATCH_INTERVAL * 3).await;
        assert_eq!(starts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn only_problems_that_need_the_user_stop_the_retries() {
        assert!(needs_user("Host key verification failed."));
        assert!(needs_user("x@gw: Permission denied (publickey)."));
        assert!(!needs_user(
            "ssh: connect to host gw port 22: Connection refused"
        ));
        assert!(!needs_user("ssh: Could not resolve hostname gw"));
    }

    /// Needs a real server whose key is not trusted yet, for example:
    /// `PYRO_TEST_SSH=user@127.0.0.1:2222` (a disposable sshd).
    #[tokio::test]
    async fn unknown_server_is_reported_and_probed() {
        let Ok(target) = std::env::var("PYRO_TEST_SSH") else {
            return;
        };
        let (user, address) = target.split_once('@').unwrap();
        let (host, port) = address.rsplit_once(':').unwrap();
        let mut config = config();
        config.ssh_user = user.into();
        config.ssh_host = host.into();
        config.ssh_port = port.parse().unwrap();
        let error = open_tunnel(&config).await.err().unwrap().to_string();
        assert!(error.contains(UNKNOWN_HOST_CODE), "{error}");
        let key = probe_host_key(&config).await.unwrap();
        assert!(key.fingerprint.starts_with("SHA256:"), "{key:?}");
        // A fingerprint the server does not present is never saved.
        assert!(trust_host_key(&config, "SHA256:other").await.is_err());
        let error = open_tunnel(&config).await.err().unwrap().to_string();
        assert!(error.contains(UNKNOWN_HOST_CODE), "{error}");
    }
}
