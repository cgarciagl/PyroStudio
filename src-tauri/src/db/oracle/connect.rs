//! Connection settings for Oracle. The profile's `database` field holds the
//! service name (`FREEPDB1`, `ORCLPDB1`); the schema shown in the tree is
//! chosen afterwards, like PostgreSQL schemas.

use std::time::Instant;

use super::backend::{OracleBackend, DEFAULT_MAX_POOL_CONNECTIONS};
use crate::db::error::PyroError;
use crate::db::models::{ConnectionConfig, ServerInfo};

pub const DEFAULT_PORT: u16 = 1521;

/// Service used when the profile names none: the pluggable database of
/// Oracle Database Free and of the official container images.
pub const DEFAULT_SERVICE: &str = "FREEPDB1";

/// Oldest release the catalog queries and `FETCH FIRST` paging support (12.2).
pub const MINIMUM_MAJOR_VERSION: u32 = 12;
pub const MINIMUM_MINOR_VERSION: u32 = 2;
pub const MINIMUM_VERSION: (u32, u32) = (MINIMUM_MAJOR_VERSION, MINIMUM_MINOR_VERSION);

pub fn service_name(config: &ConnectionConfig) -> &str {
    config
        .database
        .as_deref()
        .map(str::trim)
        .filter(|service| !service.is_empty())
        .unwrap_or(DEFAULT_SERVICE)
}

/// Easy Connect string. A host that already holds a full descriptor
/// (`(DESCRIPTION=...)`) or an Easy Connect string with a service
/// (`host:port/service`) is used as is.
pub fn connect_string(config: &ConnectionConfig) -> String {
    let host = config.host.trim();
    if host.starts_with('(') || host.contains('/') {
        return host.to_string();
    }
    let port = if config.port == 0 {
        DEFAULT_PORT
    } else {
        config.port
    };
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    format!("{host}:{port}/{}", service_name(config))
}

pub fn build_config(config: &ConnectionConfig) -> Result<oracledb::Config, PyroError> {
    if config.tls.as_ref().is_some_and(|tls| tls.enabled) {
        return Err(PyroError::InvalidOperation(
            crate::tr!("db.oracle.connect.__1").into(),
        ));
    }
    if config.user.trim().is_empty() {
        return Err(PyroError::InvalidOperation(
            crate::tr!("db.oracle.connect.__2").into(),
        ));
    }
    oracledb::Config::default()
        .set_credentials(config.user.trim(), config.password.as_deref().unwrap_or(""))
        .set_connect_string(&connect_string(config))
        .and_then(|config| config.set_program("PyroStudio"))
        .map_err(|error| {
            PyroError::InvalidOperation(crate::tr!("db.oracle.connect.__3", error = error))
        })
}

/// Opens one connection to validate the settings, then closes it.
pub async fn probe_server(config: &ConnectionConfig) -> Result<ServerInfo, PyroError> {
    let (backend, info) = open_with(config, 1).await?;
    use crate::db::backend::DatabaseBackend;
    backend.close().await;
    Ok(info)
}

/// Opens the connection set used by an interactive session.
pub async fn open_backend(
    config: &ConnectionConfig,
) -> Result<(OracleBackend, ServerInfo), PyroError> {
    open_with(config, DEFAULT_MAX_POOL_CONNECTIONS).await
}

async fn open_with(
    config: &ConnectionConfig,
    max_connections: usize,
) -> Result<(OracleBackend, ServerInfo), PyroError> {
    let driver_config = build_config(config)?;
    let start = Instant::now();
    let backend = OracleBackend::new(driver_config, max_connections, config.read_only);
    let info = backend.server_info(start).await?;
    Ok((backend, info))
}

/// Major and minor release of a version string such as `23.4.0.24.5` or `12.1.0.2`.
/// If only a major release is present (e.g. `19`), the minor release defaults to `0`.
pub fn major_minor_version(version: &str) -> Option<(u32, u32)> {
    let mut parts = version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty());
    let major = parts.next()?.parse().ok()?;
    let minor = match parts.next() {
        Some(part) => part.parse().ok()?,
        None => 0,
    };
    Some((major, minor))
}

/// Major release of a version string such as `23.4.0.24.5`.
pub fn major_version(version: &str) -> Option<u32> {
    major_minor_version(version).map(|(major, _)| major)
}

