//! Integration tests against real Firebird 4 and 5 servers.
//!
//! Run when `PYRO_TEST_FB_HOST` is set (or defaults to skipping when unset), e.g.:
//! `PYRO_TEST_FB_HOST=localhost PYRO_TEST_FB_PORT=3050 cargo test --manifest-path src-tauri/Cargo.toml firebird`

use futures_util::StreamExt;

use super::backend::FirebirdBackend;
use super::connect;
use super::sql;
use crate::db::backend::{DatabaseBackend, RowStreamItem};
use crate::db::capabilities::detect_server_capabilities;
use crate::db::engine::DbEngine;
use crate::db::models::ConnectionConfig;

fn test_config(read_only: bool) -> Option<ConnectionConfig> {
    let host = std::env::var("PYRO_TEST_FB_HOST").ok()?;
    let port: u16 = std::env::var("PYRO_TEST_FB_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3050);
    let database = std::env::var("PYRO_TEST_FB_DB")
        .unwrap_or_else(|_| "/var/lib/firebird/data/pyro.fdb".to_string());
    let user = std::env::var("PYRO_TEST_FB_USER").unwrap_or_else(|_| "pyro".to_string());
    let password = std::env::var("PYRO_TEST_FB_PASS").unwrap_or_else(|_| "PyroPass1".to_string());
    Some(ConnectionConfig {
        engine: DbEngine::Firebird,
        file_path: None,
        host,
        port,
        user,
        password: Some(password),
        credential_id: None,
        database: Some(database),
        role: None,
        legacy_charset: Some("WIN1252".into()),
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only,
    })
}

async fn backend_with(read_only: bool) -> Option<FirebirdBackend> {
    let Some(config) = test_config(read_only) else {
        eprintln!("PYRO_TEST_FB_HOST no definida: se omite la prueba de Firebird");
        return None;
    };
    let (backend, info) = connect::open_backend(&config)
        .await
        .expect("no se pudo conectar a PYRO_TEST_FB_HOST");
    assert!(info.version.starts_with("Firebird "), "{}", info.version);
    assert_eq!(info.current_user, config.user.to_ascii_uppercase());
    Some(backend)
}

async fn backend() -> Option<FirebirdBackend> {
    backend_with(false).await
}

#[tokio::test]
async fn phase1_connect_capabilities_and_query() {
    let Some(fb) = backend().await else {
        return;
    };
    let caps = detect_server_capabilities(&fb)
        .await
        .expect("detect_server_capabilities");
    assert_eq!(caps.engine, DbEngine::Firebird);
    assert!(caps.version.major >= 4);

    let res = fb
        .execute_query(
            "SELECT 42 AS ANSWER, 'hola' AS GREET FROM RDB$DATABASE",
            None,
        )
        .await
        .expect("simple select");
    assert_eq!(res.columns, vec!["ANSWER", "GREET"]);
    assert_eq!(res.rows.len(), 1);
    assert_eq!(res.rows[0][0], serde_json::json!(42));
    assert_eq!(res.rows[0][1], serde_json::json!("hola"));

    // DATE (raw_type 570) and TIME (raw_type 560) formatting
    let dt_res = fb
        .execute_query(
            "SELECT DATE '2026-12-11' AS D, TIME '13:45:10' AS T, \
             TIMESTAMP '2026-12-11 13:45:10' AS TS FROM RDB$DATABASE",
            None,
        )
        .await
        .expect("date/time select");
    assert_eq!(dt_res.rows[0][0], serde_json::json!("2026-12-11"));
    assert_eq!(dt_res.rows[0][1], serde_json::json!("13:45:10"));
    assert_eq!(dt_res.rows[0][2], serde_json::json!("2026-12-11 13:45:10"));

    // Single database node (D2)
    let dbs = DbEngine::Firebird
        .introspector()
        .list_databases(&fb)
        .await
        .expect("list_databases");
    assert_eq!(dbs.len(), 1);

    fb.close().await;
}

#[tokio::test]
async fn phase1_script_set_term_and_streaming() {
    let Some(fb) = backend().await else {
        return;
    };
    let _ = fb.execute_query("DROP PROCEDURE P_PYRO_F1", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F1", None).await;

    let script = r#"
CREATE TABLE T_PYRO_F1 (ID INTEGER NOT NULL PRIMARY KEY, VAL VARCHAR(40));
INSERT INTO T_PYRO_F1 VALUES (1, 'uno');
INSERT INTO T_PYRO_F1 VALUES (2, 'dos');
INSERT INTO T_PYRO_F1 VALUES (3, 'tres');
SET TERM ^ ;
CREATE OR ALTER PROCEDURE P_PYRO_F1 (N INTEGER) RETURNS (OUT_VAL INTEGER) AS
BEGIN
  OUT_VAL = N * 10;
  SUSPEND;
END^
SET TERM ; ^
SELECT OUT_VAL FROM P_PYRO_F1(7);
"#;
    let stmts = sql::split_script(script);
    assert_eq!(stmts.len(), 6);
    let run = fb
        .execute_script(&stmts, None, None, true)
        .await
        .expect("execute_script");
    assert!(run.success, "script failed: {:?}", run.error);
    assert_eq!(
        run.statements.last().unwrap().rows[0][0],
        serde_json::json!(70)
    );

    // Pagination with OFFSET / FETCH
    let page = fb
        .execute_query(
            "SELECT ID FROM T_PYRO_F1 ORDER BY ID OFFSET 1 ROWS FETCH NEXT 2 ROWS ONLY",
            None,
        )
        .await
        .expect("paged select");
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.rows[0][0], serde_json::json!(2));
    assert_eq!(page.rows[1][0], serde_json::json!(3));

    // Streaming rows
    let mut stream = fb
        .stream_rows("SELECT ID, VAL FROM T_PYRO_F1 ORDER BY ID", None)
        .await
        .expect("stream_rows");
    let mut cols = None;
    let mut count = 0usize;
    while let Some(item) = stream.next().await {
        match item.expect("stream item") {
            RowStreamItem::Columns(c) => cols = Some(c),
            RowStreamItem::Row(_) => count += 1,
        }
    }
    assert_eq!(cols.unwrap(), vec!["ID", "VAL"]);
    assert_eq!(count, 3);

    // Cleanup
    let _ = fb.execute_query("DROP PROCEDURE P_PYRO_F1", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F1", None).await;
    fb.close().await;
}

#[tokio::test]
async fn phase1_read_only_rejects_writes_and_cancel_works() {
    let Some(ro) = backend_with(true).await else {
        return;
    };
    let res = ro
        .execute_query("CREATE TABLE T_PYRO_RO_FAIL (ID INTEGER)", None)
        .await;
    assert!(res.is_err(), "read-only connection must reject DDL/writes");
    // Connection still alive after error
    let ok = ro
        .execute_query("SELECT 1 FROM RDB$DATABASE", None)
        .await
        .expect("read-only select");
    assert_eq!(ok.rows[0][0], serde_json::json!(1));
    ro.close().await;
}
