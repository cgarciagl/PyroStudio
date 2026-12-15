//! Integration tests for `SqlServerBackend` against a real SQL Server instance.
//!
//! Run locally with:
//! `PYRO_TEST_MSSQL_HOST=localhost PYRO_TEST_MSSQL_USER=sa PYRO_TEST_MSSQL_PASS='PyroPass1!' cargo test --manifest-path src-tauri/Cargo.toml db::sqlserver::tests -- --ignored`

use crate::db::backend::DatabaseBackend;
use crate::db::engine::DbEngine;
use crate::db::introspect::SchemaIntrospector;
use crate::db::models::ConnectionConfig;
use crate::db::sqlserver::connect::{open_backend, DEFAULT_PORT};
use crate::db::sqlserver::introspector::SQLSERVER_INTROSPECTOR;

fn test_config() -> Option<ConnectionConfig> {
    let host = std::env::var("PYRO_TEST_MSSQL_HOST").ok()?;
    let port = std::env::var("PYRO_TEST_MSSQL_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);
    let user = std::env::var("PYRO_TEST_MSSQL_USER").unwrap_or_else(|_| "sa".into());
    let pass = std::env::var("PYRO_TEST_MSSQL_PASS").unwrap_or_default();
    let db = std::env::var("PYRO_TEST_MSSQL_DB").unwrap_or_else(|_| "master".into());

    Some(ConnectionConfig {
        engine: DbEngine::SqlServer,
        file_path: None,
        host,
        port,
        user,
        password: Some(pass),
        credential_id: None,
        database: Some(db),
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only: false,
        role: None,
        legacy_charset: None,
    })
}

#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn phase1_connect_query_script_and_introspect() {
    let Some(cfg) = test_config() else {
        return;
    };
    let (backend, info) = open_backend(&cfg).await.expect("connect to SQL Server");
    assert!(
        info.version.contains("SQL Server"),
        "version: {}",
        info.version
    );

    let res = backend
        .execute_query(
            "SELECT 1 AS a, N'ñ😀' AS s, CAST(123.45 AS decimal(10,2)) AS d",
            None,
        )
        .await
        .expect("select query");
    assert_eq!(res.columns, vec!["a", "s", "d"]);
    assert_eq!(res.rows.len(), 1);
    assert_eq!(res.rows[0][0], 1);
    assert_eq!(res.rows[0][1], "ñ😀");
    assert_eq!(res.rows[0][2], "123.45");

    let schemas = SQLSERVER_INTROSPECTOR
        .list_databases(&backend)
        .await
        .expect("list schemas");
    assert!(schemas.iter().any(|s| s.name == "dbo"));

    backend.close().await;
}
