use super::backend::{DatabaseBackend, TunnelBackend};
use super::credentials;
use super::duckdb;
use super::engine::DbEngine;
use super::error::PyroError;
use super::models::{
    ConnectionConfig, ConnectionInfo, ConnectionStatus, HttpTunnelConfig, PostgresServerDatabases,
    ServerInfo,
};
use super::mysql;
use super::oracle;
use super::postgres;
use super::sqlite;
use super::ssh::{self, SshTunnel};
use super::state::{ActiveSession, DbState, SessionBackend, SessionTransport};
use super::tunnel::TunnelClient;

/// Resolves stored passwords from the encrypted vault if empty in the request config.
pub fn resolve_config_credentials(config: &mut ConnectionConfig) {
    if config.password.as_deref().unwrap_or("").is_empty() {
        let cred_id = config.credential_id.clone().or_else(|| {
            config
                .saved_connection_id
                .as_ref()
                .map(|id| format!("cred-{id}"))
        });
        if let Some(ref cid) = cred_id {
            if let Ok(secret) = credentials::get_credential(cid) {
                config.password = Some(secret);
            }
        }
    }
    if let Some(ref mut tunnel) = config.tunnel {
        if tunnel.http_password.as_deref().unwrap_or("").is_empty() {
            let t_cred_id = tunnel.tunnel_credential_id.clone().or_else(|| {
                config
                    .saved_connection_id
                    .as_ref()
                    .map(|id| format!("tunnel-cred-{id}"))
            });
            if let Some(ref tcid) = t_cred_id {
                if let Ok(secret) = credentials::get_credential(tcid) {
                    tunnel.http_password = Some(secret);
                }
            }
        }
        // Independent of the password: a typed password must not skip the saved token.
        if tunnel.auth_token.as_deref().unwrap_or("").is_empty() {
            let token_id = tunnel.token_credential_id.clone().or_else(|| {
                config
                    .saved_connection_id
                    .as_ref()
                    .map(|id| format!("tunnel-token-cred-{id}"))
            });
            if let Some(ref token_id) = token_id {
                if let Ok(secret) = credentials::get_credential(token_id) {
                    tunnel.auth_token = Some(secret);
                }
            }
        }
    }
}

/// Tests connection without modifying application state.
pub async fn test_connection(mut config: ConnectionConfig) -> Result<ServerInfo, PyroError> {
    resolve_config_credentials(&mut config);

    ensure_single_tunnel(&config)?;

    if let Some(tunnel_cfg) = active_http_tunnel(&config) {
        let client = TunnelClient::new(config.clone(), tunnel_cfg.clone())?;
        return client.test_connection().await;
    }

    match config.engine {
        DbEngine::Postgres => {
            let ssh_tunnel = open_ssh_if_configured(&mut config).await?;
            let server_info = postgres::connect::probe_server(&config).await;
            drop(ssh_tunnel);
            server_info
        }
        DbEngine::Oracle => {
            let ssh_tunnel = open_ssh_if_configured(&mut config).await?;
            let server_info = oracle::connect::probe_server(&config).await;
            drop(ssh_tunnel);
            server_info
        }
        DbEngine::Firebird => {
            let ssh_tunnel = open_ssh_if_configured(&mut config).await?;
            let server_info = super::firebird::connect::probe_server(&config).await;
            drop(ssh_tunnel);
            server_info
        }
        DbEngine::SqlServer => {
            let ssh_tunnel = open_ssh_if_configured(&mut config).await?;
            let server_info = super::sqlserver::connect::probe_server(&config).await;
            drop(ssh_tunnel);
            server_info
        }
        DbEngine::Sqlite => sqlite::connect::probe_file(database_file(&config)?).await,
        DbEngine::DuckDb => duckdb::connect::probe_file(database_file(&config)?).await,
        DbEngine::MySql => {
            let ssh_tunnel = open_ssh_if_configured(&mut config).await?;
            let server_info = mysql::connect::probe_server(&config).await;
            drop(ssh_tunnel);
            server_info
        }
    }
}

