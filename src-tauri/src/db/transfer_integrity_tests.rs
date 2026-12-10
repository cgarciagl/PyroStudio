//! Adversarial data integrity and post-transfer verification tests (Audit Phase 3).
//!
//! Covers:
//! - High-precision DECIMAL/NUMERIC and BIGINT beyond JS safe integer (2^53 - 1)
//! - Strict NULL vs empty string "" vs literal "NULL" vs 0
//! - Large BLOB (with 0x00/0xFF) and CLOB/TEXT payloads, defaults, and AUTOINCREMENT
//! - Composite PKs/FKs and circular foreign keys
//! - Simulated connection drop mid-transfer, partial failure detection, and safe retry without duplicates
//! - Post-transfer per-table and per-column discrepancy detection

use futures_util::future::BoxFuture;
use futures_util::FutureExt;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::backend::DatabaseBackend;
use super::engine::DbEngine;
use super::error::PyroError;
use super::introspect::introspector;
use super::models::{CellUpdateRequest, DeleteRowRequest, QueryExecutionResult};
use super::sqlite::connect::{create_database_file, open_backend};
use super::sqlite::SqliteBackend;
use super::transfer::{
    run_transfer, transfer_values_equivalent, verify_transferred_table, TableTransferItem,
    TableTransferMode, TransferOptions, TransferRequest,
};

async fn temp_sqlite_pair(name: &str) -> (tempfile::TempDir, SqliteBackend, SqliteBackend) {
    let dir = tempfile::tempdir().unwrap();
    let src_path = dir.path().join(format!("{name}_src.sqlite"));
    let tgt_path = dir.path().join(format!("{name}_tgt.sqlite"));
    create_database_file(src_path.to_str().unwrap())
        .await
        .unwrap();
    create_database_file(tgt_path.to_str().unwrap())
        .await
        .unwrap();
    let (src, _) = open_backend(src_path.to_str().unwrap(), false)
        .await
        .unwrap();
    let (tgt, _) = open_backend(tgt_path.to_str().unwrap(), false)
        .await
        .unwrap();
    (dir, src, tgt)
}

#[test]
fn value_equivalence_never_confuses_null_empty_and_zero() {
    assert!(transfer_values_equivalent(&Value::Null, &Value::Null));
    assert!(!transfer_values_equivalent(&Value::Null, &json!("")));
    assert!(!transfer_values_equivalent(&Value::Null, &json!(0)));
    assert!(!transfer_values_equivalent(&Value::Null, &json!("NULL")));
    assert!(!transfer_values_equivalent(&json!(""), &json!(0)));
    assert!(!transfer_values_equivalent(&json!(""), &json!("0")));
    assert!(transfer_values_equivalent(&json!(""), &json!("")));
    assert!(transfer_values_equivalent(&json!(0), &json!(0)));
    assert!(transfer_values_equivalent(
        &json!("12345678901234567890.123456789012345678"),
        &json!("12345678901234567890.12345678901234567800")
    ));
    assert!(!transfer_values_equivalent(
        &json!("12345678901234567890.123456789012345678"),
        &json!("12345678901234567890.123456789012345679")
    ));
    assert!(transfer_values_equivalent(
        &json!(9_007_199_254_740_993_i64),
        &json!("9007199254740993")
    ));
}

