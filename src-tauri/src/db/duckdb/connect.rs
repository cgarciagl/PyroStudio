//! Opening `.duckdb` files. DuckDB lets a single process write to a file, but its
//! lock does not stop this same process from opening the file twice, which would
//! corrupt it: every opening goes through the register of open files kept here.

use ::duckdb::{AccessMode, Config, Connection};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use super::backend::DuckDbBackend;
use super::value::{error_text, path_literal, quote_ident, text_cell};
use crate::db::error::PyroError;
use crate::db::models::ServerInfo;
use crate::db::sqlite::connect::file_name;

/// Extensions offered by the file dialogs.
pub const DUCKDB_FILE_EXTENSIONS: [&str; 3] = ["duckdb", "ddb", "db"];

/// Bytes 8 to 11 of every DuckDB file.
const MAGIC: &[u8] = b"DUCK";
/// DuckDB takes 80 % of the memory by default; the rest of the system needs some.
const MEMORY_LIMIT: &str = "60%";

/// Schemas DuckDB keeps for itself.
pub const SYSTEM_SCHEMAS: [&str; 2] = ["information_schema", "pg_catalog"];

enum Holder {
    /// A connection of the app: another one to the same file shares it.
    Connection(Weak<Database>),
    /// "Local analysis" has the file.
    Analysis,
}

static OPEN_FILES: LazyLock<Mutex<HashMap<PathBuf, Holder>>> = LazyLock::new(Mutex::default);

fn open_files() -> MutexGuard<'static, HashMap<PathBuf, Holder>> {
    OPEN_FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The same path for every way of writing it. Only to compare: on Windows it starts
/// with `\\?\`, and DuckDB cuts a path at the `?` to name its write-ahead log.
fn canonical(path: &Path) -> PathBuf {
    if let Ok(path) = path.canonicalize() {
        return path;
    }
    // A file that does not exist yet, in a folder that does.
    match (path.parent().map(Path::canonicalize), path.file_name()) {
        (Some(Ok(folder)), Some(name)) => folder.join(name),
        _ => path.to_path_buf(),
    }
}

/// Mark of a file opened by "Local analysis", until it is dropped.
#[derive(Debug)]
pub struct FileClaim(PathBuf);

impl Drop for FileClaim {
    fn drop(&mut self) {
        open_files().remove(&self.0);
    }
}

/// Reserves `path` for "Local analysis"; fails when a connection has it open.
pub fn claim_file(path: &Path) -> Result<FileClaim, String> {
    let key = canonical(path);
    let mut files = open_files();
    let taken = match files.get(&key) {
        Some(Holder::Connection(database)) => database.strong_count() > 0,
        Some(Holder::Analysis) => true,
        None => false,
    };
    if taken {
        return Err(crate::tr!("db.duckdb.openInApp", file = path.display()));
    }
    files.insert(key.clone(), Holder::Analysis);
    Ok(FileClaim(key))
}

/// An open file. Its connections share one instance of DuckDB.
pub struct Database {
    /// Every other connection is cloned from this one.
    root: Mutex<Connection>,
    /// Name to select in each connection, when it is not the default of DuckDB.
    alias: Option<String>,
    read_only: bool,
}

impl Database {
    pub fn connection(&self) -> ::duckdb::Result<Connection> {
        let root = self.root.lock().unwrap_or_else(PoisonError::into_inner);
        let conn = root.try_clone()?;
        if let Some(alias) = &self.alias {
            conn.execute_batch(&format!("USE {}", quote_ident(alias)))?;
        }
        Ok(conn)
    }
}

/// Opens a file, or joins the connection that already has it.
pub fn open_database(
    file_path: &str,
    create: bool,
    read_only: bool,
) -> Result<Arc<Database>, PyroError> {
    let file_path = file_path.trim();
    if file_path.is_empty() {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "common.db_connection___6"
        )));
    }
    let path = Path::new(file_path);
    let key = canonical(path);
    if !create {
        check_header(path)?;
    }
    let mut files = open_files();
    files.retain(|_, holder| match holder {
        Holder::Connection(database) => database.strong_count() > 0,
        Holder::Analysis => true,
    });
    match files.get(&key) {
        Some(Holder::Analysis) => {
            return Err(PyroError::Connection(crate::tr!(
                "db.duckdb.openInAnalysis",
                file = path.display()
            )));
        }
        Some(Holder::Connection(database)) => {
            if let Some(database) = database.upgrade() {
                if database.read_only && !read_only {
                    return Err(PyroError::Connection(crate::tr!(
                        "db.duckdb.openReadOnly",
                        file = path.display()
                    )));
                }
                return Ok(database);
            }
        }
        None => {}
    }
    let database = open_file(path, read_only).map_err(|error| open_error(path, error))?;
    let database = Arc::new(database);
    files.insert(key, Holder::Connection(Arc::downgrade(&database)));
    Ok(database)
}

