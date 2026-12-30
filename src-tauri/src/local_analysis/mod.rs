//! "Local analysis": SQL over CSV, Parquet and JSON files and over copies of
//! tables, in a DuckDB database inside the app. It is not one more engine: the
//! tables come through the connections PyroStudio already has, so it works with
//! every engine and transport, and the server only answers one `SELECT`.
//!
//! The analysis lives in a private scratch file until the user saves it as a
//! local copy, a `.duckdb` file that holds the data and where it came from.

pub mod commands;
mod engine;
mod files;
mod import;
pub mod parquet;
#[cfg(test)]
mod tests;

use duckdb::{Connection, InterruptHandle};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use crate::db::backend::RowStream;
use crate::db::duckdb::connect::{claim_file, FileClaim};
use crate::db::engine::DbEngine;
use crate::db::models::{ConnectionConfig, QueryExecutionResult};
use engine::{count_cell, error_text, path_literal, quote_ident, quote_text, read_rows};

/// Schema of the analysis file with what PyroStudio knows about each source.
const META_SCHEMA: &str = "_pyro";
const DATABASE_FILE: &str = "analysis.duckdb";
const CANCEL_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// Lets the interface stop what is running, be it reading rows or DuckDB itself.
#[derive(Default)]
pub struct Cancellation {
    flag: AtomicBool,
    interrupt: Mutex<Option<Arc<InterruptHandle>>>,
}

impl Cancellation {
    pub fn is_requested(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }

    /// Ends when a cancellation is asked for.
    pub async fn requested(&self) {
        while !self.is_requested() {
            tokio::time::sleep(CANCEL_POLL).await;
        }
    }

    pub fn request(&self) {
        self.flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.interrupt.lock().ok().and_then(|h| h.clone()) {
            handle.interrupt();
        }
    }

    fn reset(&self) {
        self.flag.store(false, Ordering::Relaxed);
    }

