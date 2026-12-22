use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::ConnectionConfig;

/// Storage directory for backup automation and profiles.
pub fn backup_meta_dir() -> PathBuf {
    let workspace = crate::workspace::service::WorkspaceManager::new(
        crate::workspace::service::default_config_path(),
    );
    match workspace.root() {
        Ok(root) => root.join(".pyro").join("backups"),
        Err(_) => dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("PyroStudio")
            .join("backups"),
    }
}

pub fn profiles_file_path() -> PathBuf {
    backup_meta_dir().join("profiles.json")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BackupProfile {
    pub id: String,
    pub name: String,
    pub connection_id: String,
    /// Engine the profile was created on (older profiles: MariaDB/MySQL).
    #[serde(default)]
    pub engine: DbEngine,
    /// PostgreSQL: server database that holds the schema named in `database`.
    #[serde(default)]
    pub server_database: Option<String>,
    pub database: String,
    pub target_dir: String,
    pub backup_format: String,           // "directory" | "sql"
    pub structured_type: Option<String>, // "full" | "differential"
    pub base_backup_dir: Option<String>,
    pub compression: Option<String>, // "zstd" | "gzip" | "none"
    pub zstd_level: Option<u32>,
    pub chunk_size_rows: Option<usize>,
    pub tables: Option<Vec<String>>,
    pub include_views: bool,
    pub include_routines: bool,
    pub include_triggers: bool,
    pub schedule_enabled: bool,
    pub schedule_interval_hours: u32,
    pub retention_max_backups: Option<usize>,
    pub retention_max_days: Option<u32>,
    pub last_run_at: Option<String>,
    pub last_status: Option<String>,
    pub created_at: String,
}

impl BackupProfile {
    pub fn new(name: &str, connection_id: &str, database: &str, target_dir: &str) -> Self {
        let now = chrono::Local::now().to_rfc3339();
        Self {
            id: format!("bp-{}", chrono::Utc::now().timestamp_millis()),
            name: name.to_string(),
            connection_id: connection_id.to_string(),
            engine: DbEngine::MySql,
            server_database: None,
            database: database.to_string(),
            target_dir: target_dir.to_string(),
            backup_format: "directory".to_string(),
            structured_type: Some("full".to_string()),
            base_backup_dir: None,
            compression: Some("zstd".to_string()),
            zstd_level: Some(3),
            chunk_size_rows: Some(50000),
            tables: None,
            include_views: true,
            include_routines: true,
            include_triggers: true,
            schedule_enabled: false,
            schedule_interval_hours: 24,
            retention_max_backups: Some(7),
            retention_max_days: Some(30),
            last_run_at: None,
            last_status: None,
            created_at: now,
        }
    }

    /// Ties the profile to the open connection. Every PostgreSQL database has a
    /// `public` schema, so the schema name alone does not say what to back up.
    pub fn bind_to(&mut self, config: &ConnectionConfig) {
        self.engine = config.engine;
        if config.engine == DbEngine::Postgres {
            self.connection_id = connection_key(config);
            self.server_database = server_database(config);
            self.backup_format = "sql".to_string();
        }
    }

    /// Keeps the connection of the stored version when a profile is edited.
    pub fn keep_binding(&mut self, stored: &BackupProfile) {
        self.engine = stored.engine;
        self.connection_id = stored.connection_id.clone();
        self.server_database = stored.server_database.clone();
    }

    /// Whether running the profile on this connection backs up the right server.
    pub fn belongs_to(&self, config: &ConnectionConfig) -> bool {
        self.engine == config.engine
            && (self.engine != DbEngine::Postgres
                || (self.connection_id == connection_key(config)
                    && self.server_database == server_database(config)))
    }

    /// Whether the scheduler may run the profile on this connection.
    pub fn is_scheduled_for(&self, config: &ConnectionConfig) -> bool {
        self.belongs_to(config)
            && (self.engine == DbEngine::Postgres
                || config.database.as_deref() == Some(self.database.as_str()))
    }

    /// One `.sql` file per copy instead of a structured directory.
    pub fn writes_sql_file(&self) -> bool {
        self.backup_format == "sql"
    }

    /// What the profile backs up, as shown to the user (`shop.public`).
    pub fn source_label(&self) -> String {
        match &self.server_database {
            Some(database) => format!("{database}.{}", self.database),
            None => self.database.clone(),
        }
    }
}

/// The saved connection, or its address when it was never saved.
fn connection_key(config: &ConnectionConfig) -> String {
    if let Some(id) = config
        .saved_connection_id
        .as_deref()
        .filter(|id| !id.is_empty())
    {
        return id.to_string();
    }
    let mut key = format!("{}:{}", config.host, config.port);
    if let Some(ssh) = config.ssh_tunnel.as_ref().filter(|t| t.enabled) {
        key.push_str(&format!(" ssh {}:{}", ssh.ssh_host, ssh.ssh_port));
    }
    if let Some(tunnel) = config.tunnel.as_ref().filter(|t| t.enabled) {
        key.push_str(&format!(" http {}", tunnel.url));
    }
    key
}

fn server_database(config: &ConnectionConfig) -> Option<String> {
    config.database.clone().filter(|name| !name.is_empty())
}

pub fn load_profiles() -> Result<Vec<BackupProfile>, PyroError> {
    let path = profiles_file_path();
    if !path.exists() {
        return Ok(Vec::new());
    }

    let content = fs::read_to_string(&path)
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.profile._b1", e = e)))?;

    if content.trim().is_empty() {
        return Ok(Vec::new());
    }

    let profiles: Vec<BackupProfile> = serde_json::from_str(&content)
        .map_err(|e| PyroError::InvalidOperation(crate::tr!("db.backup.profile._b2", e = e)))?;

    Ok(profiles)
}

pub fn save_profile(profile: BackupProfile) -> Result<(), PyroError> {
    let dir = backup_meta_dir();
    fs::create_dir_all(&dir)
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.profile._b3", e = e)))?;

    let mut profiles = load_profiles().unwrap_or_default();
    if let Some(existing) = profiles.iter_mut().find(|p| p.id == profile.id) {
        *existing = profile;
    } else {
        profiles.push(profile);
    }

    let json = serde_json::to_string_pretty(&profiles).map_err(|e| {
        PyroError::InvalidOperation(crate::tr!("db.backup.profilesSerializeError", e = e))
    })?;

    let tmp_path = dir.join("profiles.tmp");
    fs::write(&tmp_path, json.as_bytes())
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.profile.__1", e = e)))?;

    fs::rename(&tmp_path, profiles_file_path())
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.profile._b4", e = e)))?;

    Ok(())
}

pub fn delete_profile(id: &str) -> Result<(), PyroError> {
    let dir = backup_meta_dir();
    let mut profiles = load_profiles().unwrap_or_default();
    let len_before = profiles.len();
    profiles.retain(|p| p.id != id);

    if profiles.len() == len_before {
        return Ok(());
    }

    let json = serde_json::to_string_pretty(&profiles).map_err(|e| {
        PyroError::InvalidOperation(crate::tr!("db.backup.profilesSerializeError", e = e))
    })?;

    let tmp_path = dir.join("profiles.tmp");
    fs::write(&tmp_path, json.as_bytes())
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.profile.__1", e = e)))?;

    fs::rename(&tmp_path, profiles_file_path())
        .map_err(|e| PyroError::Io(crate::tr!("db.backup.profilesUpdateError", e = e)))?;

    Ok(())
}

pub fn find_profile(id: &str) -> Result<BackupProfile, PyroError> {
    let profiles = load_profiles()?;
    profiles
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| PyroError::InvalidOperation(crate::tr!("db.backup.profile._b5", id = id)))
}

