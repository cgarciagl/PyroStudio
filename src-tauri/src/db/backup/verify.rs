use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::manifest::{BackupManifest, CompressionFormat};
use crate::db::error::PyroError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupVerificationResult {
    pub valid: bool,
    pub total_files: usize,
    pub verified_files: usize,
    /// Files whose content changed or cannot be read.
    pub corrupted_files: Vec<String>,
    pub missing_files: Vec<String>,
    pub decompression_errors: Vec<String>,
    /// What happened with each file above, explained.
    pub errors: Vec<String>,
}

pub fn calculate_file_sha256(path: &Path) -> Result<String, PyroError> {
    let mut file = File::open(path).map_err(|e| {
        PyroError::Io(crate::tr!(
            "common.db_backup_restore___3",
            path = format!("{:?}", path),
            e = e
        ))
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|e| {
            PyroError::Io(crate::tr!(
                "db.backup.verify.__2",
                path = format!("{:?}", path),
                e = e
            ))
        })?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn verify_chunk_decompression(
    path: &Path,
    compression: CompressionFormat,
) -> Result<u64, PyroError> {
    let file = File::open(path).map_err(|e| {
        PyroError::Io(crate::tr!(
            "db.backup.verify.__3",
            path = format!("{:?}", path),
            e = e
        ))
    })?;

    let mut count = 0u64;
    let mut buffer = [0u8; 64 * 1024];

    match compression {
        CompressionFormat::Zstd => {
            let mut decoder = zstd::Decoder::new(file).map_err(|e| {
                PyroError::Io(crate::tr!(
                    "common.db_backup_restore___4",
                    path = format!("{:?}", path),
                    e = e
                ))
            })?;
            loop {
                let n = decoder
                    .read(&mut buffer)
                    .map_err(|e| PyroError::Io(format!("Chunk zstd corrupto '{path:?}': {e}")))?;
                if n == 0 {
                    break;
                }
                count += n as u64;
            }
        }
        CompressionFormat::Gzip => {
            let mut decoder = flate2::read::GzDecoder::new(file);
            loop {
                let n = decoder
                    .read(&mut buffer)
                    .map_err(|e| PyroError::Io(format!("Chunk gzip corrupto '{path:?}': {e}")))?;
                if n == 0 {
                    break;
                }
                count += n as u64;
            }
        }
        CompressionFormat::None => {
            let mut reader = file;
            loop {
                let n = reader.read(&mut buffer).map_err(|e| {
                    PyroError::Io(crate::tr!(
                        "common.db_backup_restore__b1",
                        path = format!("{:?}", path),
                        e = e
                    ))
                })?;
                if n == 0 {
                    break;
                }
                count += n as u64;
            }
        }
    }
    Ok(count)
}

pub fn verify_backup(backup_dir: &Path) -> Result<BackupVerificationResult, PyroError> {
    let manifest_path = backup_dir.join("manifest.json");
    if !manifest_path.exists() {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "db.backup.verify.__5",
            backup_dir = format!("{:?}", backup_dir)
        )));
    }

    let manifest_content = std::fs::read_to_string(&manifest_path)
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.verify.__6", e = e)))?;

    let manifest: BackupManifest = serde_json::from_str(&manifest_content).map_err(|e| {
        PyroError::InvalidOperation(crate::tr!("common.db_backup_restore___6", e = e))
    })?;

    let mut total_files = 0usize;
    let mut verified_files = 0usize;
    let mut corrupted_files = Vec::new();
    let mut missing_files = Vec::new();
    let mut decompression_errors = Vec::new();
    let mut errors = Vec::new();

    // 1. Verify schema files
    for table in &manifest.tables {
        if !table.schema_file.is_empty() {
            total_files += 1;
            let schema_path =
                match super::restore::resolve_contained_path(backup_dir, &table.schema_file) {
                    Ok(p) => p,
                    Err(e) => {
                        corrupted_files.push(table.schema_file.clone());
                        errors.push(crate::tr!(
                            "db.backup.verify.__8",
                            schema_file = table.schema_file,
                            e = e
                        ));
                        continue;
                    }
                };
            if !schema_path.exists() {
                missing_files.push(table.schema_file.clone());
                errors.push(crate::tr!(
                    "db.backup.verify.__9",
                    schema_file = table.schema_file
                ));
                continue;
            }
            match calculate_file_sha256(&schema_path) {
                Ok(hash) => {
                    if hash.eq_ignore_ascii_case(&table.schema_sha256) {
                        verified_files += 1;
                    } else {
                        corrupted_files.push(table.schema_file.clone());
                        errors.push(crate::tr!(
                            "db.backup.verify._b2",
                            schema_file = table.schema_file,
                            schema_sha256 = table.schema_sha256,
                            hash = hash
                        ));
                    }
                }
                Err(err) => {
                    corrupted_files.push(table.schema_file.clone());
                    errors.push(crate::tr!(
                        "db.backup.verify._b3",
                        schema_file = table.schema_file,
                        err = err
                    ));
                }
            }
        }

        // 2. Verify data chunks
        let base_dir_and_compression: Option<(
            std::path::PathBuf,
            super::manifest::CompressionFormat,
        )> = if table.is_differential_unchanged {
            if let Some(base_str) = manifest.base_backup_dir.as_deref() {
                if crate::file_grants::require(base_str).is_err() {
                    errors.push(crate::tr!(
                        "db.backup.verify.__10",
                        name = table.name,
                        base_str = base_str
                    ));
                    for chunk in &table.chunks {
                        total_files += 1;
                        corrupted_files.push(chunk.file_name.clone());
                    }
                    continue;
                }
                let base_path = std::path::PathBuf::from(base_str);
                let base_comp = std::fs::read_to_string(base_path.join("manifest.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str::<BackupManifest>(&s).ok())
                    .map(|m| m.compression)
                    .unwrap_or(manifest.compression);
                Some((base_path, base_comp))
            } else {
                None
            }
        } else {
            None
        };

        for chunk in &table.chunks {
            total_files += 1;
            let (base_for_chunk, chunk_compression) = match &base_dir_and_compression {
                Some((base_dir, base_comp)) => (base_dir.as_path(), *base_comp),
                None => (backup_dir, manifest.compression),
            };
            let chunk_path =
                match super::restore::resolve_contained_path(base_for_chunk, &chunk.file_name) {
                    Ok(p) => p,
                    Err(e) => {
                        corrupted_files.push(chunk.file_name.clone());
                        errors.push(crate::tr!(
                            "db.backup.verify.__11",
                            file_name = chunk.file_name,
                            e = e
                        ));
                        continue;
                    }
                };
            if !chunk_path.exists() {
                missing_files.push(chunk.file_name.clone());
                errors.push(crate::tr!(
                    "db.backup.verify.__12",
                    file_name = chunk.file_name
                ));
                continue;
            }

            match calculate_file_sha256(&chunk_path) {
                Ok(hash) => {
                    if hash.eq_ignore_ascii_case(&chunk.sha256) {
                        // Check decompressibility
                        match verify_chunk_decompression(&chunk_path, chunk_compression) {
                            Ok(_) => verified_files += 1,
                            Err(e) => {
                                decompression_errors.push(chunk.file_name.clone());
                                errors.push(crate::tr!(
                                    "db.backup.verify.__13",
                                    file_name = chunk.file_name,
                                    e = e
                                ));
                            }
                        }
                    } else {
                        corrupted_files.push(chunk.file_name.clone());
                        errors.push(crate::tr!(
                            "db.backup.verify._b4",
                            file_name = chunk.file_name,
                            sha256 = chunk.sha256,
                            hash = hash
                        ));
                    }
                }
                Err(err) => {
                    corrupted_files.push(chunk.file_name.clone());
                    errors.push(crate::tr!(
                        "db.backup.chunkVerifyError",
                        file_name = chunk.file_name,
                        err = err
                    ));
                }
            }
        }
    }

    Ok(BackupVerificationResult {
        valid: corrupted_files.is_empty()
            && missing_files.is_empty()
            && decompression_errors.is_empty(),
        total_files,
        verified_files,
        corrupted_files,
        missing_files,
        decompression_errors,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::backup::manifest::{
        BackupStatus, BackupType, ChunkManifest, CompressionFormat, TableBackupManifest,
    };
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::fs;
    use std::io::Write;

    #[test]
    fn verify_backup_handles_differential_compression_and_blocks_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let base_dir = tmp.path().join("base_full");
        let diff_dir = tmp.path().join("diff_inc");
        fs::create_dir_all(base_dir.join("data")).unwrap();
        fs::create_dir_all(diff_dir.join("schema")).unwrap();

        // Create a Gzip-compressed chunk in the base backup
        let chunk_rel = "data/users.00001.sql.gz";
        let chunk_path = base_dir.join(chunk_rel);
        {
            let f = fs::File::create(&chunk_path).unwrap();
            let mut enc = GzEncoder::new(f, Compression::default());
            enc.write_all(b"INSERT INTO `users` VALUES (1);\n").unwrap();
            enc.finish().unwrap();
        }
        let chunk_sha = calculate_file_sha256(&chunk_path).unwrap();

        let mut base_manifest = BackupManifest::new(
            "base-1".into(),
            BackupType::Full,
            CompressionFormat::Gzip,
            "8.0.36".into(),
            "app".into(),
        );
        base_manifest.status = BackupStatus::Completed;
        fs::write(
            base_dir.join("manifest.json"),
            serde_json::to_string(&base_manifest).unwrap(),
        )
        .unwrap();

        // Create a Zstd differential backup referencing the Gzip base backup
        let schema_rel = "schema/users.sql";
        let schema_path = diff_dir.join(schema_rel);
        fs::write(&schema_path, "CREATE TABLE `users` (id INT);").unwrap();
        let schema_sha = calculate_file_sha256(&schema_path).unwrap();

        let mut diff_manifest = BackupManifest::new(
            "diff-1".into(),
            BackupType::Differential,
            CompressionFormat::Zstd,
            "8.0.36".into(),
            "app".into(),
        );
        diff_manifest.status = BackupStatus::Completed;
        diff_manifest.base_backup_dir = Some(base_dir.to_string_lossy().to_string());
        diff_manifest.tables.push(TableBackupManifest {
            name: "users".into(),
            table_type: "BASE TABLE".into(),
            engine: Some("InnoDB".into()),
            is_transactional: true,
            schema_file: schema_rel.into(),
            schema_sha256: schema_sha,
            is_differential_unchanged: true,
            chunks: vec![ChunkManifest {
                chunk_index: 1,
                file_name: chunk_rel.into(),
                first_key: None,
                last_key: None,
                rows: 1,
                uncompressed_bytes: 32,
                compressed_bytes: fs::metadata(&chunk_path).unwrap().len(),
                sha256: chunk_sha,
                completed: true,
            }],
            total_rows: 1,
            total_uncompressed_bytes: 32,
            total_compressed_bytes: fs::metadata(&chunk_path).unwrap().len(),
            completed: true,
            checksum: None,
        });
        fs::write(
            diff_dir.join("manifest.json"),
            serde_json::to_string(&diff_manifest).unwrap(),
        )
        .unwrap();

        // Grant base_dir as if chosen via dialog and verify differential passes with base Gzip compression
        crate::file_grants::grant(&base_dir);
        let res = verify_backup(&diff_dir).unwrap();
        assert!(
            res.valid,
            "Expected valid differential backup, got errors: {:?}",
            res.errors
        );
        assert_eq!(res.verified_files, 2);

        // Now inject a path traversal in schema_file and verify it is rejected
        diff_manifest.tables[0].schema_file = "../outside.sql".into();
        fs::write(
            diff_dir.join("manifest.json"),
            serde_json::to_string(&diff_manifest).unwrap(),
        )
        .unwrap();
        let bad = verify_backup(&diff_dir).unwrap();
        assert!(!bad.valid);
        assert!(bad.corrupted_files.contains(&"../outside.sql".to_string()));
    }
}