    fn watch(&self, conn: Option<&Connection>) {
        if let Ok(mut interrupt) = self.interrupt.lock() {
            *interrupt = conn.map(Connection::interrupt_handle);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    File,
    Table,
    Query,
}

/// Where a source came from: enough to show it and to bring it again. It is saved
/// in the local copy, so it holds no address, user or password.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub kind: SourceKind,
    /// Milliseconds since 1970, when the data was read.
    pub taken_at: i64,
    #[serde(default)]
    pub rows: Option<u64>,
    #[serde(default)]
    pub file: Option<String>,
    /// Every column of the file as text.
    #[serde(default)]
    pub as_text: bool,
    #[serde(default)]
    pub connection: Option<String>,
    /// Tells whether the open connection is the same one, without saying which.
    #[serde(default)]
    pub connection_key: Option<String>,
    #[serde(default)]
    pub engine: Option<DbEngine>,
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub table: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub filter: Option<String>,
    /// Date columns whose `0000-00-00` values were left empty.
    #[serde(default)]
    pub zero_dates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SourceColumn {
    pub name: String,
    pub data_type: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub name: String,
    pub columns: Vec<SourceColumn>,
    /// Read from the file on every query, instead of copied.
    pub live: bool,
    /// `None` for a table the user created with SQL.
    pub origin: Option<Origin>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisState {
    /// File of the local copy, when it was saved or opened from one.
    pub path: Option<String>,
    pub sources: Vec<Source>,
}

/// Rows to bring from a connection, already being read.
pub struct Incoming {
    pub rows: RowStream,
    pub engine: DbEngine,
    /// Declared type of each column, when they are the ones of a table.
    pub declared: Vec<(String, String)>,
}

struct Open {
    conn: Connection,
    path: PathBuf,
    /// Of the file the user chose; `None` while it is the scratch one.
    claim: Option<FileClaim>,
    /// Files the SQL of this analysis can read.
    files: Vec<PathBuf>,
}

pub struct LocalAnalysis {
    root: PathBuf,
    scratch: PathBuf,
    open: Mutex<Option<Open>>,
    pub cancellation: Cancellation,
}

/// Identifies a server and database without revealing them.
pub fn connection_key(config: &ConnectionConfig) -> String {
    let url = config
        .tunnel
        .as_ref()
        .filter(|tunnel| tunnel.enabled)
        .map(|tunnel| tunnel.url.as_str())
        .unwrap_or("");
    let text = format!(
        "{:?}|{}|{}|{}|{}",
        config.engine,
        config.host,
        config.port,
        config.file_path.as_deref().unwrap_or(""),
        url
    );
    Sha256::digest(text.as_bytes())
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn default_root() -> PathBuf {
    // Not the temporary folder: on Linux it can live in memory.
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("pyrostudio-analysis")
}

impl LocalAnalysis {
    pub fn new(root: PathBuf) -> Self {
        Self {
            scratch: root.join(std::process::id().to_string()),
            root,
            open: Mutex::new(None),
            cancellation: Cancellation::default(),
        }
    }

    /// One operation at a time: another one is told to wait instead of queueing.
    fn lock(&self) -> Result<MutexGuard<'_, Option<Open>>, String> {
        match self.open.try_lock() {
            Ok(guard) => {
                self.cancellation.reset();
                Ok(guard)
            }
            Err(TryLockError::Poisoned(poisoned)) => {
                self.cancellation.reset();
                Ok(poisoned.into_inner())
            }
            Err(TryLockError::WouldBlock) => Err(crate::tr!("localAnalysis.busy")),
        }
    }

    /// Forgets an old cancellation before work that starts outside of [`Self::lock`],
    /// unless the analysis is busy: then it is meant for what is running.
    pub fn expect_work(&self) {
        drop(self.lock());
    }

    /// Folder for what DuckDB writes on its way to a file of the user.
    fn outbox(&self) -> PathBuf {
        self.scratch.join("out")
    }

    fn prepare_scratch(&self) -> Result<(), String> {
        std::fs::create_dir_all(self.outbox())
            .map_err(|error| crate::tr!("localAnalysis.fileError", error = error))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // It holds copies of the user's data.
            let _ = std::fs::set_permissions(&self.scratch, std::fs::Permissions::from_mode(0o700));
        }
        Ok(())
    }

    fn connect(&self, path: &Path, files: &[PathBuf]) -> Result<Connection, String> {
        self.prepare_scratch()?;
        let allowed: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
        let conn = engine::open(path, &allowed, &self.outbox()).map_err(error_text)?;
        self.cancellation.watch(Some(&conn));
        Ok(conn)
    }

    /// The analysis in use, or a new empty one.
    fn ensure<'a>(&self, slot: &'a mut Option<Open>) -> Result<&'a mut Open, String> {
        if slot.is_none() {
            let _ = std::fs::remove_dir_all(&self.scratch);
            let path = self.scratch.join(DATABASE_FILE);
            *slot = Some(Open {
                conn: self.connect(&path, &[])?,
                path,
                claim: None,
                files: Vec::new(),
            });
        }
        slot.as_mut()
            .ok_or_else(|| crate::tr!("localAnalysis.busy"))
    }

    /// Opens the same database again with more files within reach: DuckDB does not
    /// let anyone widen the list once it is locked.
    fn allow_files(&self, slot: &mut Option<Open>, more: &[PathBuf]) -> Result<(), String> {
        self.ensure(slot)?;
        let Some(current) = slot.take() else {
            return Ok(());
        };
        let Open {
            conn,
            path,
            claim,
            mut files,
        } = current;
        let before = files.clone();
        for file in more {
            if !files.contains(file) {
                files.push(file.clone());
            }
        }
        self.cancellation.watch(None);
        drop(conn);
        let conn = match self.connect(&path, &files) {
            Ok(conn) => conn,
            Err(error) => {
                // The analysis stays open as it was.
                let conn = self.connect(&path, &before)?;
                *slot = Some(Open {
                    conn,
                    path,
                    claim,
                    files: before,
                });
                return Err(error);
            }
        };
        *slot = Some(Open {
            conn,
            path,
            claim,
            files,
        });
        Ok(())
    }

