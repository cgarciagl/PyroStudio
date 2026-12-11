//! Connection settings and server validation for Firebird 4.0+ (dialect 3).

use std::time::Instant;

use super::backend::{FirebirdBackend, FirebirdConfig, DEFAULT_MAX_POOL_CONNECTIONS};
use super::row::DEFAULT_LEGACY_CHARSET;
use crate::db::error::PyroError;
use crate::db::models::{ConnectionConfig, ServerInfo};

pub const DEFAULT_PORT: u16 = 3050;
pub const MINIMUM_MAJOR_VERSION: u32 = 4;
pub const REQUIRED_SQL_DIALECT: i64 = 3;

/// Derives a friendly display name for the single database node (D2):
/// alias as-is, or file basename without extension when a path is provided.
pub fn display_database_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "firebird".to_string();
    }
    let last_segment = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    last_segment.to_string()
}

pub fn build_config(config: &ConnectionConfig) -> Result<FirebirdConfig, PyroError> {
    if config.tls.as_ref().is_some_and(|tls| tls.enabled) {
        return Err(PyroError::InvalidOperation(
            "Firebird usa cifrado de canal nativo (WireCrypt/ChaCha); para TLS adicional usa un túnel SSH.".into(),
        ));
    }
    let host = config.host.trim();
    if host.is_empty() {
        return Err(PyroError::InvalidOperation(
            "Firebird requiere un host de servidor.".into(),
        ));
    }
    let user = config.user.trim();
    if user.is_empty() {
        return Err(PyroError::InvalidOperation(
            "Firebird requiere un usuario.".into(),
        ));
    }
    let database = config
        .database
        .as_deref()
        .or(config.file_path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            PyroError::InvalidOperation(
                "Firebird requiere la ruta del archivo .fdb o el alias de la base de datos.".into(),
            )
        })?;
    let port = if config.port == 0 {
        DEFAULT_PORT
    } else {
        config.port
    };
    let role = config
        .role
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let legacy_charset = config
        .legacy_charset
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_LEGACY_CHARSET)
        .to_string();

    Ok(FirebirdConfig {
        host: host.to_string(),
        port,
        database: database.to_string(),
        user: user.to_string(),
        password: config.password.clone().unwrap_or_default(),
        role,
        legacy_charset,
    })
}

/// Opens one connection to validate settings, version >= 4.0, and dialect == 3,
/// then closes it.
pub async fn probe_server(config: &ConnectionConfig) -> Result<ServerInfo, PyroError> {
    let (backend, info) = open_with(config, 1).await?;
    use crate::db::backend::DatabaseBackend;
    backend.close().await;
    Ok(info)
}

/// Opens the connection pool used by an interactive session.
pub async fn open_backend(
    config: &ConnectionConfig,
) -> Result<(FirebirdBackend, ServerInfo), PyroError> {
    open_with(config, DEFAULT_MAX_POOL_CONNECTIONS).await
}

async fn open_with(
    config: &ConnectionConfig,
    max_connections: usize,
) -> Result<(FirebirdBackend, ServerInfo), PyroError> {
    let fb_config = build_config(config)?;
    let start = Instant::now();
    let backend = FirebirdBackend::new(fb_config, max_connections, config.read_only);
    let info = match backend.server_info(start).await {
        Ok(info) => info,
        Err(err) => {
            use crate::db::backend::DatabaseBackend;
            backend.close().await;
            return Err(err);
        }
    };
    Ok((backend, info))
}

/// Parses `(major, minor)` from a Firebird `ENGINE_VERSION` string such as
/// `"5.0.4"` or `"4.0.7"`.
pub fn major_minor_version(version: &str) -> Option<(u32, u32)> {
    let mut parts = version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty());
    let major = parts.next()?.parse().ok()?;
    let minor = match parts.next() {
        Some(p) => p.parse().ok()?,
        None => 0,
    };
    Some((major, minor))
}

/// Validates D3: minimum Firebird 4.0 and SQL dialect 3.
pub fn validate_server_compatibility(version: &str, dialect: i64) -> Result<(), PyroError> {
    match major_minor_version(version) {
        Some((major, _)) if major < MINIMUM_MAJOR_VERSION => {
            return Err(PyroError::InvalidOperation(format!(
                "Firebird {version} no es compatible. PyroStudio requiere Firebird {MINIMUM_MAJOR_VERSION}.0 o superior (se encontró {version})."
            )));
        }
        None => {
            return Err(PyroError::InvalidOperation(format!(
                "No se pudo determinar la versión de Firebird («{}»). PyroStudio requiere Firebird {MINIMUM_MAJOR_VERSION}.0 o superior.",
                version.trim()
            )));
        }
        Some(_) => {}
    }
    if dialect != REQUIRED_SQL_DIALECT {
        return Err(PyroError::InvalidOperation(format!(
            "La base de datos usa dialecto SQL {dialect}. PyroStudio requiere dialecto SQL {REQUIRED_SQL_DIALECT}."
        )));
    }
    Ok(())
}

pub fn server_info(version: String, user: String, database: String, ping_ms: u64) -> ServerInfo {
    ServerInfo {
        version: format!("Firebird {version}"),
        current_user: user,
        current_database: Some(display_database_name(&database)),
        ping_ms,
        warnings: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_minimum_version_and_dialect() {
        assert!(validate_server_compatibility("4.0.0", 3).is_ok());
        assert!(validate_server_compatibility("4.0.7", 3).is_ok());
        assert!(validate_server_compatibility("5.0.4", 3).is_ok());
        assert!(validate_server_compatibility("3.0.11", 3).is_err());
        assert!(validate_server_compatibility("2.5.9", 3).is_err());
        assert!(validate_server_compatibility("", 3).is_err());
        assert!(validate_server_compatibility("5.0.4", 1).is_err());
        assert!(validate_server_compatibility("4.0.7", 2).is_err());
    }

    #[test]
    fn extracts_display_database_name() {
        assert_eq!(
            display_database_name("/var/lib/firebird/data/pyro.fdb"),
            "pyro.fdb"
        );
        assert_eq!(
            display_database_name(r"C:\datos\empresa.fdb"),
            "empresa.fdb"
        );
        assert_eq!(display_database_name("employee"), "employee");
    }
}
