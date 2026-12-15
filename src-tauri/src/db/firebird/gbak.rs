//! Native Firebird backup and restore through the `gbak` command-line tool.
//!
//! PyroStudio does not write portable SQL dumps for Firebird (docs/FIREBIRD_PLAN.md,
//! phase 5): it finds a local gbak, runs it against the active connection and
//! streams its verbose output as progress. Two modes:
//! - client (`Local`): gbak reads/writes the `.fbk` on this machine and moves
//!   the data over the network;
//! - service (`Server`): `-se host/port:service_mgr`, the server reads/writes
//!   the file on its own disk.
//!
//! Credentials go through `ISC_USER` / `ISC_PASSWORD`, never on the command
//! line, so they do not show up in process listings.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::db::error::PyroError;

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GbakInstallation {
    pub executable: PathBuf,
    /// Version line reported by the gbak -z probe.
    pub version: String,
}

/// Finds the first usable local gbak executable in PATH or conventional
/// Firebird installation directories. A candidate is accepted only after
/// its own version banner has been verified.
pub async fn detect_gbak() -> Option<GbakInstallation> {
    for executable in candidate_paths() {
        if !executable.is_file() {
            continue;
        }
        if let Some(version) = probe_version(&executable).await {
            return Some(GbakInstallation {
                executable,
                version,
            });
        }
    }
    None
}

/// Validates a user-chosen gbak executable (settings) or falls back to discovery.
pub async fn resolve_gbak(custom: Option<&str>) -> Result<GbakInstallation, PyroError> {
    if let Some(path) = custom.map(str::trim).filter(|path| !path.is_empty()) {
        let executable = PathBuf::from(path);
        if !executable.is_file() {
            return Err(PyroError::InvalidOperation(format!(
                "No existe el ejecutable de gbak indicado: {path}"
            )));
        }
        let version = probe_version(&executable).await.ok_or_else(|| {
            PyroError::InvalidOperation(format!(
                "El archivo indicado no responde como gbak de Firebird: {path}"
            ))
        })?;
        return Ok(GbakInstallation {
            executable,
            version,
        });
    }
    detect_gbak().await.ok_or_else(|| {
        PyroError::InvalidOperation(
            "No se encontró gbak. Instala las herramientas cliente de Firebird 4 o 5 (o indica la ruta de gbak) para respaldar y restaurar."
                .into(),
        )
    })
}

async fn probe_version(executable: &Path) -> Option<String> {
    // Firebird documents that gbak -z prints the version and then exits
    // with status 1 because the backup/restore filenames are missing.
    // Validate the banner rather than the exit status.
    let output = timeout(
        PROBE_TIMEOUT,
        no_window(Command::new(executable).arg("-z"))
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_version_banner(&stdout, &stderr)
}

fn parse_version_banner(stdout: &str, stderr: &str) -> Option<String> {
    stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("gbak") && lower.contains("version")
        })
        .map(str::to_owned)
}

/// Hides the console window gbak would open on Windows.
fn no_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW
        command.creation_flags(0x0800_0000);
    }
    command
}