    pub fn state(&self) -> Result<AnalysisState, String> {
        self.lock()?.as_ref().map_or_else(
            || Ok(AnalysisState::default()),
            |open| open.state().map_err(error_text),
        )
    }

    /// Adds files as sources; returns their names, in order.
    pub fn add_files(&self, paths: &[PathBuf], as_text: bool) -> Result<Vec<String>, String> {
        let mut slot = self.lock()?;
        self.ensure(&mut slot)?;
        let mut names = Vec::new();
        for path in paths {
            let open = self.ensure(&mut slot)?;
            let name = open.free_name(&files::stem(path)).map_err(error_text)?;
            self.put_file(&mut slot, &name, path, as_text)
                .map_err(|error| self.explain(error))
                .map_err(|error| {
                    let file = path.file_name().unwrap_or_default().to_string_lossy();
                    crate::tr!("localAnalysis.addFileError", file = file, error = error)
                })?;
            names.push(name);
        }
        Ok(names)
    }

    fn put_file(
        &self,
        slot: &mut Option<Open>,
        name: &str,
        path: &Path,
        as_text: bool,
    ) -> Result<(), String> {
        let readable = files::readable(path, &self.scratch, &safe_file_name(name))?;
        self.allow_files(slot, std::slice::from_ref(&readable))?;
        let open = self.ensure(slot)?;
        let relation = files::relation(&open.conn, &readable, as_text)?;
        let target = quote_ident(name);
        // A local copy has to work without the file; otherwise there is no need to
        // duplicate it.
        let kind = if open.is_saved() { "TABLE" } else { "VIEW" };
        // All or nothing: a damaged file must not take the previous data with it.
        open.conn
            .execute_batch("BEGIN TRANSACTION")
            .map_err(error_text)?;
        let replaced = (|| {
            open.drop_relation(name)?;
            open.conn.execute_batch(&format!(
                "CREATE {kind} main.{target} AS SELECT * FROM {relation}"
            ))?;
            let rows = if open.is_saved() {
                Some(open.rows_of(name)?)
            } else {
                None
            };
            open.remember(
                name,
                &Origin {
                    kind: SourceKind::File,
                    taken_at: chrono::Utc::now().timestamp_millis(),
                    rows,
                    file: Some(path.to_string_lossy().to_string()),
                    as_text,
                    connection: None,
                    connection_key: None,
                    engine: None,
                    database: None,
                    table: None,
                    query: None,
                    columns: Vec::new(),
                    filter: None,
                    zero_dates: Vec::new(),
                },
            )?;
            open.conn.execute_batch("COMMIT")
        })();
        if replaced.is_err() {
            let _ = open.conn.execute_batch("ROLLBACK");
        }
        replaced.map_err(error_text)
    }

    /// Reads a file again, or another one in its place.
    pub fn refresh_file(&self, name: &str, path: &Path) -> Result<(), String> {
        let mut slot = self.lock()?;
        let open = self.ensure(&mut slot)?;
        let as_text = open
            .origin(name)
            .map_err(error_text)?
            .is_some_and(|origin| origin.as_text);
        self.put_file(&mut slot, name, path, as_text)
            .map_err(|error| self.explain(error))
    }

    /// Copies the rows into a table. With `replace`, the one with that name is only
    /// replaced once every row has arrived.
    pub fn import(
        &self,
        name: &str,
        replace: bool,
        incoming: Incoming,
        mut origin: Origin,
        runtime: &tokio::runtime::Handle,
        progress: &dyn Fn(u64),
    ) -> Result<String, String> {
        let mut slot = self.lock()?;
        let open = self.ensure(&mut slot)?;
        let name = if replace {
            name.to_string()
        } else {
            open.free_name(name).map_err(error_text)?
        };
        let result = (|| {
            let staged = import::stage(
                &open.conn,
                incoming.rows,
                runtime,
                &self.cancellation,
                progress,
            )?;
            let typed =
                import::typed_select(&open.conn, &staged, incoming.engine, &incoming.declared)?;
            open.conn
                .execute_batch(&format!(
                    "CREATE OR REPLACE TABLE main.{} AS {}",
                    quote_ident(&name),
                    typed.select
                ))
                .map_err(error_text)?;
            origin.rows = Some(staged.rows);
            origin.zero_dates = typed.zero_dates;
            open.remember(&name, &origin).map_err(error_text)
        })();
        import::drop_staging(&open.conn);
        if open.is_saved() {
            let _ = open.conn.execute_batch("CHECKPOINT");
        }
        result.map_err(|error| self.explain(error))?;
        Ok(name)
    }