/// Lists accessible databases on a PostgreSQL server using a connection config
/// without modifying application state. Falls back to the default `postgres`
/// database if the configured database cannot be opened.
pub async fn list_postgres_databases_for_config(
    mut config: ConnectionConfig,
) -> Result<Vec<String>, PyroError> {
    if config.engine != DbEngine::Postgres {
        return Err(PyroError::InvalidOperation(
            crate::tr!("db.connection.__1").into(),
        ));
    }

    resolve_config_credentials(&mut config);
    ensure_single_tunnel(&config)?;

    let has_custom_db = config
        .database
        .as_deref()
        .map(str::trim)
        .is_some_and(|db| !db.is_empty() && db != postgres::connect::DEFAULT_DATABASE);

    if let Some(tunnel_cfg) = active_http_tunnel(&config).cloned() {
        let query_tunnel = |cfg: ConnectionConfig| {
            let tunnel_cfg = tunnel_cfg.clone();
            async move {
                let client = TunnelClient::new(cfg, tunnel_cfg)?;
                let backend = TunnelBackend::new(client);
                let result = backend
                    .execute_query(postgres::connect::LIST_SERVER_DATABASES_SQL, None)
                    .await?;
                Ok::<Vec<String>, PyroError>(extract_database_names(&result.rows))
            }
        };

        match query_tunnel(config.clone()).await {
            Ok(dbs) => return Ok(dbs),
            Err(_) if has_custom_db => {
                let mut fallback = config;
                fallback.database = None;
                return query_tunnel(fallback).await;
            }
            Err(err) => return Err(err),
        }
    }

    let ssh_tunnel = open_ssh_if_configured(&mut config).await?;
    let result = match postgres::connect::list_server_databases(&config).await {
        Ok(dbs) => Ok(dbs),
        Err(_) if has_custom_db => {
            let mut fallback = config;
            fallback.database = None;
            postgres::connect::list_server_databases(&fallback).await
        }
        Err(err) => Err(err),
    };
    drop(ssh_tunnel);
    result
}

/// Lists accessible databases on the currently connected PostgreSQL or SQL Server
/// instance along with the active database name.
pub async fn list_postgres_databases(
    state: &DbState,
) -> Result<PostgresServerDatabases, PyroError> {
    let session = super::session::get_session(state).await?;
    match session.config.engine {
        DbEngine::Postgres => {
            let result = session
                .backend
                .execute_query(postgres::connect::LIST_SERVER_DATABASES_SQL, None)
                .await?;
            let databases = extract_database_names(&result.rows);
            let current = session
                .backend
                .execute_query("SELECT current_database()::text", None)
                .await?;
            let current_database = extract_database_names(&current.rows)
                .into_iter()
                .next()
                .unwrap_or_else(|| postgres::connect::database_name(&session.config).to_string());

            Ok(PostgresServerDatabases {
                current_database,
                databases,
            })
        }
        DbEngine::SqlServer => {
            let result = session
                .backend
                .execute_query(
                    "SELECT name FROM sys.databases WHERE state = 0 AND HAS_DBACCESS(name) = 1 ORDER BY name",
                    None,
                )
                .await?;
            let databases = extract_database_names(&result.rows);
            let current = session
                .backend
                .execute_query("SELECT DB_NAME()", None)
                .await?;
            let current_database = extract_database_names(&current.rows)
                .into_iter()
                .next()
                .unwrap_or_else(|| {
                    session
                        .config
                        .database
                        .clone()
                        .unwrap_or_else(|| "master".to_string())
                });

            Ok(PostgresServerDatabases {
                current_database,
                databases,
            })
        }
        _ => Err(PyroError::InvalidOperation(
            crate::tr!("db.connection.__2").into(),
        )),
    }
}