fn config(read_only: bool) -> ::duckdb::Result<Config> {
    Config::default()
        // Never downloads an extension on its own; `INSTALL` still works.
        .with("autoinstall_known_extensions", "false")?
        .with("memory_limit", MEMORY_LIMIT)?
        .access_mode(if read_only {
            AccessMode::ReadOnly
        } else {
            AccessMode::Automatic
        })
}

fn open_file(path: &Path, read_only: bool) -> ::duckdb::Result<Database> {
    let root = Connection::open_with_flags(path, config(read_only)?)?;
    // The name of the file is the name of the database inside DuckDB. With a schema
    // of the same name, `ventas.clientes` would be ambiguous and every table
    // unreachable: the database is then opened under another name.
    let clash = text_cell(
        &root,
        "SELECT coalesce(max(current_database()), '') FROM duckdb_schemas() \
         WHERE database_name = current_database() \
           AND lower(schema_name) = lower(current_database())",
    )?;
    if clash.is_empty() {
        return Ok(Database {
            root: Mutex::new(root),
            alias: None,
            read_only,
        });
    }
    drop(root);
    let alias = format!("{clash}_db");
    let root = Connection::open_in_memory_with_flags(config(false)?)?;
    root.execute_batch(&format!(
        "ATTACH {} AS {}{}",
        path_literal(path),
        quote_ident(&alias),
        if read_only { " (READ_ONLY)" } else { "" }
    ))?;
    Ok(Database {
        root: Mutex::new(root),
        alias: Some(alias),
        read_only,
    })
}

/// DuckDB would take a SQLite file for one of its extensions, and anything else
/// for a damaged database.
fn check_header(path: &Path) -> Result<(), PyroError> {
    if !path.is_file() {
        return Err(PyroError::Connection(crate::tr!(
            "db.duckdb.notFound",
            file = path.display()
        )));
    }
    let mut start = [0u8; 12];
    let is_duckdb = std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut start))
        .is_ok_and(|()| &start[8..] == MAGIC);
    if is_duckdb {
        return Ok(());
    }
    // On Windows a locked file cannot even be read: DuckDB explains it better.
    if std::fs::File::open(path)
        .and_then(|mut file| file.read(&mut start))
        .is_err()
    {
        return Ok(());
    }
    let file = path.display();
    Err(PyroError::Connection(if start.starts_with(b"SQLite") {
        crate::tr!("db.duckdb.isSqlite", file = file)
    } else {
        crate::tr!("db.duckdb.notDuckdb", file = file)
    }))
}

fn open_error(path: &Path, error: ::duckdb::Error) -> PyroError {
    let detail = error_text(error);
    let locked = detail.contains("Could not set lock")
        || detail.contains("being used by another process")
        || detail.contains("already open");
    if locked {
        return PyroError::Connection(crate::tr!(
            "db.duckdb.locked",
            file = path.display(),
            detail = detail
        ));
    }
    PyroError::Connection(crate::tr!("db.duckdb.openError", detail = detail))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, PyroError> + Send + 'static,
) -> Result<T, PyroError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| PyroError::Database(error.to_string()))?
}

/// Opens an existing file for an interactive session.
pub async fn open_backend(
    file_path: &str,
    read_only: bool,
) -> Result<(DuckDbBackend, ServerInfo), PyroError> {
    let start = Instant::now();
    let path = file_path.trim().to_string();
    blocking(move || {
        let database = open_database(&path, false, read_only)?;
        let info = server_info(&database, &path, start)?;
        Ok((DuckDbBackend::new(database, path), info))
    })
    .await
}

/// Validates that the file opens as a database, without keeping it open.
pub async fn probe_file(file_path: &str) -> Result<ServerInfo, PyroError> {
    let start = Instant::now();
    let path = file_path.trim().to_string();
    blocking(move || {
        // Reading is enough to test it, and works while other programs read it.
        let database = open_database(&path, false, true)?;
        server_info(&database, &path, start)
    })
    .await
}

/// Creates a new, empty database file. Never overwrites an existing file.
pub async fn create_database_file(file_path: &str) -> Result<(), PyroError> {
    let path = file_path.trim().to_string();
    blocking(move || {
        if Path::new(&path).exists() {
            return Err(PyroError::InvalidOperation(crate::tr!(
                "db.sqlite.connect.__1",
                file_path = path
            )));
        }
        open_database(&path, true, false).map(drop)
    })
    .await
}

fn server_info(
    database: &Database,
    file_path: &str,
    start: Instant,
) -> Result<ServerInfo, PyroError> {
    let version = database
        .connection()
        .and_then(|conn| text_cell(&conn, "SELECT version()"))
        .map_err(|error| PyroError::Database(error_text(error)))?;
    Ok(ServerInfo {
        version: format!("DuckDB {}", version.trim_start_matches('v')),
        current_user: file_name(file_path),
        current_database: Some("main".into()),
        ping_ms: start.elapsed().as_millis() as u64,
        warnings: Vec::new(),
    })
}