    pub fn origin(&self, name: &str) -> Result<Option<Origin>, String> {
        self.lock()?
            .as_ref()
            .map_or(Ok(None), |open| open.origin(name).map_err(error_text))
    }

    pub fn remove(&self, name: &str) -> Result<(), String> {
        let slot = self.lock()?;
        let Some(open) = slot.as_ref() else {
            return Ok(());
        };
        open.drop_relation(name).map_err(error_text)?;
        open.forget(name).map_err(error_text)
    }

    pub fn query(&self, sql: &str) -> Result<QueryExecutionResult, String> {
        let mut slot = self.lock()?;
        let open = self.ensure(&mut slot)?;
        engine::run_script(&open.conn, sql).map_err(|error| self.explain(error))
    }

    /// Writes every row of one query to a Parquet or CSV file.
    pub fn export(&self, sql: &str, target: &Path) -> Result<u64, String> {
        let sql = engine::single_query(sql)?;
        let mut slot = self.lock()?;
        let open = self.ensure(&mut slot)?;
        parquet::copy_query(&open.conn, &sql, &self.outbox(), target)
            .map_err(|error| self.explain(error))
    }

    /// Saves everything in `target` and goes on working there. The files become
    /// tables, so the copy needs nothing else.
    pub fn save(&self, target: &Path) -> Result<(), String> {
        let mut slot = self.lock()?;
        let open = self.ensure(&mut slot)?;
        if same_file(&open.path, target) {
            return Err(crate::tr!("localAnalysis.sameFile"));
        }
        let claim = claim_file(target)?;
        let draft = self.outbox().join("copy.duckdb");
        let _ = std::fs::remove_file(&draft);
        let result = open.copy_into(&draft).map_err(error_text);
        let _ = open
            .conn
            .execute_batch("DETACH DATABASE IF EXISTS pyro_copy");
        if let Err(error) = result {
            let _ = std::fs::remove_file(&draft);
            return Err(self.explain(error));
        }
        parquet::place(&draft, target, &[])?;
        self.replace_with(&mut slot, target, claim)
    }

    /// Opens a local copy (or any DuckDB database) in place of the current analysis.
    pub fn open_copy(&self, path: &Path) -> Result<(), String> {
        let mut slot = self.lock()?;
        if slot
            .as_ref()
            .is_some_and(|open| same_file(&open.path, path))
        {
            return Ok(());
        }
        let claim = claim_file(path)?;
        // DuckDB would create a missing file.
        std::fs::File::open(path)
            .map_err(|error| crate::tr!("localAnalysis.fileError", error = error))?;
        self.replace_with(&mut slot, path, claim)
    }

    fn replace_with(
        &self,
        slot: &mut Option<Open>,
        path: &Path,
        claim: FileClaim,
    ) -> Result<(), String> {
        // Opened before letting go of the current one: if it fails, nothing is lost.
        let conn = engine::open(path, &[], &self.outbox())
            .map_err(|error| crate::tr!("localAnalysis.openError", error = error_text(error)))?;
        let previous = slot.take();
        self.cancellation.watch(Some(&conn));
        *slot = Some(Open {
            conn,
            path: path.to_path_buf(),
            claim: Some(claim),
            files: Vec::new(),
        });
        if let Some(previous) = previous {
            let was_scratch = previous.claim.is_none();
            drop(previous);
            if was_scratch {
                self.remove_scratch_database();
            }
        }
        Ok(())
    }

    fn remove_scratch_database(&self) {
        let _ = std::fs::remove_dir_all(&self.scratch);
        let _ = self.prepare_scratch();
    }