/// Switches the active PostgreSQL or SQL Server session to another database on the same server,
/// keeping the existing credentials and transport (Direct, SSH, or HTTP tunnel).
/// If connecting to the target database fails, the current session stays active.
pub async fn switch_postgres_database(
    database: String,
    state: &DbState,
) -> Result<ServerInfo, PyroError> {
    let target = database.trim().to_string();
    if target.is_empty() {
        return Err(PyroError::InvalidOperation(
            crate::tr!("db.connection.__3").into(),
        ));
    }

    let session = super::session::get_session(state).await?;
    if !matches!(
        session.config.engine,
        DbEngine::Postgres | DbEngine::SqlServer
    ) {
        return Err(PyroError::InvalidOperation(
            crate::tr!("db.connection.__4").into(),
        ));
    }

    let mut next_config = session.config.clone();
    next_config.database = Some(target);
    connect(next_config, state).await
}

fn extract_database_names(rows: &[Vec<serde_json::Value>]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| row.first().and_then(|v| v.as_str()).map(String::from))
        .collect()
}

/// Connects to database and returns a standalone ActiveSession (used for tests and cross-connection compare).
pub async fn create_standalone_session(
    mut config: ConnectionConfig,
) -> Result<ActiveSession, PyroError> {
    resolve_config_credentials(&mut config);

    ensure_single_tunnel(&config)?;

    if let Some(tunnel_cfg) = active_http_tunnel(&config) {
        let client = TunnelClient::new(config.clone(), tunnel_cfg.clone())?;
        let server_info = client.test_connection().await?;
        return Ok(ActiveSession {
            backend: SessionBackend::new(
                SessionTransport::Tunnel(Box::new(TunnelBackend::new(client))),
                config.read_only,
                audit_label(&config),
            ),
            config,
            server_info,
        });
    }

    if config.engine == DbEngine::Sqlite {
        let (backend, server_info) =
            sqlite::connect::open_backend(database_file(&config)?, config.read_only).await?;
        return Ok(ActiveSession {
            backend: SessionBackend::new(
                SessionTransport::Sqlite(backend),
                config.read_only,
                audit_label(&config),
            ),
            config,
            server_info,
        });
    }

    if config.engine == DbEngine::DuckDb {
        let (backend, server_info) =
            duckdb::connect::open_backend(database_file(&config)?, config.read_only).await?;
        return Ok(ActiveSession {
            backend: SessionBackend::new(
                SessionTransport::DuckDb(backend),
                config.read_only,
                audit_label(&config),
            ),
            config,
            server_info,
        });
    }

    if config.engine == DbEngine::Oracle {
        let saved_config = config.clone();
        let tunnel = open_ssh_if_configured(&mut config).await?;
        let (backend, server_info) = oracle::connect::open_backend(&config).await?;
        return Ok(ActiveSession {
            backend: SessionBackend::new(
                SessionTransport::Oracle { backend, tunnel },
                saved_config.read_only,
                audit_label(&saved_config),
            ),
            config: saved_config,
            server_info,
        });
    }

    if config.engine == DbEngine::Firebird {
        let saved_config = config.clone();
        let tunnel = open_ssh_if_configured(&mut config).await?;
        let (backend, server_info) = super::firebird::connect::open_backend(&config).await?;
        return Ok(ActiveSession {
            backend: SessionBackend::new(
                SessionTransport::Firebird { backend, tunnel },
                saved_config.read_only,
                audit_label(&saved_config),
            ),
            config: saved_config,
            server_info,
        });
    }

    if config.engine == DbEngine::SqlServer {
        let saved_config = config.clone();
        let tunnel = open_ssh_if_configured(&mut config).await?;
        let (backend, server_info) = super::sqlserver::connect::open_backend(&config).await?;
        return Ok(ActiveSession {
            backend: SessionBackend::new(
                SessionTransport::SqlServer { backend, tunnel },
                saved_config.read_only,
                audit_label(&saved_config),
            ),
            config: saved_config,
            server_info,
        });
    }

    if config.engine == DbEngine::Postgres {
        let saved_config = config.clone();
        let tunnel = open_ssh_if_configured(&mut config).await?;
        let (backend, server_info) = postgres::connect::open_backend(&config).await?;
        return Ok(ActiveSession {
            backend: SessionBackend::new(
                SessionTransport::Postgres { backend, tunnel },
                saved_config.read_only,
                audit_label(&saved_config),
            ),
            config: saved_config,
            server_info,
        });
    }

    let saved_config = config.clone();
    let ssh_tunnel = open_ssh_if_configured(&mut config).await?;
    let (direct_backend, server_info) = mysql::connect::open_backend(&config).await?;
    let backend = match ssh_tunnel {
        Some(tunnel) => SessionTransport::Ssh {
            backend: direct_backend,
            tunnel,
        },
        None => SessionTransport::Direct(direct_backend),
    };
    let backend = SessionBackend::new(backend, saved_config.read_only, audit_label(&saved_config));

    Ok(ActiveSession {
        backend,
        config: saved_config,
        server_info,
    })
}