#[tokio::test]
async fn adversarial_numeric_precision_nulls_blob_clob_defaults_and_identity() {
    let (_dir, src, tgt) = temp_sqlite_pair("adversarial").await;

    src.execute_query(
        "CREATE TABLE adversarial (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            big_val BIGINT NOT NULL,
            dec_text TEXT,
            nullable_txt TEXT,
            status TEXT NOT NULL DEFAULT 'pending',
            zero_flag INTEGER NOT NULL DEFAULT 0,
            raw_bin BLOB,
            large_doc TEXT
        );",
        None,
    )
    .await
    .unwrap();

    let big_clob = "PyroStudio-CLOB-ñ-🔥-".repeat(2000); // ~44 KB UTF-8 text
    let hex_blob = "000102FFFE007F80".repeat(512); // 4 KB binary with NUL and 0xFF bytes

    // Row 1: BIGINT > 2^53 - 1, high-precision decimal string, NULL text, binary + clob
    // Row 2: negative BIGINT < -(2^53 - 1), empty string "" (NOT NULL), zero
    // Row 3: i64::MAX, literal "NULL" string (NOT SQL NULL), quotes & newlines
    // Row 4: i64::MIN, default status
    let insert_sql = format!(
        "INSERT INTO adversarial (id, big_val, dec_text, nullable_txt, status, zero_flag, raw_bin, large_doc) VALUES
         (10, 9007199254740993, '12345678901234567890.123456789012345678', NULL, 'active', 0, X'{hex_blob}', '{big_clob}'),
         (20, -9007199254740993, '-0.000000000000000001', '', 'pending', 0, X'00', ''),
         (30, 9223372036854775807, '0', 'NULL', 'O''Reilly\nline2', 1, NULL, 'short'),
         (40, -9223372036854775808, '99999999999999999999999999999.999999999', '0', 'pending', 0, X'DEADBEEF', NULL);"
    );
    src.execute_query(&insert_sql, None).await.unwrap();

    let req = TransferRequest {
        transfer_id: "adv-1".into(),
        source_connection: None,
        source_database: "main".into(),
        target_connection: None,
        target_database: "main".into(),
        tables: vec![TableTransferItem {
            name: "adversarial".into(),
            mode: TableTransferMode::StructureAndData,
        }],
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions {
            batch_size: 2,
            verify_after_transfer: true,
            ..Default::default()
        },
    };

    let result = run_transfer(&src, &tgt, &req).await.unwrap();
    assert_eq!(result.failed, 0);
    assert_eq!(result.total_rows_transferred, 4);
    assert_eq!(
        result.verification_status, "verified",
        "verifications: {:?}",
        result.verifications
    );
    assert_eq!(result.verifications.len(), 1);
    assert!(result.verifications[0].verified);
    assert!(result.verifications[0].column_discrepancies.is_empty());

    // Confirm NULL vs "" vs "NULL" vs "0" preserved strictly
    let rows = tgt
        .execute_query(
            "SELECT id, big_val, dec_text, nullable_txt, status, length(raw_bin), length(large_doc) FROM adversarial ORDER BY id",
            None,
        )
        .await
        .unwrap()
        .rows;
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0][1], json!(9_007_199_254_740_993_i64));
    assert_eq!(rows[0][2], json!("12345678901234567890.123456789012345678"));
    assert_eq!(rows[0][3], Value::Null);
    assert_eq!(rows[0][5], json!(4096));
    assert_eq!(rows[1][1], json!(-9_007_199_254_740_993_i64));
    assert_eq!(rows[1][3], json!(""));
    assert_eq!(rows[2][1], json!(i64::MAX));
    assert_eq!(rows[2][3], json!("NULL"));
    assert_eq!(rows[2][4], json!("O'Reilly\nline2"));
    assert_eq!(rows[3][1], json!(i64::MIN));
    assert_eq!(rows[3][3], json!("0"));

    // Confirm defaults & AUTOINCREMENT sequence work after transfer without colliding with id=40
    tgt.execute_query("INSERT INTO adversarial (big_val) VALUES (42)", None)
        .await
        .unwrap();
    let newest = tgt
        .execute_query(
            "SELECT id, status, zero_flag FROM adversarial WHERE big_val = 42",
            None,
        )
        .await
        .unwrap()
        .rows;
    assert_eq!(newest.len(), 1);
    assert!(
        newest[0][0].as_i64().unwrap() > 40,
        "AUTOINCREMENT must advance past transferred max id (40)"
    );
    assert_eq!(newest[0][1], json!("pending"));
    assert_eq!(newest[0][2], json!(0));

    src.close().await;
    tgt.close().await;
}

