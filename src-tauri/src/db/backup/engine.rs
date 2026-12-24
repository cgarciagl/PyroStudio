use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::manifest::{
    BackupManifest, BackupStatus, BackupType, ChunkManifest, CompressionFormat, TableBackupManifest,
};
use super::restore::resolve_contained_path;
use super::verify::calculate_file_sha256;
use crate::db::backend::{DatabaseBackend, PinnedSession};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::routine::list_routines;
use crate::db::sql_dump::{
    build_chunk_query_with_select, extract_key, format_sql_value_typed, is_binary_column_type,
};
use crate::db::sql_utils::{qualify_table, quote_ident_mysql, sql_string_literal};
use crate::db::table::{get_table_primary_key, list_tables};
use crate::db::trigger::list_triggers;
use futures_util::future::BoxFuture;
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};

/// Custom writer that calculates SHA-256 and counts total bytes written.
pub(crate) struct CountingHashWriter<W: Write> {
    inner: W,
    hasher: Sha256,
    bytes_written: u64,
}

impl<W: Write> CountingHashWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            bytes_written: 0,
        }
    }

    fn finalize(self) -> (String, u64) {
        let hash = format!("{:x}", self.hasher.finalize());
        (hash, self.bytes_written)
    }
}

impl<W: Write> Write for CountingHashWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.bytes_written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

pub(crate) const DEFAULT_ZSTD_LEVEL: i32 = 3;

/// Dynamic compressor for writing chunk streams to disk.
pub(crate) enum ChunkEncoder {
    Zstd(zstd::Encoder<'static, CountingHashWriter<BufWriter<File>>>),
    Gzip(flate2::write::GzEncoder<CountingHashWriter<BufWriter<File>>>),
    Plain(CountingHashWriter<BufWriter<File>>),
}

impl ChunkEncoder {
    pub(crate) fn create(
        path: &Path,
        compression: CompressionFormat,
        zstd_level: i32,
    ) -> Result<Self, PyroError> {
        let file = File::create(path).map_err(|e| {
            PyroError::Io(crate::tr!(
                "common.db_sql_dump___1",
                path = format!("{:?}", path),
                e = e
            ))
        })?;
        let counting = CountingHashWriter::new(BufWriter::with_capacity(128 * 1024, file));

        match compression {
            CompressionFormat::Zstd => {
                let encoder = zstd::Encoder::new(counting, zstd_level)
                    .map_err(|e| PyroError::Io(crate::tr!("db.backup.zstdInitError", e = e)))?;
                Ok(Self::Zstd(encoder))
            }
            CompressionFormat::Gzip => {
                let encoder =
                    flate2::write::GzEncoder::new(counting, flate2::Compression::default());
                Ok(Self::Gzip(encoder))
            }
            CompressionFormat::None => Ok(Self::Plain(counting)),
        }
    }

    pub(crate) fn write_all(&mut self, buf: &[u8]) -> Result<(), PyroError> {
        match self {
            Self::Zstd(enc) => enc
                .write_all(buf)
                .map_err(|e| PyroError::Io(crate::tr!("db.backup.zstdChunkWriteError", e = e)))?,
            Self::Gzip(enc) => enc
                .write_all(buf)
                .map_err(|e| PyroError::Io(crate::tr!("db.backup.gzipChunkWriteError", e = e)))?,
            Self::Plain(enc) => enc
                .write_all(buf)
                .map_err(|e| PyroError::Io(crate::tr!("db.backup.chunkWriteError", e = e)))?,
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<(String, u64), PyroError> {
        match self {
            Self::Zstd(enc) => {
                let counting = enc
                    .finish()
                    .map_err(|e| PyroError::Io(crate::tr!("db.backup.engine.__2", e = e)))?;
                Ok(counting.finalize())
            }
            Self::Gzip(enc) => {
                let counting = enc
                    .finish()
                    .map_err(|e| PyroError::Io(crate::tr!("db.backup.engine.__3", e = e)))?;
                Ok(counting.finalize())
            }
            Self::Plain(mut enc) => {
                enc.flush()
                    .map_err(|e| PyroError::Io(crate::tr!("db.backup.engine._b1", e = e)))?;
                Ok(enc.finalize())
            }
        }
    }
}

/// Dedicated connection wrapper for snapshot queries.
struct DedicatedBackend<'a> {
    session: tokio::sync::Mutex<&'a mut dyn PinnedSession>,
    engine: DbEngine,
}

impl<'a> DatabaseBackend for DedicatedBackend<'a> {
    fn engine(&self) -> DbEngine {
        self.engine
    }

    fn execute_query<'b>(
        &'b self,
        sql: &'b str,
        database: Option<&'b str>,
    ) -> BoxFuture<'b, Result<crate::db::models::QueryExecutionResult, PyroError>> {
        async move {
            let mut session = self.session.lock().await;
            session.query(sql, database).await
        }
        .boxed()
    }