/// Name of the connection as written in the audit log.
fn audit_label(config: &ConnectionConfig) -> String {
    config
        .saved_connection_name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| match &config.file_path {
            Some(path) if matches!(config.engine, DbEngine::Sqlite | DbEngine::DuckDb) => {
                path.clone()
            }
            _ => format!("{}@{}:{}", config.user, config.host, config.port),
        })
}

/// DuckDB cannot have a file open for reading and for writing at once: to
/// change the mode, the current session lets go of the file first.
async fn release_duckdb_file(config: &ConnectionConfig, state: &DbState) {
    if config.engine != DbEngine::DuckDb {
        return;
    }
    let mut session = state.session.write().await;
    let changes_mode = session.as_ref().is_some_and(|session| {
        session.config.engine == DbEngine::DuckDb
            && session.config.file_path == config.file_path
            && session.config.read_only != config.read_only
    });
    if changes_mode {
        super::manual_tx::end_all().await;
        if let Some(session) = session.take() {
            session.backend.close().await;
        }
    }
}

/// Connects to database and saves session in DbState.
pub async fn connect(config: ConnectionConfig, state: &DbState) -> Result<ServerInfo, PyroError> {
    release_duckdb_file(&config, state).await;
    let session = create_standalone_session(config).await?;
    let server_info = session.server_info.clone();

    // Tab transactions belong to the previous session; roll them back first.
    super::manual_tx::end_all().await;

    let mut session_guard = state.session.write().await;
    if let Some(old_session) = session_guard.take() {
        old_session.backend.close().await;
    }

    if let Some(tunnel) = session.backend.transport.ssh_tunnel() {
        tunnel.announce_changes();
    }
    *session_guard = Some(session);

    Ok(server_info)
}

fn ensure_single_tunnel(config: &ConnectionConfig) -> Result<(), PyroError> {
    let http_enabled = config.tunnel.as_ref().is_some_and(|tunnel| tunnel.enabled);
    let ssh_enabled = config
        .ssh_tunnel
        .as_ref()
        .is_some_and(|tunnel| tunnel.enabled);
    if http_enabled && ssh_enabled {
        return Err(PyroError::InvalidOperation(
            crate::tr!("db.connection.__5").into(),
        ));
    }
    Ok(())
}

/// File of a SQLite or DuckDB connection.
fn database_file(config: &ConnectionConfig) -> Result<&str, PyroError> {
    config
        .file_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| PyroError::InvalidOperation(crate::tr!("common.db_connection___6").into()))
}

fn active_http_tunnel(config: &ConnectionConfig) -> Option<&HttpTunnelConfig> {
    config
        .tunnel
        .as_ref()
        .filter(|tunnel| tunnel.enabled && !tunnel.url.trim().is_empty())
}

