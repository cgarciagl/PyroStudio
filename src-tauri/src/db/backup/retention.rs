use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::manifest::BackupManifest;
use crate::db::error::PyroError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RetentionPolicy {
    pub max_backups: Option<usize>,
    /// `None` or 0: no age limit.
    pub max_days: Option<u32>,
}

impl RetentionPolicy {
    /// Whether the copy at `index` (newest first) with this age must go.
    pub(super) fn expires(&self, index: usize, age_days: i64) -> bool {
        self.max_backups.is_some_and(|max| index >= max)
            || self
                .max_days
                .is_some_and(|days| days > 0 && age_days > i64::from(days))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RetentionResult {
    pub scanned_backups: usize,
    pub deleted_backups: usize,
    pub retained_backups: usize,
    pub protected_base_backups: usize,
    pub freed_bytes: u64,
    pub deleted_directories: Vec<String>,
}

struct DiscoveredBackup {
    backup_id: String,
    path: PathBuf,
    created_at: DateTime<Utc>,
    base_backup_id: Option<String>,
    size_bytes: u64,
}

/// Enforces the retention policy on a given backup root directory.
///
/// Scans all immediate subdirectories for `manifest.json`.
/// Backups referenced as base by a differential backup are strictly protected,
/// and `InProgress` backups are never deleted.
pub fn enforce_retention(
    target_dir: &Path,
    policy: &RetentionPolicy,
) -> Result<RetentionResult, PyroError> {
    enforce_retention_for_database(target_dir, policy, None)
}

/// Same as `enforce_retention`, optionally restricted to backups matching `database_filter`.
pub fn enforce_retention_for_database(
    target_dir: &Path,
    policy: &RetentionPolicy,
    database_filter: Option<&str>,
) -> Result<RetentionResult, PyroError> {
    if !target_dir.exists() || !target_dir.is_dir() {
        return Ok(RetentionResult {
            scanned_backups: 0,
            deleted_backups: 0,
            retained_backups: 0,
            protected_base_backups: 0,
            freed_bytes: 0,
            deleted_directories: Vec::new(),
        });
    }

    let mut discovered: Vec<DiscoveredBackup> = Vec::new();
    let mut referenced_bases: HashSet<String> = HashSet::new();

    let entries = fs::read_dir(target_dir)
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.retention._b1", e = e)))?;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }

        let manifest_path = path.join("manifest.json");
        if !manifest_path.exists() {
            continue;
        }

        if let Ok(manifest_content) = fs::read_to_string(&manifest_path) {
            if let Ok(manifest) = serde_json::from_str::<BackupManifest>(&manifest_content) {
                if matches!(manifest.status, super::manifest::BackupStatus::InProgress) {
                    continue;
                }
                if let Some(target_db) = database_filter {
                    if !manifest.database.eq_ignore_ascii_case(target_db) {
                        continue;
                    }
                }
                // Copies the user made by hand are not the profile's to delete,
                // but the base they depend on still has to stay.
                if manifest.manual {
                    referenced_bases.extend(manifest.base_backup_id);
                    continue;
                }
                let created_at = DateTime::parse_from_rfc3339(&manifest.created_at)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| {
                        entry
                            .metadata()
                            .and_then(|m| m.modified())
                            .map(DateTime::<Utc>::from)
                            .unwrap_or_else(|_| Utc::now())
                    });

                let size = compute_directory_size(&path);

                discovered.push(DiscoveredBackup {
                    backup_id: manifest.backup_id,
                    path,
                    created_at,
                    base_backup_id: manifest.base_backup_id,
                    size_bytes: size,
                });
            }
        }
    }

    let total_scanned = discovered.len();
    if total_scanned == 0 {
        return Ok(RetentionResult {
            scanned_backups: 0,
            deleted_backups: 0,
            retained_backups: 0,
            protected_base_backups: 0,
            freed_bytes: 0,
            deleted_directories: Vec::new(),
        });
    }

    // Identify active base backup IDs that are referenced by any differential backup
    referenced_bases.extend(discovered.iter().filter_map(|b| b.base_backup_id.clone()));

    // Sort newest first
    discovered.sort_by_key(|a| std::cmp::Reverse(a.created_at));

    let now = Utc::now();
    let mut deleted_dirs = Vec::new();
    let mut freed_bytes: u64 = 0;
    let mut protected_count = 0;
    let mut retained_count = 0;

    for (index, backup) in discovered.into_iter().enumerate() {
        let age_days = (now - backup.created_at).num_days();

        if policy.expires(index, age_days) {
            // Check if protected as a base backup for a differential backup
            if referenced_bases.contains(&backup.backup_id) {
                protected_count += 1;
                retained_count += 1;
                tracing::info!(
                    "Respaldo base {} protegido de retención porque tiene respaldos diferenciales dependientes.",
                    backup.backup_id
                );
                continue;
            }

            // Safe to delete
            if let Ok(()) = fs::remove_dir_all(&backup.path) {
                freed_bytes += backup.size_bytes;
                deleted_dirs.push(backup.path.to_string_lossy().to_string());
            } else {
                retained_count += 1;
            }
        } else {
            retained_count += 1;
        }
    }