    fn update_cell<'b>(
        &'b self,
        _req: &'b crate::db::models::CellUpdateRequest,
    ) -> BoxFuture<'b, Result<(), PyroError>> {
        async move {
            Err(PyroError::ReadOnlyConnection(
                crate::tr!("db.backup.engine.__4").into(),
            ))
        }
        .boxed()
    }

    fn delete_row<'b>(
        &'b self,
        _req: &'b crate::db::models::DeleteRowRequest,
    ) -> BoxFuture<'b, Result<(), PyroError>> {
        async move {
            Err(PyroError::ReadOnlyConnection(
                crate::tr!("db.backup.engine.__4").into(),
            ))
        }
        .boxed()
    }

    fn execute_transaction<'b>(
        &'b self,
        _statements: &'b [String],
        _database: Option<&'b str>,
    ) -> BoxFuture<'b, Result<usize, PyroError>> {
        async move {
            Err(PyroError::ReadOnlyConnection(
                crate::tr!("db.backup.engine.__4").into(),
            ))
        }
        .boxed()
    }

    fn close<'b>(&'b self) -> BoxFuture<'b, ()> {
        async move {}.boxed()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupOptions {
    pub database: String,
    pub tables: Option<Vec<String>>,
    pub output_dir: PathBuf,
    pub compression: CompressionFormat,
    /// Rows per chunk file. A chunk is also closed at 64 MB, whatever its rows.
    #[serde(default)]
    pub chunk_size_rows: Option<u64>,
    #[serde(default = "default_true")]
    pub include_views: bool,
    pub include_routines: bool,
    pub include_triggers: bool,
    pub backup_type: Option<BackupType>,
    pub base_backup_dir: Option<PathBuf>,
    #[serde(default)]
    pub include_replication_coordinates: Option<bool>,
    /// Table definitions and objects, without rows.
    #[serde(default)]
    pub structure_only: bool,
    #[serde(default)]
    pub zstd_level: Option<i32>,
    /// Set by the service for copies the user starts (see `BackupManifest::manual`).
    #[serde(skip)]
    pub manual: bool,
}

fn default_true() -> bool {
    true
}