    /// Lets go of the analysis. A local copy stays in its file; the rest is erased.
    pub fn close(&self) -> Result<(), String> {
        let mut slot = self.lock()?;
        self.cancellation.watch(None);
        *slot = None;
        let _ = std::fs::remove_dir_all(&self.scratch);
        Ok(())
    }

    /// Erases what a previous run left behind when it did not end well. The file of
    /// another PyroStudio still open is locked, so it is left alone.
    pub fn clean_orphans(&self) {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return;
        };
        for folder in entries.flatten().map(|entry| entry.path()) {
            if folder == self.scratch {
                continue;
            }
            let database = folder.join(DATABASE_FILE);
            if !database.exists() || Connection::open(&database).is_ok() {
                let _ = std::fs::remove_dir_all(&folder);
            }
        }
    }

    /// The interruption of DuckDB, in the words of the interface.
    fn explain(&self, error: String) -> String {
        if self.cancellation.is_requested() {
            crate::tr!("localAnalysis.cancelled")
        } else {
            error
        }
    }
}

impl Open {
    fn is_saved(&self) -> bool {
        self.claim.is_some()
    }

    fn has_meta(&self) -> duckdb::Result<bool> {
        Ok(count_cell(
            &self.conn,
            &format!(
                "SELECT count(*) FROM duckdb_tables() WHERE database_name = current_database() \
                 AND schema_name = '{META_SCHEMA}' AND table_name = 'sources'"
            ),
        )? > 0)
    }

