//! Profile runs that write one logical `.sql` file per copy, the format of
//! PostgreSQL profiles. Copies are named
//! `<database>_<schema>_<YYYYMMDD>_<HHMMSS>_<tag>.sql`, where the tag identifies
//! the profile: retention only ever deletes files that carry it, so two profiles
//! (or the user's own files) can share a folder.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDateTime, Utc};
use sha2::{Digest, Sha256};

use super::profile::BackupProfile;
use super::retention::{RetentionPolicy, RetentionResult};
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::models::{SqlDumpRequest, SqlDumpSummary};
use crate::db::sql_dump::export_sql_dump;

const STAMP_FORMAT: &str = "%Y%m%d_%H%M%S";
/// `YYYYMMDD_HHMMSS`.
const STAMP_LEN: usize = 15;

/// Marks the files of one profile.
fn profile_tag(profile: &BackupProfile) -> String {
    let digest = Sha256::digest(profile.id.as_bytes());
    digest[..4].iter().map(|b| format!("{b:02x}")).collect()
}

/// Database and schema names may hold characters that file systems reject.
fn file_safe(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect()
}

pub(super) fn output_path(profile: &BackupProfile, now: DateTime<Utc>) -> PathBuf {
    let mut parts = Vec::new();
    if let Some(database) = profile.server_database.as_deref() {
        parts.push(file_safe(database));
    }
    parts.push(file_safe(&profile.database));
    parts.push(now.format(STAMP_FORMAT).to_string());
    parts.push(profile_tag(profile));
    Path::new(&profile.target_dir).join(format!("{}.sql", parts.join("_")))
}

/// When `file_name` was written, if it is a copy made by the profile of `tag`.
fn copy_time(file_name: &str, tag: &str) -> Option<DateTime<Utc>> {
    let stem = file_name.strip_suffix(&format!("_{tag}.sql"))?;
    let stamp = stem.get(stem.len().checked_sub(STAMP_LEN)?..)?;
    NaiveDateTime::parse_from_str(stamp, STAMP_FORMAT)
        .ok()
        .map(|time| time.and_utc())
}

pub(super) async fn write_copy(
    profile: &BackupProfile,
    backend: &dyn DatabaseBackend,
    path: &Path,
) -> Result<SqlDumpSummary, PyroError> {
    fs::create_dir_all(&profile.target_dir)
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.profile._b3", e = e)))?;
    export_sql_dump(
        backend,
        SqlDumpRequest {
            database: profile.database.clone(),
            tables: profile.tables.clone(),
            export_mode: "structure_and_data".into(),
            include_drop_table: true,
            include_routines: profile.include_routines,
            include_triggers: profile.include_triggers,
            include_views: profile.include_views,
            // The restore dialog picks (and creates) the target.
            include_create_database: Some(false),
            insert_batch_size: None,
            output_file_path: Some(path.to_string_lossy().into_owned()),
            include_replication_coordinates: None,
            masking: None,
        },
    )
    .await
}

/// Applies the policy to the copies of `profile`. The newest one always stays,
/// even when it is older than the maximum age.
pub fn enforce_sql_retention(
    profile: &BackupProfile,
    policy: &RetentionPolicy,
) -> Result<RetentionResult, PyroError> {
    let mut result = RetentionResult {
        scanned_backups: 0,
        deleted_backups: 0,
        retained_backups: 0,
        protected_base_backups: 0,
        freed_bytes: 0,
        deleted_directories: Vec::new(),
    };
    let target = Path::new(&profile.target_dir);
    if !target.is_dir() {
        return Ok(result);
    }
    let tag = profile_tag(profile);
    let entries = fs::read_dir(target)
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.retention._b1", e = e)))?;
    let mut copies: Vec<(DateTime<Utc>, PathBuf, u64)> = entries
        .flatten()
        .filter_map(|entry| {
            let time = copy_time(entry.file_name().to_str()?, &tag)?;
            let metadata = entry.metadata().ok().filter(|m| m.is_file())?;
            Some((time, entry.path(), metadata.len()))
        })
        .collect();
    copies.sort_by_key(|copy| std::cmp::Reverse(copy.0));

    result.scanned_backups = copies.len();
    let now = Utc::now();
    for (index, (time, path, size)) in copies.into_iter().enumerate() {
        if index > 0
            && policy.expires(index, (now - time).num_days())
            && fs::remove_file(&path).is_ok()
        {
            result.deleted_backups += 1;
            result.freed_bytes += size;
            result
                .deleted_directories
                .push(path.to_string_lossy().into_owned());
        } else {
            result.retained_backups += 1;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, dir: &Path) -> BackupProfile {
        let mut profile = BackupProfile::new("p", "c", "public", &dir.to_string_lossy());
        profile.id = id.into();
        profile.backup_format = "sql".into();
        profile.server_database = Some("mi tienda/1".into());
        profile
    }

    #[test]
    fn retention_only_touches_the_copies_of_its_profile() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (profile("a", dir.path()), profile("b", dir.path()));
        let now = Utc::now();
        let write = |p: &BackupProfile, days: i64| {
            let path = output_path(p, now - chrono::Duration::days(days));
            fs::write(&path, "x").unwrap();
            path
        };
        let a_paths: Vec<PathBuf> = [0, 1, 2, 40].iter().map(|d| write(&a, *d)).collect();
        let b_old = write(&b, 90);
        let own = dir.path().join("public_20200101_000000.sql");
        fs::write(&own, "x").unwrap();
        assert!(a_paths[0]
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("mi_tienda_1_public_"));

        // 0 days means no age limit.
        let unlimited = RetentionPolicy {
            max_backups: None,
            max_days: Some(0),
        };
        assert_eq!(
            enforce_sql_retention(&a, &unlimited)
                .unwrap()
                .deleted_backups,
            0
        );

        let policy = RetentionPolicy {
            max_backups: Some(2),
            max_days: Some(30),
        };
        let result = enforce_sql_retention(&a, &policy).unwrap();
        assert_eq!((result.scanned_backups, result.deleted_backups), (4, 2));
        assert!(a_paths[0].exists() && a_paths[1].exists());
        assert!(!a_paths[2].exists() && !a_paths[3].exists());
        assert!(own.exists());

        // The only copy left stays even though it is past the maximum age.
        assert_eq!(
            enforce_sql_retention(&b, &policy).unwrap().deleted_backups,
            0
        );
        assert!(b_old.exists());
    }
}
