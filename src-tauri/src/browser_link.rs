//! Receives SQL from the PyroStudio Bridge browser extension over native messaging.
//!
//! The browser starts this same executable with the extension's origin as first argument
//! and talks to it over stdin/stdout. That short-lived process ([`run_host`]) leaves the
//! query in a private folder and starts PyroStudio; the single-instance plugin wakes the
//! window that is already open, which takes the query and opens it in a tab. Nothing here
//! ever runs the SQL.
//!
//! It is off until the user turns it on in Settings: only then are the browsers told where
//! the executable is, and only for [`EXTENSION_IDS`].

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter};

const HOST_NAME: &str = "com.pyrostudio.bridge";
/// Extensions allowed to send queries. The first one is the unpacked extension (fixed by
/// `key` in its manifest); the Chrome Web Store assigns another when it is published.
const EXTENSION_IDS: &[&str] = &["hlbcnjiljnmlgdchmapjdnckejflabad"];
const ARRIVED_EVENT: &str = "browser-query-arrived";
const MAX_MESSAGE_BYTES: usize = 5 * 1024 * 1024;
/// How long the browser waits for the window to take the query, counting a cold start.
const TAKE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize)]
struct Request {
    r#type: String,
    #[serde(default)]
    sql: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredQuery {
    sql: String,
}

fn data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("PyroStudio")
        .join("browser-link")
}

fn inbox_dir() -> PathBuf {
    data_dir().join("inbox")
}

/// Its existence means that the link is on. On Windows the registry points to it; elsewhere
/// each browser gets a copy in its own folder.
fn manifest_path() -> PathBuf {
    data_dir().join(format!("{HOST_NAME}.json"))
}

fn origin(id: &str) -> String {
    format!("chrome-extension://{id}/")
}

/// The file the browsers and this process must start. An AppImage runs from a temporary
/// mount, so its own path is the one that lasts.
fn executable() -> io::Result<PathBuf> {
    match std::env::var_os("APPIMAGE") {
        Some(path) => Ok(PathBuf::from(path)),
        None => std::env::current_exe(),
    }
}

// ── The process started by the browser ──

/// Whether this process was started by a browser on behalf of the extension.
pub fn is_host_call(first_argument: Option<&str>) -> bool {
    first_argument.is_some_and(|arg| arg.starts_with("chrome-extension://"))
}

/// Attends one message of the browser and answers it.
pub fn run_host(caller: &str) {
    let answer = match handle(caller, &mut io::stdin().lock()) {
        Ok(()) => json!({ "ok": true }),
        Err(code) => json!({ "ok": false, "error": code }),
    };
    let _ = write_message(&mut io::stdout().lock(), &answer.to_string());
}

/// The error is a code: the extension words it in the language of the browser.
fn handle(caller: &str, input: &mut impl Read) -> Result<(), &'static str> {
    if !EXTENSION_IDS.iter().any(|id| origin(id) == caller) {
        return Err("forbidden");
    }
    let request: Request =
        serde_json::from_slice(&read_message(input)?).map_err(|_| "invalid_message")?;
    if request.r#type != "query" || request.sql.trim().is_empty() {
        return Err("invalid_message");
    }
    let stored = store(&inbox_dir(), &request.sql).map_err(|_| "not_stored")?;
    if start_app().is_err() {
        let _ = fs::remove_file(&stored);
        return Err("not_opened");
    }
    let deadline = Instant::now() + TAKE_TIMEOUT;
    while stored.exists() {
        if Instant::now() >= deadline {
            // If it can no longer be withdrawn, the window has just taken it.
            return match fs::remove_file(&stored) {
                Ok(()) => Err("not_opened"),
                Err(_) => Ok(()),
            };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Native messaging frames: length in native byte order, then UTF-8 JSON.
fn read_message(input: &mut impl Read) -> Result<Vec<u8>, &'static str> {
    let mut length = [0u8; 4];
    input
        .read_exact(&mut length)
        .map_err(|_| "invalid_message")?;
    let length = u32::from_ne_bytes(length) as usize;
    if length > MAX_MESSAGE_BYTES {
        return Err("too_large");
    }
    let mut message = vec![0u8; length];
    input
        .read_exact(&mut message)
        .map_err(|_| "invalid_message")?;
    Ok(message)
}

fn write_message(output: &mut impl Write, message: &str) -> io::Result<()> {
    output.write_all(&(message.len() as u32).to_ne_bytes())?;
    output.write_all(message.as_bytes())?;
    output.flush()
}

fn start_app() -> io::Result<()> {
    let mut command = Command::new(executable()?);
    // The browser reads stdout until the last process holding it ends.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Out of the browser's process group, so closing the browser leaves PyroStudio open.
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        keep_pipes_from_children();
        // Out of the browser's job, which would close PyroStudio with it.
        command.creation_flags(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB);
        if command.spawn().is_ok() {
            return Ok(());
        }
        // The job does not allow leaving it.
        command.creation_flags(DETACHED_PROCESS);
    }
    command.spawn().map(|_| ())
}

