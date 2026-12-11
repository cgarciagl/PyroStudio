use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgSslMode};
use sqlx::Executor;
use std::path::Path;
use std::time::{Duration, Instant};

use super::backend::{PostgresBackend, DEFAULT_MAX_POOL_CONNECTIONS, DEFAULT_MIN_POOL_CONNECTIONS};
use crate::db::error::PyroError;
use crate::db::models::{ConnectionConfig, ServerInfo};

/// Database used when the profile names none.
pub const DEFAULT_DATABASE: &str = "postgres";

pub const DEFAULT_PORT: u16 = 5432;

/// Lists non-template databases the current role is allowed to connect to.
pub const LIST_SERVER_DATABASES_SQL: &str = "SELECT datname::text \
     FROM pg_database \
     WHERE datistemplate = false \
       AND datallowconn = true \
       AND has_database_privilege(oid, 'CONNECT') \
     ORDER BY datname";

/// Session settings every connection needs: literals are inlined with only
/// quotes doubled, which is safe only with standard-conforming strings.
const SESSION_SETUP: &str = "SET standard_conforming_strings = on; SET client_encoding = 'UTF8'";

pub fn database_name(config: &ConnectionConfig) -> &str {
    config
        .database
        .as_deref()
        .map(str::trim)
        .filter(|db| !db.is_empty())
        .unwrap_or(DEFAULT_DATABASE)
}

pub fn build_connect_options(config: &ConnectionConfig) -> Result<PgConnectOptions, PyroError> {
    let port = if config.port == 0 {
        DEFAULT_PORT
    } else {
        config.port
    };
    let mut opts = PgConnectOptions::new()
        .host(&config.host)
        .port(port)
        .username(&config.user)
        .database(database_name(config))
        .application_name("PyroStudio")
        // The simple protocol needs no prepared statements.
        .statement_cache_capacity(0);
    if let Some(password) = config.password.as_deref().filter(|p| !p.is_empty()) {
        opts = opts.password(password);
    }
    opts = match &config.tls {
        Some(tls) if tls.enabled => {
            let mode = if tls.verify_certificate {
                if config
                    .ssh_tunnel
                    .as_ref()
                    .is_some_and(|tunnel| tunnel.enabled)
                {
                    PgSslMode::VerifyCa
                } else {
                    PgSslMode::VerifyFull
                }
            } else if tls.allow_insecure_tls {
                PgSslMode::Require
            } else {
                return Err(PyroError::InvalidOperation(
                    "Desactivar la validación de certificados requiere habilitar explícitamente «Permitir TLS inseguro».".into(),
                ));
            };
            let mut opts = opts.ssl_mode(mode);
            if let Some(ca_path) = tls
                .ca_cert_path
                .as_deref()
                .filter(|path| !path.trim().is_empty())
            {
                opts = opts.ssl_root_cert(Path::new(ca_path));
            }
            opts
        }
        Some(_) => opts.ssl_mode(PgSslMode::Disable),
        // Like libpq: encrypt when the server offers it.
        None => opts.ssl_mode(PgSslMode::Prefer),
    };
    Ok(opts)
}

fn pool_options(read_only: bool) -> PgPoolOptions {
    PgPoolOptions::new().after_connect(move |conn, _meta| {
        Box::pin(async move {
            conn.execute(SESSION_SETUP).await?;
            // Second barrier for read-only connections: the server itself
            // rejects writes, even those hidden in functions.
            if read_only {
                conn.execute("SET default_transaction_read_only = on")
                    .await?;
            }
            Ok(())
        })
    })
}

fn connection_error(error: sqlx::Error) -> PyroError {
    PyroError::Connection(format!("Error conectando a PostgreSQL: {error}"))
}