/// Where the `.fbk` file lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GbakFileLocation {
    /// On this machine (gbak client mode).
    Local,
    /// On the database server (gbak `-se`, service manager).
    Server,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GbakBackupRequest {
    pub operation_id: String,
    pub file_path: String,
    pub location: GbakFileLocation,
    #[serde(default)]
    pub gbak_path: Option<String>,
    /// `-g`: skip garbage collection while reading (faster on busy databases).
    #[serde(default)]
    pub skip_garbage_collection: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GbakRestoreRequest {
    pub operation_id: String,
    pub backup_path: String,
    pub location: GbakFileLocation,
    /// Path or alias of the database to create on the connected server.
    pub target_database: String,
    /// `-rep`: overwrite an existing database instead of failing.
    #[serde(default)]
    pub replace: bool,
    #[serde(default)]
    pub page_size: Option<u32>,
    #[serde(default)]
    pub gbak_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GbakStatus {
    pub found: bool,
    pub executable: Option<String>,
    pub version: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GbakProgressEvent {
    pub operation_id: String,
    pub line: String,
    pub line_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GbakRunResult {
    pub success: bool,
    pub cancelled: bool,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    /// Size of the local backup file (client-mode backups only).
    pub file_size: Option<u64>,
    /// gbak `ERROR:` lines, if any.
    pub error: Option<String>,
    /// Last lines of gbak output.
    pub log: Vec<String>,
    pub gbak_version: String,
}

pub const PROGRESS_EVENT: &str = "firebird-gbak-progress";
const LOG_TAIL_LINES: usize = 200;
const VERBOSE_INTERVAL: &str = "1000";

/// Server, database and credentials gbak connects with.
#[derive(Debug, Clone)]
pub struct GbakConnection {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub role: Option<String>,
}

impl GbakConnection {
    fn server_prefix(&self) -> String {
        // IPv6 literals need brackets in the Firebird connection string.
        let host = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!("{host}/{}", self.port)
    }

    /// `host/port:database`, the client-mode database argument.
    fn database_url(&self, database: &str) -> String {
        format!("{}:{database}", self.server_prefix())
    }

    /// `host/port:service_mgr`, the `-se` argument.
    fn service_url(&self) -> String {
        format!("{}:service_mgr", self.server_prefix())
    }

    fn common_args(&self, args: &mut Vec<String>) {
        if let Some(role) = self.role.as_deref().filter(|role| !role.is_empty()) {
            args.push("-role".into());
            args.push(role.to_string());
        }
    }
}

fn backup_args(
    connection: &GbakConnection,
    database: &str,
    file: &str,
    location: GbakFileLocation,
    skip_garbage_collection: bool,
) -> Vec<String> {
    let mut args = vec!["-b".to_string(), "-verbint".into(), VERBOSE_INTERVAL.into()];
    if skip_garbage_collection {
        args.push("-g".into());
    }
    connection.common_args(&mut args);
    match location {
        GbakFileLocation::Local => args.push(connection.database_url(database)),
        GbakFileLocation::Server => {
            args.push("-se".into());
            args.push(connection.service_url());
            args.push(database.to_string());
        }
    }
    args.push(file.to_string());
    args
}

fn restore_args(
    connection: &GbakConnection,
    file: &str,
    target_database: &str,
    location: GbakFileLocation,
    replace: bool,
    page_size: Option<u32>,
) -> Vec<String> {
    let mut args = vec![
        if replace { "-rep" } else { "-c" }.to_string(),
        "-verbint".into(),
        VERBOSE_INTERVAL.into(),
    ];
    if let Some(page_size) = page_size {
        args.push("-p".into());
        args.push(page_size.to_string());
    }
    connection.common_args(&mut args);
    match location {
        GbakFileLocation::Local => {
            args.push(file.to_string());
            args.push(connection.database_url(target_database));
        }
        GbakFileLocation::Server => {
            args.push("-se".into());
            args.push(connection.service_url());
            args.push(file.to_string());
            args.push(target_database.to_string());
        }
    }
    args
}

static RUNNING: LazyLock<Mutex<HashMap<String, oneshot::Sender<()>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Stops a running backup/restore. Returns `false` if it already finished.
pub fn cancel(operation_id: &str) -> bool {
    let sender = RUNNING
        .lock()
        .ok()
        .and_then(|mut running| running.remove(operation_id));
    sender.is_some_and(|sender| sender.send(()).is_ok())
}

struct RunningGuard(String);

impl Drop for RunningGuard {
    fn drop(&mut self) {
        if let Ok(mut running) = RUNNING.lock() {
            running.remove(&self.0);
        }
    }
}

fn forward_lines<R: AsyncRead + Unpin + Send + 'static>(reader: R, sender: mpsc::Sender<String>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if sender.send(line).await.is_err() {
                break;
            }
        }
    });
}

fn error_lines(log: &VecDeque<String>) -> Option<String> {
    let errors: Vec<&str> = log
        .iter()
        .filter_map(|line| {
            line.split_once("ERROR:")
                .map(|(_, message)| message.trim())
                .filter(|message| !message.is_empty())
        })
        .collect();
    (!errors.is_empty()).then(|| errors.join("\n"))
}

struct GbakOutcome {
    exit_code: Option<i32>,
    cancelled: bool,
    log: VecDeque<String>,
}