/// On Windows a child receives every inheritable handle, not only the three it is given.
/// PyroStudio would keep the pipes of the browser open, which could then not finish closing.
#[cfg(windows)]
fn keep_pipes_from_children() {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    const HANDLE_FLAG_INHERIT: u32 = 1;
    extern "system" {
        fn SetHandleInformation(handle: RawHandle, mask: u32, flags: u32) -> i32;
    }
    for handle in [
        io::stdin().as_raw_handle(),
        io::stdout().as_raw_handle(),
        io::stderr().as_raw_handle(),
    ] {
        // SAFETY: handles of this process; a missing one only makes the call fail.
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
}

// ── The folder between both processes ──

fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn store(inbox: &Path, sql: &str) -> io::Result<PathBuf> {
    create_private_dir(inbox)?;
    let since_epoch = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    // The name sorts by arrival; the process id keeps two simultaneous ones apart.
    let name = format!("{:020}-{}", since_epoch.as_micros(), std::process::id());
    let partial = inbox.join(format!("{name}.tmp"));
    let stored = StoredQuery {
        sql: sql.to_string(),
    };
    fs::write(&partial, serde_json::to_vec(&stored)?)?;
    let path = inbox.join(format!("{name}.json"));
    fs::rename(&partial, &path)?;
    Ok(path)
}

/// Takes the waiting queries, oldest first. What nobody took in time (the process that left
/// it was killed) is discarded: a tab opening on its own much later would only confuse.
fn take(inbox: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(inbox) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    files.sort();
    let mut queries = Vec::new();
    for file in files {
        let expired = fs::metadata(&file)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > TAKE_TIMEOUT * 2);
        if expired {
            let _ = fs::remove_file(&file);
            continue;
        }
        if file.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let content = fs::read(&file);
        // Removing it is what tells the browser that the query arrived.
        if fs::remove_file(&file).is_err() {
            continue;
        }
        if let Some(query) = content
            .ok()
            .and_then(|bytes| serde_json::from_slice::<StoredQuery>(&bytes).ok())
        {
            queries.push(query.sql);
        }
    }
    queries
}

// ── Telling the browsers ──

fn manifest(executable: &Path) -> String {
    let origins: Vec<String> = EXTENSION_IDS.iter().map(|id| origin(id)).collect();
    json!({
        "name": HOST_NAME,
        "description": "PyroStudio",
        "path": executable,
        "type": "stdio",
        "allowed_origins": origins,
    })
    .to_string()
}

#[cfg(windows)]
mod browsers {
    use super::{io, manifest_path, HOST_NAME};
    use windows_registry::CURRENT_USER;

    /// Brave, Vivaldi and Opera read the key of Chrome.
    const VENDORS: &[&str] = &["Google\\Chrome", "Microsoft\\Edge", "Chromium"];

    fn key(vendor: &str) -> String {
        format!("Software\\{vendor}\\NativeMessagingHosts\\{HOST_NAME}")
    }

    pub fn register(_manifest: &str) -> io::Result<()> {
        let path = manifest_path().to_string_lossy().into_owned();
        for vendor in VENDORS {
            CURRENT_USER
                .create(key(vendor))
                .and_then(|key| key.set_string("", &path))
                .map_err(io::Error::other)?;
        }
        Ok(())
    }