/// Opens a short-lived single connection to validate the settings.
pub async fn probe_server(config: &ConnectionConfig) -> Result<ServerInfo, PyroError> {
    let opts = build_connect_options(config)?;
    let start = Instant::now();
    let pool = pool_options(false)
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(opts)
        .await
        .map_err(connection_error)?;
    let ping_ms = start.elapsed().as_millis() as u64;
    let info = fetch_server_info(&pool, &config.user, ping_ms).await;
    pool.close().await;
    info
}

/// Opens a short-lived single connection to list accessible databases on the server.
pub async fn list_server_databases(config: &ConnectionConfig) -> Result<Vec<String>, PyroError> {
    let opts = build_connect_options(config)?;
    let pool = pool_options(true)
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(opts)
        .await
        .map_err(connection_error)?;
    let result = sqlx::query_scalar::<_, String>(LIST_SERVER_DATABASES_SQL)
        .fetch_all(&pool)
        .await
        .map_err(|error| {
            PyroError::Database(format!("Error listando bases de datos PostgreSQL: {error}"))
        });
    pool.close().await;
    result
}

/// Opens the pool used by an interactive session.
pub async fn open_backend(
    config: &ConnectionConfig,
) -> Result<(PostgresBackend, ServerInfo), PyroError> {
    let opts = build_connect_options(config)?;
    let start = Instant::now();
    let pool = pool_options(config.read_only)
        .max_connections(DEFAULT_MAX_POOL_CONNECTIONS)
        .min_connections(DEFAULT_MIN_POOL_CONNECTIONS)
        .acquire_timeout(Duration::from_secs(10))
        .idle_timeout(Some(Duration::from_secs(300)))
        .max_lifetime(Some(Duration::from_secs(1800)))
        .connect_with(opts)
        .await
        .map_err(connection_error)?;
    let ping_ms = start.elapsed().as_millis() as u64;
    let info = fetch_server_info(&pool, &config.user, ping_ms).await?;
    Ok((PostgresBackend::new(pool), info))
}

async fn fetch_server_info(
    pool: &PgPool,
    configured_user: &str,
    ping_ms: u64,
) -> Result<ServerInfo, PyroError> {
    let (version, user, schema): (String, String, Option<String>) =
        sqlx::query_as("SELECT version(), current_user::text, current_schema()::text")
            .fetch_one(pool)
            .await
            .map_err(|error| {
                PyroError::Database(format!("Error obteniendo metadatos del servidor: {error}"))
            })?;
    Ok(ServerInfo {
        version,
        current_user: if user.is_empty() {
            configured_user.to_string()
        } else {
            user
        },
        // PyroStudio's "database" is the schema.
        current_database: schema,
        ping_ms,
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::engine::DbEngine;
    use crate::db::models::TlsConfig;

    fn config(tls: Option<TlsConfig>, database: Option<&str>) -> ConnectionConfig {
        ConnectionConfig {
            engine: DbEngine::Postgres,
            file_path: None,
            host: "db.example.test".into(),
            port: 0,
            user: "test".into(),
            password: None,
            credential_id: None,
            database: database.map(Into::into),
            tunnel: None,
            tls,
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
    fn defaults_to_the_postgres_database_and_port() {
        let cfg = config(None, Some("  "));
        assert_eq!(database_name(&cfg), "postgres");
        let opts = build_connect_options(&cfg).unwrap();
        assert_eq!(opts.get_port(), 5432);
        assert_eq!(opts.get_database(), Some("postgres"));
        assert_eq!(database_name(&config(None, Some("ventas"))), "ventas");
    }

    #[test]
    fn disabling_tls_verification_requires_explicit_acknowledgement() {
        let tls = |verify, insecure| TlsConfig {
            enabled: true,
            ca_cert_path: None,
            verify_certificate: verify,
            allow_insecure_tls: insecure,
        };
        assert!(build_connect_options(&config(Some(tls(false, false)), None)).is_err());
        assert!(build_connect_options(&config(Some(tls(false, true)), None)).is_ok());
        assert!(build_connect_options(&config(Some(tls(true, false)), None)).is_ok());
    }
}
