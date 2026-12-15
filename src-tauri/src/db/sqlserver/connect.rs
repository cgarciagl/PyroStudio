//! Connection settings and server validation for Microsoft SQL Server (2017–2025).

use std::time::Instant;

use mssql_tds::core::EncryptionSetting;

use super::backend::{SqlServerBackend, SqlServerConfig, DEFAULT_MAX_POOL_CONNECTIONS};
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::models::{ConnectionConfig, ServerInfo};

pub const DEFAULT_PORT: u16 = 1433;
pub const DEFAULT_DATABASE: &str = "master";

/// Formats the `mssql-tds` datasource string.
///
/// Accepts standard `host` + `port` (`tcp:host,1433`) as well as SQL Server
/// instance syntax (`localhost\SQLEXPRESS`, `(localdb)\MSSQLLocalDB`) or
/// explicit transport prefixes (`tcp:`, `np:`, `lpc:`).
pub fn format_datasource(host: &str, port: u16) -> String {
    let trimmed = host.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("tcp:")
        || lower.starts_with("np:")
        || lower.starts_with("lpc:")
        || lower.starts_with("(localdb)")
        || trimmed.contains('\\')
    {
        return trimmed.to_string();
    }
    let effective_port = if port == 0 { DEFAULT_PORT } else { port };
    format!("tcp:{trimmed},{effective_port}")
}

pub fn build_config(config: &ConnectionConfig) -> Result<SqlServerConfig, PyroError> {
    let host = config.host.trim();
    if host.is_empty() {
        return Err(PyroError::InvalidOperation(
            "SQL Server requiere un host o instancia de servidor.".into(),
        ));
    }

    let port = if config.port == 0 {
        DEFAULT_PORT
    } else {
        config.port
    };

    let database = config
        .database
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_DATABASE)
        .to_string();

    let user = config.user.trim().to_string();
    let password = config.password.clone().unwrap_or_default();
    let integrated_auth = user.is_empty();

    let (encryption_mode, trust_server_certificate) = match config.tls.as_ref() {
        Some(tls) if tls.enabled => (
            EncryptionSetting::Required,
            !tls.verify_certificate || tls.allow_insecure_tls,
        ),
        _ => (EncryptionSetting::Required, true),
    };

    Ok(SqlServerConfig {
        datasource: format_datasource(host, port),
        database,
        user,
        password,
        integrated_auth,
        encryption_mode,
        trust_server_certificate,
    })
}

/// Opens one connection to validate settings and read server version, then closes it.
pub async fn probe_server(config: &ConnectionConfig) -> Result<ServerInfo, PyroError> {
    let (backend, info) = open_with(config, 1).await?;
    backend.close().await;
    Ok(info)
}

/// Opens the connection pool used by an interactive session.
pub async fn open_backend(
    config: &ConnectionConfig,
) -> Result<(SqlServerBackend, ServerInfo), PyroError> {
    open_with(config, DEFAULT_MAX_POOL_CONNECTIONS).await
}

async fn open_with(
    config: &ConnectionConfig,
    max_connections: usize,
) -> Result<(SqlServerBackend, ServerInfo), PyroError> {
    let mssql_config = build_config(config)?;
    let start = Instant::now();
    let backend = SqlServerBackend::new(mssql_config, max_connections, config.read_only);
    let info = match backend.server_info(start).await {
        Ok(info) => info,
        Err(err) => {
            backend.close().await;
            return Err(err);
        }
    };
    Ok((backend, info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_tcp_and_special_datasources() {
        assert_eq!(format_datasource("localhost", 1433), "tcp:localhost,1433");
        assert_eq!(format_datasource("10.0.0.5", 0), "tcp:10.0.0.5,1433");
        assert_eq!(
            format_datasource(r"localhost\SQLEXPRESS", 1433),
            r"localhost\SQLEXPRESS"
        );
        assert_eq!(
            format_datasource(r"(localdb)\MSSQLLocalDB", 1433),
            r"(localdb)\MSSQLLocalDB"
        );
        assert_eq!(format_datasource("lpc:.", 1433), "lpc:.");
        assert_eq!(
            format_datasource(r"np:\\.\pipe\sql\query", 1433),
            r"np:\\.\pipe\sql\query"
        );
    }
}
