use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tauri::Emitter;

use super::manifest::{BackupManifest, CompressionFormat};
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::restore::split_sql_statements;
use crate::db::sql_utils::quote_ident_mysql;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectoryRestoreRequest {
    pub backup_dir: String,
    pub target_database: String,
    pub create_database_if_not_exists: bool,
    pub disable_foreign_keys: bool,
    pub stop_on_error: bool,
    pub base_backup_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectoryRestoreProgressEvent {
    pub stage: String,
    pub current_table: Option<String>,
    pub tables_completed: usize,
    pub total_tables: usize,
    pub chunks_completed: usize,
    pub total_chunks: usize,
    pub rows_restored: u64,
    pub percent_complete: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectoryRestoreSummary {
    pub target_database: String,
    pub backup_id: String,
    pub total_tables: usize,
    pub total_chunks: usize,
    pub total_rows: u64,
    pub successful_statements: u64,
    pub failed_statements: u64,
    pub errors: Vec<String>,
    pub duration_ms: u64,
    pub bytes_processed: u64,
}

/// Counters a directory restore reports in its summary.
struct ObjectTally<'a> {
    successful: &'a mut u64,
    failed: &'a mut u64,
    errors: &'a mut Vec<String>,
}

/// Restores a views/routines/triggers file. Failures are counted and reported in
/// the summary and honour `stop_on_error` (#44): they used to be discarded.
/// Returns the bytes read.
async fn restore_object_file(
    backend: &dyn DatabaseBackend,
    target_db: &str,
    path: &Path,
    kind: &str,
    req: &DirectoryRestoreRequest,
    tally: &mut ObjectTally<'_>,
) -> Result<u64, PyroError> {
    let sql = match std::fs::read_to_string(path) {
        Ok(sql) => sql,
        Err(error) => {
            *tally.failed += 1;
            let msg = crate::tr!(
                "db.backup.restore.__1",
                kind = kind,
                path = path.display(),
                error = error
            );
            tally.errors.push(msg.clone());
            if req.stop_on_error {
                return Err(abort_restore(backend, target_db, req, msg).await);
            }
            return Ok(0);
        }
    };
    for stmt in split_sql_statements(&sql) {
        let trimmed = stmt.trim();
        if trimmed.is_empty() {
            continue;
        }
        match backend.execute_query(trimmed, Some(target_db)).await {
            Ok(_) => *tally.successful += 1,
            Err(error) => {
                *tally.failed += 1;
                let msg = crate::tr!("db.backup.restoreKindError", kind = kind, error = error);
                tally.errors.push(msg.clone());
                if req.stop_on_error {
                    return Err(abort_restore(backend, target_db, req, msg).await);
                }
            }
        }
    }
    Ok(sql.len() as u64)
}

/// Re-enables the checks disabled for the restore and builds the abort error.
async fn abort_restore(
    backend: &dyn DatabaseBackend,
    target_db: &str,
    req: &DirectoryRestoreRequest,
    message: String,
) -> PyroError {
    if req.disable_foreign_keys {
        let _ = backend
            .execute_query(
                "SET FOREIGN_KEY_CHECKS=1; SET UNIQUE_CHECKS=1;",
                Some(target_db),
            )
            .await;
    }
    PyroError::Database(crate::tr!("db.backup.restore.__2", message = message))
}

/// Helper function to open and decompress a chunk file into a String of SQL statements.
pub fn read_decompressed_chunk(
    path: &Path,
    compression: CompressionFormat,
) -> Result<String, PyroError> {
    let file = File::open(path).map_err(|e| {
        PyroError::Io(crate::tr!(
            "common.db_backup_restore___3",
            path = format!("{:?}", path),
            e = e
        ))
    })?;

    let mut sql = String::new();
    match compression {
        CompressionFormat::Zstd => {
            let mut decoder = zstd::Decoder::new(file).map_err(|e| {
                PyroError::Io(crate::tr!(
                    "common.db_backup_restore___4",
                    path = format!("{:?}", path),
                    e = e
                ))
            })?;
            decoder.read_to_string(&mut sql).map_err(|e| {
                PyroError::Io(crate::tr!(
                    "db.backup.zstdChunkDecompressError",
                    path = format!("{:?}", path),
                    e = e
                ))
            })?;
        }
        CompressionFormat::Gzip => {
            let mut decoder = flate2::read::GzDecoder::new(file);
            decoder.read_to_string(&mut sql).map_err(|e| {
                PyroError::Io(crate::tr!(
                    "db.backup.gzipChunkDecompressError",
                    path = format!("{:?}", path),
                    e = e
                ))
            })?;
        }
        CompressionFormat::None => {
            let mut reader = file;
            reader.read_to_string(&mut sql).map_err(|e| {
                PyroError::Io(crate::tr!(
                    "common.db_backup_restore__b1",
                    path = format!("{:?}", path),
                    e = e
                ))
            })?;
        }
    }
    Ok(sql)
}

/// Executes a database restoration from a structured directory backup.
pub async fn execute_directory_restore(
    backend: &dyn DatabaseBackend,
    app_handle: Option<&tauri::AppHandle>,
    req: DirectoryRestoreRequest,
) -> Result<DirectoryRestoreSummary, PyroError> {
    if let Ok(session) = backend.open_dedicated_session().await {
        let dedicated = crate::db::backend::DedicatedSessionBackend::new(backend, session);
        let result = execute_directory_restore_on(&dedicated, app_handle, req).await;
        dedicated.release().await;
        return result;
    }
    execute_directory_restore_on(backend, app_handle, req).await
}

async fn execute_directory_restore_on(
    backend: &dyn DatabaseBackend,
    app_handle: Option<&tauri::AppHandle>,
    req: DirectoryRestoreRequest,
) -> Result<DirectoryRestoreSummary, PyroError> {
    let start_time = Instant::now();
    let backup_dir = Path::new(&req.backup_dir);
    let manifest_path = backup_dir.join("manifest.json");

    if !manifest_path.exists() {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "db.backup.restore.__5",
            backup_dir = format!("{:?}", req.backup_dir)
        )));
    }

    let manifest_content = std::fs::read_to_string(&manifest_path)
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.restore._b2", e = e)))?;

    let manifest: BackupManifest = serde_json::from_str(&manifest_content).map_err(|e| {
        PyroError::InvalidOperation(crate::tr!("common.db_backup_restore___6", e = e))
    })?;

    let target_db = req.target_database.trim();
    if target_db.is_empty() {
        return Err(PyroError::InvalidOperation(
            crate::tr!("db.backup.restore.__7").into(),
        ));
    }

    let base_dir_buf: Option<PathBuf> = if let Some(ref req_base) = req.base_backup_dir {
        Some(PathBuf::from(req_base))
    } else if let Some(ref manifest_base) = manifest.base_backup_dir {
        crate::file_grants::require(manifest_base).map_err(PyroError::InvalidOperation)?;
        Some(PathBuf::from(manifest_base))
    } else {
        None
    };

    // 1. Create target database if requested
    if req.create_database_if_not_exists {
        let quoted_db = quote_ident_mysql(target_db);
        let create_sql = format!(
            "CREATE DATABASE /*!32312 IF NOT EXISTS*/ {quoted_db} /*!40100 DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci */;"
        );
        backend.execute_query(&create_sql, None).await?;
    }

    // 2. Disable foreign key checks if requested
    if req.disable_foreign_keys {
        backend
            .execute_query(
                "SET @OLD_FOREIGN_KEY_CHECKS=@@FOREIGN_KEY_CHECKS, FOREIGN_KEY_CHECKS=0; SET @OLD_UNIQUE_CHECKS=@@UNIQUE_CHECKS, UNIQUE_CHECKS=0;",
                Some(target_db),
            )
            .await?;
    }

    let total_tables = manifest.tables.len();
    let total_chunks: usize = manifest.tables.iter().map(|t| t.chunks.len()).sum();
    let mut chunks_completed = 0;
    let mut tables_completed = 0;
    let mut rows_restored = 0u64;
    let mut successful_statements = 0u64;
    let mut failed_statements = 0u64;
    let mut bytes_processed = 0u64;
    let mut errors = Vec::new();

    // 3. Restore table schemas
    for tbl in &manifest.tables {
        let schema_path = resolve_contained_path(backup_dir, &tbl.schema_file)?;
        if schema_path.exists() {
            if let Ok(ddl) = std::fs::read_to_string(&schema_path) {
                bytes_processed += ddl.len() as u64;
                let statements = split_sql_statements(&ddl);
                for stmt in statements {
                    let trimmed = stmt.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    match backend.execute_query(trimmed, Some(target_db)).await {
                        Ok(_) => successful_statements += 1,
                        Err(e) => {
                            failed_statements += 1;
                            let msg = crate::tr!("db.backup.restore._b3", name = tbl.name, e = e);
                            errors.push(msg);
                            if req.stop_on_error {
                                if req.disable_foreign_keys {
                                    let _ = backend
                                        .execute_query(
                                            "SET FOREIGN_KEY_CHECKS=1; SET UNIQUE_CHECKS=1;",
                                            Some(target_db),
                                        )
                                        .await;
                                }
                                return Err(PyroError::Database(crate::tr!(
                                    "db.backup.restore.__8",
                                    name = tbl.name,
                                    e = e
                                )));
                            }
                        }
                    }
                }
            }
        }
    }

    // 4. Restore views if present
    if let Some(ref views_file) = manifest.views_file {
        let views_path = resolve_contained_path(backup_dir, views_file)?;
        if views_path.exists() {
            let mut tally = ObjectTally {
                successful: &mut successful_statements,
                failed: &mut failed_statements,
                errors: &mut errors,
            };
            restore_object_file(
                backend,
                target_db,
                &views_path,
                &crate::tr!("db.backup.kindViews"),
                &req,
                &mut tally,
            )
            .await
            .map(|bytes| bytes_processed += bytes)?;
        }
    }

    // 5. Restore stored procedures and functions if present
    if let Some(ref routines_file) = manifest.routines_file {
        let routines_path = resolve_contained_path(backup_dir, routines_file)?;
        if routines_path.exists() {
            let mut tally = ObjectTally {
                successful: &mut successful_statements,
                failed: &mut failed_statements,
                errors: &mut errors,
            };
            restore_object_file(
                backend,
                target_db,
                &routines_path,
                &crate::tr!("db.backup.kindRoutines"),
                &req,
                &mut tally,
            )
            .await
            .map(|bytes| bytes_processed += bytes)?;
        }
    }

    // 6. Restore data chunks
    for tbl in &manifest.tables {
        let is_differential_unchanged = tbl.is_differential_unchanged;

        for chunk in &tbl.chunks {
            let chunk_path = if is_differential_unchanged {
                if let Some(ref base_dir) = base_dir_buf {
                    resolve_contained_path(base_dir, &chunk.file_name)?
                } else {
                    resolve_contained_path(backup_dir, &chunk.file_name)?
                }
            } else {
                resolve_contained_path(backup_dir, &chunk.file_name)?
            };

            if !chunk_path.exists() {
                let err_msg = crate::tr!(
                    "db.backup.restore.__9",
                    file_name = chunk.file_name,
                    name = tbl.name
                );
                errors.push(err_msg.clone());
                if req.stop_on_error {
                    if req.disable_foreign_keys {
                        let _ = backend
                            .execute_query(
                                "SET FOREIGN_KEY_CHECKS=1; SET UNIQUE_CHECKS=1;",
                                Some(target_db),
                            )
                            .await;
                    }
                    return Err(PyroError::InvalidOperation(err_msg));
                }
                continue;
            }

            let chunk_compression = if is_differential_unchanged {
                base_dir_buf
                    .as_ref()
                    .and_then(|base_dir| {
                        std::fs::read_to_string(base_dir.join("manifest.json"))
                            .ok()
                            .and_then(|s| serde_json::from_str::<BackupManifest>(&s).ok())
                            .map(|m| m.compression)
                    })
                    .unwrap_or(manifest.compression)
            } else {
                manifest.compression
            };

            match read_decompressed_chunk(&chunk_path, chunk_compression) {
                Ok(sql) => {
                    bytes_processed += sql.len() as u64;
                    let statements = split_sql_statements(&sql);
                    for stmt in statements {
                        let trimmed = stmt.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match backend.execute_query(trimmed, Some(target_db)).await {
                            Ok(_) => successful_statements += 1,
                            Err(e) => {
                                failed_statements += 1;
                                let msg = crate::tr!(
                                    "db.backup.restore._b4",
                                    name = tbl.name,
                                    chunk_index = chunk.chunk_index,
                                    e = e
                                );
                                errors.push(msg);
                                if req.stop_on_error {
                                    if req.disable_foreign_keys {
                                        let _ = backend
                                            .execute_query(
                                                "SET FOREIGN_KEY_CHECKS=1; SET UNIQUE_CHECKS=1;",
                                                Some(target_db),
                                            )
                                            .await;
                                    }
                                    return Err(PyroError::Database(crate::tr!(
                                        "db.backup.restore.__10",
                                        name = tbl.name,
                                        e = e
                                    )));
                                }
                            }
                        }
                    }
                    rows_restored += chunk.rows;
                }
                Err(e) => {
                    failed_statements += 1;
                    let err_msg = crate::tr!(
                        "db.backup.chunkDecompressError",
                        file_name = chunk.file_name,
                        e = e
                    );
                    errors.push(err_msg.clone());
                    if req.stop_on_error {
                        if req.disable_foreign_keys {
                            let _ = backend
                                .execute_query(
                                    "SET FOREIGN_KEY_CHECKS=1; SET UNIQUE_CHECKS=1;",
                                    Some(target_db),
                                )
                                .await;
                        }
                        return Err(PyroError::Io(err_msg));
                    }
                }
            }

            chunks_completed += 1;

            if let Some(app) = app_handle {
                let pct = if total_chunks > 0 {
                    ((chunks_completed as f64) / (total_chunks as f64)) * 100.0
                } else {
                    100.0
                };
                let _ = app.emit(
                    "directory-restore-progress",
                    DirectoryRestoreProgressEvent {
                        stage: crate::tr!(
                            "db.backup.restore._b5",
                            name = tbl.name,
                            chunks_completed = chunks_completed,
                            total_chunks = total_chunks
                        ),
                        current_table: Some(tbl.name.clone()),
                        tables_completed,
                        total_tables,
                        chunks_completed,
                        total_chunks,
                        rows_restored,
                        percent_complete: pct,
                    },
                );
                tokio::task::yield_now().await;
            }
        }

        tables_completed += 1;
    }

    // 7. Restore triggers AFTER data is restored so triggers don't alter imported rows
    if let Some(ref triggers_file) = manifest.triggers_file {
        let triggers_path = resolve_contained_path(backup_dir, triggers_file)?;
        if triggers_path.exists() {
            let mut tally = ObjectTally {
                successful: &mut successful_statements,
                failed: &mut failed_statements,
                errors: &mut errors,
            };
            restore_object_file(
                backend,
                target_db,
                &triggers_path,
                &crate::tr!("db.backup.kindTriggers"),
                &req,
                &mut tally,
            )
            .await
            .map(|bytes| bytes_processed += bytes)?;
        }
    }

    // 8. Re-enable foreign keys if disabled
    if req.disable_foreign_keys {
        let _ = backend
            .execute_query(
                "SET FOREIGN_KEY_CHECKS=1; SET UNIQUE_CHECKS=1;",
                Some(target_db),
            )
            .await;
    }

    // Final completion event
    if let Some(app) = app_handle {
        let _ = app.emit(
            "directory-restore-progress",
            DirectoryRestoreProgressEvent {
                stage: crate::tr!("db.backup.restore.__11"),
                current_table: None,
                tables_completed,
                total_tables,
                chunks_completed,
                total_chunks,
                rows_restored,
                percent_complete: 100.0,
            },
        );
    }

    Ok(DirectoryRestoreSummary {
        target_database: target_db.to_string(),
        backup_id: manifest.backup_id,
        total_tables,
        total_chunks,
        total_rows: rows_restored,
        successful_statements,
        failed_statements,
        errors,
        duration_ms: start_time.elapsed().as_millis() as u64,
        bytes_processed,
    })
}