/// New folder for one copy inside the folder the user chose. Writing straight into
/// it would resume (and so return) the previous copy, or replace its manifest.
pub fn new_copy_dir(parent: &Path, database: &str, kind: &str) -> PathBuf {
    let name = format!(
        "{}_{kind}_{}",
        safe_table_file_stem(database),
        chrono::Local::now().format("%Y%m%d_%H%M%S")
    );
    let mut dir = parent.join(&name);
    let mut n = 2;
    while dir.exists() {
        dir = parent.join(format!("{name}_{n}"));
        n += 1;
    }
    dir
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupSummary {
    /// Full backup a differential depends on.
    pub base_backup_dir: Option<String>,
    pub backup_id: String,
    pub directory: String,
    pub database: String,
    pub total_tables: usize,
    pub total_views: usize,
    pub total_chunks: usize,
    pub total_rows: u64,
    pub total_uncompressed_bytes: u64,
    pub total_compressed_bytes: u64,
    pub compression: CompressionFormat,
    pub duration_ms: u64,
    /// Every table was read from one transaction snapshot.
    pub consistent_snapshot: bool,
    pub non_transactional_tables: Vec<String>,
    pub binlog_coordinates: Option<String>,
    pub warnings: Vec<String>,
    pub manifest_file: String,
}

/// Atomically writes `manifest.json` using a temporary file.
pub fn save_manifest(dir: &Path, manifest: &BackupManifest) -> Result<(), PyroError> {
    let tmp_path = dir.join("manifest.json.tmp");
    let final_path = dir.join("manifest.json");

    let json = serde_json::to_string_pretty(manifest).map_err(|e| {
        PyroError::InvalidOperation(crate::tr!("db.backup.manifestSerializeError", e = e))
    })?;

    std::fs::write(&tmp_path, json)
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.engine.__5", e = e)))?;

    std::fs::rename(&tmp_path, &final_path)
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.engine.__6", e = e)))?;

    Ok(())
}

/// Executes a high-performance, structured, consistent backup into `options.output_dir`.
///
/// The snapshot session is always released and, on any error, `manifest.json` is
/// marked `Failed` so retention can clean the directory (#43): the dump has many
/// early returns and used to leave the snapshot open and the manifest `InProgress`.
pub async fn execute_backup(
    backend: &dyn DatabaseBackend,
    options: BackupOptions,
) -> Result<BackupSummary, PyroError> {
    let start_time = Instant::now();
    let output_dir = options.output_dir.clone();

    // Open dedicated snapshot session
    let mut snapshot_session = backend.open_snapshot_session().await.ok();
    let consistent_snapshot = snapshot_session.is_some();
    let _fallback_slot = if snapshot_session.is_none() {
        backend.acquire_background_slot().await.ok()
    } else {
        None
    };
    let result = {
        let dedicated;
        let dump_backend: &dyn DatabaseBackend = if let Some(ref mut session) = snapshot_session {
            dedicated = DedicatedBackend {
                session: tokio::sync::Mutex::new(session.as_mut()),
                engine: backend.engine(),
            };
            &dedicated
        } else {
            backend
        };
        run_backup(dump_backend, options, start_time)
            .await
            .map(|summary| BackupSummary {
                consistent_snapshot,
                ..summary
            })
    };

    if let Some(session) = snapshot_session {
        session.release().await;
    }
    if let Err(error) = &result {
        mark_manifest_failed(&output_dir, error);
    }
    result
}

/// Marks an unfinished manifest as `Failed`, recording the error as a warning.
fn mark_manifest_failed(dir: &Path, error: &PyroError) {
    let Ok(text) = std::fs::read_to_string(dir.join("manifest.json")) else {
        return;
    };
    let Ok(mut manifest) = serde_json::from_str::<BackupManifest>(&text) else {
        return;
    };
    if !matches!(manifest.status, BackupStatus::InProgress) {
        return;
    }
    manifest.status = BackupStatus::Failed;
    manifest.error = Some(error.to_string());
    let _ = save_manifest(dir, &manifest);
}

async fn run_backup(
    dump_backend: &dyn DatabaseBackend,
    options: BackupOptions,
    start_time: Instant,
) -> Result<BackupSummary, PyroError> {
    let database = &options.database;
    let target_dir = &options.output_dir;

    std::fs::create_dir_all(target_dir).map_err(|e| {
        PyroError::Io(crate::tr!(
            "db.backup.engine.__7",
            target_dir = format!("{:?}", target_dir),
            e = e
        ))
    })?;

    let schema_dir = target_dir.join("schema");
    let data_dir = target_dir.join("data");
    std::fs::create_dir_all(&schema_dir).map_err(|e| {
        PyroError::Io(crate::tr!(
            "db.backup.engine._b2",
            schema_dir = format!("{:?}", schema_dir),
            e = e
        ))
    })?;
    std::fs::create_dir_all(&data_dir).map_err(|e| {
        PyroError::Io(crate::tr!(
            "db.backup.engine._b3",
            data_dir = format!("{:?}", data_dir),
            e = e
        ))
    })?;

    let req_backup_type = options.backup_type.clone().unwrap_or(BackupType::Full);
    let mut base_manifest: Option<BackupManifest> = None;
    if req_backup_type == BackupType::Differential {
        if let Some(ref base_dir) = options.base_backup_dir {
            let base_manifest_path = base_dir.join("manifest.json");
            if let Ok(content) = std::fs::read_to_string(&base_manifest_path) {
                if let Ok(m) = serde_json::from_str::<BackupManifest>(&content) {
                    base_manifest = Some(m);
                }
            }
        }
    }

    // Check for an existing in-progress manifest to support resume
    let manifest_path = target_dir.join("manifest.json");
    let mut manifest = if manifest_path.exists() {
        let content = std::fs::read_to_string(&manifest_path).unwrap_or_default();
        serde_json::from_str::<BackupManifest>(&content).unwrap_or_else(|_| {
            let id = format!("backup-{}", chrono::Utc::now().format("%Y%m%dT%H%M%S"));
            BackupManifest::new(
                id,
                req_backup_type.clone(),
                options.compression,
                "Unknown".to_string(),
                database.clone(),
            )
        })
    } else {
        let id = format!("backup-{}", chrono::Utc::now().format("%Y%m%dT%H%M%S"));
        BackupManifest::new(
            id,
            req_backup_type.clone(),
            options.compression,
            "Unknown".to_string(),
            database.clone(),
        )
    };

    manifest.backup_type = req_backup_type;
    manifest.manual = options.manual;
    if let Some(ref base) = base_manifest {
        manifest.base_backup_id = Some(base.backup_id.clone());
        manifest.base_backup_dir = options
            .base_backup_dir
            .as_ref()
            .map(|p| p.to_string_lossy().to_string());
    }

    manifest.compression = options.compression;
    manifest.status = BackupStatus::InProgress;
    save_manifest(target_dir, &manifest)?;

    // Query server version
    if let Ok(res) = dump_backend.execute_query("SELECT VERSION()", None).await {
        if let Some(v) = res
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(|val| val.as_str())
        {
            manifest.server_version = v.to_string();
        }
    }

    // Coordinates
    let include_coords = options.include_replication_coordinates.unwrap_or(false);
    let (coords, warn) = crate::db::sql_dump::detect_binlog_coordinates_atomic(
        dump_backend,
        &manifest.server_version,
        include_coords,
    )
    .await;
    if let Some(c) = coords {
        manifest.binlog_coordinates = Some(c.clone());
        if let Some(pos) = c.find("GTID: ") {
            let gtid_str = &c[pos + 6..];
            let gtid_val = gtid_str.split(';').next().unwrap_or("").trim();
            if !gtid_val.is_empty() {
                manifest.gtid = Some(gtid_val.to_string());
            }
        }
    }
    if let Some(w) = warn {
        manifest.warnings.push(w);
    }

    // List all tables
    let all_tables = list_tables(dump_backend, database).await?;
    let target_tables: Vec<_> = if let Some(ref sel) = options.tables {
        if sel.is_empty() {
            all_tables
        } else {
            all_tables
                .into_iter()
                .filter(|t| sel.iter().any(|s| s.eq_ignore_ascii_case(&t.name)))
                .collect()
        }
    } else {
        all_tables
    };

    let base_tables: Vec<_> = target_tables
        .iter()
        .filter(|t| t.table_type != "VIEW")
        .collect();
    let views: Vec<_> = target_tables
        .iter()
        .filter(|t| t.table_type == "VIEW" && options.include_views)
        .collect();

    manifest.total_tables = base_tables.len();
    manifest.total_views = views.len();

    // Check non-transactional engines
    let clean_db = sql_string_literal(dump_backend.engine().dialect(), database);
    let non_tx_query = format!(
        "SELECT TABLE_NAME, ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA = {clean_db} AND ENGINE IN ('MyISAM', 'Aria', 'MEMORY', 'CSV')"
    );
    if let Ok(res) = dump_backend
        .execute_query(&non_tx_query, Some(database))
        .await
    {
        for row in res.rows {
            if let (Some(t_name), Some(eng)) = (
                row.first().and_then(|v| v.as_str()),
                row.get(1).and_then(|v| v.as_str()),
            ) {
                if base_tables
                    .iter()
                    .any(|t| t.name.eq_ignore_ascii_case(t_name))
                {
                    manifest.non_transactional_tables.push(t_name.to_string());
                    manifest.warnings.push(crate::tr!(
                        "db.backup.engine._b4",
                        t_name = t_name,
                        eng = eng
                    ));
                }
            }
        }
    }

    // 1. Export Views, Routines, Triggers
    if !views.is_empty() {
        let views_file = "schema/views.sql";
        let mut views_sql = String::from("-- PyroStudio Views Dump\n\n");
        for v in &views {
            let qualified = qualify_table(Some(database), &v.name)?;
            if let Ok(res) = dump_backend
                .execute_query(&format!("SHOW CREATE VIEW {qualified}"), Some(database))
                .await
            {
                if let Some(ddl) = res
                    .rows
                    .first()
                    .and_then(|r| r.get(1))
                    .and_then(|val| val.as_str())
                {
                    views_sql.push_str(&format!(
                        "DROP VIEW IF EXISTS {};\n",
                        quote_ident_mysql(&v.name)
                    ));
                    views_sql.push_str(ddl);
                    views_sql.push_str(";\n\n");
                }
            }
        }
        std::fs::write(target_dir.join(views_file), views_sql)
            .map_err(|e| PyroError::Io(crate::tr!("db.backup.engine._b5", e = e)))?;
        manifest.views_file = Some(views_file.to_string());
    }

    if options.include_routines {
        let routines = list_routines(dump_backend, database, None)
            .await
            .unwrap_or_default();
        if !routines.is_empty() {
            let routines_file = "schema/routines.sql";
            let mut routines_sql = String::from("-- PyroStudio Stored Routines Dump\n\n");
            for r in routines {
                let show_sql = format!(
                    "SHOW CREATE {} {}.{}",
                    r.routine_type,
                    quote_ident_mysql(database),
                    quote_ident_mysql(&r.name)
                );
                if let Ok(res) = dump_backend.execute_query(&show_sql, Some(database)).await {
                    if let Some(ddl) = res
                        .rows
                        .first()
                        .and_then(|row| row.get(2))
                        .and_then(|v| v.as_str())
                    {
                        routines_sql.push_str(&format!(
                            "DROP {} IF EXISTS {};\nDELIMITER ;;\n",
                            r.routine_type,
                            quote_ident_mysql(&r.name)
                        ));
                        routines_sql.push_str(ddl);
                        routines_sql.push_str(" ;;\nDELIMITER ;\n\n");
                    }
                }
            }
            std::fs::write(target_dir.join(routines_file), routines_sql)
                .map_err(|e| PyroError::Io(crate::tr!("db.backup.routinesSaveError", e = e)))?;
            manifest.routines_file = Some(routines_file.to_string());
        }
    }

    if options.include_triggers {
        let triggers = list_triggers(dump_backend, database, None)
            .await
            .unwrap_or_default()
            .into_iter()
            // With chosen tables, the triggers of the others would fail to restore.
            .filter(|tr| {
                options.tables.as_ref().is_none_or(|sel| sel.is_empty())
                    || base_tables
                        .iter()
                        .any(|t| t.name.eq_ignore_ascii_case(&tr.table_name))
            })
            .collect::<Vec<_>>();
        if !triggers.is_empty() {
            let triggers_file = "schema/triggers.sql";
            let mut triggers_sql = String::from("-- PyroStudio Triggers Dump\n\n");
            for tr in triggers {
                let show_sql = format!(
                    "SHOW CREATE TRIGGER {}.{}",
                    quote_ident_mysql(database),
                    quote_ident_mysql(&tr.name)
                );
                if let Ok(res) = dump_backend.execute_query(&show_sql, Some(database)).await {
                    if let Some(ddl) = res
                        .rows
                        .first()
                        .and_then(|row| row.get(2))
                        .and_then(|v| v.as_str())
                    {
                        triggers_sql.push_str(&format!(
                            "DROP TRIGGER IF EXISTS {};\nDELIMITER ;;\n",
                            quote_ident_mysql(&tr.name)
                        ));
                        triggers_sql
                            .push_str(&crate::db::sql_utils::unqualify_trigger_ddl(ddl, database));
                        triggers_sql.push_str(" ;;\nDELIMITER ;\n\n");
                    }
                }
            }
            std::fs::write(target_dir.join(triggers_file), triggers_sql)
                .map_err(|e| PyroError::Io(crate::tr!("db.backup.triggersSaveError", e = e)))?;
            manifest.triggers_file = Some(triggers_file.to_string());
        }
    }

    let chunk_limit_bytes = 64 * 1024 * 1024;
    let chunk_limit_rows = options.chunk_size_rows.unwrap_or(u64::MAX).max(1);
    let zstd_level = options
        .zstd_level
        .unwrap_or(DEFAULT_ZSTD_LEVEL)
        .clamp(1, 19);
    let ext = options.compression.extension();

    // 2. Export each Base Table
    for tbl in base_tables {
        let qualified = qualify_table(Some(database), &tbl.name)?;
        let safe_stem = safe_table_file_stem(&tbl.name);

        // Find or create table entry in manifest
        let table_idx = match manifest
            .tables
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(&tbl.name))
        {
            Some(idx) => idx,
            None => {
                let schema_file = format!("schema/{safe_stem}.sql");
                let ddl_sql = format!("SHOW CREATE TABLE {qualified}");
                let ddl = match dump_backend.execute_query(&ddl_sql, Some(database)).await {
                    Ok(res) => res
                        .rows
                        .first()
                        .and_then(|row| row.get(1))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    Err(e) => {
                        return Err(PyroError::Database(crate::tr!(
                            "common.db_sql_dump___10",
                            name = tbl.name,
                            e = e
                        )));
                    }
                };
                let full_schema = format!(
                    "DROP TABLE IF EXISTS {};\n{ddl};\n",
                    quote_ident_mysql(&tbl.name)
                );
                let schema_path = resolve_contained_path(target_dir, &schema_file)?;
                std::fs::write(&schema_path, full_schema).map_err(|e| {
                    PyroError::Io(crate::tr!("db.backup.engine._b6", name = tbl.name, e = e))
                })?;
                let schema_sha256 = calculate_file_sha256(&schema_path)?;

                let entry = TableBackupManifest {
                    name: tbl.name.clone(),
                    table_type: tbl.table_type.clone(),
                    engine: None,
                    is_transactional: !manifest
                        .non_transactional_tables
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case(&tbl.name)),
                    schema_file,
                    schema_sha256,
                    total_rows: 0,
                    total_uncompressed_bytes: 0,
                    total_compressed_bytes: 0,
                    chunks: Vec::new(),
                    completed: false,
                    checksum: None,
                    is_differential_unchanged: false,
                };
                manifest.tables.push(entry);
                manifest.tables.len() - 1
            }
        };

        if manifest.tables[table_idx].completed {
            continue; // Table already finished in a previous run
        }

        // No checksum: a differential must not take these tables as already copied.
        if options.structure_only {
            manifest.tables[table_idx].completed = true;
            save_manifest(target_dir, &manifest)?;
            continue;
        }

        // Query CHECKSUM TABLE for integrity and differential checks
        let checksum_query = format!(
            "CHECKSUM TABLE {}.{}",
            quote_ident_mysql(database),
            quote_ident_mysql(&tbl.name)
        );
        let table_checksum = dump_backend
            .execute_query(&checksum_query, Some(database))
            .await
            .ok()
            .and_then(|res| res.rows.first().and_then(|row| row.get(1)).cloned())
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
            });

        manifest.tables[table_idx].checksum = table_checksum;

        // Differential optimization: if table checksum matches base backup, skip dumping data chunks
        if manifest.backup_type == BackupType::Differential {
            if let Some(ref base) = base_manifest {
                if let Some(base_tbl) = base
                    .tables
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(&tbl.name))
                {
                    if table_checksum.is_some() && table_checksum == base_tbl.checksum {
                        manifest.tables[table_idx].is_differential_unchanged = true;
                        manifest.tables[table_idx].chunks = base_tbl.chunks.clone();
                        manifest.tables[table_idx].total_rows = base_tbl.total_rows;
                        manifest.tables[table_idx].total_uncompressed_bytes =
                            base_tbl.total_uncompressed_bytes;
                        manifest.tables[table_idx].total_compressed_bytes =
                            base_tbl.total_compressed_bytes;
                        manifest.tables[table_idx].completed = true;
                        save_manifest(target_dir, &manifest)?;
                        continue;
                    }
                }
            }
        }

        // Columns for INSERT and SELECT (skip GENERATED columns which cannot be inserted)
        let columns_meta: Vec<_> =
            crate::db::table::get_table_columns(dump_backend, database, &tbl.name)
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|col| !crate::db::schema_design::is_generated_extra(&col.extra))
                .collect();
        let is_sqlite = dump_backend.engine() == DbEngine::Sqlite;

        let select_items: Vec<String> = columns_meta
            .iter()
            .map(|col| {
                let is_bin = is_binary_column_type(&col.data_type)
                    || is_binary_column_type(&col.column_type);
                if is_sqlite {
                    let q = format!("\"{}\"", col.name.replace('"', "\"\""));
                    if is_bin {
                        format!("hex({q}) AS {q}")
                    } else {
                        q
                    }
                } else {
                    let q = format!("`{}`", col.name.replace('`', "``"));
                    if is_bin {
                        format!("HEX({q}) AS {q}")
                    } else {
                        q
                    }
                }
            })
            .collect();
        let select_clause = if select_items.is_empty() {
            "*".to_string()
        } else {
            select_items.join(", ")
        };

        let col_names: Vec<String> = columns_meta
            .iter()
            .map(|col| {
                if is_sqlite {
                    format!("\"{}\"", col.name.replace('"', "\"\""))
                } else {
                    format!("`{}`", col.name.replace('`', "``"))
                }
            })
            .collect();

        let cols_clause = if !col_names.is_empty() {
            format!(" ({})", col_names.join(", "))
        } else {
            String::new()
        };

        let pk_columns = get_table_primary_key(dump_backend, database, &tbl.name)
            .await?
            .columns;
        let pk_types: Vec<&str> = pk_columns
            .iter()
            .map(|pk| {
                let pk_clean = pk.trim_matches(|ch| ch == '`' || ch == '"');
                columns_meta
                    .iter()
                    .find(|c| {
                        let c_clean = c.name.trim_matches(|ch| ch == '`' || ch == '"');
                        c_clean.eq_ignore_ascii_case(pk_clean)
                    })
                    .map(|c| {
                        if !c.data_type.is_empty() {
                            c.data_type.as_str()
                        } else {
                            c.column_type.as_str()
                        }
                    })
                    .unwrap_or("")
            })
            .collect();

        // Resume state from existing chunks
        let mut chunk_index = manifest.tables[table_idx].chunks.len() + 1;
        let mut last_key = manifest.tables[table_idx]
            .chunks
            .last()
            .and_then(|c| c.last_key.clone());
        let mut offset = manifest.tables[table_idx]
            .chunks
            .iter()
            .map(|c| c.rows as usize)
            .sum::<usize>();

        let query_batch_size = 2000;
        let mut current_encoder: Option<ChunkEncoder> = None;
        let mut current_chunk_rows = 0u64;
        let mut current_uncompressed_bytes = 0u64;
        let mut first_key: Option<Vec<serde_json::Value>> = None;
        let mut chunk_filename = String::new();
        let mut chunk_partial_path = PathBuf::new();
        let mut chunk_final_path = PathBuf::new();

        loop {
            let fetch_sql = build_chunk_query_with_select(
                &select_clause,
                &qualified,
                &pk_columns,
                &pk_types,
                columns_meta.len(),
                last_key.as_deref(),
                query_batch_size,
                offset,
            )?;

            let chunk_res = dump_backend
                .execute_query(&fetch_sql, Some(database))
                .await
                .map_err(|e| {
                    PyroError::Database(crate::tr!(
                        "db.backup.engine._b7",
                        name = tbl.name,
                        offset = offset,
                        e = e
                    ))
                })?;

            let rows_count = chunk_res.rows.len();
            if rows_count == 0 {
                // Done with table
                if let Some(mut encoder) = current_encoder.take() {
                    let quoted_tbl = quote_ident_mysql(&tbl.name);
                    let footer = format!(
                        "\n/*!40000 ALTER TABLE {quoted_tbl} ENABLE KEYS */;\nUNLOCK TABLES;\n"
                    );
                    encoder.write_all(footer.as_bytes())?;
                    current_uncompressed_bytes += footer.len() as u64;

                    let (sha256, compressed_bytes) = encoder.finish()?;
                    std::fs::rename(&chunk_partial_path, &chunk_final_path).map_err(|e| {
                        PyroError::Io(crate::tr!(
                            "db.backup.chunkRenameError",
                            chunk_final_path = format!("{:?}", chunk_final_path),
                            e = e
                        ))
                    })?;

                    manifest.tables[table_idx].chunks.push(ChunkManifest {
                        chunk_index,
                        file_name: chunk_filename,
                        first_key,
                        last_key: last_key.clone(),
                        rows: current_chunk_rows,
                        uncompressed_bytes: current_uncompressed_bytes,
                        compressed_bytes,
                        sha256,
                        completed: true,
                    });
                    manifest.tables[table_idx].total_rows += current_chunk_rows;
                    manifest.tables[table_idx].total_uncompressed_bytes +=
                        current_uncompressed_bytes;
                    manifest.tables[table_idx].total_compressed_bytes += compressed_bytes;
                    manifest.total_rows += current_chunk_rows;
                    manifest.total_uncompressed_bytes += current_uncompressed_bytes;
                    manifest.total_compressed_bytes += compressed_bytes;
                    save_manifest(target_dir, &manifest)?;
                }
                break;
            }

            // Extract last key
            if !pk_columns.is_empty() {
                if let Some(first_row) = chunk_res.rows.first() {
                    if first_key.is_none() {
                        first_key = Some(extract_key(&chunk_res.columns, first_row, &pk_columns)?);
                    }
                }
                if let Some(last_row) = chunk_res.rows.last() {
                    last_key = Some(extract_key(&chunk_res.columns, last_row, &pk_columns)?);
                }
            } else {
                offset += rows_count;
            }

            // Open chunk encoder if not open
            if current_encoder.is_none() {
                chunk_filename = format!("data/{safe_stem}.{:05}.{ext}", chunk_index);
                chunk_final_path = resolve_contained_path(target_dir, &chunk_filename)?;
                chunk_partial_path =
                    resolve_contained_path(target_dir, &format!("{chunk_filename}.partial"))?;
                let mut encoder =
                    ChunkEncoder::create(&chunk_partial_path, options.compression, zstd_level)?;

                // Chunk header
                let quoted_tbl = quote_ident_mysql(&tbl.name);
                let header = format!(
                    "-- Table: `{}` (Chunk {:05})\nLOCK TABLES {quoted_tbl} WRITE;\n/*!40000 ALTER TABLE {quoted_tbl} DISABLE KEYS */;\n",
                    tbl.name, chunk_index
                );
                encoder.write_all(header.as_bytes())?;
                current_uncompressed_bytes += header.len() as u64;
                current_encoder = Some(encoder);
                current_chunk_rows = 0;
            }

            // Build multi-row INSERTs in batches of 250 rows
            let mut insert_buffer = String::with_capacity(32 * 1024);
            let mut in_batch = 0usize;

            for row in chunk_res.rows {
                if in_batch == 0 {
                    let quoted_tbl = quote_ident_mysql(&tbl.name);
                    insert_buffer
                        .push_str(&format!("INSERT INTO {quoted_tbl}{cols_clause} VALUES\n"));
                } else {
                    insert_buffer.push_str(",\n");
                }

                let values: Vec<String> = row
                    .iter()
                    .enumerate()
                    .map(|(i, val)| {
                        let col_type = columns_meta
                            .get(i)
                            .map(|c| c.data_type.as_str())
                            .unwrap_or("");
                        format_sql_value_typed(val, col_type)
                    })
                    .collect();
                insert_buffer.push('(');
                insert_buffer.push_str(&values.join(", "));
                insert_buffer.push(')');

                in_batch += 1;
                current_chunk_rows += 1;

                if in_batch >= 250 {
                    insert_buffer.push_str(";\n");
                    if let Some(ref mut enc) = current_encoder {
                        enc.write_all(insert_buffer.as_bytes())?;
                        current_uncompressed_bytes += insert_buffer.len() as u64;
                    }
                    insert_buffer.clear();
                    in_batch = 0;
                }
            }

            if in_batch > 0 {
                insert_buffer.push_str(";\n");
                if let Some(ref mut enc) = current_encoder {
                    enc.write_all(insert_buffer.as_bytes())?;
                    current_uncompressed_bytes += insert_buffer.len() as u64;
                }
                insert_buffer.clear();
            }

            // Close the chunk once it reaches either limit
            if current_uncompressed_bytes >= chunk_limit_bytes
                || current_chunk_rows >= chunk_limit_rows
            {
                let footer = format!(
                    "/*!40000 ALTER TABLE {} ENABLE KEYS */;\nUNLOCK TABLES;\n",
                    quote_ident_mysql(&tbl.name)
                );
                if let Some(mut enc) = current_encoder.take() {
                    enc.write_all(footer.as_bytes())?;
                    current_uncompressed_bytes += footer.len() as u64;
                    let (sha256, compressed_bytes) = enc.finish()?;
                    std::fs::rename(&chunk_partial_path, &chunk_final_path).map_err(|e| {
                        PyroError::Io(crate::tr!(
                            "db.backup.chunkRenameError",
                            chunk_final_path = format!("{:?}", chunk_final_path),
                            e = e
                        ))
                    })?;

                    manifest.tables[table_idx].chunks.push(ChunkManifest {
                        chunk_index,
                        file_name: chunk_filename.clone(),
                        first_key: first_key.take(),
                        last_key: last_key.clone(),
                        rows: current_chunk_rows,
                        uncompressed_bytes: current_uncompressed_bytes,
                        compressed_bytes,
                        sha256,
                        completed: true,
                    });
                    manifest.tables[table_idx].total_rows += current_chunk_rows;
                    manifest.tables[table_idx].total_uncompressed_bytes +=
                        current_uncompressed_bytes;
                    manifest.tables[table_idx].total_compressed_bytes += compressed_bytes;
                    manifest.total_rows += current_chunk_rows;
                    manifest.total_uncompressed_bytes += current_uncompressed_bytes;
                    manifest.total_compressed_bytes += compressed_bytes;
                    save_manifest(target_dir, &manifest)?;

                    chunk_index += 1;
                    current_chunk_rows = 0;
                    current_uncompressed_bytes = 0;
                }
            }
        }

        manifest.tables[table_idx].completed = true;
        save_manifest(target_dir, &manifest)?;
    }

    // Finish backup
    manifest.status = BackupStatus::Completed;
    manifest.completed_at = Some(chrono::Utc::now().to_rfc3339());
    manifest.duration_ms = start_time.elapsed().as_millis() as u64;
    save_manifest(target_dir, &manifest)?;

    Ok(BackupSummary {
        backup_id: manifest.backup_id,
        directory: target_dir.to_string_lossy().to_string(),
        database: manifest.database,
        total_tables: manifest.total_tables,
        total_views: manifest.total_views,
        base_backup_dir: manifest.base_backup_dir.clone(),
        total_chunks: manifest.tables.iter().map(|t| t.chunks.len()).sum(),
        total_rows: manifest.total_rows,
        total_uncompressed_bytes: manifest.total_uncompressed_bytes,
        total_compressed_bytes: manifest.total_compressed_bytes,
        compression: manifest.compression,
        duration_ms: manifest.duration_ms,
        consistent_snapshot: false,
        non_transactional_tables: manifest.non_transactional_tables,
        binlog_coordinates: manifest.binlog_coordinates,
        warnings: manifest.warnings,
        manifest_file: target_dir
            .join("manifest.json")
            .to_string_lossy()
            .to_string(),
    })
}

