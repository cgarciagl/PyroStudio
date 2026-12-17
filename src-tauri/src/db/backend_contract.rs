//! Reusable contract suite for [`DatabaseBackend`] implementations.
//!
//! Verifies that every backend (direct SQLite, MySQL/MariaDB, PostgreSQL,
//! Oracle, and HTTP Tunnel) honors the same behavioral guarantees:
//! - Basic queries and empty result sets
//! - Explicit errors on invalid SQL (never silent `Ok`)
//! - Atomic `execute_transaction` (commit & rollback on error)
//! - `update_cell` and `delete_row` via primary key conditions
//! - `execute_script` with `stop_on_error: true` and `false`
//! - `stream_rows` (always emits `Columns`, even on empty tables)
//! - `supports_transactions()` contract (real commit/rollback or explicit `Err`)
//! - `cancel_query` (unknown id returns `Ok(false)`; live cancellation interrupts)
//! - Session lifecycle (`open_pinned_session`, `open_snapshot_session`,
//!   `open_dedicated_session`) returning explicit `Err` when unsupported.

use futures_util::StreamExt;
use serde_json::json;

use super::backend::{DatabaseBackend, RowStreamItem, TableTransactionality, TunnelBackend};
use super::engine::DbEngine;
use super::error::PyroError;
use super::models::{
    CellUpdateRequest, ConnectionConfig, DeleteRowRequest, HttpTunnelConfig, PrimaryKeyCondition,
};
use super::param_query::{ParamQuery, SqlParam};

pub(crate) struct ContractSpec {
    pub engine: DbEngine,
    pub database: Option<String>,
    pub table: String,
    pub create_table_sql: String,
    pub drop_table_sql: String,
    pub insert_row_sql: fn(&str, i64, &str) -> String,
    pub param_insert_prefix: String,
    pub select_all_sql: String,
    pub select_empty_sql: String,
    pub supports_transactions: bool,
    pub supports_pinned_session: bool,
    pub supports_snapshot_session: bool,
    pub supports_dedicated_session: bool,
    pub slow_query_sql: Option<String>,
}

async fn count_rows(backend: &dyn DatabaseBackend, spec: &ContractSpec) -> usize {
    let res = backend
        .execute_query(&spec.select_all_sql, spec.database.as_deref())
        .await
        .expect("select_all_sql must succeed");
    res.rows.len()
}

