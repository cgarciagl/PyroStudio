use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout, Instant};

use super::error::PyroError;
use super::models::{SshAuthentication, SshTunnelConfig};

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

#[derive(Clone)]
pub struct SshTunnel {
    local_port: u16,
    child: Arc<Mutex<Child>>,
}

impl SshTunnel {
    pub fn local_port(&self) -> u16 {
        self.local_port
    }

    pub fn close(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for SshTunnel {
    fn drop(&mut self) {
        if Arc::strong_count(&self.child) == 1 {
            self.close();
        }
    }
}

pub async fn open_tunnel(config: &SshTunnelConfig) -> Result<SshTunnel, PyroError> {
    validate_config(config)?;
    let local_port = reserve_local_port()?;
    let mut command = ssh_command(config)?;
    command
        .arg("-o")
        .arg("ExitOnForwardFailure=yes")
        .arg("-L")
        .arg(format!(
            "127.0.0.1:{local_port}:{}:{}",
            format_remote_host(&config.remote_host),
            config.remote_port
        ))
        .arg(&config.ssh_host)
        .stderr(Stdio::piped());

    let mut child = command
        .spawn()
        .map_err(|error| PyroError::Connection(crate::tr!("db.ssh.startError", error = error)))?;
    let stderr = child.stderr.take().map(collect_stderr);
    let child = Arc::new(Mutex::new(child));
    let deadline = Instant::now() + Duration::from_secs(10);
    let tunnel = SshTunnel { local_port, child };

    loop {
        if TcpStream::connect(("127.0.0.1", local_port)).await.is_ok() {
            return Ok(tunnel);
        }
        let exited = tunnel
            .child
            .lock()
            .map_err(|_| PyroError::Connection(crate::tr!("db.ssh.statusUnavailable").into()))?
            .try_wait()
            .map_err(|error| PyroError::Connection(crate::tr!("db.ssh.checkError", error = error)))?
            .is_some();
        if exited {
            let output = stderr
                .and_then(|output| output.recv_timeout(Duration::from_secs(1)).ok())
                .unwrap_or_default();
            return Err(exit_error(&output, &config.ssh_host));
        }
        if Instant::now() >= deadline {
            return Err(PyroError::Connection(crate::tr!("db.ssh.__3").into()));
        }
        sleep(Duration::from_millis(100)).await;
    }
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