pub fn update_profile_status(id: &str, status: &str) -> Result<(), PyroError> {
    let mut profiles = load_profiles()?;
    if let Some(profile) = profiles.iter_mut().find(|p| p.id == id) {
        profile.last_run_at = Some(chrono::Local::now().to_rfc3339());
        profile.last_status = Some(status.to_string());

        let json = serde_json::to_string_pretty(&profiles).map_err(|e| {
            PyroError::InvalidOperation(crate::tr!("db.backup.profilesSerializeError", e = e))
        })?;

        let dir = backup_meta_dir();
        let tmp_path = dir.join("profiles.tmp");
        fs::write(&tmp_path, json.as_bytes())
            .map_err(|e| PyroError::Io(crate::tr!("db.backup.tempWriteError", e = e)))?;

        fs::rename(&tmp_path, profiles_file_path())
            .map_err(|e| PyroError::Io(crate::tr!("db.backup.profilesSaveError", e = e)))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(json: serde_json::Value) -> ConnectionConfig {
        serde_json::from_value(json).unwrap()
    }

    fn postgres(database: &str, saved_id: Option<&str>) -> ConnectionConfig {
        config(serde_json::json!({
            "engine": "postgres", "host": "db", "port": 5432, "user": "u",
            "database": database, "saved_connection_id": saved_id,
        }))
    }

    #[test]
    fn postgres_profile_only_runs_on_its_own_connection_and_database() {
        let mut profile = BackupProfile::new("p", "default", "public", "/tmp");
        profile.bind_to(&postgres("shop", Some("c1")));
        assert!(profile.writes_sql_file());
        assert_eq!(profile.source_label(), "shop.public");
        assert!(profile.is_scheduled_for(&postgres("shop", Some("c1"))));
        assert!(!profile.is_scheduled_for(&postgres("other", Some("c1"))));
        assert!(!profile.is_scheduled_for(&postgres("shop", Some("c2"))));
        assert!(!profile.is_scheduled_for(&postgres("shop", None)));
    }

    #[test]
    fn profiles_saved_before_postgres_stay_on_mysql() {
        let mut json =
            serde_json::to_value(BackupProfile::new("p", "default", "shop", "/tmp")).unwrap();
        let fields = json.as_object_mut().unwrap();
        fields.remove("engine");
        fields.remove("server_database");
        let profile: BackupProfile = serde_json::from_value(json).unwrap();
        let mysql = config(serde_json::json!({ "host": "db", "database": "shop" }));
        assert!(profile.is_scheduled_for(&mysql));
        assert!(!profile.belongs_to(&postgres("shop", None)));
    }
}