    pub fn unregister() -> io::Result<()> {
        for vendor in VENDORS {
            if CURRENT_USER.open(key(vendor)).is_ok() {
                CURRENT_USER
                    .remove_tree(key(vendor))
                    .map_err(io::Error::other)?;
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod browsers {
    use super::{fs, io, PathBuf, HOST_NAME};

    #[cfg(target_os = "macos")]
    const PROFILES: &[&str] = &[
        "Google/Chrome",
        "Google/Chrome Beta",
        "Chromium",
        "Microsoft Edge",
        "BraveSoftware/Brave-Browser",
        "Vivaldi",
    ];
    #[cfg(not(target_os = "macos"))]
    const PROFILES: &[&str] = &[
        "google-chrome",
        "google-chrome-beta",
        "chromium",
        "microsoft-edge",
        "BraveSoftware/Brave-Browser",
        "vivaldi",
    ];

    /// Folders of the browsers that this user has.
    fn installed() -> Vec<PathBuf> {
        // Application Support on macOS, ~/.config on Linux.
        let Some(root) = dirs::config_dir() else {
            return Vec::new();
        };
        PROFILES
            .iter()
            .map(|profile| root.join(profile))
            .filter(|dir| dir.is_dir())
            .map(|dir| dir.join("NativeMessagingHosts"))
            .collect()
    }

    pub fn register(manifest: &str) -> io::Result<()> {
        for dir in installed() {
            fs::create_dir_all(&dir)?;
            fs::write(dir.join(format!("{HOST_NAME}.json")), manifest)?;
        }
        Ok(())
    }

    pub fn unregister() -> io::Result<()> {
        for dir in installed() {
            super::remove_if_present(&dir.join(format!("{HOST_NAME}.json")))?;
        }
        Ok(())
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn enable() -> io::Result<()> {
    create_private_dir(&data_dir())?;
    let manifest = manifest(&executable()?);
    fs::write(manifest_path(), &manifest)?;
    browsers::register(&manifest)
}

fn disable() -> io::Result<()> {
    browsers::unregister()?;
    remove_if_present(&manifest_path())
}

/// Keeps the link working after the executable was moved or a browser was installed.
pub fn refresh() {
    if !manifest_path().exists() {
        return;
    }
    if let Err(error) = enable() {
        tracing::warn!("Could not refresh the browser link: {error}");
    }
}

/// Another start of the program may have left a query: the window takes it.
pub fn notify_window(app: &AppHandle) {
    let _ = app.emit(ARRIVED_EVENT, ());
}

#[tauri::command]
pub async fn take_browser_queries() -> Vec<String> {
    take(&inbox_dir())
}

#[tauri::command]
pub async fn get_browser_link() -> bool {
    manifest_path().exists()
}

#[tauri::command]
pub async fn set_browser_link(enabled: bool) -> Result<(), String> {
    let result = if enabled { enable() } else { disable() };
    result.map_err(|error| crate::tr!("browserLink.changeError", error = error))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(body: &[u8]) -> Vec<u8> {
        let mut bytes = (body.len() as u32).to_ne_bytes().to_vec();
        bytes.extend_from_slice(body);
        bytes
    }

    #[test]
    fn only_a_browser_starts_the_host() {
        assert!(is_host_call(Some("chrome-extension://abc/")));
        assert!(!is_host_call(Some("--flag")));
        assert!(!is_host_call(None));
    }

    #[test]
    fn frames_round_trip_and_long_ones_are_refused() {
        let mut out = Vec::new();
        write_message(&mut out, "{\"a\":\"ñ\"}").unwrap();
        assert_eq!(
            read_message(&mut out.as_slice()).unwrap(),
            "{\"a\":\"ñ\"}".as_bytes()
        );
        let huge = (MAX_MESSAGE_BYTES as u32 + 1).to_ne_bytes();
        assert_eq!(read_message(&mut huge.as_slice()), Err("too_large"));
        assert_eq!(
            read_message(&mut [9u8, 0].as_slice()),
            Err("invalid_message")
        );
    }

    #[test]
    fn refuses_other_extensions_and_other_messages() {
        let query = frame(br#"{"type":"query","sql":"SELECT 1"}"#);
        assert_eq!(
            handle("chrome-extension://other/", &mut query.as_slice()),
            Err("forbidden")
        );
        let ours = origin(EXTENSION_IDS[0]);
        for body in [
            &br#"{"type":"run","sql":"SELECT 1"}"#[..],
            br#"{"type":"query","sql":"  "}"#,
            b"nope",
        ] {
            assert_eq!(
                handle(&ours, &mut frame(body).as_slice()),
                Err("invalid_message")
            );
        }
    }

    #[test]
    fn takes_each_query_once_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        assert!(take(&inbox).is_empty());
        let first = store(&inbox, "SELECT 1 -- one\nFROM a").unwrap();
        std::thread::sleep(Duration::from_millis(2));
        store(&inbox, "SELECT 2").unwrap();
        fs::write(inbox.join("half.tmp"), "{").unwrap();
        assert_eq!(take(&inbox), ["SELECT 1 -- one\nFROM a", "SELECT 2"]);
        assert!(!first.exists());
        assert!(take(&inbox).is_empty());
    }

    #[test]
    fn the_manifest_names_the_executable_and_the_extension() {
        let value: serde_json::Value =
            serde_json::from_str(&manifest(Path::new("/opt/pyro studio"))).unwrap();
        assert_eq!(value["name"], HOST_NAME);
        assert_eq!(value["path"], "/opt/pyro studio");
        assert_eq!(value["allowed_origins"][0], origin(EXTENSION_IDS[0]));
    }
}
