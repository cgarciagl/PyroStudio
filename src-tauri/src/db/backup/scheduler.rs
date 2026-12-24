use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::Emitter;
use tokio::time::{sleep, Duration};

use super::engine::execute_backup;
use super::history::{append_history, BackupExecutionRecord};
use super::manifest::{BackupType, CompressionFormat};
use super::profile::{load_profiles, update_profile_status, BackupProfile};
use super::retention::{enforce_retention_for_database, RetentionPolicy, RetentionResult};
use super::sql_file::{self, enforce_sql_retention};
use crate::db::backend::DatabaseBackend;
use crate::db::backup::BackupOptions;
use crate::db::error::PyroError;
use crate::db::state::DbState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerEventPayload {
    pub profile_id: String,
    pub profile_name: String,
    pub event_type: String, // "started" | "completed" | "failed"
    pub message: String,
    pub timestamp: String,
}

/// Evaluates whether a profile is due for execution.
pub fn should_run_now(profile: &BackupProfile) -> bool {
    if !profile.schedule_enabled {
        return false;
    }

    let last_run = match &profile.last_run_at {
        Some(ts) => match DateTime::parse_from_rfc3339(ts) {
            Ok(dt) => dt.with_timezone(&Utc),
            Err(_) => return true,
        },
        None => return true,
    };

    let now = Utc::now();
    let hours_elapsed = (now - last_run).num_hours();
    hours_elapsed >= i64::from(profile.schedule_interval_hours)
}

/// Totals of a finished copy, whatever its format.
struct CopyTotals {
    tables: usize,
    rows: u64,
    bytes: u64,
}

/// Writes a structured directory copy.
async fn write_directory_copy(
    profile: &BackupProfile,
    backend: &dyn DatabaseBackend,
    output_dir: PathBuf,
) -> Result<CopyTotals, PyroError> {
    let btype = match profile.structured_type.as_deref() {
        Some("differential") => BackupType::Differential,
        _ => BackupType::Full,
    };

    let compression = match profile.compression.as_deref() {
        Some("gzip") => CompressionFormat::Gzip,
        Some("none") => CompressionFormat::None,
        _ => CompressionFormat::Zstd,
    };

    let options = BackupOptions {
        database: profile.database.clone(),
        output_dir,
        backup_type: Some(btype),
        base_backup_dir: profile.base_backup_dir.as_ref().map(PathBuf::from),
        compression,
        chunk_size_rows: profile.chunk_size_rows.map(|r| r as u64),
        tables: profile.tables.clone(),
        include_views: profile.include_views,
        include_routines: profile.include_routines,
        structure_only: false,
        zstd_level: profile.zstd_level.map(|level| level as i32),
        manual: false,
        include_triggers: profile.include_triggers,
        include_replication_coordinates: None,
    };
    let summary = execute_backup(backend, options).await?;
    Ok(CopyTotals {
        tables: summary.total_tables,
        rows: summary.total_rows,
        bytes: summary.total_compressed_bytes,
    })
}

/// Applies the retention policy of the profile to its copies.
pub fn enforce_profile_retention(profile: &BackupProfile) -> Result<RetentionResult, PyroError> {
    let policy = RetentionPolicy {
        max_backups: profile.retention_max_backups,
        max_days: profile.retention_max_days,
    };
    if profile.writes_sql_file() {
        enforce_sql_retention(profile, &policy)
    } else {
        enforce_retention_for_database(
            Path::new(&profile.target_dir),
            &policy,
            Some(&profile.database),
        )
    }
}

/// Executes a backup profile using a provided DatabaseBackend.
pub async fn execute_profile_with_backend(
    profile: &BackupProfile,
    backend: &dyn DatabaseBackend,
) -> Result<BackupExecutionRecord, PyroError> {
    let now = Utc::now();

    let target_base = PathBuf::from(&profile.target_dir);
    crate::file_grants::grant(&target_base);

    let output_path = if profile.writes_sql_file() {
        sql_file::output_path(profile, now)
    } else {
        target_base.join(format!(
            "{}_backup_{}",
            profile.database,
            now.format("%Y%m%d_%H%M%S")
        ))
    };
    crate::file_grants::grant(&output_path);

    let outcome = if profile.writes_sql_file() {
        sql_file::write_copy(profile, backend, &output_path)
            .await
            .map(|summary| CopyTotals {
                tables: summary.total_tables,
                rows: summary.total_rows_exported,
                bytes: summary.file_size_bytes,
            })
    } else {
        write_directory_copy(profile, backend, output_path.clone()).await
    };

    let completed = Utc::now();
    let mut record = BackupExecutionRecord {
        id: format!("rec-{}", completed.timestamp_millis()),
        profile_id: Some(profile.id.clone()),
        profile_name: profile.name.clone(),
        database: profile.source_label(),
        backup_format: profile.backup_format.clone(),
        target_path: output_path.to_string_lossy().to_string(),
        started_at: now.to_rfc3339(),
        completed_at: completed.to_rfc3339(),
        duration_ms: (completed - now).num_milliseconds().max(0) as u64,
        status: "success".to_string(),
        error_message: None,
        total_tables: 0,
        total_rows: 0,
        total_bytes: 0,
    };

    let result = match outcome {
        Ok(totals) => {
            record.total_tables = totals.tables;
            record.total_rows = totals.rows;
            record.total_bytes = totals.bytes;
            if let Err(e) = enforce_profile_retention(profile) {
                tracing::warn!("No se pudo aplicar la retención del perfil: {e}");
            }
            Ok(())
        }
        Err(err) => {
            record.status = "failed".to_string();
            record.error_message = Some(err.to_string());
            Err(err)
        }
    };
    let _ = update_profile_status(&profile.id, &record.status);
    let _ = append_history(&record);
    result.map(|()| record)
}

/// Spawns a background task that periodically checks and executes scheduled backups.
pub fn start_scheduler_task(state: DbState, app_handle: Option<tauri::AppHandle>) {
    // `setup` de Tauri corre fuera de un runtime de Tokio: usar el runtime de Tauri.
    tauri::async_runtime::spawn(async move {
        tracing::info!("Iniciando planificador de backups en segundo plano.");
        let emit = |profile: &BackupProfile, event_type: &str, message: String| {
            if let Some(handle) = &app_handle {
                let _ = handle.emit(
                    "backup-scheduler-event",
                    SchedulerEventPayload {
                        profile_id: profile.id.clone(),
                        profile_name: profile.name.clone(),
                        event_type: event_type.to_string(),
                        message,
                        timestamp: Utc::now().to_rfc3339(),
                    },
                );
            }
        };
        loop {
            sleep(Duration::from_secs(60)).await;

            let Ok(profiles) = load_profiles() else {
                continue;
            };
            for profile in profiles.into_iter().filter(should_run_now) {
                // Only the open connection can be backed up; the rest stay due.
                let Some(session) = state.session.read().await.clone() else {
                    continue;
                };
                if !profile.is_scheduled_for(&session.config) {
                    continue;
                }
                tracing::info!("Ejecutando backup programado para perfil: {}", profile.name);
                emit(
                    &profile,
                    "started",
                    crate::tr!("db.backup.scheduler._b1", database = profile.source_label()),
                );
                match execute_profile_with_backend(&profile, &session.backend).await {
                    Ok(_) => emit(&profile, "completed", crate::tr!("db.backup.scheduler.__1")),
                    Err(e) => emit(
                        &profile,
                        "failed",
                        crate::tr!("db.backup.scheduler._b3", e = e),
                    ),
                }
            }
        }
    });
}