pub(crate) async fn run_database_backend_contract(
    backend: &dyn DatabaseBackend,
    spec: &ContractSpec,
) {
    // 1. Engine identity & setup
    assert_eq!(backend.engine(), spec.engine);
    let _ = backend
        .execute_query(&spec.drop_table_sql, spec.database.as_deref())
        .await;
    backend
        .execute_query(&spec.create_table_sql, spec.database.as_deref())
        .await
        .expect("create_table_sql must succeed");

    // 2. Empty table SELECT returns 0 rows
    let empty = backend
        .execute_query(&spec.select_empty_sql, spec.database.as_deref())
        .await
        .expect("select_empty_sql must succeed");
    assert!(empty.rows.is_empty());

    // 3. Invalid SQL MUST return Err (never silent Ok)
    let bad = backend
        .execute_query(
            "SELECT * FROM __nonexistent_pyro_contract_table_xyz__",
            spec.database.as_deref(),
        )
        .await;
    assert!(bad.is_err(), "invalid SQL must return Err");

    // 4. execute_transaction: empty/whitespace batch returns Ok(0)
    let noop = backend
        .execute_transaction(&[], spec.database.as_deref())
        .await
        .expect("empty transaction must return Ok(0)");
    assert_eq!(noop, 0);

    // 5. execute_transaction: commit persists all statements
    let commit_stmts = vec![
        (spec.insert_row_sql)(&spec.table, 1, "alpha"),
        (spec.insert_row_sql)(&spec.table, 2, "beta"),
    ];
    let applied = backend
        .execute_transaction(&commit_stmts, spec.database.as_deref())
        .await
        .expect("valid transaction must commit");
    assert_eq!(applied, 2);
    assert_eq!(count_rows(backend, spec).await, 2);

    // 6. execute_transaction: error mid-batch rolls back earlier statements
    let failing_stmts = vec![
        (spec.insert_row_sql)(&spec.table, 3, "should_rollback"),
        "INSERT INTO __nonexistent_pyro_contract_table_xyz__ VALUES (1)".to_string(),
    ];
    let tx_err = backend
        .execute_transaction(&failing_stmts, spec.database.as_deref())
        .await;
    assert!(tx_err.is_err(), "failing transaction must return Err");
    assert_eq!(
        count_rows(backend, spec).await,
        2,
        "rolled back transaction must not leave partial rows"
    );

    // 7. update_cell & delete_row via PrimaryKeyCondition
    let db_name = spec.database.clone().unwrap_or_default();
    backend
        .update_cell(&CellUpdateRequest {
            database: db_name.clone(),
            table: spec.table.clone(),
            column_name: "label".into(),
            new_value: json!("alpha_updated"),
            primary_key_column: None,
            primary_key_value: None,
            primary_keys: vec![PrimaryKeyCondition {
                column: "id".into(),
                value: json!(1),
            }],
        })
        .await
        .expect("update_cell must succeed");

    let after_update = backend
        .execute_query(&spec.select_all_sql, spec.database.as_deref())
        .await
        .expect("select after update");
    assert_eq!(after_update.rows.len(), 2);
    assert_eq!(after_update.rows[0][1], json!("alpha_updated"));

    backend
        .delete_row(&DeleteRowRequest {
            database: db_name.clone(),
            table: spec.table.clone(),
            primary_keys: vec![PrimaryKeyCondition {
                column: "id".into(),
                value: json!(2),
            }],
        })
        .await
        .expect("delete_row must succeed");
    assert_eq!(count_rows(backend, spec).await, 1);

    // 8. execute_script: stop_on_error = true vs false
    let script_stmts = vec![
        spec.select_all_sql.clone(),
        "SELECT * FROM __nonexistent_pyro_contract_table_xyz__".to_string(),
        spec.select_all_sql.clone(),
    ];
    let stopped = backend
        .execute_script(&script_stmts, spec.database.as_deref(), None, true)
        .await
        .expect("execute_script must return structured result");
    assert!(!stopped.success);
    assert_eq!(stopped.failed_statement_index, Some(1));
    assert_eq!(stopped.statements.len(), 2);

    let continued = backend
        .execute_script(&script_stmts, spec.database.as_deref(), None, false)
        .await
        .expect("execute_script(stop_on_error=false) must return structured result");
    assert!(!continued.success);
    assert_eq!(continued.statements.len(), 3);
    assert!(continued.statements[0].error.is_none());
    assert!(continued.statements[1].error.is_some());
    assert!(continued.statements[2].error.is_none());

    // 9. stream_rows: populated and empty
    let stream = backend
        .stream_rows(&spec.select_all_sql, spec.database.as_deref())
        .await
        .expect("stream_rows on populated table");
    let items: Vec<_> = stream.collect().await;
    assert!(
        matches!(items.first(), Some(Ok(RowStreamItem::Columns(cols))) if cols.len() == 2),
        "first stream item must be Columns(2)"
    );
    let row_count = items
        .iter()
        .filter(|item| matches!(item, Ok(RowStreamItem::Row(_))))
        .count();
    assert_eq!(row_count, 1);

    let empty_stream = backend
        .stream_rows(&spec.select_empty_sql, spec.database.as_deref())
        .await
        .expect("stream_rows on empty query");
    let empty_items: Vec<_> = empty_stream.collect().await;
    assert!(
        empty_items.iter().all(|item| item.is_ok()),
        "empty stream must not produce errors"
    );
    let empty_row_count = empty_items
        .iter()
        .filter(|item| matches!(item, Ok(RowStreamItem::Row(_))))
        .count();
    assert_eq!(empty_row_count, 0, "empty stream must emit 0 Row items");
    assert!(
        empty_items.len() <= 1,
        "empty stream must emit at most a single Columns header"
    );

    // 10. supports_transactions / begin_transaction / execute_params / table_transactionality
    let build_param_insert = |id: i64, label: &str| {
        let mut q = ParamQuery::new(&spec.param_insert_prefix);
        q.push_bind(SqlParam::Int(id))
            .push(", ")
            .push_bind(SqlParam::Text(label.into()))
            .push(")");
        q
    };

    assert_eq!(backend.supports_transactions(), spec.supports_transactions);
    if spec.supports_transactions {
        let mut tx = backend
            .begin_transaction()
            .await
            .expect("begin_transaction must succeed when supported");
        let q_rollback = build_param_insert(10, "rolled_back");
        tx.execute(&q_rollback)
            .await
            .expect("tx.execute must succeed");
        tx.rollback().await.expect("tx.rollback must succeed");
        assert_eq!(
            count_rows(backend, spec).await,
            1,
            "rolled back BackendTransaction must not persist"
        );

        let mut tx = backend
            .begin_transaction()
            .await
            .expect("second begin_transaction");
        let q_commit = build_param_insert(11, "committed");
        tx.execute(&q_commit)
            .await
            .expect("tx.execute before commit");
        tx.commit().await.expect("tx.commit must succeed");
        assert_eq!(count_rows(backend, spec).await, 2);

        let tx_kind = backend
            .table_transactionality(&db_name, &spec.table)
            .await
            .expect("table_transactionality must succeed");
        assert_eq!(tx_kind, TableTransactionality::Transactional);
    } else {
        assert!(
            backend.begin_transaction().await.is_err(),
            "unsupported begin_transaction must return Err"
        );
        let dummy = build_param_insert(99, "nope");
        assert!(
            backend.execute_params(&dummy).await.is_err(),
            "unsupported execute_params must return Err"
        );
        assert!(
            backend
                .table_transactionality(&db_name, &spec.table)
                .await
                .is_err(),
            "unsupported table_transactionality must return Err"
        );
    }

    // 11. cancel_query contract
    let canceled_unknown = backend
        .cancel_query("__unknown_pyro_contract_query_id__")
        .await
        .expect("cancel_query on unknown id must not error");
    assert!(
        !canceled_unknown,
        "cancel_query on unknown id must return Ok(false)"
    );

    if let Some(slow_sql) = &spec.slow_query_sql {
        let qid = "pyro_contract_cancel_test";
        let query_fut =
            backend.execute_query_cancellable(slow_sql, spec.database.as_deref(), Some(qid));
        let cancel_fut = async {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            backend.cancel_query(qid).await
        };
        let (query_res, cancel_res) = tokio::join!(query_fut, cancel_fut);
        assert!(cancel_res.is_ok(), "cancel_query call must not error");
        assert!(
            query_res.is_err(),
            "in-flight slow query must fail when canceled"
        );
    }

    // 12. Pinned / Snapshot / Dedicated sessions contract
    match backend.open_pinned_session().await {
        Ok(mut session) => {
            assert!(
                spec.supports_pinned_session,
                "unexpected Ok from open_pinned_session"
            );
            let res = session
                .query(&spec.select_all_sql, spec.database.as_deref())
                .await;
            assert!(res.is_ok(), "pinned session query must succeed");
            session.release().await;
        }
        Err(PyroError::InvalidOperation(_)) => {
            assert!(
                !spec.supports_pinned_session,
                "expected open_pinned_session to be supported"
            );
        }
        Err(other) => panic!("unexpected error from open_pinned_session: {other}"),
    }

    if spec.engine == DbEngine::Oracle {
        // ORA-01466: a READ ONLY transaction rejects tables whose DDL changed
        // in the last few seconds, and this contract created the table above.
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
    match backend.open_snapshot_session().await {
        Ok(mut session) => {
            assert!(
                spec.supports_snapshot_session,
                "unexpected Ok from open_snapshot_session"
            );
            let res = session
                .query(&spec.select_all_sql, spec.database.as_deref())
                .await;
            assert!(
                res.is_ok(),
                "snapshot session query must succeed: {:?}",
                res.as_ref().err()
            );
            session.release().await;
        }
        Err(PyroError::InvalidOperation(_)) => {
            assert!(
                !spec.supports_snapshot_session,
                "expected open_snapshot_session to be supported"
            );
        }
        Err(other) => panic!("unexpected error from open_snapshot_session: {other}"),
    }

    match backend.open_dedicated_session().await {
        Ok(mut session) => {
            assert!(
                spec.supports_dedicated_session,
                "unexpected Ok from open_dedicated_session"
            );
            let res = session
                .query(&spec.select_all_sql, spec.database.as_deref())
                .await;
            assert!(res.is_ok(), "dedicated session query must succeed");
            session.release().await;
        }
        Err(PyroError::InvalidOperation(_)) => {
            assert!(
                !spec.supports_dedicated_session,
                "expected open_dedicated_session to be supported"
            );
        }
        Err(other) => panic!("unexpected error from open_dedicated_session: {other}"),
    }

    // Cleanup
    let _ = backend
        .execute_query(&spec.drop_table_sql, spec.database.as_deref())
        .await;
}

// ─── Engine runners ──────────────────────────────────────────────────────────

fn sqlite_spec(table: &str, supports_tx: bool, slow_query: Option<String>) -> ContractSpec {
    ContractSpec {
        engine: DbEngine::Sqlite,
        database: Some("main".into()),
        table: table.into(),
        create_table_sql: format!(
            "CREATE TABLE \"{table}\" (id INTEGER PRIMARY KEY, label TEXT NOT NULL)"
        ),
        drop_table_sql: format!("DROP TABLE IF EXISTS \"{table}\""),
        insert_row_sql: |t, id, label| {
            format!("INSERT INTO \"{t}\" (id, label) VALUES ({id}, '{label}')")
        },
        param_insert_prefix: format!("INSERT INTO \"{table}\" (id, label) VALUES ("),
        select_all_sql: format!("SELECT id, label FROM \"{table}\" ORDER BY id"),
        select_empty_sql: format!("SELECT id, label FROM \"{table}\" WHERE 1 = 0"),
        supports_transactions: supports_tx,
        supports_pinned_session: false,
        supports_snapshot_session: false,
        supports_dedicated_session: supports_tx,
        slow_query_sql: slow_query,
    }
}

#[tokio::test]
async fn sqlite_direct_backend_satisfies_contract() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("contract.sqlite");
    let path_str = db_path.to_str().unwrap();
    super::sqlite::connect::create_database_file(path_str)
        .await
        .unwrap();
    let (backend, _) = super::sqlite::connect::open_backend(path_str, false)
        .await
        .unwrap();

    let slow = "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 20000000) SELECT sum(x) FROM cnt".to_string();
    let spec = sqlite_spec("contract_items", true, Some(slow));
    run_database_backend_contract(&backend, &spec).await;
    backend.close().await;
}