async fn run_gbak(
    installation: &GbakInstallation,
    connection: &GbakConnection,
    args: Vec<String>,
    operation_id: &str,
    mut on_line: impl FnMut(GbakProgressEvent),
) -> Result<GbakOutcome, PyroError> {
    let (cancel_sender, mut cancel_receiver) = oneshot::channel();
    RUNNING
        .lock()
        .map_err(|_| PyroError::InvalidOperation("Registro de gbak bloqueado.".into()))?
        .insert(operation_id.to_string(), cancel_sender);
    let _guard = RunningGuard(operation_id.to_string());

    let mut command = Command::new(&installation.executable);
    no_window(&mut command)
        .args(&args)
        .env("ISC_USER", &connection.user)
        .env("ISC_PASSWORD", &connection.password)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|error| PyroError::Io(format!("No se pudo ejecutar gbak: {error}")))?;

    let (line_sender, mut line_receiver) = mpsc::channel::<String>(256);
    if let Some(stdout) = child.stdout.take() {
        forward_lines(stdout, line_sender.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        forward_lines(stderr, line_sender.clone());
    }
    drop(line_sender);

    let mut log = VecDeque::with_capacity(LOG_TAIL_LINES);
    let mut line_count = 0usize;
    let mut cancelled = false;
    let mut push_line = |line: String, log: &mut VecDeque<String>| {
        line_count += 1;
        if log.len() == LOG_TAIL_LINES {
            log.pop_front();
        }
        log.push_back(line.clone());
        on_line(GbakProgressEvent {
            operation_id: operation_id.to_string(),
            line,
            line_count,
        });
    };

    let mut lines_open = true;
    let status = loop {
        tokio::select! {
            line = line_receiver.recv(), if lines_open => match line {
                Some(line) => push_line(line, &mut log),
                None => lines_open = false,
            },
            status = child.wait() => break status,
            _ = &mut cancel_receiver, if !cancelled => {
                cancelled = true;
                let _ = child.start_kill();
            }
        }
    };
    while let Some(line) = line_receiver.recv().await {
        push_line(line, &mut log);
    }
    let status =
        status.map_err(|error| PyroError::Io(format!("gbak terminó con un error: {error}")))?;
    Ok(GbakOutcome {
        exit_code: status.code(),
        cancelled,
        log,
    })
}

fn finish(
    outcome: GbakOutcome,
    started: Instant,
    installation: &GbakInstallation,
    file_size: Option<u64>,
) -> GbakRunResult {
    let success = !outcome.cancelled && outcome.exit_code == Some(0);
    let error = if success {
        None
    } else if outcome.cancelled {
        Some("Operación cancelada.".into())
    } else {
        error_lines(&outcome.log).or_else(|| {
            Some(format!(
                "gbak terminó con código {}",
                outcome
                    .exit_code
                    .map_or_else(|| "desconocido".to_string(), |code| code.to_string())
            ))
        })
    };
    GbakRunResult {
        success,
        cancelled: outcome.cancelled,
        exit_code: outcome.exit_code,
        duration_ms: started.elapsed().as_millis() as u64,
        file_size: if success { file_size } else { None },
        error,
        log: outcome.log.into_iter().collect(),
        gbak_version: installation.version.clone(),
    }
}

/// Temporary sibling for client-mode backups: the destination is replaced
/// only after gbak succeeds, so a failed run never destroys an older backup.
fn temporary_sibling(destination: &Path) -> PathBuf {
    let mut name = destination.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".pyro-tmp-{}", std::process::id()));
    destination.with_file_name(name)
}