pub fn version_warnings(version: &str) -> Vec<String> {
    match major_minor_version(version) {
        Some(parsed) if parsed < MINIMUM_VERSION => vec![crate::tr!(
            "db.oracle.connect._b1",
            version = version,
            minimum_major_version = MINIMUM_MAJOR_VERSION,
            minimum_minor_version = MINIMUM_MINOR_VERSION
        )],
        Some(_) => Vec::new(),
        None => {
            let trimmed = version.trim();
            if trimmed.is_empty() {
                vec![crate::tr!(
                    "db.oracle.connect.__4",
                    minimum_major_version = MINIMUM_MAJOR_VERSION,
                    minimum_minor_version = MINIMUM_MINOR_VERSION
                )]
            } else {
                vec![crate::tr!(
                    "db.oracle.connect.__5",
                    trimmed = trimmed,
                    minimum_major_version = MINIMUM_MAJOR_VERSION,
                    minimum_minor_version = MINIMUM_MINOR_VERSION
                )]
            }
        }
    }
}

pub fn server_info(
    version: String,
    user: String,
    schema: Option<String>,
    ping_ms: u64,
) -> ServerInfo {
    let warnings = version_warnings(&version);
    ServerInfo {
        version: format!("Oracle {version}"),
        current_user: user,
        current_database: schema,
        ping_ms,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::engine::DbEngine;

    fn config(host: &str, port: u16, database: Option<&str>) -> ConnectionConfig {
        ConnectionConfig {
            engine: DbEngine::Oracle,
            file_path: None,
            host: host.into(),
            port,
            user: "pyro".into(),
            password: None,
            credential_id: None,
            database: database.map(Into::into),
            tunnel: None,
            tls: None,
            ssh_tunnel: None,
            saved_connection_id: None,
            saved_connection_name: None,
            environment: None,
            read_only: false,
            role: None,
            legacy_charset: None,
        }
    }

    #[test]
    fn builds_easy_connect_strings() {
        assert_eq!(connect_string(&config("db", 0, None)), "db:1521/FREEPDB1");
        assert_eq!(
            connect_string(&config("db", 1522, Some(" ORCLPDB1 "))),
            "db:1522/ORCLPDB1"
        );
        assert_eq!(connect_string(&config("::1", 0, Some("x"))), "[::1]:1521/x");
        assert_eq!(
            connect_string(&config("db:1530/SVC", 0, None)),
            "db:1530/SVC"
        );
        let descriptor =
            "(DESCRIPTION=(ADDRESS=(HOST=db)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=X)))";
        assert_eq!(connect_string(&config(descriptor, 0, None)), descriptor);
    }

    #[test]
    fn parses_major_and_minor_versions() {
        assert_eq!(major_minor_version("11.2.0.4"), Some((11, 2)));
        assert_eq!(major_minor_version("12.1.0.2"), Some((12, 1)));
        assert_eq!(major_minor_version("12.2.0.1"), Some((12, 2)));
        assert_eq!(major_minor_version("19.3.0.0"), Some((19, 3)));
        assert_eq!(major_minor_version("21.3.0.0"), Some((21, 3)));
        assert_eq!(major_minor_version("23.4.0.24.5"), Some((23, 4)));
        assert_eq!(major_minor_version("19"), Some((19, 0)));
        assert_eq!(major_minor_version("unknown"), None);
        assert_eq!(major_minor_version(""), None);
        assert_eq!(major_version("23.4.0.24.5"), Some(23));
    }

    #[test]
    fn warns_about_old_and_unknown_releases() {
        // 11g and 12.1 are below 12.2 -> must warn
        assert_eq!(version_warnings("11.2.0.4").len(), 1);
        assert_eq!(version_warnings("12.1.0.2").len(), 1);
        assert_eq!(version_warnings("12").len(), 1);

        // 12.2, 19c, 21c, 23ai are supported -> no warnings
        assert!(version_warnings("12.2.0.1").is_empty());
        assert!(version_warnings("19.3.0.0").is_empty());
        assert!(version_warnings("21.3.0.0").is_empty());
        assert!(version_warnings("23.4.0.24.5").is_empty());

        // Unknown / unparseable versions must warn explicitly
        assert_eq!(version_warnings("").len(), 1);
        assert_eq!(version_warnings("unknown").len(), 1);
    }
}