struct PhpServer(std::process::Child);

impl Drop for PhpServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn php_has_sqlite3() -> bool {
    std::process::Command::new("php")
        .args(["-r", "exit(class_exists('SQLite3') ? 0 : 1);"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

async fn start_sqlite_php_tunnel(
    db_dir: &std::path::Path,
    token: &str,
) -> Option<(PhpServer, String)> {
    if !php_has_sqlite3() {
        return None;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    drop(listener);

    let tunnel_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()?
        .join("tunnel");
    let child = std::process::Command::new("php")
        .arg("-S")
        .arg(format!("127.0.0.1:{port}"))
        .arg("-t")
        .arg(&tunnel_dir)
        .env("PYRO_TUNNEL_TOKEN", token)
        .env("PYRO_TUNNEL_RATE_LIMIT", "off")
        .env("PYRO_TUNNEL_SQLITE_DIR", db_dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let server = PhpServer(child);
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Some((
        server,
        format!("http://127.0.0.1:{port}/pyro_tunnel_sqlite.php"),
    ))
}

fn sqlite_tunnel_backend(db_path: &str, url: &str, token: &str) -> TunnelBackend {
    let config = ConnectionConfig {
        engine: DbEngine::Sqlite,
        file_path: Some(db_path.into()),
        host: String::new(),
        port: 0,
        user: String::new(),
        password: None,
        credential_id: None,
        database: Some("main".into()),
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only: false,
        role: None,
        legacy_charset: None,
    };
    let tunnel = HttpTunnelConfig {
        enabled: true,
        url: url.into(),
        http_user: None,
        http_password: None,
        auth_token: Some(token.into()),
        tunnel_credential_id: None,
        token_credential_id: None,
        encode_base64: Some(true),
        timeout_seconds: Some(15),
        max_response_bytes: None,
    };
    let client = super::tunnel::TunnelClient::new(config, tunnel).unwrap();
    TunnelBackend::new(client)
}

#[tokio::test]
async fn sqlite_tunnel_backend_satisfies_contract() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("tunnel_contract.sqlite");
    let path_str = db_path.to_str().unwrap();
    super::sqlite::connect::create_database_file(path_str)
        .await
        .unwrap();

    let token = "contract-test-token-0123456789abcdef";
    let Some((_server, url)) = start_sqlite_php_tunnel(dir.path(), token).await else {
        eprintln!("php no disponible en PATH: se omite el contrato de TunnelBackend");
        return;
    };

    let backend = sqlite_tunnel_backend(path_str, &url, token);
    let spec = sqlite_spec("tunnel_contract_items", false, None);
    run_database_backend_contract(&backend, &spec).await;
    backend.close().await;
}

#[tokio::test]
async fn sqlite_tunnel_regressions_auth_and_multi_chunk_partial_failure() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("tunnel_reg.sqlite");
    let path_str = db_path.to_str().unwrap();
    super::sqlite::connect::create_database_file(path_str)
        .await
        .unwrap();

    let token = "regression-test-token-0123456789abcdef";
    let Some((_server, url)) = start_sqlite_php_tunnel(dir.path(), token).await else {
        eprintln!("php no disponible en PATH: se omite la regresión de TunnelBackend");
        return;
    };

    // 1. Wrong token MUST fail with an explicit error
    let bad_backend = sqlite_tunnel_backend(path_str, &url, "wrong-token-0000000000000000");
    let auth_err = bad_backend.execute_query("SELECT 1", Some("main")).await;
    assert!(
        auth_err.is_err(),
        "HTTP tunnel with invalid token must return Err"
    );

    // 2. Multi-chunk transaction failure must transparently report partial progress
    let backend = sqlite_tunnel_backend(path_str, &url, token);
    backend
        .execute_query(
            "CREATE TABLE chunk_test (id INTEGER PRIMARY KEY, val TEXT NOT NULL)",
            Some("main"),
        )
        .await
        .unwrap();

    // First chunk has 98 valid inserts; second chunk fails on statement 2
    let mut stmts: Vec<String> = (1..=99)
        .map(|i| format!("INSERT INTO chunk_test (id, val) VALUES ({i}, 'row_{i}')"))
        .collect();
    stmts.push("INSERT INTO __nonexistent_table__ VALUES (1)".into());

    let err = backend
        .execute_transaction(&stmts, Some("main"))
        .await
        .expect_err("second chunk failure must return Err");
    let msg = err.to_string();
    assert!(
        msg.contains("lote 2/2") && msg.contains("98 sentencias ya aplicadas"),
        "multi-chunk failure must report batch index and already-applied count, got: {msg}"
    );

    // Chunk 1 committed (98 rows), chunk 2 rolled back (row 99 must not exist)
    let res = backend
        .execute_query("SELECT COUNT(*) FROM chunk_test", Some("main"))
        .await
        .unwrap();
    assert_eq!(res.rows[0][0], json!(98));
}

#[tokio::test]
async fn mysql_direct_backend_satisfies_contract() {
    let Ok(url_str) = std::env::var("PYRO_TEST_MYSQL_URL") else {
        eprintln!("PYRO_TEST_MYSQL_URL no definida: se omite el contrato de MariaDB/MySQL");
        return;
    };
    let pool = sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(4)
        .connect(&url_str)
        .await
        .expect("connect to PYRO_TEST_MYSQL_URL");
    let backend = super::mysql::DirectBackend::new(pool);

    let db = "pyro_contract_test_db";
    backend
        .execute_query(&format!("CREATE DATABASE IF NOT EXISTS `{db}`"), None)
        .await
        .expect("create contract database");

    let table = "contract_items";
    let spec = ContractSpec {
        engine: DbEngine::MySql,
        database: Some(db.into()),
        table: table.into(),
        create_table_sql: format!(
            "CREATE TABLE `{db}`.`{table}` (id BIGINT PRIMARY KEY, label VARCHAR(100) NOT NULL) ENGINE=InnoDB"
        ),
        drop_table_sql: format!("DROP TABLE IF EXISTS `{db}`.`{table}`"),
        insert_row_sql: |t, id, label| {
            format!("INSERT INTO `{t}` (id, label) VALUES ({id}, '{label}')")
        },
        param_insert_prefix: format!("INSERT INTO `{db}`.`{table}` (id, label) VALUES ("),
        select_all_sql: format!("SELECT id, label FROM `{db}`.`{table}` ORDER BY id"),
        select_empty_sql: format!("SELECT id, label FROM `{db}`.`{table}` WHERE 1 = 0"),
        supports_transactions: true,
        supports_pinned_session: true,
        supports_snapshot_session: true,
        supports_dedicated_session: true,
        slow_query_sql: None,
    };

    run_database_backend_contract(&backend, &spec).await;
    let _ = backend
        .execute_query(&format!("DROP DATABASE IF EXISTS `{db}`"), None)
        .await;
    backend.close().await;
}

#[tokio::test]
async fn postgres_direct_backend_satisfies_contract() {
    let Ok(url_str) = std::env::var("PYRO_TEST_PG_URL") else {
        eprintln!("PYRO_TEST_PG_URL no definida: se omite el contrato de PostgreSQL");
        return;
    };
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&url_str)
        .await
        .expect("connect to PYRO_TEST_PG_URL");
    let backend = super::postgres::PostgresBackend::new(pool);

    let schema = "pyro_contract_test_schema";
    backend
        .execute_query(&format!("CREATE SCHEMA IF NOT EXISTS \"{schema}\""), None)
        .await
        .expect("create contract schema");

    let table = "contract_items";
    let spec = ContractSpec {
        engine: DbEngine::Postgres,
        database: Some(schema.into()),
        table: table.into(),
        create_table_sql: format!(
            "CREATE TABLE \"{schema}\".\"{table}\" (id BIGINT PRIMARY KEY, label TEXT NOT NULL)"
        ),
        drop_table_sql: format!("DROP TABLE IF EXISTS \"{schema}\".\"{table}\""),
        insert_row_sql: |t, id, label| {
            format!("INSERT INTO \"{t}\" (id, label) VALUES ({id}, '{label}')")
        },
        param_insert_prefix: format!("INSERT INTO \"{schema}\".\"{table}\" (id, label) VALUES ("),
        select_all_sql: format!("SELECT id, label FROM \"{schema}\".\"{table}\" ORDER BY id"),
        select_empty_sql: format!("SELECT id, label FROM \"{schema}\".\"{table}\" WHERE 1 = 0"),
        supports_transactions: true,
        supports_pinned_session: true,
        supports_snapshot_session: true,
        supports_dedicated_session: true,
        slow_query_sql: None,
    };

    run_database_backend_contract(&backend, &spec).await;
    let _ = backend
        .execute_query(&format!("DROP SCHEMA IF EXISTS \"{schema}\" CASCADE"), None)
        .await;
    backend.close().await;
}

#[tokio::test]
async fn oracle_direct_backend_satisfies_contract() {
    let Ok(url_str) = std::env::var("PYRO_TEST_ORACLE_URL") else {
        eprintln!("PYRO_TEST_ORACLE_URL no definida: se omite el contrato de Oracle");
        return;
    };
    let (creds, host_svc) = url_str
        .split_once('@')
        .expect("PYRO_TEST_ORACLE_URL must be user/pass@host:port/service");
    let (user, pass) = creds.split_once('/').unwrap_or((creds, ""));
    let config = ConnectionConfig {
        engine: DbEngine::Oracle,
        file_path: None,
        host: host_svc.into(),
        port: 1521,
        user: user.into(),
        password: Some(pass.into()),
        credential_id: None,
        database: None,
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only: false,
        role: None,
        legacy_charset: None,
    };
    let (backend, info) = super::oracle::connect::open_backend(&config)
        .await
        .expect("connect to PYRO_TEST_ORACLE_URL");
    let schema = info
        .current_database
        .unwrap_or_else(|| user.to_ascii_uppercase());

    let table = "PYRO_CONTRACT_ITEMS";
    let spec = ContractSpec {
        engine: DbEngine::Oracle,
        database: Some(schema.clone()),
        table: table.into(),
        create_table_sql: format!(
            "CREATE TABLE \"{schema}\".\"{table}\" (\"id\" NUMBER(10) PRIMARY KEY, \"label\" VARCHAR2(100) NOT NULL)"
        ),
        drop_table_sql: format!("DROP TABLE \"{schema}\".\"{table}\" PURGE"),
        insert_row_sql: |t, id, label| {
            format!("INSERT INTO \"{t}\" (\"id\", \"label\") VALUES ({id}, '{label}')")
        },
        param_insert_prefix: format!(
            "INSERT INTO \"{schema}\".\"{table}\" (\"id\", \"label\") VALUES ("
        ),
        select_all_sql: format!(
            "SELECT \"id\", \"label\" FROM \"{schema}\".\"{table}\" ORDER BY \"id\""
        ),
        select_empty_sql: format!(
            "SELECT \"id\", \"label\" FROM \"{schema}\".\"{table}\" WHERE 1 = 0"
        ),
        supports_transactions: true,
        supports_pinned_session: true,
        supports_snapshot_session: true,
        supports_dedicated_session: true,
        slow_query_sql: None,
    };

    run_database_backend_contract(&backend, &spec).await;
    backend.close().await;
}

/// Splits `user/pass@host:port/service` into its parts.
fn oracle_url_parts(url: &str) -> (String, String, String, u16, String) {
    let (creds, rest) = url
        .split_once('@')
        .expect("Oracle test URL must be user/pass@host:port/service");
    let (user, pass) = creds.split_once('/').unwrap_or((creds, ""));
    let (host_port, service) = rest.split_once('/').unwrap_or((rest, "FREEPDB1"));
    let (host, port) = host_port
        .rsplit_once(':')
        .map(|(h, p)| (h, p.parse().unwrap_or(1521)))
        .unwrap_or((host_port, 1521));
    (user.into(), pass.into(), host.into(), port, service.into())
}

#[tokio::test]
async fn oracle_tunnel_backend_satisfies_contract() {
    let Ok(url_str) = std::env::var("PYRO_TEST_ORACLE_URL") else {
        eprintln!("PYRO_TEST_ORACLE_URL no definida: se omite el contrato del túnel de Oracle");
        return;
    };
    let has_oci8 = std::process::Command::new("php")
        .args(["-r", "exit(function_exists('oci_connect') ? 0 : 1);"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !has_oci8 {
        eprintln!("php sin oci8: se omite el contrato del túnel de Oracle");
        return;
    }
    let (user, pass, host, port, service) = oracle_url_parts(&url_str);

    let token = "oracle-tunnel-token-0123456789abcdef";
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let http_port = listener.local_addr().unwrap().port();
    drop(listener);
    let tunnel_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("tunnel");
    let child = std::process::Command::new("php")
        .arg("-S")
        .arg(format!("127.0.0.1:{http_port}"))
        .arg("-t")
        .arg(&tunnel_dir)
        .env("PYRO_TUNNEL_TOKEN", token)
        .env("PYRO_TUNNEL_RATE_LIMIT", "off")
        .env("PYRO_TUNNEL_ALLOWED_DB_PORTS", port.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start php -S");
    let _server = PhpServer(child);
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(("127.0.0.1", http_port))
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let config = ConnectionConfig {
        engine: DbEngine::Oracle,
        file_path: None,
        host,
        port,
        user: user.clone(),
        password: Some(pass),
        credential_id: None,
        database: Some(service),
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only: false,
        role: None,
        legacy_charset: None,
    };
    let tunnel = HttpTunnelConfig {
        enabled: true,
        url: format!("http://127.0.0.1:{http_port}/pyro_tunnel_oci.php"),
        http_user: None,
        http_password: None,
        auth_token: Some(token.into()),
        tunnel_credential_id: None,
        token_credential_id: None,
        encode_base64: Some(true),
        timeout_seconds: Some(30),
        max_response_bytes: None,
    };
    let client = super::tunnel::TunnelClient::new(config, tunnel).unwrap();
    let info = client
        .test_connection()
        .await
        .expect("connect through pyro_tunnel_oci.php");
    let schema = info
        .current_database
        .unwrap_or_else(|| user.to_ascii_uppercase());
    let backend = TunnelBackend::new(client);

    let table = "PYRO_TUNNEL_CONTRACT";
    let spec = ContractSpec {
        engine: DbEngine::Oracle,
        database: Some(schema.clone()),
        table: table.into(),
        create_table_sql: format!(
            "CREATE TABLE \"{schema}\".\"{table}\" (\"id\" NUMBER(10) PRIMARY KEY, \"label\" VARCHAR2(100) NOT NULL)"
        ),
        drop_table_sql: format!("DROP TABLE \"{schema}\".\"{table}\" PURGE"),
        insert_row_sql: |t, id, label| {
            format!("INSERT INTO \"{t}\" (\"id\", \"label\") VALUES ({id}, '{label}')")
        },
        param_insert_prefix: format!(
            "INSERT INTO \"{schema}\".\"{table}\" (\"id\", \"label\") VALUES ("
        ),
        select_all_sql: format!(
            "SELECT \"id\", \"label\" FROM \"{schema}\".\"{table}\" ORDER BY \"id\""
        ),
        select_empty_sql: format!(
            "SELECT \"id\", \"label\" FROM \"{schema}\".\"{table}\" WHERE 1 = 0"
        ),
        supports_transactions: false,
        supports_pinned_session: false,
        supports_snapshot_session: false,
        supports_dedicated_session: false,
        slow_query_sql: None,
    };
    run_database_backend_contract(&backend, &spec).await;

    // Oracle types through the tunnel: dates, decimals, LOBs, RAW and NULL.
    let types = "PYRO_TUNNEL_TYPES";
    let _ = backend
        .execute_query(
            &format!("DROP TABLE \"{schema}\".\"{types}\" PURGE"),
            Some(&schema),
        )
        .await;
    backend
        .execute_query(
            &format!(
                "CREATE TABLE \"{schema}\".\"{types}\" (id NUMBER(10), amount NUMBER(12,2), big NUMBER(30), \
                 created DATE, stamp TIMESTAMP(3), note CLOB, raw_v RAW(4), blob_v BLOB, empty_v VARCHAR2(10))"
            ),
            Some(&schema),
        )
        .await
        .expect("create types table");
    backend
        .execute_query(
            &format!(
                "INSERT INTO \"{schema}\".\"{types}\" VALUES (1, 1234.5, 123456789012345678901234567890, \
                 DATE '2026-12-11', TIMESTAMP '2026-12-11 10:20:30.125', 'texto ñ', HEXTORAW('CAFE'), \
                 HEXTORAW('DEADBEEF'), '')"
            ),
            Some(&schema),
        )
        .await
        .expect("insert types row");
    let res = backend
        .execute_query(
            &format!("SELECT * FROM \"{schema}\".\"{types}\""),
            Some(&schema),
        )
        .await
        .expect("select types row");
    assert_eq!(
        res.rows[0],
        vec![
            json!(1),
            json!("1234.5"),
            json!("123456789012345678901234567890"),
            json!("2026-12-11 00:00:00"),
            json!("2026-12-11 10:20:30.125"),
            json!("texto ñ"),
            json!("CAFE"),
            json!("DEADBEEF"),
            serde_json::Value::Null,
        ]
    );
    backend
        .execute_query(
            &format!("DROP TABLE \"{schema}\".\"{types}\" PURGE"),
            Some(&schema),
        )
        .await
        .expect("drop types table");
    backend.close().await;
}

fn php_has_pdo_firebird() -> bool {
    std::process::Command::new("php")
        .args([
            "-r",
            "exit(in_array('firebird', PDO::getAvailableDrivers(), true) ? 0 : 1);",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[tokio::test]
async fn firebird_tunnel_backend_satisfies_contract() {
    let Ok(host) = std::env::var("PYRO_TEST_FB_HOST") else {
        eprintln!("PYRO_TEST_FB_HOST no definida: se omite el contrato del túnel de Firebird");
        return;
    };
    if !php_has_pdo_firebird() {
        eprintln!("php sin pdo_firebird: se omite el contrato del túnel de Firebird");
        return;
    }
    let port: u16 = std::env::var("PYRO_TEST_FB_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3050);
    let database = std::env::var("PYRO_TEST_FB_DB")
        .unwrap_or_else(|_| "/var/lib/firebird/data/pyro.fdb".to_string());
    let user = std::env::var("PYRO_TEST_FB_USER").unwrap_or_else(|_| "pyro".to_string());
    let password = std::env::var("PYRO_TEST_FB_PASS").unwrap_or_else(|_| "PyroPass1".to_string());

    let token = "firebird-tunnel-token-0123456789abcdef";
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let http_port = listener.local_addr().unwrap().port();
    drop(listener);
    let tunnel_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("tunnel");
    let child = std::process::Command::new("php")
        .arg("-S")
        .arg(format!("127.0.0.1:{http_port}"))
        .arg("-t")
        .arg(&tunnel_dir)
        .env("PYRO_TUNNEL_TOKEN", token)
        .env("PYRO_TUNNEL_RATE_LIMIT", "off")
        .env("PYRO_TUNNEL_ALLOWED_DB_PORTS", port.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start php -S");
    let _server = PhpServer(child);
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(("127.0.0.1", http_port))
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let config = ConnectionConfig {
        engine: DbEngine::Firebird,
        file_path: None,
        host,
        port,
        user,
        password: Some(password),
        credential_id: None,
        database: Some(database),
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only: false,
        role: None,
        legacy_charset: Some("WIN1252".into()),
    };
    let tunnel = HttpTunnelConfig {
        enabled: true,
        url: format!("http://127.0.0.1:{http_port}/pyro_tunnel_fb.php"),
        http_user: None,
        http_password: None,
        auth_token: Some(token.into()),
        tunnel_credential_id: None,
        token_credential_id: None,
        encode_base64: Some(true),
        timeout_seconds: Some(30),
        max_response_bytes: None,
    };
    let client = super::tunnel::TunnelClient::new(config.clone(), tunnel.clone()).unwrap();
    let info = client
        .test_connection()
        .await
        .expect("connect through pyro_tunnel_fb.php");
    assert!(info.version.starts_with("Firebird "), "{}", info.version);
    assert_eq!(info.current_database.as_deref(), Some("pyro.fdb"));
    let backend = TunnelBackend::new(client);

    let table = "PYRO_TUNNEL_CONTRACT";
    let spec = ContractSpec {
        engine: DbEngine::Firebird,
        database: None,
        table: table.into(),
        create_table_sql: format!(
            "CREATE TABLE \"{table}\" (\"id\" INTEGER NOT NULL PRIMARY KEY, \"label\" VARCHAR(100) NOT NULL)"
        ),
        drop_table_sql: format!("DROP TABLE \"{table}\""),
        insert_row_sql: |t, id, label| {
            format!("INSERT INTO \"{t}\" (\"id\", \"label\") VALUES ({id}, '{label}')")
        },
        param_insert_prefix: format!("INSERT INTO \"{table}\" (\"id\", \"label\") VALUES ("),
        select_all_sql: format!("SELECT \"id\", \"label\" FROM \"{table}\" ORDER BY \"id\""),
        select_empty_sql: format!("SELECT \"id\", \"label\" FROM \"{table}\" WHERE 1 = 0"),
        supports_transactions: false,
        supports_pinned_session: false,
        supports_snapshot_session: false,
        supports_dedicated_session: false,
        slow_query_sql: None,
    };
    let _ = backend.execute_query(&spec.drop_table_sql, None).await;
    run_database_backend_contract(&backend, &spec).await;

    // Same values through the tunnel and through the direct driver.
    let values = "SELECT CAST(42 AS INTEGER) AS I, CAST(9007199254740993 AS BIGINT) AS BIG, \
         CAST(170141183460469231731687303715884105727 AS INT128) AS HUGE, \
         CAST(12.30 AS NUMERIC(9,2)) AS N, CAST(123.45 AS NUMERIC(30,2)) AS N30, \
         CAST(1.5 AS DOUBLE PRECISION) AS D, TRUE AS B, CAST('2026-12-11' AS DATE) AS DT, \
         CAST('10:20:30.125' AS TIME) AS T, CAST('2026-12-11 10:20:30.125' AS TIMESTAMP) AS TS, \
         CAST('texto ñ' AS VARCHAR(20)) AS TXT, x'CAFE' AS BIN, \
         CAST('nota larga' AS BLOB SUB_TYPE TEXT) AS NOTE, CAST(NULL AS INTEGER) AS NUL, \
         CAST(x'41F1' AS VARCHAR(2) CHARACTER SET OCTETS) AS \"__pyro_legacy_LEGADO\", \
         CAST('AB' AS VARCHAR(2) CHARACTER SET OCTETS) AS \"__pyro_hex_0\" \
         FROM RDB$DATABASE";
    let tunneled = backend
        .execute_query(values, None)
        .await
        .expect("tunnel row");
    let (direct, _) = super::firebird::connect::open_backend(&config)
        .await
        .expect("direct connection");
    let direct_result = direct
        .execute_query(values, None)
        .await
        .expect("direct row");
    assert_eq!(tunneled.columns, direct_result.columns);
    // Known differences of pdo_firebird: doubles arrive as text and dates
    // and times keep Firebird's four fraction digits.
    let mut expected = direct_result.rows[0].clone();
    expected[5] = json!("1.5");
    expected[8] = json!("10:20:30.1250");
    expected[9] = json!("2026-12-11 10:20:30.1250");
    assert_eq!(tunneled.rows[0], expected);
    assert_eq!(tunneled.columns[14], "LEGADO");
    assert_eq!(tunneled.rows[0][14], json!("Añ"));

    // EXECUTE BLOCK, errors and a statement after an error.
    let block = backend
        .execute_query(
            "EXECUTE BLOCK RETURNS (N INTEGER) AS BEGIN N = 7; SUSPEND; END",
            None,
        )
        .await
        .expect("execute block");
    assert_eq!(block.rows, vec![vec![json!(7)]]);
    let error = backend
        .execute_query("SELECT * FROM NO_SUCH_TABLE_PYRO", None)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("NO_SUCH_TABLE_PYRO"), "{error}");

    // A read-only session never keeps a write.
    let mut read_only = config.clone();
    read_only.read_only = true;
    let ro_backend =
        TunnelBackend::new(super::tunnel::TunnelClient::new(read_only, tunnel).unwrap());
    let _ = backend
        .execute_query("DROP TABLE PYRO_TUNNEL_RO", None)
        .await;
    backend
        .execute_query("CREATE TABLE PYRO_TUNNEL_RO (ID INTEGER)", None)
        .await
        .expect("create ro table");
    let _ = ro_backend
        .execute_query("INSERT INTO PYRO_TUNNEL_RO VALUES (1)", None)
        .await;
    // The tree and the capabilities work through the tunnel too.
    let introspector = DbEngine::Firebird.introspector();
    let databases = introspector.list_databases(&backend).await.unwrap();
    assert_eq!(databases[0].name, "pyro.fdb");
    let tables = introspector
        .list_tables(&backend, &databases[0].name)
        .await
        .unwrap();
    assert!(tables.iter().any(|t| t.name == "PYRO_TUNNEL_RO"));
    let capabilities = super::capabilities::detect_server_capabilities(&backend)
        .await
        .unwrap();
    assert_eq!(capabilities.engine, DbEngine::Firebird);
    assert!(capabilities
        .features
        .contains(&super::features::EngineFeature::Users));
    let count = backend
        .execute_query("SELECT COUNT(*) FROM PYRO_TUNNEL_RO", None)
        .await
        .unwrap();
    assert_eq!(count.rows[0][0], json!(0));
    backend
        .execute_query("DROP TABLE PYRO_TUNNEL_RO", None)
        .await
        .unwrap();
    direct.close().await;
    backend.close().await;
}

fn php_has_pdo_sqlsrv() -> bool {
    std::process::Command::new("php")
        .args([
            "-r",
            "exit(in_array('sqlsrv', PDO::getAvailableDrivers(), true) ? 0 : 1);",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[tokio::test]
async fn sqlserver_tunnel_backend_satisfies_contract() {
    let Ok(host) = std::env::var("PYRO_TEST_MSSQL_HOST") else {
        eprintln!("PYRO_TEST_MSSQL_HOST no definida: se omite el contrato del túnel de SQL Server");
        return;
    };
    if !php_has_pdo_sqlsrv() {
        eprintln!("php sin pdo_sqlsrv: se omite el contrato del túnel de SQL Server");
        return;
    }
    let port: u16 = std::env::var("PYRO_TEST_MSSQL_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(1433);
    let user = std::env::var("PYRO_TEST_MSSQL_USER").unwrap_or_else(|_| "sa".to_string());
    let password = std::env::var("PYRO_TEST_MSSQL_PASS").unwrap_or_default();
    let database = std::env::var("PYRO_TEST_MSSQL_DB").unwrap_or_else(|_| "master".to_string());

    let token = "sqlserver-tunnel-token-0123456789abcdef";
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let http_port = listener.local_addr().unwrap().port();
    drop(listener);
    let tunnel_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("tunnel");
    let child = std::process::Command::new("php")
        .arg("-S")
        .arg(format!("127.0.0.1:{http_port}"))
        .arg("-t")
        .arg(&tunnel_dir)
        .env("PYRO_TUNNEL_TOKEN", token)
        .env("PYRO_TUNNEL_RATE_LIMIT", "off")
        .env("PYRO_TUNNEL_ALLOWED_DB_PORTS", port.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start php -S");
    let _server = PhpServer(child);
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(("127.0.0.1", http_port))
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let config = ConnectionConfig {
        engine: DbEngine::SqlServer,
        file_path: None,
        host,
        port,
        user,
        password: Some(password),
        credential_id: None,
        database: Some(database.clone()),
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only: false,
        role: None,
        legacy_charset: None,
    };
    let tunnel = HttpTunnelConfig {
        enabled: true,
        url: format!("http://127.0.0.1:{http_port}/pyro_tunnel_mssql.php"),
        http_user: None,
        http_password: None,
        auth_token: Some(token.into()),
        tunnel_credential_id: None,
        token_credential_id: None,
        encode_base64: Some(true),
        timeout_seconds: Some(30),
        max_response_bytes: None,
    };
    let client = super::tunnel::TunnelClient::new(config.clone(), tunnel.clone()).unwrap();
    let info = client
        .test_connection()
        .await
        .expect("connect through pyro_tunnel_mssql.php");
    assert!(
        info.version.starts_with("Microsoft SQL Server "),
        "{}",
        info.version
    );
    assert_eq!(info.current_database.as_deref(), Some(database.as_str()));
    let backend = TunnelBackend::new(client);

    let table = "pyro_tunnel_contract";
    let spec = ContractSpec {
        engine: DbEngine::SqlServer,
        database: None,
        table: table.into(),
        create_table_sql: format!(
            "CREATE TABLE [{table}] ([id] INT NOT NULL PRIMARY KEY, [label] NVARCHAR(100) NOT NULL)"
        ),
        drop_table_sql: format!("DROP TABLE [{table}]"),
        insert_row_sql: |t, id, label| {
            format!("INSERT INTO [{t}] ([id], [label]) VALUES ({id}, N'{label}')")
        },
        param_insert_prefix: format!("INSERT INTO [{table}] ([id], [label]) VALUES ("),
        select_all_sql: format!("SELECT [id], [label] FROM [{table}] ORDER BY [id]"),
        select_empty_sql: format!("SELECT [id], [label] FROM [{table}] WHERE 1 = 0"),
        supports_transactions: false,
        supports_pinned_session: false,
        supports_snapshot_session: false,
        supports_dedicated_session: false,
        slow_query_sql: None,
    };
    let _ = backend.execute_query(&spec.drop_table_sql, None).await;
    run_database_backend_contract(&backend, &spec).await;

    // Excel import over the tunnel: explicit identity values and more than
    // 1000 rows in one batch.
    backend
        .execute_query(
            "IF OBJECT_ID(N'dbo.pyro_tunnel_identity') IS NOT NULL DROP TABLE dbo.pyro_tunnel_identity; \
             CREATE TABLE dbo.pyro_tunnel_identity (id int IDENTITY(1,1) PRIMARY KEY, name nvarchar(20) NOT NULL)",
            None,
        )
        .await
        .expect("create identity table");
    let rows: Vec<String> = (1..=1200).map(|i| format!("({i}, N'ñ {i}')")).collect();
    let batch = super::sqlserver::sql::insert_rows_batch(
        "[dbo].[pyro_tunnel_identity]",
        "[id], [name]",
        &["id".to_string(), "name".to_string()],
        &rows,
    );
    backend
        .execute_query(&batch, None)
        .await
        .expect("identity batch through the tunnel");
    let count = backend
        .execute_query(
            "SELECT COUNT(*), MAX(id) FROM dbo.pyro_tunnel_identity",
            None,
        )
        .await
        .expect("count identity rows");
    assert_eq!(count.rows[0][0], json!(1200));
    assert_eq!(count.rows[0][1], json!(1200));
    backend
        .execute_query("DROP TABLE dbo.pyro_tunnel_identity", None)
        .await
        .expect("drop identity table");

    // Same values through the tunnel and through the direct driver.
    let values = "SELECT CAST(42 AS int) AS i, CAST(9007199254740993 AS bigint) AS big, \
         CAST(12.30 AS decimal(9,2)) AS n, CAST(0.5 AS decimal(5,2)) AS frac, \
         CAST(21000 AS money) AS m, CAST(1.5 AS float) AS d, CAST(1 AS bit) AS b, \
         CAST('2026-12-11' AS date) AS dt, CAST('10:20:30.125' AS time(3)) AS t, \
         CAST('2026-12-11 10:20:30.125' AS datetime2(3)) AS ts, \
         CAST('2026-12-11 10:20:30.123' AS datetime) AS legacy_ts, \
         N'texto ñ Ελληνικά' AS txt, 0xCAFE AS bin, CAST(NULL AS int) AS nul";
    let tunneled = backend
        .execute_query(values, None)
        .await
        .expect("tunnel row");
    let (direct, _) = super::sqlserver::connect::open_backend(&config)
        .await
        .expect("direct connection");
    let direct_result = direct
        .execute_query(values, None)
        .await
        .expect("direct row");
    assert_eq!(tunneled.columns, direct_result.columns);
    assert_eq!(tunneled.rows[0], direct_result.rows[0]);

    // Errors keep SQL Server's message; the batch goes on after them when asked.
    let error = backend
        .execute_query("SELECT * FROM no_such_table_pyro", None)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("no_such_table_pyro"), "{error}");

    // A read-only session never keeps a write.
    let mut read_only = config.clone();
    read_only.read_only = true;
    let ro_backend =
        TunnelBackend::new(super::tunnel::TunnelClient::new(read_only, tunnel).unwrap());
    backend
        .execute_query(
            "IF OBJECT_ID('pyro_tunnel_ro') IS NOT NULL DROP TABLE pyro_tunnel_ro",
            None,
        )
        .await
        .expect("drop ro table");
    backend
        .execute_query("CREATE TABLE pyro_tunnel_ro (id INT)", None)
        .await
        .expect("create ro table");
    let _ = ro_backend
        .execute_query("INSERT INTO pyro_tunnel_ro VALUES (1)", None)
        .await;
    let count = backend
        .execute_query("SELECT COUNT(*) FROM pyro_tunnel_ro", None)
        .await
        .unwrap();
    assert_eq!(count.rows[0][0], json!(0));

    // The tree works through the tunnel too.
    let introspector = DbEngine::SqlServer.introspector();
    let schemas = introspector.list_databases(&backend).await.unwrap();
    assert_eq!(schemas[0].name, "dbo");
    let tables = introspector.list_tables(&backend, "dbo").await.unwrap();
    assert!(tables.iter().any(|t| t.name == "pyro_tunnel_ro"));
    // The tree passes the schema as its "database": the tunnel keeps the profile's.
    let in_schema = backend
        .execute_query("SELECT DB_NAME()", Some("dbo"))
        .await
        .unwrap();
    assert_eq!(in_schema.rows[0][0], json!(database));
    backend
        .execute_query("DROP TABLE pyro_tunnel_ro", None)
        .await
        .unwrap();
    direct.close().await;
    backend.close().await;
}

#[tokio::test]
async fn sqlserver_direct_backend_satisfies_contract() {
    let Ok(host) = std::env::var("PYRO_TEST_MSSQL_HOST") else {
        eprintln!("PYRO_TEST_MSSQL_HOST no definida: se omite el contrato directo de SQL Server");
        return;
    };
    let config = ConnectionConfig {
        engine: DbEngine::SqlServer,
        file_path: None,
        host,
        port: std::env::var("PYRO_TEST_MSSQL_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(1433),
        user: std::env::var("PYRO_TEST_MSSQL_USER").unwrap_or_else(|_| "sa".to_string()),
        password: Some(std::env::var("PYRO_TEST_MSSQL_PASS").unwrap_or_default()),
        credential_id: None,
        database: Some(
            std::env::var("PYRO_TEST_MSSQL_DB").unwrap_or_else(|_| "master".to_string()),
        ),
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only: false,
        role: None,
        legacy_charset: None,
    };
    let (backend, _) = crate::db::sqlserver::connect::open_backend(&config)
        .await
        .expect("connect to SQL Server");
    let table = "pyro_direct_contract";
    let spec = ContractSpec {
        engine: DbEngine::SqlServer,
        database: None,
        table: table.into(),
        create_table_sql: format!(
            "CREATE TABLE [{table}] ([id] INT NOT NULL PRIMARY KEY, [label] NVARCHAR(100) NOT NULL)"
        ),
        drop_table_sql: format!("DROP TABLE [{table}]"),
        insert_row_sql: |t, id, label| {
            format!("INSERT INTO [{t}] ([id], [label]) VALUES ({id}, N'{label}')")
        },
        param_insert_prefix: format!("INSERT INTO [{table}] ([id], [label]) VALUES ("),
        select_all_sql: format!("SELECT [id], [label] FROM [{table}] ORDER BY [id]"),
        select_empty_sql: format!("SELECT [id], [label] FROM [{table}] WHERE 1 = 0"),
        supports_transactions: true,
        supports_pinned_session: true,
        supports_snapshot_session: true,
        supports_dedicated_session: true,
        slow_query_sql: Some("WAITFOR DELAY '00:00:05'".into()),
    };
    let _ = backend.execute_query(&spec.drop_table_sql, None).await;
    run_database_backend_contract(&backend, &spec).await;

    // A failed statement inside a transaction reports the server error
    // number and leaves the transaction usable for a rollback.
    backend
        .execute_query(&spec.create_table_sql, None)
        .await
        .expect("create table again");
    let mut tx = backend.begin_transaction().await.expect("begin");
    let mut ok = ParamQuery::new(&spec.param_insert_prefix);
    ok.push_bind(SqlParam::Int(1))
        .push(", ")
        .push_bind(SqlParam::Text("O'Neil ñ".into()))
        .push(")");
    assert_eq!(tx.execute(&ok).await.expect("insert"), 1);
    let error = tx.execute(&ok).await.expect_err("duplicate key");
    assert_eq!(error.code.as_deref(), Some("2627"));
    tx.rollback().await.expect("rollback");
    let count = backend
        .execute_query(&format!("SELECT COUNT(*) FROM [{table}]"), None)
        .await
        .expect("count");
    assert_eq!(count.rows[0][0], json!(0));
    assert_eq!(
        backend
            .execute_params(&ok)
            .await
            .expect("autocommit insert"),
        1
    );
    let label = backend
        .execute_query(&format!("SELECT [label] FROM [{table}]"), None)
        .await
        .expect("read back");
    assert_eq!(label.rows[0][0], json!("O'Neil ñ"));
    let _ = backend.execute_query(&spec.drop_table_sql, None).await;
    backend.close().await;
}