/// Converts a database table name into a safe, single-component filename stem
/// that cannot traverse directories or fail on Windows filesystems.
/// Normal names are preserved as-is; sanitized names get a deterministic hash
/// suffix to prevent collisions between distinct tables.
pub(super) fn safe_table_file_stem(table_name: &str) -> String {
    let is_windows_reserved = |s: &str| {
        let base = s.split('.').next().unwrap_or(s).to_ascii_uppercase();
        matches!(
            base.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    };

    let is_safe_char = |c: char| {
        !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    };

    let needs_sanitization = table_name.is_empty()
        || table_name.contains("..")
        || table_name.starts_with('.')
        || table_name.ends_with('.')
        || table_name.starts_with(' ')
        || table_name.ends_with(' ')
        || !table_name.chars().all(is_safe_char)
        || is_windows_reserved(table_name);

    if !needs_sanitization {
        return table_name.to_string();
    }

    let mut sanitized: String = table_name
        .chars()
        .map(|c| if is_safe_char(c) { c } else { '_' })
        .collect();
    while sanitized.contains("..") {
        sanitized = sanitized.replace("..", "_");
    }
    let trimmed = sanitized.trim_matches(|c| c == '.' || c == ' ');
    let base = if trimmed.is_empty() || is_windows_reserved(trimmed) {
        "table"
    } else {
        trimmed
    };

    let mut hasher = Sha256::new();
    hasher.update(table_name.as_bytes());
    let digest: String = hasher
        .finalize()
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{base}_{digest}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_table_file_stem_preserves_normal_names() {
        assert_eq!(safe_table_file_stem("users"), "users");
        assert_eq!(safe_table_file_stem("order_items_2026"), "order_items_2026");
    }

    #[test]
    fn safe_table_file_stem_blocks_traversal_and_illegal_chars() {
        let root = std::env::temp_dir().join(format!("pyro_bak_stem_{}", std::process::id()));
        std::fs::create_dir_all(root.join("schema")).unwrap();

        for evil in [
            "../outside",
            "../../etc/passwd",
            "a/b",
            r"a\b",
            "foo:bar*baz",
            "CON",
            "..",
        ] {
            let stem = safe_table_file_stem(evil);
            assert!(!stem.contains('/'), "{evil} -> {stem}");
            assert!(!stem.contains('\\'), "{evil} -> {stem}");
            assert!(!stem.contains(".."), "{evil} -> {stem}");
            assert!(
                resolve_contained_path(&root, &format!("schema/{stem}.sql")).is_ok(),
                "{evil} -> {stem}"
            );
        }

        // Distinct invalid names must not collide
        assert_ne!(safe_table_file_stem("a/b"), safe_table_file_stem(r"a\b"));
        std::fs::remove_dir_all(&root).ok();
    }
}

#[cfg(test)]
mod failure_cleanup_tests {
    use super::*;
    use crate::db::sqlite::tests::TempDatabase;

    fn options(dir: PathBuf) -> BackupOptions {
        BackupOptions {
            database: "missing_schema".into(),
            tables: None,
            output_dir: dir,
            compression: CompressionFormat::None,
            chunk_size_rows: None,
            include_views: true,
            include_routines: false,
            include_triggers: false,
            backup_type: None,
            base_backup_dir: None,
            include_replication_coordinates: None,
            structure_only: false,
            zstd_level: None,
            manual: false,
        }
    }

    #[tokio::test]
    async fn failed_backup_marks_manifest_failed() {
        // #43: an error after the manifest was written left it `InProgress` forever.
        let db = TempDatabase::with_schema("CREATE TABLE t (id INTEGER PRIMARY KEY)").await;
        let dir = std::env::temp_dir().join(format!("pyro-backup-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data/t.00000.sql")).unwrap(); // blocks the chunk file
        let result = execute_backup(&db.backend, options(dir.clone())).await;
        let manifest_path = dir.join("manifest.json");
        if result.is_err() && manifest_path.exists() {
            let manifest: BackupManifest =
                serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
            assert!(matches!(manifest.status, BackupStatus::Failed));
            assert!(manifest.error.is_some());
        } else {
            panic!("expected a failure after the manifest was written: {result:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn completed_manifest_is_never_downgraded() {
        let dir = std::env::temp_dir().join(format!("pyro-backup-done-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut manifest = BackupManifest::new(
            "id".into(),
            BackupType::Full,
            CompressionFormat::None,
            String::new(),
            "db".into(),
        );
        manifest.status = BackupStatus::Completed;
        save_manifest(&dir, &manifest).unwrap();
        mark_manifest_failed(&dir, &PyroError::Database("x".into()));
        let text = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
        let reread: BackupManifest = serde_json::from_str(&text).unwrap();
        assert!(matches!(reread.status, BackupStatus::Completed));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