async fn open_ssh_if_configured(
    config: &mut ConnectionConfig,
) -> Result<Option<SshTunnel>, PyroError> {
    let Some(ssh_config) = config.ssh_tunnel.as_ref().filter(|ssh| ssh.enabled) else {
        return Ok(None);
    };
    let tunnel = ssh::open_tunnel(ssh_config).await?;
    config.host = "127.0.0.1".to_string();
    config.port = tunnel.local_port();
    Ok(Some(tunnel))
}

/// Closes the current active session.
pub async fn disconnect(state: &DbState) -> Result<(), PyroError> {
    super::manual_tx::end_all().await;
    let mut session_guard = state.session.write().await;
    if let Some(session) = session_guard.take() {
        session.backend.close().await;
    }
    Ok(())
}

/// Returns current connection status.
pub async fn get_connection_status(state: &DbState) -> Result<ConnectionStatus, PyroError> {
    let session_guard = state.session.read().await;
    match &*session_guard {
        Some(session) => {
            let info = ConnectionInfo {
                engine: session.config.engine,
                file_path: session.config.file_path.clone(),
                host: session.config.host.clone(),
                port: session.config.port,
                username: session.config.user.clone(),
                user: session.config.user.clone(),
                database: session.config.database.clone(),
                tunnel_enabled: session
                    .config
                    .tunnel
                    .as_ref()
                    .map(|t| t.enabled)
                    .unwrap_or(false),
                credential_id: session.config.credential_id.clone(),
                saved_connection_name: session.config.saved_connection_name.clone(),
                saved_connection_id: session.config.saved_connection_id.clone(),
                environment: session.config.environment.clone(),
                read_only: session.config.read_only,
                role: session.config.role.clone(),
                legacy_charset: session.config.legacy_charset.clone(),
                tunnel: session.config.tunnel.clone(),
                tls: session.config.tls.clone(),
                ssh_tunnel: session.config.ssh_tunnel.clone(),
            };
            Ok(ConnectionStatus {
                is_connected: true,
                connection_info: Some(info.clone()),
                config: Some(info),
                server_info: Some(session.server_info.clone()),
            })
        }
        None => Ok(ConnectionStatus {
            is_connected: false,
            connection_info: None,
            config: None,
            server_info: None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::{SshTunnelConfig, TlsConfig};

    fn config(tls: Option<TlsConfig>) -> ConnectionConfig {
        ConnectionConfig {
            engine: Default::default(),
            file_path: None,
            host: "db.example.test".into(),
            port: 3306,
            user: "test".into(),
            password: None,
            credential_id: None,
            database: None,
            tunnel: Some(HttpTunnelConfig {
                enabled: false,
                url: String::new(),
                http_user: None,
                http_password: None,
                auth_token: None,
                tunnel_credential_id: None,
                token_credential_id: None,
                encode_base64: None,
                timeout_seconds: None,
                max_response_bytes: None,
            }),
            tls,
            ssh_tunnel: Some(SshTunnelConfig {
                enabled: false,
                ssh_host: String::new(),
                ssh_port: 22,
                ssh_user: String::new(),
                remote_host: String::new(),
                remote_port: 3306,
                authentication: Default::default(),
                private_key_path: None,
            }),
            saved_connection_id: None,
            saved_connection_name: None,
            environment: None,
            read_only: false,
            role: None,
            legacy_charset: None,
        }
    }

    #[test]
    fn connection_serialization_never_exposes_passwords_or_tunnel_tokens() {
        let mut config = config(None);
        config.password = Some("db-secret-value".into());
        let tunnel = config.tunnel.as_mut().unwrap();
        tunnel.http_password = Some("basic-secret-value".into());
        tunnel.auth_token = Some("bearer-secret-value".into());
        let serialized = serde_json::to_string(&config).unwrap();
        assert!(!serialized.contains("db-secret-value"));
        assert!(!serialized.contains("basic-secret-value"));
        assert!(!serialized.contains("bearer-secret-value"));
    }
}