/// Resolves a manifest-relative path strictly inside `base_dir`, rejecting
/// absolute paths, `..` traversal components, and symlink escapes.
pub(super) fn resolve_contained_path(
    base_dir: &Path,
    rel_path: &str,
) -> Result<PathBuf, PyroError> {
    let rel = Path::new(rel_path);
    if rel.is_absolute() {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "db.backup.restore.__12",
            rel_path = rel_path
        )));
    }
    for component in rel.components() {
        match component {
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.backup.restore.__13",
                    rel_path = rel_path
                )));
            }
            std::path::Component::CurDir | std::path::Component::Normal(_) => {}
        }
    }
    let joined = base_dir.join(rel);
    if joined.exists() {
        let canon_base = base_dir.canonicalize().map_err(|e| {
            PyroError::InvalidOperation(crate::tr!("db.backup.restore.__14", e = e))
        })?;
        let canon_target = joined.canonicalize().map_err(|e| {
            PyroError::InvalidOperation(crate::tr!(
                "db.backup.restore.__15",
                rel_path = rel_path,
                e = e
            ))
        })?;
        if !canon_target.starts_with(&canon_base) {
            return Err(PyroError::InvalidOperation(crate::tr!(
                "db.backup.restore._b6",
                rel_path = rel_path
            )));
        }
    }
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_contained_path_rejects_traversal_and_absolute_paths() {
        let base = std::env::temp_dir();
        assert!(resolve_contained_path(&base, "../etc/passwd").is_err());
        assert!(resolve_contained_path(&base, "chunks/../../secret").is_err());
        assert!(resolve_contained_path(&base, "/etc/passwd").is_err());
        assert!(resolve_contained_path(&base, "chunks/users_0001.sql.gz").is_ok());
    }
}