#[tokio::test]
async fn composite_and_circular_foreign_keys_transfer_and_verify() {
    let (_dir, src, tgt) = temp_sqlite_pair("fks").await;

    src.execute_query(
        "PRAGMA foreign_keys = OFF;
         CREATE TABLE org_depts (
             tenant_id INTEGER NOT NULL,
             dept_id INTEGER NOT NULL,
             lead_emp_id INTEGER,
             name TEXT NOT NULL,
             PRIMARY KEY (tenant_id, dept_id),
             FOREIGN KEY (tenant_id, lead_emp_id) REFERENCES org_emps(tenant_id, emp_id)
         );
         CREATE TABLE org_emps (
             tenant_id INTEGER NOT NULL,
             emp_id INTEGER NOT NULL,
             dept_id INTEGER NOT NULL,
             full_name TEXT NOT NULL,
             PRIMARY KEY (tenant_id, emp_id),
             FOREIGN KEY (tenant_id, dept_id) REFERENCES org_depts(tenant_id, dept_id)
         );
         INSERT INTO org_depts (tenant_id, dept_id, lead_emp_id, name) VALUES (1, 10, 100, 'Engineering'), (1, 20, 200, 'Operations');
         INSERT INTO org_emps (tenant_id, emp_id, dept_id, full_name) VALUES (1, 100, 10, 'Ada'), (1, 200, 20, 'Grace');
         PRAGMA foreign_keys = ON;",
        None,
    )
    .await
    .unwrap();

    let req = TransferRequest {
        transfer_id: "fk-circular".into(),
        source_connection: None,
        source_database: "main".into(),
        target_connection: None,
        target_database: "main".into(),
        tables: vec![
            TableTransferItem {
                name: "org_depts".into(),
                mode: TableTransferMode::StructureAndData,
            },
            TableTransferItem {
                name: "org_emps".into(),
                mode: TableTransferMode::StructureAndData,
            },
        ],
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions {
            disable_foreign_keys: true,
            verify_after_transfer: true,
            ..Default::default()
        },
    };

    let result = run_transfer(&src, &tgt, &req).await.unwrap();
    assert_eq!(result.failed, 0);
    assert_eq!(result.verification_status, "verified");
    assert_eq!(result.verifications.len(), 2);
    assert!(result.verifications.iter().all(|v| v.verified));

    // Confirm foreign key integrity holds on target
    let fk_check = tgt
        .execute_query("PRAGMA foreign_key_check", None)
        .await
        .unwrap();
    assert!(
        fk_check.rows.is_empty(),
        "transferred circular FKs must satisfy PRAGMA foreign_key_check"
    );

    src.close().await;
    tgt.close().await;
}

/// Wrapper backend that simulates a transient connection drop on the N-th INSERT.
struct FailingOnInsertBackend {
    inner: SqliteBackend,
    fail_on_insert: usize,
    insert_count: AtomicUsize,
}

impl DatabaseBackend for FailingOnInsertBackend {
    fn engine(&self) -> DbEngine {
        self.inner.engine()
    }

    fn execute_query<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        if sql.trim_start().to_ascii_uppercase().starts_with("INSERT") {
            let n = self.insert_count.fetch_add(1, Ordering::SeqCst) + 1;
            if n == self.fail_on_insert {
                return async move {
                    Err(PyroError::Connection(
                        "simulated connection drop mid-transfer".into(),
                    ))
                }
                .boxed();
            }
        }
        self.inner.execute_query(sql, database)
    }

    fn update_cell<'a>(
        &'a self,
        req: &'a CellUpdateRequest,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        self.inner.update_cell(req)
    }

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>> {
        self.inner.delete_row(req)
    }

    fn execute_transaction<'a>(
        &'a self,
        statements: &'a [String],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<usize, PyroError>> {
        self.inner.execute_transaction(statements, database)
    }

    fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        self.inner.close()
    }
}