pub async fn backup(
    installation: &GbakInstallation,
    connection: &GbakConnection,
    database: &str,
    request: &GbakBackupRequest,
    on_line: impl FnMut(GbakProgressEvent),
) -> Result<GbakRunResult, PyroError> {
    let file = request.file_path.trim();
    if file.is_empty() {
        return Err(PyroError::InvalidOperation(
            "Indica el archivo de respaldo.".into(),
        ));
    }
    let started = Instant::now();
    match request.location {
        GbakFileLocation::Server => {
            let args = backup_args(
                connection,
                database,
                file,
                GbakFileLocation::Server,
                request.skip_garbage_collection,
            );
            let outcome = run_gbak(
                installation,
                connection,
                args,
                &request.operation_id,
                on_line,
            )
            .await?;
            Ok(finish(outcome, started, installation, None))
        }
        GbakFileLocation::Local => {
            let destination = PathBuf::from(file);
            let temporary = temporary_sibling(&destination);
            let _ = std::fs::remove_file(&temporary);
            let args = backup_args(
                connection,
                database,
                &temporary.to_string_lossy(),
                GbakFileLocation::Local,
                request.skip_garbage_collection,
            );
            let outcome = run_gbak(
                installation,
                connection,
                args,
                &request.operation_id,
                on_line,
            )
            .await;
            let outcome = match outcome {
                Ok(outcome) => outcome,
                Err(error) => {
                    let _ = std::fs::remove_file(&temporary);
                    return Err(error);
                }
            };
            if outcome.cancelled || outcome.exit_code != Some(0) {
                let _ = std::fs::remove_file(&temporary);
                return Ok(finish(outcome, started, installation, None));
            }
            if destination.exists() {
                // `rename` does not overwrite on every platform.
                std::fs::remove_file(&destination).map_err(|error| {
                    let _ = std::fs::remove_file(&temporary);
                    PyroError::Io(format!(
                        "No se pudo reemplazar el respaldo existente: {error}"
                    ))
                })?;
            }
            std::fs::rename(&temporary, &destination).map_err(|error| {
                let _ = std::fs::remove_file(&temporary);
                PyroError::Io(format!("No se pudo guardar el respaldo: {error}"))
            })?;
            let size = std::fs::metadata(&destination).ok().map(|meta| meta.len());
            Ok(finish(outcome, started, installation, size))
        }
    }
}

pub async fn restore(
    installation: &GbakInstallation,
    connection: &GbakConnection,
    request: &GbakRestoreRequest,
    on_line: impl FnMut(GbakProgressEvent),
) -> Result<GbakRunResult, PyroError> {
    let file = request.backup_path.trim();
    let target = request.target_database.trim();
    if file.is_empty() || target.is_empty() {
        return Err(PyroError::InvalidOperation(
            "Indica el archivo de respaldo y la base de datos destino.".into(),
        ));
    }
    if request.location == GbakFileLocation::Local && !Path::new(file).is_file() {
        return Err(PyroError::InvalidOperation(format!(
            "No existe el archivo de respaldo: {file}"
        )));
    }
    if let Some(page_size) = request.page_size {
        if ![4096, 8192, 16384, 32768].contains(&page_size) {
            return Err(PyroError::InvalidOperation(format!(
                "Tamaño de página no válido para Firebird 4+: {page_size}"
            )));
        }
    }
    let started = Instant::now();
    let args = restore_args(
        connection,
        file,
        target,
        request.location,
        request.replace,
        request.page_size,
    );
    let outcome = run_gbak(
        installation,
        connection,
        args,
        &request.operation_id,
        on_line,
    )
    .await?;
    Ok(finish(outcome, started, installation, None))
}

fn executable_name() -> &'static str {
    if cfg!(windows) {
        "gbak.exe"
    } else {
        "gbak"
    }
}

fn add_root_candidates(root: &Path, executable: &str, candidates: &mut Vec<PathBuf>) {
    candidates.push(root.join(executable));
    candidates.push(root.join("bin").join(executable));
}