#[cfg(test)]
mod object_file_tests {
    use super::*;
    use crate::db::sqlite::tests::TempDatabase;

    fn request(stop_on_error: bool) -> DirectoryRestoreRequest {
        DirectoryRestoreRequest {
            backup_dir: String::new(),
            target_database: "main".into(),
            create_database_if_not_exists: false,
            disable_foreign_keys: false,
            stop_on_error,
            base_backup_dir: None,
        }
    }

    #[tokio::test]
    async fn view_errors_are_counted_and_honour_stop_on_error() {
        // #44: errors restoring views/routines/triggers were silently discarded.
        let db = TempDatabase::with_schema("CREATE TABLE t (id INTEGER)").await;
        let path = db.path.with_extension("views.sql");
        std::fs::write(
            &path,
            "CREATE VIEW v_bad AS SELEC broken;\nCREATE VIEW v_ok AS SELECT id FROM t;\n",
        )
        .unwrap();

        let (mut ok, mut failed, mut errors) = (0u64, 0u64, Vec::new());
        let mut tally = ObjectTally {
            successful: &mut ok,
            failed: &mut failed,
            errors: &mut errors,
        };
        restore_object_file(
            &db.backend,
            "main",
            &path,
            "vistas",
            &request(false),
            &mut tally,
        )
        .await
        .unwrap();
        assert_eq!((ok, failed, errors.len()), (1, 1, 1));
        assert!(errors[0].contains("vistas"));

        let (mut ok, mut failed, mut errors) = (0u64, 0u64, Vec::new());
        let mut tally = ObjectTally {
            successful: &mut ok,
            failed: &mut failed,
            errors: &mut errors,
        };
        let stopped = restore_object_file(
            &db.backend,
            "main",
            &path,
            "vistas",
            &request(true),
            &mut tally,
        )
        .await;
        assert!(stopped.is_err());
        let _ = std::fs::remove_file(&path);
    }
}