#[tokio::test]
async fn simulated_connection_drop_reports_partial_failure_and_retry_recovers_without_duplicates() {
    let (_dir, src, tgt) = temp_sqlite_pair("retry").await;

    src.execute_query(
        "CREATE TABLE ledger (id INTEGER PRIMARY KEY, amount INTEGER NOT NULL);
         INSERT INTO ledger VALUES (1, 100), (2, 200), (3, 300), (4, 400), (5, 500);",
        None,
    )
    .await
    .unwrap();

    // First attempt: drop connection on 2nd INSERT batch (batch_size = 2 -> batch 1 inserts rows 1-2, batch 2 fails)
    let flaky_tgt = FailingOnInsertBackend {
        inner: tgt.clone(),
        fail_on_insert: 2,
        insert_count: AtomicUsize::new(0),
    };

    let req1 = TransferRequest {
        transfer_id: "retry-1".into(),
        source_connection: None,
        source_database: "main".into(),
        target_connection: None,
        target_database: "main".into(),
        tables: vec![TableTransferItem {
            name: "ledger".into(),
            mode: TableTransferMode::StructureAndData,
        }],
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions {
            batch_size: 2,
            verify_after_transfer: true,
            ..Default::default()
        },
    };

    let first = run_transfer(&src, &flaky_tgt, &req1).await.unwrap();
    assert_eq!(first.failed, 1, "connection drop must be reported as error");
    assert_eq!(
        first.verification_status, "discrepancy",
        "partial copy must NOT be marked verified"
    );
    assert!(!first.verifications[0].verified);
    assert_eq!(first.verifications[0].source_rows, 5);
    assert_eq!(first.verifications[0].target_rows, 2);

    // Retry with truncate_before_insert = true -> recovers cleanly with 0 duplicates
    let req2 = TransferRequest {
        transfer_id: "retry-2".into(),
        options: TransferOptions {
            batch_size: 2,
            truncate_before_insert: true,
            verify_after_transfer: true,
            ..Default::default()
        },
        ..req1
    };

    let second = run_transfer(&src, &tgt, &req2).await.unwrap();
    assert_eq!(second.failed, 0);
    assert_eq!(second.total_rows_transferred, 5);
    assert_eq!(second.verification_status, "verified");
    assert!(second.verifications[0].verified);
    assert_eq!(second.verifications[0].target_rows, 5);

    src.close().await;
    tgt.close().await;
}

#[tokio::test]
async fn post_transfer_verification_pinpoints_table_and_column_discrepancies() {
    let (_dir, src, tgt) = temp_sqlite_pair("discrepancy").await;

    src.execute_query(
        "CREATE TABLE accounts (id INTEGER PRIMARY KEY, email TEXT, balance TEXT);
         INSERT INTO accounts VALUES (1, 'a@test.com', '100.50'), (2, 'b@test.com', '250.00');",
        None,
    )
    .await
    .unwrap();

    let req = TransferRequest {
        transfer_id: "disc-1".into(),
        source_connection: None,
        source_database: "main".into(),
        target_connection: None,
        target_database: "main".into(),
        tables: vec![TableTransferItem {
            name: "accounts".into(),
            mode: TableTransferMode::StructureAndData,
        }],
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions::default(),
    };
    let res = run_transfer(&src, &tgt, &req).await.unwrap();
    assert_eq!(res.verification_status, "verified");

    // Deliberately tamper with 1 cell in target
    tgt.execute_query("UPDATE accounts SET balance = '250.01' WHERE id = 2", None)
        .await
        .unwrap();

    let cols = introspector(&src)
        .table_columns(&src, "main", "accounts")
        .await
        .unwrap();
    let check = verify_transferred_table(&src, &tgt, "main", "main", "accounts", &cols).await;
    assert!(!check.verified);
    assert_eq!(check.source_rows, 2);
    assert_eq!(check.target_rows, 2);
    assert_eq!(check.column_discrepancies.len(), 1);
    assert_eq!(check.column_discrepancies[0].column, "balance");
    assert_eq!(check.column_discrepancies[0].row_index, 1);
    assert_eq!(check.column_discrepancies[0].source_value, "250.00");
    assert_eq!(check.column_discrepancies[0].target_value, "250.01");

    src.close().await;
    tgt.close().await;
}