fn candidate_paths() -> Vec<PathBuf> {
    let executable = executable_name();
    let mut candidates = Vec::new();

    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|dir| dir.join(executable)));
    }

    for variable in ["FIREBIRD_HOME", "FIREBIRD"] {
        if let Some(root) = std::env::var_os(variable) {
            add_root_candidates(Path::new(&root), executable, &mut candidates);
        }
    }

    #[cfg(windows)]
    {
        for variable in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Some(program_files) = std::env::var_os(variable) {
                let firebird_root = PathBuf::from(program_files).join("Firebird");
                if let Ok(entries) = std::fs::read_dir(firebird_root) {
                    for entry in entries.flatten() {
                        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                            add_root_candidates(&entry.path(), executable, &mut candidates);
                        }
                    }
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        for root in [
            "/Library/Frameworks/Firebird.framework/Versions/A",
            "/Library/Frameworks/Firebird.framework/Versions/Current",
            "/opt/homebrew",
            "/usr/local",
        ] {
            add_root_candidates(Path::new(root), executable, &mut candidates);
        }
    }

    #[cfg(target_os = "linux")]
    {
        for root in [
            "/opt/firebird",
            "/usr/lib/firebird",
            "/usr/lib/firebird/4.0",
            "/usr/lib/firebird/5.0",
            "/usr/local",
        ] {
            add_root_candidates(Path::new(root), executable, &mut candidates);
        }
    }

    let mut seen = HashSet::new();
    candidates.retain(|candidate| seen.insert(candidate.clone()));
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gbak_version_even_when_command_reports_an_error() {
        let stdout = "gbak:gbak version LI-V5.0.2.1613 Firebird 5.0";
        let stderr = "gbak: ERROR:requires both input and output filenames";
        assert_eq!(
            parse_version_banner(stdout, stderr).as_deref(),
            Some("gbak:gbak version LI-V5.0.2.1613 Firebird 5.0")
        );
    }

    #[test]
    fn rejects_output_without_a_gbak_version_banner() {
        assert!(parse_version_banner("not a Firebird utility", "access denied").is_none());
    }

    #[test]
    fn checks_install_root_and_bin_directory() {
        let mut candidates = Vec::new();
        add_root_candidates(Path::new("/opt/firebird"), "gbak", &mut candidates);
        assert_eq!(
            candidates,
            vec![
                Path::new("/opt/firebird/gbak").to_path_buf(),
                Path::new("/opt/firebird/bin/gbak").to_path_buf(),
            ]
        );
    }

    fn connection() -> GbakConnection {
        GbakConnection {
            host: "db.local".into(),
            port: 3051,
            user: "SYSDBA".into(),
            password: "secret".into(),
            role: Some("RDB$ADMIN".into()),
        }
    }

    #[test]
    fn backup_arguments_never_carry_the_password() {
        let local = backup_args(
            &connection(),
            "/data/app.fdb",
            "/tmp/app.fbk",
            GbakFileLocation::Local,
            true,
        );
        assert_eq!(
            local,
            [
                "-b",
                "-verbint",
                "1000",
                "-g",
                "-role",
                "RDB$ADMIN",
                "db.local/3051:/data/app.fdb",
                "/tmp/app.fbk"
            ]
        );
        assert!(!local.iter().any(|arg| arg.contains("secret")));

        let server = backup_args(
            &connection(),
            "app",
            "/srv/app.fbk",
            GbakFileLocation::Server,
            false,
        );
        assert_eq!(
            &server[server.len() - 4..],
            ["-se", "db.local/3051:service_mgr", "app", "/srv/app.fbk"]
        );
    }

    #[test]
    fn restore_arguments_create_or_replace() {
        let create = restore_args(
            &connection(),
            "/tmp/app.fbk",
            "/data/copy.fdb",
            GbakFileLocation::Local,
            false,
            Some(16384),
        );
        assert_eq!(create[0], "-c");
        assert!(create.windows(2).any(|pair| pair == ["-p", "16384"]));
        assert_eq!(
            &create[create.len() - 2..],
            ["/tmp/app.fbk", "db.local/3051:/data/copy.fdb"]
        );

        let replace = restore_args(
            &connection(),
            "/srv/app.fbk",
            "copy",
            GbakFileLocation::Server,
            true,
            None,
        );
        assert_eq!(replace[0], "-rep");
        assert_eq!(
            &replace[replace.len() - 4..],
            ["-se", "db.local/3051:service_mgr", "/srv/app.fbk", "copy"]
        );
    }

    #[test]
    fn ipv6_hosts_are_bracketed() {
        let mut connection = connection();
        connection.host = "::1".into();
        assert_eq!(connection.database_url("x"), "[::1]/3051:x");
    }

    #[test]
    fn collects_gbak_error_lines() {
        let log: VecDeque<String> = [
            "gbak:readied database",
            "gbak: ERROR:I/O error during \"open\" operation",
            "gbak: ERROR:    No such file or directory",
            "gbak:Exiting before completion due to errors",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(
            error_lines(&log).as_deref(),
            Some("I/O error during \"open\" operation\nNo such file or directory")
        );
    }
}