    fn origins(&self) -> duckdb::Result<Vec<(String, Origin)>> {
        if !self.has_meta()? {
            return Ok(Vec::new());
        }
        let (_, rows) = read_rows(
            &self.conn,
            &format!("SELECT name, origin FROM {META_SCHEMA}.sources"),
        )?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                Some((
                    row.first()?.as_str()?.to_string(),
                    serde_json::from_str(row.get(1)?.as_str()?).ok()?,
                ))
            })
            .collect())
    }

    fn origin(&self, name: &str) -> duckdb::Result<Option<Origin>> {
        Ok(self
            .origins()?
            .into_iter()
            .find(|(source, _)| source == name)
            .map(|(_, origin)| origin))
    }

    fn remember(&self, name: &str, origin: &Origin) -> duckdb::Result<()> {
        let text = serde_json::to_string(origin).unwrap_or_default();
        self.conn.execute_batch(&format!(
            "CREATE SCHEMA IF NOT EXISTS {META_SCHEMA}; \
             CREATE TABLE IF NOT EXISTS {META_SCHEMA}.sources (name VARCHAR, origin VARCHAR);"
        ))?;
        self.forget(name)?;
        self.conn.execute(
            &format!("INSERT INTO {META_SCHEMA}.sources VALUES (?, ?)"),
            [name, &text],
        )?;
        Ok(())
    }

    fn forget(&self, name: &str) -> duckdb::Result<()> {
        if self.has_meta()? {
            self.conn.execute(
                &format!("DELETE FROM {META_SCHEMA}.sources WHERE name = ?"),
                [name],
            )?;
        }
        Ok(())
    }

    /// Tables and views of the analysis, and whether each one is a view.
    fn relations(&self) -> duckdb::Result<Vec<(String, bool)>> {
        let (_, rows) = read_rows(
            &self.conn,
            "SELECT table_name, table_type = 'VIEW' FROM information_schema.tables \
             WHERE table_catalog = current_database() AND table_schema = 'main' \
             ORDER BY lower(table_name)",
        )?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                Some((
                    row.first()?.as_str()?.to_string(),
                    row.get(1)?.as_bool().unwrap_or(false),
                ))
            })
            .collect())
    }

    fn state(&self) -> duckdb::Result<AnalysisState> {
        let origins = self.origins()?;
        let (_, columns) = read_rows(
            &self.conn,
            "SELECT table_name, column_name, data_type FROM information_schema.columns \
             WHERE table_catalog = current_database() AND table_schema = 'main' \
             ORDER BY table_name, ordinal_position",
        )?;
        let text = |row: &[serde_json::Value], index: usize| {
            row.get(index)
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let sources = self
            .relations()?
            .into_iter()
            .map(|(name, live)| Source {
                columns: columns
                    .iter()
                    .filter(|row| text(row, 0) == name)
                    .map(|row| SourceColumn {
                        name: text(row, 1),
                        data_type: text(row, 2),
                    })
                    .collect(),
                origin: origins
                    .iter()
                    .find(|(source, _)| *source == name)
                    .map(|(_, origin)| origin.clone()),
                live,
                name,
            })
            .collect();
        Ok(AnalysisState {
            path: self
                .is_saved()
                .then(|| self.path.to_string_lossy().to_string()),
            sources,
        })
    }

    fn free_name(&self, wanted: &str) -> duckdb::Result<String> {
        let taken: Vec<String> = self
            .relations()?
            .into_iter()
            .map(|(name, _)| name.to_lowercase())
            .collect();
        let base = source_name(wanted);
        let mut name = base.clone();
        let mut number = 2;
        while taken.contains(&name.to_lowercase()) {
            name = format!("{base}_{number}");
            number += 1;
        }
        Ok(name)
    }

    fn drop_relation(&self, name: &str) -> duckdb::Result<()> {
        let kind = self
            .relations()?
            .into_iter()
            .find(|(relation, _)| relation == name)
            .map(|(_, is_view)| if is_view { "VIEW" } else { "TABLE" });
        match kind {
            Some(kind) => self
                .conn
                .execute_batch(&format!("DROP {kind} main.{}", quote_ident(name))),
            None => Ok(()),
        }
    }

    fn rows_of(&self, name: &str) -> duckdb::Result<u64> {
        count_cell(
            &self.conn,
            &format!("SELECT count(*) FROM main.{}", quote_ident(name)),
        )
        .map(|rows| rows.unsigned_abs())
    }

    fn copy_into(&self, draft: &Path) -> duckdb::Result<()> {
        self.conn
            .execute_batch(&format!("ATTACH {} AS pyro_copy", path_literal(draft)))?;
        self.conn.execute_batch(&format!(
            "CREATE SCHEMA pyro_copy.{META_SCHEMA}; \
             CREATE TABLE pyro_copy.{META_SCHEMA}.sources (name VARCHAR, origin VARCHAR);"
        ))?;
        let origins = self.origins()?;
        for (name, _) in self.relations()? {
            let target = quote_ident(&name);
            self.conn.execute_batch(&format!(
                "CREATE TABLE pyro_copy.main.{target} AS SELECT * FROM main.{target}"
            ))?;
            let Some((_, origin)) = origins.iter().find(|(source, _)| *source == name) else {
                continue;
            };
            let mut origin = origin.clone();
            origin.rows = Some(
                count_cell(
                    &self.conn,
                    &format!("SELECT count(*) FROM pyro_copy.main.{target}"),
                )?
                .unsigned_abs(),
            );
            if origin.kind == SourceKind::File {
                origin.taken_at = chrono::Utc::now().timestamp_millis();
            }
            self.conn.execute_batch(&format!(
                "INSERT INTO pyro_copy.{META_SCHEMA}.sources VALUES ({}, {})",
                quote_text(&name),
                quote_text(&serde_json::to_string(&origin).unwrap_or_default())
            ))?;
        }
        self.conn.execute_batch("DETACH pyro_copy")
    }
}

/// Name that can be written in SQL without quotes in most cases.
fn source_name(wanted: &str) -> String {
    let clean: String = wanted
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .take(60)
        .collect();
    let clean = clean.trim_matches('_');
    if clean.is_empty() {
        crate::tr!("localAnalysis.defaultName")
    } else if clean.starts_with(|c: char| c.is_numeric()) {
        format!("t_{clean}")
    } else {
        clean.to_string()
    }
}

/// ASCII name for a scratch file, whatever the source is called.
fn safe_file_name(name: &str) -> String {
    Sha256::digest(name.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}