    Ok(RetentionResult {
        scanned_backups: total_scanned,
        deleted_backups: deleted_dirs.len(),
        retained_backups: retained_count,
        protected_base_backups: protected_count,
        freed_bytes,
        deleted_directories: deleted_dirs,
    })
}

fn compute_directory_size(path: &Path) -> u64 {
    let mut total = 0;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                total += entry.metadata().map(|m| m.len()).unwrap_or(0);
            } else if p.is_dir() {
                total += compute_directory_size(&p);
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::backup::manifest::{BackupType, CompressionFormat};

    #[test]
    fn test_retention_preserves_referenced_base_backups() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();

        // 1. Create base backup dir (old)
        let base_dir = root.join("backup-20260101-000000");
        fs::create_dir_all(&base_dir).unwrap();
        let mut base_manifest = BackupManifest::new(
            "base-123".to_string(),
            BackupType::Full,
            CompressionFormat::Zstd,
            "10.11.0".to_string(),
            "mydb".to_string(),
        );
        base_manifest.created_at = "2026-01-01T00:00:00Z".to_string();
        base_manifest.status = crate::db::backup::BackupStatus::Completed;
        fs::write(
            base_dir.join("manifest.json"),
            serde_json::to_string(&base_manifest).unwrap(),
        )
        .unwrap();

        // 2. Create differential backup dir (newer) referencing base-123
        let diff_dir = root.join("backup-20260102-000000");
        fs::create_dir_all(&diff_dir).unwrap();
        let mut diff_manifest = BackupManifest::new(
            "diff-456".to_string(),
            BackupType::Differential,
            CompressionFormat::Zstd,
            "10.11.0".to_string(),
            "mydb".to_string(),
        );
        diff_manifest.created_at = "2026-01-02T00:00:00Z".to_string();
        diff_manifest.status = crate::db::backup::BackupStatus::Completed;
        diff_manifest.base_backup_id = Some("base-123".to_string());
        diff_manifest.base_backup_dir = Some(base_dir.to_string_lossy().to_string());
        fs::write(
            diff_dir.join("manifest.json"),
            serde_json::to_string(&diff_manifest).unwrap(),
        )
        .unwrap();

        // 3. Create an InProgress backup and a backup of another database: neither may be deleted
        let in_progress_dir = root.join("backup-20260100-inprogress");
        fs::create_dir_all(&in_progress_dir).unwrap();
        let in_progress_manifest = BackupManifest::new(
            "inprog-1".to_string(),
            BackupType::Full,
            CompressionFormat::Zstd,
            "10.11.0".to_string(),
            "mydb".to_string(),
        );
        fs::write(
            in_progress_dir.join("manifest.json"),
            serde_json::to_string(&in_progress_manifest).unwrap(),
        )
        .unwrap();

        let other_db_dir = root.join("backup-20250101-otherdb");
        fs::create_dir_all(&other_db_dir).unwrap();
        let mut other_db_manifest = BackupManifest::new(
            "other-1".to_string(),
            BackupType::Full,
            CompressionFormat::Zstd,
            "10.11.0".to_string(),
            "other_db".to_string(),
        );
        other_db_manifest.created_at = "2025-01-01T00:00:00Z".to_string();
        other_db_manifest.status = crate::db::backup::BackupStatus::Completed;
        fs::write(
            other_db_dir.join("manifest.json"),
            serde_json::to_string(&other_db_manifest).unwrap(),
        )
        .unwrap();

        // 4. A copy the user made by hand in the same folder is not the profile's to delete
        let manual_dir = root.join("mydb_manual_20250101_000000");
        fs::create_dir_all(&manual_dir).unwrap();
        let mut manual_manifest = base_manifest.clone();
        manual_manifest.backup_id = "manual-1".to_string();
        manual_manifest.created_at = "2025-01-01T00:00:00Z".to_string();
        manual_manifest.manual = true;
        fs::write(
            manual_dir.join("manifest.json"),
            serde_json::to_string(&manual_manifest).unwrap(),
        )
        .unwrap();

        // Policy: max 1 backup for "mydb".
        let policy = RetentionPolicy {
            max_backups: Some(1),
            max_days: None,
        };

        let result = enforce_retention_for_database(root, &policy, Some("mydb")).unwrap();
        assert_eq!(result.scanned_backups, 2);
        assert_eq!(result.protected_base_backups, 1);
        assert_eq!(result.deleted_backups, 0);
        assert!(base_dir.exists(), "Base dir must remain untouched");
        assert!(manual_dir.exists(), "Manual copies must remain untouched");
        assert!(diff_dir.exists(), "Diff dir must remain untouched");
        assert!(
            in_progress_dir.exists(),
            "InProgress backup must never be deleted"
        );
        assert!(
            other_db_dir.exists(),
            "Backups of other databases must remain untouched"
        );
    }
}
