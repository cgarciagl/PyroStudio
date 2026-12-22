//! Integration tests against real Firebird 4 and 5 servers.
//!
//! Run when `PYRO_TEST_FB_HOST` is set (or defaults to skipping when unset), e.g.:
//! `PYRO_TEST_FB_HOST=localhost PYRO_TEST_FB_PORT=3050 cargo test --manifest-path src-tauri/Cargo.toml firebird`

use futures_util::StreamExt;

use super::backend::FirebirdBackend;
use super::connect;
use super::sql;
use super::users;
use crate::db::backend::{DatabaseBackend, RowStreamItem};
use crate::db::capabilities::detect_server_capabilities;
use crate::db::engine::DbEngine;
use crate::db::models::ConnectionConfig;
use crate::db::param_query::{ParamQuery, SqlParam};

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

use std::sync::OnceLock;
use tokio::sync::{Mutex, MutexGuard};

fn test_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

async fn backend_with(read_only: bool) -> Option<(FirebirdBackend, MutexGuard<'static, ()>)> {
    let Some(config) = test_config(read_only) else {
        eprintln!("PYRO_TEST_FB_HOST no definida: se omite la prueba de Firebird");
        return None;
    };
    let guard = test_lock().lock().await;
    let (backend, info) = connect::open_backend(&config)
        .await
        .expect("no se pudo conectar a PYRO_TEST_FB_HOST");
    assert!(info.version.starts_with("Firebird "), "{}", info.version);
    assert_eq!(info.current_user, config.user.to_ascii_uppercase());
    Some((backend, guard))
}

async fn backend() -> Option<(FirebirdBackend, MutexGuard<'static, ()>)> {
    backend_with(false).await
}

#[tokio::test]
async fn phase1_connect_capabilities_and_query() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    // The status bar's periodic ping must be valid Firebird SQL.
    fb.execute_query(crate::db::service::ping_sql(DbEngine::Firebird), None)
        .await
        .expect("ping query");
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

    // TIME WITH TIME ZONE (raw_type 32756) must not acquire a date;
    // TIMESTAMP WITH TIME ZONE (raw_type 32754) must retain its date.
    let zoned_res = fb
        .execute_query(
            concat!(
                "SELECT TIME '13:45:10 America/Mexico_City' AS TMZ, ",
                "TIMESTAMP '2026-12-11 13:45:10 -06:00' AS TSZ FROM RDB$DATABASE"
            ),
            None,
        )
        .await
        .expect("time zone select");
    let time_tz = zoned_res.rows[0][0].as_str().expect("TIME TZ text");
    let timestamp_tz = zoned_res.rows[0][1].as_str().expect("TIMESTAMP TZ text");
    assert!(
        time_tz.starts_with("13:45:10") && !time_tz.starts_with("2026-"),
        "TIME WITH TIME ZONE must remain time-only: {time_tz}"
    );
    assert!(
        timestamp_tz.starts_with("2026-12-11 13:45:10"),
        "TIMESTAMP WITH TIME ZONE must retain its date: {timestamp_tz}"
    );
    assert!(
        time_tz.contains("-06:00") || time_tz.contains("America/Mexico_City"),
        "TIME TZ zone information missing: {time_tz}"
    );
    assert!(
        timestamp_tz.contains("-06:00"),
        "TIMESTAMP TZ offset missing: {timestamp_tz}"
    );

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
async fn explain_plan_returns_legacy_and_explained_forms() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let (brief, detailed) = fb
        .explain_plan("SELECT RDB$RELATION_NAME FROM RDB$RELATIONS WHERE RDB$RELATION_NAME = 'X'")
        .await
        .expect("explain_plan");
    let brief = brief.expect("legacy plan");
    assert!(brief.contains("PLAN"), "{brief}");
    assert!(brief.contains("RDB$RELATIONS"), "{brief}");
    let detailed = detailed.expect("explained plan");
    assert!(detailed.contains("Select Expression"), "{detailed}");
}

#[tokio::test]
async fn phase1_script_set_term_and_streaming() {
    let Some((fb, _guard)) = backend().await else {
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
    let Some((ro, _guard)) = backend_with(true).await else {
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

#[tokio::test]
async fn phase2_introspector_ddl_and_legacy_charset() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let intro = DbEngine::Firebird.introspector();

    // Clean up any leftovers
    let _ = fb.execute_query("DROP TRIGGER TR_PYRO_F2", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F2_CHILD", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F2_PARENT", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F2_NOPK", None).await;

    let setup = r#"
CREATE TABLE T_PYRO_F2_PARENT (
  ID INTEGER GENERATED BY DEFAULT AS IDENTITY NOT NULL,
  CODE VARCHAR(20) NOT NULL,
  AMOUNT NUMERIC(18,4) DEFAULT 0,
  FLAG BOOLEAN DEFAULT TRUE,
  CREATED_AT TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
  DOUBLE_AMT COMPUTED BY (AMOUNT * 2),
  PRIMARY KEY (ID),
  UNIQUE (CODE)
);
COMMENT ON TABLE T_PYRO_F2_PARENT IS 'Parent table comment';
COMMENT ON COLUMN T_PYRO_F2_PARENT.CODE IS 'Unique code';
CREATE INDEX IX_PYRO_F2_LOWER ON T_PYRO_F2_PARENT COMPUTED BY (LOWER(CODE));
CREATE TABLE T_PYRO_F2_CHILD (
  ID INTEGER NOT NULL PRIMARY KEY,
  PARENT_ID INTEGER NOT NULL,
  NOTE BLOB SUB_TYPE TEXT,
  CONSTRAINT FK_PYRO_F2_PARENT FOREIGN KEY (PARENT_ID) REFERENCES T_PYRO_F2_PARENT (ID) ON DELETE CASCADE
);
SET TERM ^ ;
CREATE OR ALTER TRIGGER TR_PYRO_F2 FOR T_PYRO_F2_PARENT
ACTIVE BEFORE INSERT POSITION 0
AS
BEGIN
  IF (NEW.CODE IS NULL) THEN NEW.CODE = 'AUTO';
END^
SET TERM ; ^
CREATE TABLE T_PYRO_F2_NOPK (A INTEGER, B VARCHAR(20));
INSERT INTO T_PYRO_F2_NOPK VALUES (1, 'first');
INSERT INTO T_PYRO_F2_NOPK VALUES (1, 'first');
"#;
    let stmts = sql::split_script(setup);
    let run = fb
        .execute_script(&stmts, None, None, true)
        .await
        .expect("setup script");
    assert!(run.success, "phase2 setup failed: {:?}", run.error);

    // 1. list_tables
    let tables = intro.list_tables(&fb, "").await.expect("list_tables");
    assert!(tables.iter().any(|t| t.name == "T_PYRO_F2_PARENT"));
    assert!(tables.iter().any(|t| t.name == "T_PYRO_F2_CHILD"));

    // 2. table_columns
    let cols = intro
        .table_columns(&fb, "", "T_PYRO_F2_PARENT")
        .await
        .expect("table_columns");
    assert_eq!(cols.len(), 6);
    assert_eq!(cols[0].name, "ID");
    assert_eq!(cols[0].column_key, "PRI");
    assert!(cols[0].extra.contains("auto_increment"));
    assert_eq!(cols[1].name, "CODE");
    assert_eq!(cols[1].column_type, "VARCHAR(20)");
    assert_eq!(cols[1].comment, "Unique code");
    assert_eq!(cols[2].column_type, "NUMERIC(18,4)");
    assert_eq!(cols[3].column_type, "BOOLEAN");
    assert!(cols[5].extra.contains("COMPUTED BY"));

    // 3. primary_key & foreign_keys
    let pk = intro
        .primary_key(&fb, "", "T_PYRO_F2_PARENT")
        .await
        .expect("primary_key");
    assert_eq!(pk.columns, vec!["ID"]);

    let fks = intro.foreign_keys(&fb, "").await.expect("foreign_keys");
    let child_fks = fks.get("T_PYRO_F2_CHILD").expect("child FKs");
    assert_eq!(child_fks.len(), 1);
    assert_eq!(child_fks[0].referenced_table, "T_PYRO_F2_PARENT");
    assert_eq!(child_fks[0].delete_rule, "CASCADE");

    // 4. list_indexes
    let idxs = intro
        .list_indexes(&fb, "", "T_PYRO_F2_PARENT")
        .await
        .expect("list_indexes");
    assert!(idxs.iter().any(|i| i.is_primary));
    assert!(idxs.iter().any(|i| i.key_name == "IX_PYRO_F2_LOWER"));

    // 5. list_triggers & trigger_definition
    let trigs = intro
        .list_triggers(&fb, "", Some("T_PYRO_F2_PARENT"))
        .await
        .expect("list_triggers");
    assert_eq!(trigs.len(), 1);
    assert_eq!(trigs[0].name, "TR_PYRO_F2");
    assert_eq!(trigs[0].timing, "BEFORE");
    assert_eq!(trigs[0].event, "INSERT");
    let trig_def = intro
        .trigger_definition(&fb, "", "TR_PYRO_F2", None)
        .await
        .expect("trigger_definition");
    assert!(trig_def.ddl.contains("SET TERM ^ ;"));

    // 6. completion_schema
    let comp = intro
        .completion_schema(&fb, "")
        .await
        .expect("completion_schema");
    assert!(comp
        .get("T_PYRO_F2_PARENT")
        .is_some_and(|c| c.contains(&"CODE".to_string())));

    // 7. table_storage DDL
    let storage = intro
        .table_storage(&fb, "", "T_PYRO_F2_PARENT")
        .await
        .expect("table_storage");
    assert!(storage.ddl.contains("CREATE TABLE \"T_PYRO_F2_PARENT\""));
    assert!(storage.ddl.contains("NUMERIC(18,4)"));
    assert!(storage.ddl.contains("COMMENT ON TABLE"));

    // 8. PK-less table edit affects only 1 row via ROWS 1
    let update_req = crate::db::models::CellUpdateRequest {
        database: String::new(),
        table: "T_PYRO_F2_NOPK".into(),
        column_name: "B".into(),
        new_value: serde_json::json!("updated"),
        primary_keys: vec![
            crate::db::models::PrimaryKeyCondition {
                column: "A".into(),
                value: serde_json::json!(1),
            },
            crate::db::models::PrimaryKeyCondition {
                column: "B".into(),
                value: serde_json::json!("first"),
            },
        ],
        primary_key_column: None,
        primary_key_value: None,
    };
    fb.update_cell(&update_req)
        .await
        .expect("update_cell ROWS 1");
    let after = fb
        .execute_query("SELECT B FROM T_PYRO_F2_NOPK ORDER BY B", None)
        .await
        .expect("verify nopk");
    assert_eq!(after.rows.len(), 2);
    assert_eq!(after.rows[0][0], serde_json::json!("first"));
    assert_eq!(after.rows[1][0], serde_json::json!("updated"));

    // 9. Legacy WIN1252 + CHARACTER SET NONE via browse_select_list (if legacy.fdb exists)
    if let Ok(legacy_db) = std::env::var("PYRO_TEST_FB_LEGACY_DB") {
        let mut lcfg = test_config(false).unwrap();
        lcfg.database = Some(legacy_db);
        let (lfb, _) = connect::open_backend(&lcfg).await.expect("open legacy db");
        let select_list = intro
            .browse_select_list(&lfb, "", "CLIENTES")
            .await
            .expect("browse_select_list");
        assert!(select_list.contains("CHARACTER SET OCTETS"));
        let res = lfb
            .execute_query(&format!("SELECT {select_list} FROM \"CLIENTES\""), None)
            .await
            .expect("query legacy table");
        assert_eq!(res.columns, vec!["ID", "NOMBRE", "NOTA"]);
        assert_eq!(res.rows[0][1], serde_json::json!("Ñandú café"));
        assert_eq!(res.rows[0][2], serde_json::json!("ñandú"));
        lfb.close().await;
    }

    // Cleanup
    let _ = fb.execute_query("DROP TRIGGER TR_PYRO_F2", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F2_CHILD", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F2_PARENT", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F2_NOPK", None).await;
    fb.close().await;
}

#[tokio::test]
async fn phase3_schema_designer_indexes_and_duplicate_table() {
    let Some(cfg) = test_config(false) else {
        return;
    };
    let _guard = test_lock().lock().await;
    let (fb, _) = connect::open_backend(&cfg).await.expect("connect");

    let _ = fb.execute_query("DROP TABLE T_PYRO_F3_COPY", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F3", None).await;

    // 1. Create table via schema_design::build_migration (lowercase names uppercased)
    let current = crate::db::schema_design::fetch_design_schema(&fb, "")
        .await
        .expect("fetch empty design");
    let mut desired = current.clone();
    desired.tables.push(crate::db::schema_design::DesignTable {
        name: "t_pyro_f3".into(),
        columns: vec![
            crate::db::schema_design::DesignColumn {
                name: "id".into(),
                column_type: "BIGINT".into(),
                nullable: false,
                primary_key: true,
                auto_increment: true,
                ..Default::default()
            },
            crate::db::schema_design::DesignColumn {
                name: "label".into(),
                column_type: "VARCHAR(50)".into(),
                nullable: true,
                comment: "Etiqueta inicial".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    });

    let migration =
        crate::db::schema_design::build_migration("", DbEngine::Firebird, &current, &desired)
            .expect("build create migration");
    assert!(migration.has_changes);
    assert!(
        migration.up_sql.contains("\"T_PYRO_F3\"")
            && migration
                .up_sql
                .contains("GENERATED BY DEFAULT AS IDENTITY"),
        "up_sql={}",
        migration.up_sql
    );
    assert!(
        !migration.up_sql.contains(" NULL,"),
        "Firebird must not emit NULL constraint: {}",
        migration.up_sql
    );
    for stmt in &migration.up {
        fb.execute_query(&stmt.sql, None)
            .await
            .unwrap_or_else(|e| panic!("stmt failed: {}\nerr: {e}", stmt.sql));
    }

    // 2. Rename column, widen type, set NOT NULL, add comment, add column
    let current2 = crate::db::schema_design::fetch_design_schema(&fb, "")
        .await
        .expect("fetch after create");
    let mut desired2 = current2.clone();
    let tbl = desired2
        .tables
        .iter_mut()
        .find(|t| t.name == "T_PYRO_F3")
        .expect("T_PYRO_F3 present");
    let label_col = tbl
        .columns
        .iter_mut()
        .find(|c| c.name == "LABEL")
        .expect("LABEL present");
    label_col.original_name = Some("LABEL".into());
    label_col.name = "TITLE".into();
    label_col.column_type = "VARCHAR(120)".into();
    label_col.nullable = false;
    label_col.default_value = Some("sin titulo".into());
    label_col.comment = "Título".into();
    tbl.columns.push(crate::db::schema_design::DesignColumn {
        name: "score".into(),
        column_type: "INTEGER".into(),
        nullable: true,
        default_value: Some("0".into()),
        ..Default::default()
    });

    let mig2 =
        crate::db::schema_design::build_migration("", DbEngine::Firebird, &current2, &desired2)
            .expect("build alter migration");
    assert!(
        mig2.up_sql.contains("ALTER COLUMN \"LABEL\" TO \"TITLE\""),
        "up_sql={}",
        mig2.up_sql
    );
    assert!(
        !mig2.up_sql.contains("USING "),
        "Firebird must not emit PostgreSQL USING cast: {}",
        mig2.up_sql
    );
    for stmt in &mig2.up {
        fb.execute_query(&stmt.sql, None)
            .await
            .unwrap_or_else(|e| panic!("alter stmt failed: {}\nerr: {e}", stmt.sql));
    }

    // 3. Reject converting an existing column to identity
    let current3 = crate::db::schema_design::fetch_design_schema(&fb, "")
        .await
        .expect("fetch after alter");
    let mut bad_desired = current3.clone();
    let tbl3 = bad_desired
        .tables
        .iter_mut()
        .find(|t| t.name == "T_PYRO_F3")
        .unwrap();
    for col in &mut tbl3.columns {
        if col.name == "ID" {
            col.primary_key = false;
            col.auto_increment = false;
        } else if col.name == "SCORE" {
            col.primary_key = true;
            col.nullable = false;
            col.auto_increment = true;
        }
    }
    let err =
        crate::db::schema_design::build_migration("", DbEngine::Firebird, &current3, &bad_desired)
            .unwrap_err();
    assert!(
        err.to_string().contains("Firebird no puede convertir"),
        "unexpected err: {err}"
    );

    // 4. Create DESC index + expression index + comment, then drop
    crate::db::index::create_index(
        &fb,
        crate::db::models::CreateIndexRequest {
            database: String::new(),
            table: "T_PYRO_F3".into(),
            index_name: "IX_PYRO_F3_SCORE_DESC".into(),
            index_type: "DESC".into(),
            columns: vec!["SCORE".into()],
            comment: Some("Indice descendente".into()),
        },
    )
    .await
    .expect("create DESC index");
    crate::db::index::create_index(
        &fb,
        crate::db::models::CreateIndexRequest {
            database: String::new(),
            table: "T_PYRO_F3".into(),
            index_name: "IX_PYRO_F3_UPPER".into(),
            index_type: "INDEX".into(),
            columns: vec!["UPPER(\"TITLE\")".into()],
            comment: None,
        },
    )
    .await
    .expect("create expression index");
    crate::db::index::drop_index(&fb, "", "T_PYRO_F3", "IX_PYRO_F3_SCORE_DESC")
        .await
        .expect("drop DESC index");
    crate::db::index::drop_index(&fb, "", "T_PYRO_F3", "IX_PYRO_F3_UPPER")
        .await
        .expect("drop expression index");

    // 5. Duplicate table with data
    fb.execute_query(
        "INSERT INTO T_PYRO_F3 (TITLE, SCORE) VALUES ('uno', 42)",
        None,
    )
    .await
    .expect("insert row before duplicate");
    crate::db::table::duplicate_table(&fb, "", "T_PYRO_F3", "T_PYRO_F3_COPY", true)
        .await
        .expect("duplicate_table");
    let copy_rows = fb
        .execute_query("SELECT TITLE, SCORE FROM T_PYRO_F3_COPY", None)
        .await
        .expect("select copied rows");
    assert_eq!(copy_rows.rows.len(), 1);
    assert_eq!(copy_rows.rows[0][0], serde_json::json!("uno"));
    assert_eq!(copy_rows.rows[0][1], serde_json::json!(42));

    let _ = fb.execute_query("DROP TABLE T_PYRO_F3_COPY", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F3", None).await;
    fb.close().await;
}

/// Native structure dumps must preserve core table metadata on both Firebird 4 and 5.
#[tokio::test]
async fn phase5_binary_aliases_encode_raw_bytes_in_rust() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let _ = fb.execute_query("DROP TABLE T_PYRO_F5_BIN", None).await;
    let setup = "CREATE TABLE T_PYRO_F5_BIN (ID INTEGER PRIMARY KEY, V VARBINARY(4), B BLOB SUB_TYPE BINARY); \
                 INSERT INTO T_PYRO_F5_BIN VALUES (1, x'007F80FF', x'00FF')";
    let run = fb
        .execute_script(&sql::split_script(setup), None, None, true)
        .await
        .expect("binary setup");
    assert!(run.success, "binary setup failed: {:?}", run.error);

    let result = fb
        .execute_query(
            "SELECT V AS \"__pyro_hex_0\", B AS \"__pyro_hex_1\" FROM T_PYRO_F5_BIN",
            None,
        )
        .await
        .expect("binary projection");
    assert_eq!(result.rows.len(), 1);
    assert_eq!(result.rows[0][0], serde_json::json!("007F80FF"));
    assert_eq!(result.rows[0][1], serde_json::json!("00FF"));

    fb.execute_query("DROP TABLE T_PYRO_F5_BIN", None)
        .await
        .expect("binary cleanup");
}

/// Binary BLOB export must preserve bytes across chunk boundaries and NULL/empty values.
#[tokio::test]
async fn phase5_snapshot_session_keeps_a_consistent_read_view() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_SNAPSHOT", None)
        .await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_F5_SNAPSHOT (ID INTEGER PRIMARY KEY)",
        None,
    )
    .await
    .expect("create snapshot test table");
    fb.execute_query("INSERT INTO T_PYRO_F5_SNAPSHOT VALUES (1)", None)
        .await
        .expect("insert initial snapshot row");

    let mut snapshot = fb
        .open_snapshot_session()
        .await
        .expect("open Firebird snapshot session");
    let first = snapshot
        .query("SELECT COUNT(*) FROM T_PYRO_F5_SNAPSHOT", None)
        .await
        .expect("read initial snapshot");
    assert_eq!(first.rows[0][0], serde_json::json!(1));

    // This statement uses another pooled connection and commits while the
    // read-only snapshot remains open.
    fb.execute_query("INSERT INTO T_PYRO_F5_SNAPSHOT VALUES (2)", None)
        .await
        .expect("commit concurrent insert");

    let repeated = snapshot
        .query("SELECT COUNT(*) FROM T_PYRO_F5_SNAPSHOT", None)
        .await
        .expect("repeat snapshot read");
    assert_eq!(
        repeated.rows[0][0],
        serde_json::json!(1),
        "the snapshot must not observe rows committed after it began"
    );

    let current = fb
        .execute_query("SELECT COUNT(*) FROM T_PYRO_F5_SNAPSHOT", None)
        .await
        .expect("read current committed state");
    assert_eq!(current.rows[0][0], serde_json::json!(2));

    snapshot.release().await;
    fb.execute_query("DROP TABLE T_PYRO_F5_SNAPSHOT", None)
        .await
        .expect("drop snapshot test table");
}

/// Scalar data export uses the same snapshot session and DB_KEY keyset paging,
/// including tables without a primary key and exact NUMERIC text values.
#[tokio::test]
async fn phase5_bound_binary_blob_parameters_roundtrip() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_BIND_BIN", None)
        .await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_F5_BIND_BIN (ID INTEGER NOT NULL PRIMARY KEY, PAYLOAD BLOB SUB_TYPE BINARY)",
        None,
    )
    .await
    .expect("create bound binary target");

    let mut insert = ParamQuery::new("INSERT INTO T_PYRO_F5_BIND_BIN (ID, PAYLOAD) VALUES (");
    insert
        .push_bind(SqlParam::Int(1))
        .push(", ")
        .push_bind(SqlParam::Binary(vec![0x00, 0x7F, 0x80, 0xFF]))
        .push(")");
    fb.execute_params(&insert)
        .await
        .expect("insert bound binary BLOB");

    let mut empty = ParamQuery::new("INSERT INTO T_PYRO_F5_BIND_BIN (ID, PAYLOAD) VALUES (");
    empty
        .push_bind(SqlParam::Int(2))
        .push(", ")
        .push_bind(SqlParam::Binary(Vec::new()))
        .push(")");
    fb.execute_params(&empty)
        .await
        .expect("insert empty bound binary BLOB");

    let mut null = ParamQuery::new("INSERT INTO T_PYRO_F5_BIND_BIN (ID, PAYLOAD) VALUES (");
    null.push_bind(SqlParam::Int(3))
        .push(", ")
        .push_bind(SqlParam::Null)
        .push(")");
    fb.execute_params(&null).await.expect("insert NULL BLOB");

    let result = fb
        .execute_query(
            "SELECT PAYLOAD AS \"__pyro_hex_0\" FROM T_PYRO_F5_BIND_BIN ORDER BY ID",
            None,
        )
        .await
        .expect("read bound binary BLOBs");
    assert_eq!(result.rows.len(), 3);
    assert_eq!(result.rows[0][0], serde_json::json!("007F80FF"));
    assert_eq!(result.rows[1][0], serde_json::json!(""));
    assert_eq!(result.rows[2][0], serde_json::Value::Null);

    fb.execute_query("DROP TABLE T_PYRO_F5_BIND_BIN", None)
        .await
        .expect("drop bound binary target");
}

/// Exercises the complete SQLite -> Firebird transfer path for binary and text BLOBs.
#[tokio::test]
async fn phase5_sqlite_to_firebird_transfer_roundtrips_blobs() {
    use crate::db::sqlite::connect::{create_database_file, open_backend};
    use crate::db::transfer::{
        run_transfer, TableTransferItem, TableTransferMode, TransferOptions, TransferRequest,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let src_path = std::env::temp_dir().join(format!(
        "pyro-firebird-transfer-src-{}-{id}.db",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&src_path);
    create_database_file(src_path.to_str().unwrap())
        .await
        .expect("create SQLite transfer source");
    let (sqlite, _) = open_backend(src_path.to_str().unwrap(), false)
        .await
        .expect("open SQLite transfer source");

    sqlite
        .execute_query(
            "CREATE TABLE t_pyro_f5_transfer_blob (
                id INTEGER PRIMARY KEY,
                payload BLOB,
                note TEXT
            );
            INSERT INTO t_pyro_f5_transfer_blob VALUES
                (1, X'007F80FF', 'texto con acentos: áéíóú'),
                (2, X'', ''),
                (3, NULL, NULL);",
            None,
        )
        .await
        .expect("populate SQLite transfer source");

    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_TRANSFER_BLOB", None)
        .await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_F5_TRANSFER_BLOB (
            ID INTEGER NOT NULL PRIMARY KEY,
            PAYLOAD BLOB SUB_TYPE BINARY,
            NOTE BLOB SUB_TYPE TEXT
        )",
        None,
    )
    .await
    .expect("create Firebird transfer target");

    let request = TransferRequest {
        transfer_id: "phase5-sqlite-firebird-blobs".into(),
        source_connection: None,
        source_database: "main".into(),
        target_connection: None,
        target_database: "main".into(),
        tables: vec![TableTransferItem {
            name: "t_pyro_f5_transfer_blob".into(),
            mode: TableTransferMode::DataOnly,
        }],
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions {
            batch_size: 2,
            disable_foreign_keys: false,
            continue_on_error: false,
            verify_after_transfer: true,
            ..Default::default()
        },
    };

    let result = run_transfer(&sqlite, &fb, &request)
        .await
        .expect("run SQLite -> Firebird transfer");
    assert_eq!(result.failed, 0, "{:?}", result.items);
    assert_eq!(result.total_rows_transferred, 3);

    let rows = fb
        .execute_query(
            "SELECT PAYLOAD AS \"__pyro_hex_1\",
                    CAST(NOTE AS VARCHAR(100)) AS NOTE
             FROM T_PYRO_F5_TRANSFER_BLOB ORDER BY ID",
            None,
        )
        .await
        .expect("read transferred Firebird BLOBs")
        .rows;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0][0], serde_json::json!("007F80FF"));
    assert_eq!(rows[0][1], serde_json::json!("texto con acentos: áéíóú"));
    assert_eq!(rows[1][0], serde_json::json!(""));
    assert_eq!(rows[1][1], serde_json::json!(""));
    assert_eq!(rows[2][0], serde_json::Value::Null);
    assert_eq!(rows[2][1], serde_json::Value::Null);

    // Recreate the SQLite table empty: transfers preserve the source table
    // name, so the reverse direction must target an empty table with that name.
    sqlite
        .execute_query("DROP TABLE t_pyro_f5_transfer_blob", None)
        .await
        .expect("drop original SQLite transfer source");
    sqlite
        .execute_query(
            "CREATE TABLE t_pyro_f5_transfer_blob (
                id INTEGER NOT NULL PRIMARY KEY,
                payload BLOB,
                note TEXT
            )",
            None,
        )
        .await
        .expect("create SQLite reverse-transfer target");
    let reverse_request = TransferRequest {
        transfer_id: "phase5-firebird-sqlite-blobs".into(),
        source_connection: None,
        source_database: "main".into(),
        target_connection: None,
        target_database: "main".into(),
        tables: vec![TableTransferItem {
            name: "T_PYRO_F5_TRANSFER_BLOB".into(),
            mode: TableTransferMode::DataOnly,
        }],
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions {
            batch_size: 2,
            disable_foreign_keys: false,
            continue_on_error: false,
            verify_after_transfer: true,
            ..Default::default()
        },
    };
    let reverse = run_transfer(&fb, &sqlite, &reverse_request)
        .await
        .expect("run Firebird -> SQLite transfer");
    assert_eq!(reverse.failed, 0, "{:?}", reverse.items);
    assert_eq!(reverse.total_rows_transferred, 3);
    let copied = sqlite
        .execute_query(
            "SELECT id, CASE WHEN payload IS NULL THEN NULL ELSE hex(payload) END, typeof(payload), note FROM t_pyro_f5_transfer_blob ORDER BY id",
            None,
        )
        .await
        .expect("read reverse-transferred SQLite BLOBs")
        .rows;
    assert_eq!(copied.len(), 3);
    assert_eq!(copied[0][1], serde_json::json!("007F80FF"));
    assert_eq!(copied[0][2], serde_json::json!("blob"));
    assert_eq!(copied[0][3], serde_json::json!("texto con acentos: áéíóú"));
    assert_eq!(copied[1][1], serde_json::json!(""));
    assert_eq!(copied[1][2], serde_json::json!("blob"));
    assert_eq!(copied[1][3], serde_json::json!(""));
    assert_eq!(copied[2][1], serde_json::Value::Null);
    assert_eq!(copied[2][2], serde_json::json!("null"));
    assert_eq!(copied[2][3], serde_json::Value::Null);

    sqlite
        .execute_query("DROP TABLE t_pyro_f5_transfer_blob", None)
        .await
        .expect("drop SQLite reverse-transfer target");
    fb.execute_query("DROP TABLE T_PYRO_F5_TRANSFER_BLOB", None)
        .await
        .expect("drop Firebird transfer target");
    sqlite.close().await;
    let _ = std::fs::remove_file(&src_path);
}

/// gbak backup and restore (phase 5). Needs a local gbak in `PYRO_TEST_GBAK`
/// and an administrator able to create databases (`PYRO_TEST_FB_ADMIN_USER` /
/// `PYRO_TEST_FB_ADMIN_PASS`, default SYSDBA / masterkey).
#[tokio::test]
async fn phase5_gbak_backup_and_restore_roundtrip() {
    use super::gbak::{
        self, GbakBackupRequest, GbakConnection, GbakFileLocation, GbakRestoreRequest,
    };

    let Ok(gbak_path) = std::env::var("PYRO_TEST_GBAK") else {
        return;
    };
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let config = test_config(false).expect("config");
    let database = config.database.clone().expect("database");
    let connection = GbakConnection {
        host: config.host.clone(),
        port: config.port,
        user: std::env::var("PYRO_TEST_FB_ADMIN_USER").unwrap_or_else(|_| "SYSDBA".into()),
        password: std::env::var("PYRO_TEST_FB_ADMIN_PASS").unwrap_or_else(|_| "masterkey".into()),
        role: None,
    };
    let installation = gbak::resolve_gbak(Some(&gbak_path)).await.expect("gbak");

    let _ = fb.execute_query("DROP TABLE T_PYRO_GBAK", None).await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_GBAK (ID INTEGER NOT NULL PRIMARY KEY, NAME VARCHAR(20))",
        None,
    )
    .await
    .expect("create table");
    fb.execute_query("INSERT INTO T_PYRO_GBAK VALUES (7, 'siete')", None)
        .await
        .expect("insert");

    // Client mode: the .fbk lands on this machine.
    let dir = std::env::temp_dir().join(format!("pyro-gbak-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let local_file = dir.join("pyro.fbk");
    let mut lines = 0;
    let backup = gbak::backup(
        &installation,
        &connection,
        &database,
        &GbakBackupRequest {
            operation_id: "test-backup".into(),
            file_path: local_file.to_string_lossy().to_string(),
            location: GbakFileLocation::Local,
            gbak_path: None,
            skip_garbage_collection: false,
        },
        |_| lines += 1,
    )
    .await
    .expect("backup");
    assert!(backup.success, "{backup:?}");
    assert!(backup.file_size.unwrap_or(0) > 0);
    assert!(lines > 0, "gbak should report progress");
    assert!(local_file.is_file());

    let restored = std::path::Path::new(&database)
        .with_file_name("pyro_gbak_restore.fdb")
        .to_string_lossy()
        .replace('\\', "/");
    let restore_request = |replace: bool| GbakRestoreRequest {
        operation_id: "test-restore".into(),
        backup_path: local_file.to_string_lossy().to_string(),
        location: GbakFileLocation::Local,
        target_database: restored.clone(),
        replace,
        page_size: None,
        gbak_path: None,
    };
    let restore = gbak::restore(&installation, &connection, &restore_request(true), |_| {})
        .await
        .expect("restore");
    assert!(restore.success, "{restore:?}");

    // Without -rep an existing database is never overwritten.
    let refused = gbak::restore(&installation, &connection, &restore_request(false), |_| {})
        .await
        .expect("restore without replace");
    assert!(!refused.success);
    assert!(
        refused.error.as_deref().unwrap_or("").contains("exists"),
        "{refused:?}"
    );

    let mut restored_config = config.clone();
    restored_config.database = Some(restored.clone());
    restored_config.user = connection.user.clone();
    restored_config.password = Some(connection.password.clone());
    let (copy, _) = connect::open_backend(&restored_config)
        .await
        .expect("connect to restored database");
    let rows = copy
        .execute_query("SELECT NAME FROM T_PYRO_GBAK WHERE ID = 7", None)
        .await
        .expect("query restored");
    assert_eq!(rows.rows[0][0], serde_json::json!("siete"));
    copy.close().await;

    // Service mode: the server writes the file on its own disk.
    let server_file = std::path::Path::new(&database)
        .with_file_name("pyro_gbak_service.fbk")
        .to_string_lossy()
        .replace('\\', "/");
    let service = gbak::backup(
        &installation,
        &connection,
        &database,
        &GbakBackupRequest {
            operation_id: "test-service".into(),
            file_path: server_file,
            location: GbakFileLocation::Server,
            gbak_path: None,
            skip_garbage_collection: true,
        },
        |_| {},
    )
    .await
    .expect("service backup");
    assert!(service.success, "{service:?}");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = fb.execute_query("DROP TABLE T_PYRO_GBAK", None).await;
}

/// Firebird -> SQLite / PostgreSQL / MariaDB / Oracle -> Firebird with structure, data, BLOBs and
/// identity (phase 5 transfer matrix). SQLite always runs; PostgreSQL, MariaDB
/// and Oracle when their test URL is set (`PYRO_TEST_PG_URL`,
/// `PYRO_TEST_MYSQL_URL`, `PYRO_TEST_ORACLE_URL`).
#[tokio::test]
async fn phase5_transfer_matrix_roundtrips_through_other_engines() {
    use crate::db::transfer::{
        run_transfer, TableTransferItem, TableTransferMode, TransferOptions, TransferRequest,
    };

    let Some((fb, _guard)) = backend().await else {
        return;
    };

    let mut targets: Vec<(&str, Box<dyn DatabaseBackend>, String)> = Vec::new();
    if let Some(config) = crate::db::postgres::tests::config_from_env(false) {
        let (pg, _) = crate::db::postgres::connect::open_backend(&config)
            .await
            .expect("connect PostgreSQL");
        pg.execute_query(
            "DROP SCHEMA IF EXISTS pyro_fb_matrix CASCADE; CREATE SCHEMA pyro_fb_matrix",
            None,
        )
        .await
        .expect("PostgreSQL schema");
        targets.push(("postgres", Box::new(pg), "pyro_fb_matrix".into()));
    }
    if let Some(config) = crate::db::mysql::tests::config_from_env() {
        let (maria, _) = crate::db::mysql::connect::open_backend(&config)
            .await
            .expect("connect MariaDB");
        maria
            .execute_query("DROP DATABASE IF EXISTS pyro_fb_matrix", None)
            .await
            .expect("drop MariaDB database");
        maria
            .execute_query("CREATE DATABASE pyro_fb_matrix", None)
            .await
            .expect("MariaDB database");
        targets.push(("mysql", Box::new(maria), "pyro_fb_matrix".into()));
    }
    if let Some(config) = crate::db::oracle::tests::test_config(false) {
        let (oracle, _) = crate::db::oracle::connect::open_backend(&config)
            .await
            .expect("connect Oracle");
        let _ = oracle
            .execute_query("DROP TABLE T_PYRO_MATRIX PURGE", None)
            .await;
        let schema = config.user.to_ascii_uppercase();
        targets.push(("oracle", Box::new(oracle), schema));
    }
    let sqlite_path =
        std::env::temp_dir().join(format!("pyro-firebird-matrix-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&sqlite_path);
    crate::db::sqlite::connect::create_database_file(sqlite_path.to_str().unwrap())
        .await
        .expect("create SQLite file");
    let (sqlite, _) =
        crate::db::sqlite::connect::open_backend(sqlite_path.to_str().unwrap(), false)
            .await
            .expect("open SQLite");
    targets.push(("sqlite", Box::new(sqlite), "main".into()));

    const CREATE_SOURCE: &str = "CREATE TABLE T_PYRO_MATRIX (
        ID INTEGER GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
        NAME VARCHAR(40) NOT NULL,
        AMOUNT NUMERIC(18,4),
        BIG BIGINT,
        FLAG BOOLEAN,
        CREATED TIMESTAMP,
        BORN DATE,
        PAYLOAD BLOB SUB_TYPE BINARY,
        NOTE BLOB SUB_TYPE TEXT
    )";
    let request = |id: &str, source_db: &str, target_db: &str, table: &str| TransferRequest {
        transfer_id: id.into(),
        source_connection: None,
        source_database: source_db.into(),
        target_connection: None,
        target_database: target_db.into(),
        tables: vec![TableTransferItem {
            name: table.into(),
            mode: TableTransferMode::StructureAndData,
        }],
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions {
            batch_size: 2,
            disable_foreign_keys: true,
            continue_on_error: false,
            verify_after_transfer: true,
            ..Default::default()
        },
    };
    let check_firebird = |label: &'static str, fb: &FirebirdBackend| {
        let fb = fb.clone();
        async move {
            let rows = fb
                .execute_query(
                    "SELECT ID, NAME, AMOUNT, BIG, PAYLOAD AS \"__pyro_hex_4\", CAST(NOTE AS VARCHAR(100)) FROM T_PYRO_MATRIX ORDER BY ID",
                    None,
                )
                .await
                .unwrap_or_else(|error| panic!("{label}: read Firebird rows: {error}"))
                .rows;
            assert_eq!(rows.len(), 3, "{label}: {rows:?}");
            assert_eq!(rows[0][1], serde_json::json!("Añejo ñandú"), "{label}");
            assert_eq!(rows[0][2], serde_json::json!("1234.5678"), "{label}");
            assert_eq!(
                rows[0][3],
                serde_json::json!(9007199254740993_i64.to_string()),
                "{label}"
            );
            assert_eq!(rows[0][4], serde_json::json!("00FF10"), "{label}");
            assert_eq!(rows[0][5], serde_json::json!("nota larga"), "{label}");
            assert_eq!(rows[2][4], serde_json::Value::Null, "{label}");
        }
    };

    for (label, target, target_db) in &targets {
        let _ = fb.execute_query("DROP TABLE T_PYRO_MATRIX", None).await;
        fb.execute_query(CREATE_SOURCE, None)
            .await
            .expect("create Firebird source");
        fb.execute_query(
            "INSERT INTO T_PYRO_MATRIX (NAME, AMOUNT, BIG, FLAG, CREATED, BORN, PAYLOAD, NOTE)
             VALUES ('Añejo ñandú', 1234.5678, 9007199254740993, TRUE,
                     TIMESTAMP '2026-12-15 10:20:30', DATE '2000-02-29', x'00FF10', 'nota larga')",
            None,
        )
        .await
        .expect("row 1");
        fb.execute_query(
            "INSERT INTO T_PYRO_MATRIX (NAME, AMOUNT, FLAG, PAYLOAD) VALUES ('vacío', 0, FALSE, x'')",
            None,
        )
        .await
        .expect("row 2");
        fb.execute_query("INSERT INTO T_PYRO_MATRIX (NAME) VALUES ('nulos')", None)
            .await
            .expect("row 3");
        check_firebird("source", &fb).await;

        // Firebird -> target
        let out = run_transfer(
            &fb,
            target.as_ref(),
            &request("fb-matrix-out", "main", target_db, "T_PYRO_MATRIX"),
        )
        .await
        .unwrap_or_else(|error| panic!("{label}: Firebird -> target: {error}"));
        assert_eq!(out.failed, 0, "{label}: {:?}", out.items);
        assert_eq!(out.total_rows_transferred, 3, "{label}");

        // ALL-UPPERCASE Firebird names arrive in lowercase (transfer::target_case).
        // Oracle keeps them in uppercase.
        let target_table = if *label == "oracle" {
            "T_PYRO_MATRIX"
        } else {
            "t_pyro_matrix"
        };
        let qualified = format!("{target_db}.{target_table}");
        let copied = target
            .execute_query(&format!("SELECT name FROM {qualified} ORDER BY id"), None)
            .await
            .unwrap_or_else(|error| panic!("{label}: read target: {error}"))
            .rows;
        assert_eq!(copied.len(), 3, "{label}");
        assert_eq!(copied[0][0], serde_json::json!("Añejo ñandú"), "{label}");
        // The identity keeps counting after the copied rows.
        target
            .execute_query(
                &format!("INSERT INTO {qualified} (name) VALUES ('nuevo')"),
                None,
            )
            .await
            .unwrap_or_else(|error| panic!("{label}: identity on target: {error}"));
        let next = target
            .execute_query(&format!("SELECT MAX(id) FROM {qualified}"), None)
            .await
            .expect("max id")
            .rows;
        assert_eq!(
            crate::db::query::value_to_i64(&next[0][0]),
            Some(4),
            "{label}"
        );
        target
            .execute_query(&format!("DELETE FROM {qualified} WHERE id = 4"), None)
            .await
            .expect("delete probe row");

        // target -> Firebird, into a fresh table.
        fb.execute_query("DROP TABLE T_PYRO_MATRIX", None)
            .await
            .expect("drop Firebird source");
        let back = run_transfer(
            target.as_ref(),
            &fb,
            &request("fb-matrix-back", target_db, "main", target_table),
        )
        .await
        .unwrap_or_else(|error| panic!("{label}: target -> Firebird: {error}"));
        assert_eq!(back.failed, 0, "{label}: {:?}", back.items);
        check_firebird(label, &fb).await;
        fb.execute_query("INSERT INTO T_PYRO_MATRIX (NAME) VALUES ('nuevo')", None)
            .await
            .unwrap_or_else(|error| panic!("{label}: identity back on Firebird: {error}"));
        let next = fb
            .execute_query("SELECT MAX(ID) FROM T_PYRO_MATRIX", None)
            .await
            .expect("max id")
            .rows;
        assert_eq!(
            crate::db::query::value_to_i64(&next[0][0]),
            Some(4),
            "{label}"
        );
    }

    let _ = fb.execute_query("DROP TABLE T_PYRO_MATRIX", None).await;
    for (label, target, _) in &targets {
        let cleanup = match *label {
            "postgres" => "DROP SCHEMA IF EXISTS pyro_fb_matrix CASCADE",
            "mysql" => "DROP DATABASE IF EXISTS pyro_fb_matrix",
            "oracle" => "DROP TABLE T_PYRO_MATRIX PURGE",
            _ => "SELECT 1",
        };
        let _ = target.execute_query(cleanup, None).await;
        target.close().await;
    }
    let _ = std::fs::remove_file(&sqlite_path);
}

/// Excel/CSV import into a new and an existing Firebird table, then export
/// back to CSV and XLSX (phase 5).
#[tokio::test]
async fn phase5_excel_import_and_export() {
    use crate::excel::models::{
        ColumnMapping, ExportRequest, ImportErrorStrategy, ImportMode, ImportRequest,
        NewTableColumnDef, NewTableConfig,
    };

    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let config = test_config(false).expect("config");
    let _ = fb.execute_query("DROP TABLE XL_PEOPLE", None).await;
    let dir = std::env::temp_dir().join(format!("pyro_fb_xl_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("people.csv");
    std::fs::write(
        &csv,
        "NAME,SALARY,BORN,ACTIVE\nAna,1200.50,2024-02-29 10:00:00,1\nBob,,1999-12-31 00:00:00,0\nCé,3,,1\n",
    )
    .unwrap();
    let state = crate::db::state::DbState::new();
    crate::db::connection::connect(config, &state)
        .await
        .expect("connect state");
    let column = |name: &str, data_type: &str, pk: bool| NewTableColumnDef {
        name: name.into(),
        data_type: data_type.into(),
        is_primary_key: pk,
        is_nullable: !pk,
        auto_increment: pk,
    };
    let mapping = |name: &str| ColumnMapping {
        excel_column: name.into(),
        db_column: name.into(),
        ignored: false,
        is_key: false,
    };
    let request = |path: &std::path::Path, mode: ImportMode, new_table: Option<NewTableConfig>| {
        ImportRequest {
            file_path: path.to_string_lossy().into_owned(),
            sheet_name: None,
            database: String::new(),
            table: "XL_PEOPLE".into(),
            mappings: vec![
                mapping("NAME"),
                mapping("SALARY"),
                mapping("BORN"),
                mapping("ACTIVE"),
            ],
            mode,
            batch_size: Some(2),
            new_table_config: new_table,
            error_strategy: ImportErrorStrategy::Strict,
            dry_run: false,
            truncate_before_import: false,
        }
    };

    let created = crate::excel::importer::import_excel(
        request(
            &csv,
            ImportMode::Append,
            Some(NewTableConfig {
                table_name: "XL_PEOPLE".into(),
                engine: None,
                collation: None,
                columns: vec![
                    column("ID", "INT", true),
                    column("NAME", "VARCHAR(100)", false),
                    column("SALARY", "DECIMAL(12,2)", false),
                    column("BORN", "DATETIME", false),
                    column("ACTIVE", "TINYINT(1)", false),
                ],
            }),
        ),
        &state,
        None,
        None,
    )
    .await
    .expect("import into new table");
    assert_eq!(created.successful_rows, 3, "{created:?}");

    // Upsert keyed by NAME: Ana changes, Dee is new.
    let update = dir.join("update.csv");
    std::fs::write(
        &update,
        "NAME,SALARY,BORN,ACTIVE\nAna,999.99,2024-02-29 10:00:00,0\nDee,10,2001-01-01 00:00:00,1\n",
    )
    .unwrap();
    let upsert = crate::excel::importer::import_excel(
        request(
            &update,
            ImportMode::AppendUpdate {
                primary_key_db: Some("NAME".into()),
                primary_key_excel: Some("NAME".into()),
            },
            None,
        ),
        &state,
        None,
        None,
    )
    .await
    .expect("upsert into existing table");
    assert_eq!(upsert.successful_rows, 2, "{upsert:?}");

    let rows = fb
        .execute_query(
            "SELECT ID, NAME, SALARY, BORN, ACTIVE FROM XL_PEOPLE ORDER BY ID",
            None,
        )
        .await
        .expect("read imported rows")
        .rows;
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0][1], serde_json::json!("Ana"));
    assert_eq!(rows[0][2], serde_json::json!("999.99"));
    assert_eq!(rows[1][2], serde_json::Value::Null);
    assert_eq!(rows[2][1], serde_json::json!("Cé"));
    assert_eq!(rows[3][1], serde_json::json!("Dee"));
    assert_eq!(rows[3][0], serde_json::json!(4), "identity keeps counting");

    // Append without update keyed by NAME: Ana is skipped, Eve is new.
    let ignore = dir.join("ignore.csv");
    std::fs::write(
        &ignore,
        "NAME,SALARY,BORN,ACTIVE\nAna,1,2024-01-01 00:00:00,si\nEve,7.5,2002-02-02 00:00:00,no\n",
    )
    .unwrap();
    let mut ignore_request = request(&ignore, ImportMode::AppendWithoutUpdate, None);
    ignore_request.mappings[0].is_key = true;
    let ignored = crate::excel::importer::import_excel(ignore_request, &state, None, None)
        .await
        .expect("append without update");
    assert_eq!(ignored.successful_rows, 1, "{ignored:?}");
    let rows = fb
        .execute_query(
            "SELECT NAME, SALARY, ACTIVE FROM XL_PEOPLE WHERE NAME IN ('Ana', 'Eve') ORDER BY ID",
            None,
        )
        .await
        .expect("read ignored rows")
        .rows;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0][1], serde_json::json!("999.99"), "Ana untouched");
    assert_eq!(rows[1][2], serde_json::json!(false));
    fb.execute_query("DELETE FROM XL_PEOPLE WHERE NAME = 'Eve'", None)
        .await
        .expect("remove Eve");

    for extension in ["csv", "xlsx"] {
        let out = dir.join(format!("export.{extension}"));
        let summary = crate::excel::exporter::export_to_excel(
            ExportRequest {
                database: String::new(),
                table: "XL_PEOPLE".into(),
                file_path: Some(out.to_string_lossy().into_owned()),
                query: None,
                csv_part_rows: None,
                masking: None,
            },
            &state,
            None,
            None,
        )
        .await
        .unwrap_or_else(|error| panic!("export {extension}: {error}"));
        assert_eq!(summary.total_rows, 4, "{extension}");
        assert!(summary.file_size_bytes > 0, "{extension}");
    }
    let exported = std::fs::read_to_string(dir.join("export.csv")).unwrap();
    assert!(exported.contains("Cé"), "{exported}");

    let _ = fb.execute_query("DROP TABLE XL_PEOPLE", None).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A failing chunk on a Firebird target is rolled back on its own, the
/// error names the cause, and the connection stays usable (phase 5).
#[tokio::test]
async fn phase5_transfer_errors_roll_back_the_chunk_and_keep_the_connection() {
    use crate::db::transfer::{
        run_transfer, TableTransferItem, TableTransferMode, TransferOptions, TransferRequest,
    };

    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let sqlite_path =
        std::env::temp_dir().join(format!("pyro-firebird-errors-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&sqlite_path);
    crate::db::sqlite::connect::create_database_file(sqlite_path.to_str().unwrap())
        .await
        .expect("create SQLite file");
    let (sqlite, _) =
        crate::db::sqlite::connect::open_backend(sqlite_path.to_str().unwrap(), false)
            .await
            .expect("open SQLite");
    sqlite
        .execute_query(
            "CREATE TABLE T_PYRO_ERRORS (ID INTEGER PRIMARY KEY, NAME TEXT);
             INSERT INTO T_PYRO_ERRORS VALUES (1, 'uno'), (2, 'dos'), (3, 'tres'), (4, 'cuatro'), (5, 'cinco');",
            None,
        )
        .await
        .expect("SQLite source");

    let _ = fb.execute_query("DROP TABLE T_PYRO_ERRORS", None).await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_ERRORS (ID INTEGER NOT NULL PRIMARY KEY, NAME VARCHAR(6))",
        None,
    )
    .await
    .expect("Firebird target");
    // Row 3 already exists on the target: the second chunk (3, 4) fails.
    fb.execute_query("INSERT INTO T_PYRO_ERRORS VALUES (3, 'pre')", None)
        .await
        .expect("conflicting row");

    let request = |continue_on_error: bool| TransferRequest {
        transfer_id: "fb-errors".into(),
        source_connection: None,
        source_database: "main".into(),
        target_connection: None,
        target_database: "main".into(),
        tables: vec![TableTransferItem {
            name: "T_PYRO_ERRORS".into(),
            mode: TableTransferMode::DataOnly,
        }],
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions {
            batch_size: 2,
            disable_foreign_keys: false,
            continue_on_error,
            verify_after_transfer: false,
            ..Default::default()
        },
    };

    let result = run_transfer(&sqlite, &fb, &request(false)).await;
    let message = match &result {
        Ok(summary) => {
            assert_eq!(summary.failed, 1, "{:?}", summary.items);
            summary.items[0].message.clone()
        }
        Err(error) => error.to_string(),
    };
    assert!(
        message.contains("23000") || message.to_ascii_uppercase().contains("PRIMARY"),
        "the error names the key violation: {message}"
    );

    // The first chunk (1, 2) is committed; the failed chunk left nothing.
    let rows = fb
        .execute_query("SELECT ID, NAME FROM T_PYRO_ERRORS ORDER BY ID", None)
        .await
        .expect("the connection is still usable")
        .rows;
    let ids = rows
        .iter()
        .map(|row| crate::db::query::value_to_i64(&row[0]).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![1, 2, 3], "{rows:?}");
    assert_eq!(rows[2][1], serde_json::json!("pre"), "row 3 untouched");

    // Value too long for VARCHAR(6): SQLSTATE 22001 reaches the message.
    fb.execute_query("DELETE FROM T_PYRO_ERRORS", None)
        .await
        .expect("empty target");
    sqlite
        .execute_query(
            "UPDATE T_PYRO_ERRORS SET NAME = 'demasiado largo' WHERE ID = 5",
            None,
        )
        .await
        .expect("long value");
    let result = run_transfer(&sqlite, &fb, &request(false)).await;
    let message = match &result {
        Ok(summary) => {
            assert_eq!(summary.failed, 1, "{:?}", summary.items);
            summary.items[0].message.clone()
        }
        Err(error) => error.to_string(),
    };
    assert!(
        message.contains("22001") || message.contains("truncation"),
        "{message}"
    );
    let count = fb
        .execute_query("SELECT COUNT(*) FROM T_PYRO_ERRORS", None)
        .await
        .expect("count after overflow")
        .rows;
    assert_eq!(
        crate::db::query::value_to_i64(&count[0][0]),
        Some(4),
        "chunks before the long row stay"
    );

    let _ = fb.execute_query("DROP TABLE T_PYRO_ERRORS", None).await;
    sqlite.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}

/// Domain-based columns show their domain, and type changes Firebird refuses
/// are caught by the designer before anything runs (phase 3).
#[tokio::test]
async fn phase3_domains_and_refused_type_changes() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let _ = fb.execute_query("DROP TABLE T_PYRO_DOM", None).await;
    let _ = fb.execute_query("DROP DOMAIN D_PYRO_NAME", None).await;
    fb.execute_query("CREATE DOMAIN D_PYRO_NAME AS VARCHAR(30) NOT NULL", None)
        .await
        .expect("domain");
    fb.execute_query(
        "CREATE TABLE T_PYRO_DOM (ID INTEGER NOT NULL PRIMARY KEY, NAME D_PYRO_NAME, CODE VARCHAR(10))",
        None,
    )
    .await
    .expect("table");

    let intro = DbEngine::Firebird.introspector();
    let columns = intro
        .table_columns(&fb, "", "T_PYRO_DOM")
        .await
        .expect("columns");
    let name = columns.iter().find(|c| c.name == "NAME").expect("NAME");
    assert!(name.extra.contains("DOMAIN D_PYRO_NAME"), "{name:?}");
    assert_eq!(name.column_type, "VARCHAR(30)");
    let storage = intro
        .table_storage(&fb, "", "T_PYRO_DOM")
        .await
        .expect("DDL");
    assert!(storage.ddl.contains("\"D_PYRO_NAME\""), "{}", storage.ddl);

    let current = crate::db::schema_design::fetch_design_schema(&fb, "")
        .await
        .expect("design");
    let mut desired = current.clone();
    let table = desired
        .tables
        .iter_mut()
        .find(|t| t.name == "T_PYRO_DOM")
        .expect("design table");
    table
        .columns
        .iter_mut()
        .find(|c| c.name == "CODE")
        .unwrap()
        .column_type = "INTEGER".into();
    let error =
        crate::db::schema_design::build_migration("", DbEngine::Firebird, &current, &desired)
            .expect_err("text to integer is refused before running");
    assert!(
        error.to_string().contains("CAST(\"CODE\" AS INTEGER)"),
        "{error}"
    );

    // A wider text is fine and runs.
    let mut desired = current.clone();
    desired
        .tables
        .iter_mut()
        .find(|t| t.name == "T_PYRO_DOM")
        .unwrap()
        .columns
        .iter_mut()
        .find(|c| c.name == "CODE")
        .unwrap()
        .column_type = "VARCHAR(20)".into();
    let migration =
        crate::db::schema_design::build_migration("", DbEngine::Firebird, &current, &desired)
            .expect("widen");
    for statement in &migration.up {
        fb.execute_query(&statement.sql, None)
            .await
            .unwrap_or_else(|error| panic!("{}: {error}", statement.sql));
    }

    let _ = fb.execute_query("DROP TABLE T_PYRO_DOM", None).await;
    let _ = fb.execute_query("DROP DOMAIN D_PYRO_NAME", None).await;
}

/// Generators as sequences, and procedures/functions/packages through the
/// routine editor API: list, rebuilt DDL that compiles again, run, drop
/// (phase 6).
#[tokio::test]
async fn phase6_sequences_and_routines() {
    use crate::db::{routine, sequence};

    let Some((fb, _guard)) = backend().await else {
        return;
    };
    for cleanup in [
        "DROP PACKAGE PK_PYRO",
        "DROP PROCEDURE P_PYRO_SUM",
        "DROP PROCEDURE P_PYRO_LOG",
        "DROP FUNCTION F_PYRO_TWICE",
        "DROP SEQUENCE G_PYRO",
        "DROP TABLE T_PYRO_SEQ",
    ] {
        let _ = fb.execute_query(cleanup, None).await;
    }

    // Sequences: identity generators are hidden.
    fb.execute_query("CREATE SEQUENCE G_PYRO START WITH 10 INCREMENT BY 5", None)
        .await
        .expect("sequence");
    fb.execute_query("COMMENT ON SEQUENCE G_PYRO IS 'facturas'", None)
        .await
        .expect("comment");
    fb.execute_query(
        "CREATE TABLE T_PYRO_SEQ (ID INTEGER GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY)",
        None,
    )
    .await
    .expect("identity table");
    let sequences = sequence::list_sequences(&fb, "").await.expect("list");
    assert_eq!(
        sequences
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        vec!["G_PYRO"],
        "{sequences:?}"
    );
    assert_eq!(sequences[0].next_value, Some(10), "{sequences:?}");
    assert_eq!(sequences[0].increment, Some(5));
    assert_eq!(sequences[0].comment.as_deref(), Some("facturas"));
    fb.execute_query("SELECT NEXT VALUE FOR G_PYRO FROM RDB$DATABASE", None)
        .await
        .expect("next value");
    let detail = sequence::get_sequence_definition(&fb, "", "G_PYRO")
        .await
        .expect("definition");
    assert_eq!(detail.properties.next_value, Some(15));
    assert!(detail.ddl.contains("RESTART WITH 15"), "{}", detail.ddl);
    sequence::drop_sequence(&fb, "", "G_PYRO")
        .await
        .expect("drop");
    sequence::drop_sequence(&fb, "", "G_PYRO")
        .await
        .expect("dropping a missing sequence is fine");

    // Routines.
    let script = "SET TERM ^ ;
CREATE OR ALTER PROCEDURE P_PYRO_SUM (A INTEGER NOT NULL, B INTEGER = 2)
RETURNS (S INTEGER, T VARCHAR(10))
AS
BEGIN
  S = A + B;
  T = 'ok';
  SUSPEND;
END^
CREATE OR ALTER PROCEDURE P_PYRO_LOG (MSG VARCHAR(20))
RETURNS (ECHO VARCHAR(30))
AS
BEGIN
  ECHO = 'log: ' || MSG;
END^
CREATE OR ALTER FUNCTION F_PYRO_TWICE (X NUMERIC(10,2)) RETURNS NUMERIC(12,2) DETERMINISTIC
AS
BEGIN
  RETURN X * 2;
END^
CREATE OR ALTER PACKAGE PK_PYRO
AS
BEGIN
  FUNCTION HELLO(N VARCHAR(20)) RETURNS VARCHAR(40);
END^
RECREATE PACKAGE BODY PK_PYRO
AS
BEGIN
  FUNCTION HELLO(N VARCHAR(20)) RETURNS VARCHAR(40) AS
  BEGIN
    RETURN 'Hola ' || N;
  END
END^
SET TERM ; ^";
    routine::save_routine(&fb, "", None, "PROCEDURE", script)
        .await
        .expect("create routines");

    let all = routine::list_routines(&fb, "", None).await.expect("list");
    let names = all
        .iter()
        .map(|r| format!("{}:{}", r.routine_type, r.name))
        .collect::<Vec<_>>();
    for expected in [
        "PROCEDURE:P_PYRO_SUM",
        "PROCEDURE:P_PYRO_LOG",
        "FUNCTION:F_PYRO_TWICE",
        "PACKAGE:PK_PYRO",
    ] {
        assert!(names.contains(&expected.to_string()), "{names:?}");
    }
    let twice = all.iter().find(|r| r.name == "F_PYRO_TWICE").unwrap();
    assert_eq!(twice.data_type.as_deref(), Some("NUMERIC(12,2)"));

    for (name, kind) in [
        ("P_PYRO_SUM", "PROCEDURE"),
        ("F_PYRO_TWICE", "FUNCTION"),
        ("PK_PYRO", "PACKAGE"),
    ] {
        let detail = routine::get_routine_definition(&fb, "", name, kind)
            .await
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        // The rebuilt DDL compiles again as is.
        routine::save_routine(&fb, "", Some(name), kind, &detail.ddl)
            .await
            .unwrap_or_else(|error| panic!("{name} again: {error}\n{}", detail.ddl));
        if name == "P_PYRO_SUM" {
            assert!(
                detail.ddl.contains("\"A\" INTEGER NOT NULL"),
                "{}",
                detail.ddl
            );
            assert!(detail.ddl.contains("\"B\" INTEGER = 2"), "{}", detail.ddl);
            assert_eq!(
                detail
                    .params
                    .iter()
                    .map(|p| format!("{} {}", p.mode, p.name))
                    .collect::<Vec<_>>(),
                vec!["IN A", "IN B", "OUT S", "OUT T"]
            );
        }
        if name == "F_PYRO_TWICE" {
            assert!(detail.ddl.contains("DETERMINISTIC"), "{}", detail.ddl);
            assert_eq!(detail.return_type.as_deref(), Some("NUMERIC(12,2)"));
        }
    }

    let sum = routine::execute_routine(
        &fb,
        "",
        "P_PYRO_SUM",
        "PROCEDURE",
        &[serde_json::json!(3), serde_json::json!(4)],
    )
    .await
    .expect("selectable procedure");
    assert_eq!(sum.rows[0][0], serde_json::json!(7), "{sum:?}");
    let log = routine::execute_routine(
        &fb,
        "",
        "P_PYRO_LOG",
        "PROCEDURE",
        &[serde_json::json!("x")],
    )
    .await
    .expect("executable procedure");
    assert_eq!(log.rows[0][0], serde_json::json!("log: x"), "{log:?}");
    let twice = routine::execute_routine(
        &fb,
        "",
        "F_PYRO_TWICE",
        "FUNCTION",
        &[serde_json::json!(1.25)],
    )
    .await
    .expect("function");
    assert_eq!(twice.rows[0][0], serde_json::json!("2.50"), "{twice:?}");

    for (name, kind) in [
        ("PK_PYRO", "PACKAGE"),
        ("P_PYRO_SUM", "PROCEDURE"),
        ("P_PYRO_LOG", "PROCEDURE"),
        ("F_PYRO_TWICE", "FUNCTION"),
    ] {
        routine::drop_routine(&fb, "", name, kind)
            .await
            .unwrap_or_else(|error| panic!("drop {name}: {error}"));
        routine::drop_routine(&fb, "", name, kind)
            .await
            .expect("dropping a missing routine is fine");
    }
    assert!(routine::list_routines(&fb, "", None)
        .await
        .unwrap()
        .iter()
        .all(|r| !r.name.contains("PYRO")));

    // Triggers: CREATE OR ALTER saves in place, a rename drops the old one,
    // and dropping a missing trigger is fine.
    let trigger = "SET TERM ^ ;
CREATE OR ALTER TRIGGER TR_PYRO_SEQ FOR T_PYRO_SEQ
ACTIVE BEFORE INSERT POSITION 0
AS
BEGIN
  NEW.ID = COALESCE(NEW.ID, 0);
END^
SET TERM ; ^";
    crate::db::trigger::save_trigger(&fb, "", None, None, trigger)
        .await
        .expect("create trigger");
    let renamed = trigger.replace("TR_PYRO_SEQ", "TR_PYRO_SEQ2");
    crate::db::trigger::save_trigger(&fb, "", Some("TR_PYRO_SEQ"), Some("T_PYRO_SEQ"), &renamed)
        .await
        .expect("rename trigger");
    let names = crate::db::trigger::list_triggers(&fb, "", Some("T_PYRO_SEQ"))
        .await
        .expect("triggers")
        .into_iter()
        .map(|t| t.name)
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["TR_PYRO_SEQ2"]);
    crate::db::trigger::drop_trigger(&fb, "", "TR_PYRO_SEQ2", None)
        .await
        .expect("drop trigger");
    crate::db::trigger::drop_trigger(&fb, "", "TR_PYRO_SEQ2", None)
        .await
        .expect("dropping a missing trigger is fine");

    // Other one-row results without a cursor, as typed in the SQL editor.
    let inserted = fb
        .execute_query("INSERT INTO T_PYRO_SEQ DEFAULT VALUES RETURNING ID", None)
        .await
        .expect("INSERT … RETURNING");
    assert_eq!(inserted.rows.len(), 1, "{inserted:?}");
    let block = fb
        .execute_query(
            "EXECUTE BLOCK RETURNS (N INTEGER) AS BEGIN N = 41 + 1; END",
            None,
        )
        .await
        .expect("EXECUTE BLOCK RETURNS without SUSPEND");
    // Selectable block: without SUSPEND it yields no rows, as in isql.
    assert_eq!(block.columns, vec!["N"]);
    assert!(block.rows.is_empty(), "{block:?}");
    let suspended = fb
        .execute_query(
            "EXECUTE BLOCK RETURNS (N INTEGER) AS BEGIN N = 1; SUSPEND; N = 2; SUSPEND; END",
            None,
        )
        .await
        .expect("EXECUTE BLOCK with SUSPEND");
    assert_eq!(suspended.rows.len(), 2);
    fb.execute_query("INSERT INTO T_PYRO_SEQ DEFAULT VALUES", None)
        .await
        .expect("second row");
    let updated = fb
        .execute_query("UPDATE T_PYRO_SEQ SET ID = ID + 100 RETURNING ID", None)
        .await;
    // Firebird 5 returns every updated row; Firebird 4 refuses a multi-row RETURNING.
    match updated {
        Ok(result) => assert_eq!(result.rows.len(), 2, "{result:?}"),
        Err(error) => assert!(error.to_string().contains("multiple rows"), "{error}"),
    }
    let _ = fb.execute_query("DROP TABLE T_PYRO_SEQ", None).await;
}

/// The locks inspector lists another user's session and open transaction
/// for an administrator, flags a normal user that only sees itself, and
/// "kill connection" disconnects through MON$ATTACHMENTS (phase 6).
#[tokio::test]
async fn phase6_sessions_transactions_and_kill() {
    use crate::db::locks::{build_kill_sql, get_active_locks_and_transactions, KillThreadMode};

    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let mut admin_config = test_config(false).unwrap();
    admin_config.user =
        std::env::var("PYRO_TEST_FB_ADMIN_USER").unwrap_or_else(|_| "SYSDBA".into());
    admin_config.password =
        Some(std::env::var("PYRO_TEST_FB_ADMIN_PASS").unwrap_or_else(|_| "masterkey".into()));
    let (admin, _) = connect::open_backend(&admin_config)
        .await
        .expect("admin connection");

    let _ = fb.execute_query("DROP TABLE T_PYRO_MON", None).await;
    fb.execute_query("CREATE TABLE T_PYRO_MON (ID INTEGER)", None)
        .await
        .expect("table");
    // A normal user's transaction stays open with one inserted row.
    let mut open = fb.begin_transaction().await.expect("transaction");
    open.execute(&crate::db::param_query::ParamQuery::new(
        "INSERT INTO T_PYRO_MON VALUES (1)".to_string(),
    ))
    .await
    .expect("insert");
    let own_id = fb
        .execute_query("SELECT CURRENT_USER FROM RDB$DATABASE", None)
        .await
        .unwrap()
        .rows[0][0]
        .as_str()
        .unwrap()
        .trim()
        .to_string();

    let report = get_active_locks_and_transactions(&admin)
        .await
        .expect("admin report");
    let pyro_trx = report
        .transactions
        .iter()
        .find(|t| t.user.eq_ignore_ascii_case(&own_id) && t.rows_modified >= 1)
        .unwrap_or_else(|| panic!("open transaction listed: {report:#?}"));
    assert!(pyro_trx.isolation_level.is_some());
    assert!(report.engine_label.starts_with("Firebird"));
    assert!(!report
        .warnings
        .iter()
        .any(|w| w.contains("Solo ves tus propias conexiones")));

    // `pyro` owns the test database and sees every session; a plain user
    // only sees its own and gets the warning.
    let _ = admin.execute_query("DROP USER PYRO_PLAIN", None).await;
    admin
        .execute_query("CREATE USER PYRO_PLAIN PASSWORD 'Plain1'", None)
        .await
        .expect("plain user");
    let mut plain_config = test_config(false).unwrap();
    plain_config.user = "PYRO_PLAIN".into();
    plain_config.password = Some("Plain1".into());
    let (plain, _) = connect::open_backend(&plain_config)
        .await
        .expect("plain connection");
    let user_report = get_active_locks_and_transactions(&plain)
        .await
        .expect("user report");
    assert!(user_report
        .warnings
        .iter()
        .any(|w| w.contains("Solo ves tus propias conexiones")));
    assert!(user_report.transactions.is_empty(), "{user_report:#?}");
    plain.close().await;
    let _ = admin.execute_query("DROP USER PYRO_PLAIN", None).await;

    // Kill the normal user's attachment from the admin connection.
    let target = pyro_trx.thread_id;
    let sql = build_kill_sql(DbEngine::Firebird, target, KillThreadMode::Connection).unwrap();
    admin.execute_query(&sql, None).await.expect("kill");
    assert!(
        open.commit().await.is_err(),
        "the killed transaction is gone"
    );
    // The pool replaces the dead connection.
    fb.execute_query("SELECT 1 FROM RDB$DATABASE", None)
        .await
        .expect("pool recovers after the kill");
    let count = fb
        .execute_query("SELECT COUNT(*) FROM T_PYRO_MON", None)
        .await
        .unwrap();
    assert_eq!(crate::db::query::value_to_i64(&count.rows[0][0]), Some(0));

    let _ = fb.execute_query("DROP TABLE T_PYRO_MON", None).await;
    admin.close().await;
}

/// Dashboard, live metrics, health report, current statements and table
/// maintenance over MON$ (phase 6).
#[tokio::test]
async fn phase6_dashboard_health_and_maintenance() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let _ = fb.execute_query("DROP TABLE T_PYRO_HEALTH", None).await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_HEALTH (ID INTEGER NOT NULL PRIMARY KEY, NAME VARCHAR(20))",
        None,
    )
    .await
    .expect("table");
    fb.execute_query("CREATE INDEX IX_PYRO_HEALTH ON T_PYRO_HEALTH (NAME)", None)
        .await
        .expect("index");
    fb.execute_query("ALTER INDEX IX_PYRO_HEALTH INACTIVE", None)
        .await
        .expect("deactivate");

    let dashboard = crate::db::health::get_database_dashboard(&fb, "")
        .await
        .expect("dashboard");
    assert!(dashboard.tables_count >= 1);
    assert!(dashboard.total_data_bytes > 0);
    let summary = dashboard.server_summary.expect("summary");
    assert!(summary.current_connections >= 1);
    assert!(summary.innodb_buffer_pool_hit_rate > 0.0);

    let live = crate::db::health::get_live_engine_metrics(&fb)
        .await
        .expect("live metrics");
    assert!(live.threads_connected >= 1);

    let health = crate::db::health::get_health_report(&fb, "")
        .await
        .expect("health");
    let ids = health
        .issues
        .iter()
        .map(|i| i.id.as_str())
        .collect::<Vec<_>>();
    assert!(ids.contains(&"fb-inactive-indexes"), "{ids:?}");
    assert!(ids.contains(&"fb-database-size"), "{ids:?}");
    assert!(health.server_version.starts_with("Firebird"));

    let slow = crate::db::health::get_server_slow_queries(&fb, None)
        .await
        .expect("slow queries");
    assert!(!slow.is_slow_log_enabled);

    let rebuilt =
        crate::db::operations::execute_table_operation(&fb, "", "T_PYRO_HEALTH", "REINDEX")
            .await
            .expect("reindex");
    assert!(
        rebuilt.msg_text.starts_with("1 índices reconstruidos"),
        "{}",
        rebuilt.msg_text
    );
    let inactive = fb
        .execute_query(
            "SELECT COALESCE(RDB$INDEX_INACTIVE, 0) FROM RDB$INDICES WHERE RDB$INDEX_NAME = 'IX_PYRO_HEALTH'",
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        crate::db::query::value_to_i64(&inactive.rows[0][0]),
        Some(0)
    );
    let analyzed =
        crate::db::operations::execute_table_operation(&fb, "", "T_PYRO_HEALTH", "ANALYZE")
            .await
            .expect("analyze");
    assert!(
        analyzed.msg_text.contains("2 índices"),
        "{}",
        analyzed.msg_text
    );
    assert!(
        crate::db::operations::execute_table_operation(&fb, "", "T_PYRO_HEALTH", "OPTIMIZE")
            .await
            .is_err()
    );

    let _ = fb.execute_query("DROP TABLE T_PYRO_HEALTH", None).await;
}

#[tokio::test]
async fn phase6_users_roles_and_grants_roundtrip() {
    use crate::db::user::{
        get_user_permissions, list_database_users, AccountAttributes, NewAccount, PrivilegeScope,
        RoleRef, ScopeGrant, UserChangeRequest,
    };

    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let run = |plan: Vec<crate::db::user::PlannedStatement>| {
        let statements: Vec<String> = plan.into_iter().map(|s| s.sql).collect();
        let fb = &fb;
        async move {
            let result = fb
                .execute_script(&statements, None, None, true)
                .await
                .expect("script");
            assert!(result.success, "{statements:?}: {:?}", result.error);
        }
    };
    for sql in users::build_drop("PYRO_ACC").unwrap() {
        let _ = fb.execute_query(&sql, None).await;
    }
    let _ = fb.execute_query("DROP ROLE PYRO_ACC_ROLE", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_ACC", None).await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_ACC (ID INTEGER, NOMBRE VARCHAR(10))",
        None,
    )
    .await
    .expect("table");
    fb.execute_query("CREATE ROLE PYRO_ACC_ROLE", None)
        .await
        .expect("role");
    assert!(users::can_manage_users(&fb).await, "pyro has ADMIN ROLE");

    let database = DbEngine::Firebird
        .introspector()
        .list_databases(&fb)
        .await
        .expect("database")
        .remove(0)
        .name;
    let table_scope = PrivilegeScope::Table {
        database: database.clone(),
        table: "T_PYRO_ACC".into(),
    };
    let mut request = UserChangeRequest {
        user: "PYRO_ACC".into(),
        host: String::new(),
        create: Some(NewAccount {
            password: Some("Acc'1".into()),
            plugin: None,
        }),
        new_password: None,
        attributes: AccountAttributes::default(),
        grants: vec![
            ScopeGrant {
                scope: PrivilegeScope::Global,
                privileges: vec![
                    "CREATE TABLE".into(),
                    "ALTER ANY VIEW".into(),
                    "DROP ANY SEQUENCE".into(),
                ],
                with_grant_option: false,
            },
            ScopeGrant {
                scope: table_scope.clone(),
                privileges: vec!["SELECT".into(), "INSERT".into()],
                with_grant_option: true,
            },
        ],
        roles: vec![RoleRef {
            name: "PYRO_ACC_ROLE".into(),
            host: None,
        }],
    };
    run(users::build_plan(None, &request).unwrap()).await;
    fb.execute_query("GRANT UPDATE (NOMBRE) ON T_PYRO_ACC TO USER PYRO_ACC", None)
        .await
        .expect("column grant");

    let listed = list_database_users(&fb).await.expect("users");
    assert!(listed
        .iter()
        .any(|u| u.user == "PYRO_ACC" && !u.account_locked));
    let current = get_user_permissions(&fb, "PYRO_ACC", "")
        .await
        .expect("perms");
    let global = current
        .grants
        .iter()
        .find(|g| g.scope == PrivilegeScope::Global)
        .expect("global");
    let mut ddl = global.privileges.clone();
    ddl.sort();
    assert_eq!(ddl, ["ALTER ANY VIEW", "CREATE TABLE", "DROP ANY SEQUENCE"]);
    let table = current
        .grants
        .iter()
        .find(|g| g.scope == table_scope)
        .unwrap_or_else(|| panic!("table grant: {current:#?}"));
    assert!(table.with_grant_option);
    assert_eq!(current.roles[0].name, "PYRO_ACC_ROLE");
    assert_eq!(
        current.unmanaged_grants,
        ["GRANT UPDATE (\"NOMBRE\") ON \"T_PYRO_ACC\" TO USER \"PYRO_ACC\""]
    );
    // Same state again: nothing to do.
    request.create = None;
    assert!(users::build_plan(Some(&current), &request)
        .unwrap()
        .is_empty());

    // Lock, admin role, new password, fewer grants, no role.
    request.attributes.account_locked = true;
    request.new_password = Some("Otra2".into());
    request.grants = vec![
        ScopeGrant {
            scope: PrivilegeScope::Global,
            privileges: vec!["CREATE TABLE".into(), "ADMIN ROLE".into()],
            with_grant_option: false,
        },
        ScopeGrant {
            scope: table_scope.clone(),
            privileges: vec!["SELECT".into()],
            with_grant_option: false,
        },
    ];
    request.roles.clear();
    run(users::build_plan(Some(&current), &request).unwrap()).await;
    let changed = get_user_permissions(&fb, "PYRO_ACC", "")
        .await
        .expect("perms");
    assert!(changed.attributes.account_locked);
    assert!(changed.roles.is_empty());
    let global = changed
        .grants
        .iter()
        .find(|g| g.scope == PrivilegeScope::Global)
        .unwrap();
    let mut privileges = global.privileges.clone();
    privileges.sort();
    assert_eq!(privileges, ["ADMIN ROLE", "CREATE TABLE"]);
    let table = changed
        .grants
        .iter()
        .find(|g| g.scope == table_scope)
        .unwrap();
    assert_eq!(table.privileges, ["SELECT"]);
    assert!(!table.with_grant_option);
    request.new_password = None;
    assert!(users::build_plan(Some(&changed), &request)
        .unwrap()
        .is_empty());

    // Dropping removes the account and every grant left in the database.
    let drop: Vec<String> = users::build_drop("PYRO_ACC").unwrap();
    let result = fb.execute_script(&drop, None, None, true).await.unwrap();
    assert!(result.success, "{:?}", result.error);
    let left = fb
        .execute_query(
            "SELECT COUNT(*) FROM RDB$USER_PRIVILEGES WHERE RDB$USER = 'PYRO_ACC'",
            None,
        )
        .await
        .unwrap();
    assert_eq!(crate::db::query::value_to_i64(&left.rows[0][0]), Some(0));
    assert!(!list_database_users(&fb)
        .await
        .unwrap()
        .iter()
        .any(|u| u.user == "PYRO_ACC"));
    fb.execute_query("DROP ROLE PYRO_ACC_ROLE", None)
        .await
        .unwrap();
    fb.execute_query("DROP TABLE T_PYRO_ACC", None)
        .await
        .unwrap();
}

/// Creates (or recreates) a scratch database next to the test database, as
/// SYSDBA, and returns a backend connected to it.
async fn scratch_database(name: &str) -> Option<(FirebirdBackend, String)> {
    let mut config = test_config(false)?;
    let database = config.database.clone().expect("database");
    let path = std::path::Path::new(&database)
        .with_file_name(name)
        .to_string_lossy()
        .replace('\\', "/");
    let user = std::env::var("PYRO_TEST_FB_ADMIN_USER").unwrap_or_else(|_| "SYSDBA".into());
    let pass = std::env::var("PYRO_TEST_FB_ADMIN_PASS").unwrap_or_else(|_| "masterkey".into());
    let (host, port, db) = (config.host.clone(), config.port, path.clone());
    let (u, p) = (user.clone(), pass.clone());
    tokio::task::spawn_blocking(move || {
        let mut builder = rsfbclient::builder_pure_rust();
        builder
            .host(&host)
            .port(port)
            .user(&u)
            .pass(&p)
            .db_name(&db);
        if let Ok(old) = builder.connect() {
            old.drop_database().expect("drop scratch database");
        }
        builder
            .charset(rsfbclient::charset::UTF_8)
            .create_database()
            .expect("create scratch database")
            .close()
            .expect("close scratch database");
    })
    .await
    .unwrap();
    config.database = Some(path.clone());
    config.user = user;
    config.password = Some(pass);
    let (backend, _) = connect::open_backend(&config)
        .await
        .expect("connect to scratch database");
    Some((backend, name.to_string()))
}

/// Phase 8: schema comparison between two Firebird databases produces a
/// migration in Firebird syntax that leaves no differences behind.
#[tokio::test]
async fn phase8_schema_diff_migration_applies_cleanly() {
    let Some((_fb, _guard)) = backend().await else {
        return;
    };
    let (src, src_db) = scratch_database("pyro_diff_src.fdb").await.unwrap();
    let (tgt, tgt_db) = scratch_database("pyro_diff_tgt.fdb").await.unwrap();

    let src_ddl = [
        "CREATE TABLE PEOPLE (ID INTEGER GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
         NAME VARCHAR(40) NOT NULL, ACTIVE BOOLEAN DEFAULT TRUE, AGE INTEGER)",
        "CREATE INDEX IDX_PEOPLE_NAME ON PEOPLE (NAME)",
        "CREATE TABLE ORDERS (ID INTEGER NOT NULL PRIMARY KEY, PERSON_ID INTEGER, \
         CONSTRAINT FK_ORDERS_PEOPLE FOREIGN KEY (PERSON_ID) REFERENCES PEOPLE (ID) ON DELETE CASCADE)",
        "CREATE TABLE ITEMS (ID INTEGER NOT NULL PRIMARY KEY, ORDER_ID INTEGER, \
         CONSTRAINT FK_ITEMS_ORDERS FOREIGN KEY (ORDER_ID) REFERENCES ORDERS (ID))",
        "CREATE VIEW V_PEOPLE AS SELECT ID, NAME FROM PEOPLE WHERE ACTIVE",
    ];
    let tgt_ddl = [
        "CREATE TABLE PEOPLE (ID INTEGER NOT NULL PRIMARY KEY, NAME VARCHAR(20), OLD_COL INTEGER)",
        "CREATE TABLE ORDERS (ID INTEGER NOT NULL PRIMARY KEY, PERSON_ID INTEGER)",
        "CREATE TABLE GONE (ID INTEGER)",
        "CREATE VIEW V_OLD AS SELECT ID FROM GONE",
    ];
    for sql in src_ddl {
        src.execute_query(sql, None).await.expect(sql);
    }
    for sql in tgt_ddl {
        tgt.execute_query(sql, None).await.expect(sql);
    }

    let diff = crate::db::diff::compare_schemas(&src, &src_db, &tgt, &tgt_db)
        .await
        .unwrap();
    assert_eq!(diff.engine, DbEngine::Firebird);
    let plan = crate::db::migration::generate_migration_plan(&diff);
    assert!(
        plan.full_sql
            .lines()
            .all(|line| line.starts_with("--") || !line.contains('`')),
        "{}",
        plan.full_sql
    );
    let statements =
        crate::db::restore::split_sql_statements_for_engine(&plan.full_sql, DbEngine::Firebird);
    let applied = tgt
        .execute_script(&statements, None, None, true)
        .await
        .unwrap();
    assert!(applied.success, "{:?}\n{}", applied.error, plan.full_sql);

    let again = crate::db::diff::compare_schemas(&src, &src_db, &tgt, &tgt_db)
        .await
        .unwrap();
    let left: Vec<String> = again
        .tables
        .iter()
        .filter(|t| t.diff_type != crate::db::models::DiffType::Identical)
        .flat_map(|t| {
            t.columns
                .iter()
                .flat_map(|c| c.change_details.clone())
                .chain(t.change_details.clone())
                .chain(t.indexes.iter().flat_map(|i| i.change_details.clone()))
                .chain(t.foreign_keys.iter().flat_map(|f| f.change_details.clone()))
                .map(|d| format!("{}: {d}", t.table_name))
                .collect::<Vec<_>>()
        })
        .collect();
    // Firebird cannot turn an existing column into an identity: the plan
    // warns and that difference stays.
    assert!(
        plan.warnings.iter().any(|w| w.contains("PEOPLE.ID")),
        "{:?}",
        plan.warnings
    );
    assert_eq!(
        left,
        vec!["PEOPLE: Extra: '' -> 'auto_increment'"],
        "{}",
        plan.full_sql
    );

    // Index advisor: a prefix index is redundant; the proposal runs as is.
    src.execute_query(
        "CREATE INDEX IDX_PEOPLE_NAME_AGE ON PEOPLE (NAME, AGE)",
        None,
    )
    .await
    .unwrap();
    let report = crate::db::advisor::analyze_database_indexes(&src, &src_db)
        .await
        .unwrap();
    let redundant = report
        .recommendations
        .iter()
        .find(|r| r.is_redundant)
        .expect("redundant index");
    assert_eq!(redundant.sql_proposal, "DROP INDEX \"IDX_PEOPLE_NAME\";");
    src.execute_query(&redundant.sql_proposal, None)
        .await
        .unwrap();

    // Test data: identity, booleans and integers.
    use crate::db::test_data::{generate_test_data, plan_test_data, TestDataRequest};
    let data_plan = plan_test_data(&src, &src_db, "PEOPLE").await.unwrap();
    let summary = generate_test_data(
        &src,
        &TestDataRequest {
            database: src_db.clone(),
            table: "PEOPLE".into(),
            rows: 25,
            columns: data_plan.columns,
        },
    )
    .await
    .unwrap();
    assert_eq!(summary.inserted, 25);
    let count = src
        .execute_query("SELECT COUNT(*) FROM PEOPLE", None)
        .await
        .unwrap();
    assert_eq!(count.rows[0][0], serde_json::json!(25));

    src.close().await;
    tgt.close().await;
}

/// Opening a routine or trigger in its editor and saving it unchanged must
/// leave the catalog as it was: SQL SECURITY, parameter character sets,
/// `RETURNS … NOT NULL`, UDR entry points and DDL trigger events included.
#[tokio::test]
async fn phase6_routine_and_trigger_definitions_round_trip() {
    use crate::db::{routine, trigger};

    let Some((_fb, _guard)) = backend().await else {
        return;
    };
    // DDL and database triggers need the owner or an administrator.
    let mut admin_config = test_config(false).unwrap();
    admin_config.user =
        std::env::var("PYRO_TEST_FB_ADMIN_USER").unwrap_or_else(|_| "SYSDBA".into());
    admin_config.password =
        Some(std::env::var("PYRO_TEST_FB_ADMIN_PASS").unwrap_or_else(|_| "masterkey".into()));
    let (fb, _) = connect::open_backend(&admin_config)
        .await
        .expect("admin connection");
    for cleanup in [
        "DROP TRIGGER TR_PYRO_RT_DDL_ANY",
        "DROP TRIGGER TR_PYRO_RT_DDL_TABLES",
        "DROP TRIGGER TR_PYRO_RT_ROW",
        "DROP PROCEDURE P_PYRO_RT_USES",
        "DROP PROCEDURE P_PYRO_RT_FULL",
        "DROP PROCEDURE P_PYRO_RT_UDR",
        "DROP FUNCTION F_PYRO_RT_NN",
        "DROP FUNCTION F_PYRO_RT_RENAMED",
        "DROP TABLE T_PYRO_RT",
    ] {
        let _ = fb.execute_query(cleanup, None).await;
    }
    fb.execute_query(
        "CREATE TABLE T_PYRO_RT (ID INTEGER, NAME VARCHAR(20))",
        None,
    )
    .await
    .expect("table");
    let script = "SET TERM ^ ;\n\
        CREATE PROCEDURE P_PYRO_RT_FULL (B CHAR(3) CHARACTER SET NONE, A VARCHAR(10) CHARACTER SET WIN1252 = 'x')\n\
        RETURNS (C VARCHAR(30) NOT NULL)\nSQL SECURITY DEFINER\nAS\nBEGIN\n  C = A || B;\n  SUSPEND;\nEND^\n\
        CREATE FUNCTION F_PYRO_RT_NN (X INTEGER) RETURNS INTEGER NOT NULL DETERMINISTIC SQL SECURITY INVOKER\nAS\nBEGIN\n  RETURN COALESCE(X, 0);\nEND^\n\
        CREATE PROCEDURE P_PYRO_RT_UDR (A INTEGER) RETURNS (B INTEGER) EXTERNAL NAME 'udrcpp_example!gen_rows' ENGINE UDR^\n\
        CREATE PROCEDURE P_PYRO_RT_USES RETURNS (R INTEGER) AS BEGIN R = F_PYRO_RT_NN(1); SUSPEND; END^\n\
        CREATE TRIGGER TR_PYRO_RT_ROW FOR T_PYRO_RT ACTIVE BEFORE INSERT OR UPDATE POSITION 3 SQL SECURITY DEFINER\nAS\nBEGIN\n  NEW.NAME = UPPER(NEW.NAME);\nEND^\n\
        CREATE TRIGGER TR_PYRO_RT_DDL_ANY INACTIVE BEFORE ANY DDL STATEMENT POSITION 0 AS BEGIN END^\n\
        CREATE TRIGGER TR_PYRO_RT_DDL_TABLES INACTIVE AFTER CREATE TABLE OR DROP SEQUENCE POSITION 1 AS BEGIN END^\n\
        SET TERM ; ^";
    for statement in sql::split_script(script) {
        fb.execute_query(&statement, None)
            .await
            .unwrap_or_else(|e| panic!("{e}\n{statement}"));
    }

    async fn snapshot(fb: &FirebirdBackend, kind: &str, name: &str) -> String {
        let lit = format!("'{name}'");
        let sql = match kind {
            "PROCEDURE" => format!(
                "SELECT p.RDB$PROCEDURE_SOURCE, p.RDB$SQL_SECURITY, TRIM(p.RDB$ENGINE_NAME), TRIM(p.RDB$ENTRYPOINT), \
                 (SELECT LIST(TRIM(a.RDB$PARAMETER_NAME) || ':' || COALESCE(a.RDB$NULL_FLAG, 0) || ':' \
                   || COALESCE(CAST(a.RDB$DEFAULT_SOURCE AS VARCHAR(100)), '') || ':' || f.RDB$FIELD_TYPE || ':' \
                   || f.RDB$FIELD_LENGTH || ':' || COALESCE(f.RDB$CHARACTER_SET_ID, -1), ' | ') \
                  FROM RDB$PROCEDURE_PARAMETERS a JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = a.RDB$FIELD_SOURCE \
                  WHERE a.RDB$PROCEDURE_NAME = p.RDB$PROCEDURE_NAME) \
                 FROM RDB$PROCEDURES p WHERE p.RDB$PROCEDURE_NAME = {lit}"
            ),
            "FUNCTION" => format!(
                "SELECT p.RDB$FUNCTION_SOURCE, p.RDB$SQL_SECURITY, p.RDB$DETERMINISTIC_FLAG, \
                 (SELECT LIST(a.RDB$ARGUMENT_POSITION || ':' || COALESCE(a.RDB$NULL_FLAG, 0), ' | ') \
                  FROM RDB$FUNCTION_ARGUMENTS a WHERE a.RDB$FUNCTION_NAME = p.RDB$FUNCTION_NAME) \
                 FROM RDB$FUNCTIONS p WHERE p.RDB$FUNCTION_NAME = {lit}"
            ),
            _ => format!(
                "SELECT RDB$TRIGGER_SOURCE, RDB$TRIGGER_TYPE, RDB$TRIGGER_INACTIVE, RDB$TRIGGER_SEQUENCE, \
                 RDB$SQL_SECURITY FROM RDB$TRIGGERS WHERE RDB$TRIGGER_NAME = {lit}"
            ),
        };
        let rows = fb.execute_query(&sql, None).await.expect("snapshot").rows;
        assert_eq!(rows.len(), 1, "{kind} {name} not found");
        format!("{:?}", rows[0])
    }

    for (kind, name) in [
        ("PROCEDURE", "P_PYRO_RT_FULL"),
        ("PROCEDURE", "P_PYRO_RT_UDR"),
        ("FUNCTION", "F_PYRO_RT_NN"),
        ("TRIGGER", "TR_PYRO_RT_ROW"),
        ("TRIGGER", "TR_PYRO_RT_DDL_ANY"),
        ("TRIGGER", "TR_PYRO_RT_DDL_TABLES"),
    ] {
        let before = snapshot(&fb, kind, name).await;
        if kind == "TRIGGER" {
            let ddl = trigger::get_trigger_definition(&fb, "", name, None)
                .await
                .expect("definition")
                .ddl;
            trigger::save_trigger(&fb, "", Some(name), None, &ddl)
                .await
                .unwrap_or_else(|e| panic!("{name}: {e}\n{ddl}"));
        } else {
            let ddl = routine::get_routine_definition(&fb, "", name, kind)
                .await
                .expect("definition")
                .ddl;
            routine::save_routine(&fb, "", Some(name), kind, &ddl)
                .await
                .unwrap_or_else(|e| panic!("{name}: {e}\n{ddl}"));
        }
        assert_eq!(before, snapshot(&fb, kind, name).await, "{kind} {name}");
    }

    let triggers = trigger::list_triggers(&fb, "", None).await.expect("list");
    let event = |name: &str| {
        triggers
            .iter()
            .find(|t| t.name == name)
            .map(|t| format!("{} {}", t.timing, t.event))
    };
    assert_eq!(
        event("TR_PYRO_RT_DDL_ANY").as_deref(),
        Some("BEFORE ANY DDL STATEMENT")
    );
    assert_eq!(
        event("TR_PYRO_RT_DDL_TABLES").as_deref(),
        Some("AFTER CREATE TABLE OR DROP SEQUENCE")
    );

    // Renaming a function another routine calls is refused before anything
    // is created, instead of leaving both versions behind.
    let renamed = routine::get_routine_definition(&fb, "", "F_PYRO_RT_NN", "FUNCTION")
        .await
        .expect("definition")
        .ddl
        .replace("\"F_PYRO_RT_NN\"", "\"F_PYRO_RT_RENAMED\"");
    let err = routine::save_routine(&fb, "", Some("F_PYRO_RT_NN"), "FUNCTION", &renamed)
        .await
        .expect_err("rename with a dependent");
    assert!(err.to_string().contains("P_PYRO_RT_USES"), "{err}");
    let functions: Vec<String> = routine::list_routines(&fb, "", Some("FUNCTION"))
        .await
        .expect("functions")
        .into_iter()
        .map(|r| r.name)
        .filter(|n| n.starts_with("F_PYRO_RT"))
        .collect();
    assert_eq!(functions, vec!["F_PYRO_RT_NN"]);

    for cleanup in [
        "DROP TRIGGER TR_PYRO_RT_DDL_ANY",
        "DROP TRIGGER TR_PYRO_RT_DDL_TABLES",
        "DROP PROCEDURE P_PYRO_RT_USES",
        "DROP PROCEDURE P_PYRO_RT_FULL",
        "DROP PROCEDURE P_PYRO_RT_UDR",
        "DROP FUNCTION F_PYRO_RT_NN",
        "DROP TABLE T_PYRO_RT",
    ] {
        let _ = fb.execute_query(cleanup, None).await;
    }
}

/// The Ragnos dataset of the shared fixture, with Firebird types and names,
/// plus the old generator + trigger key and computed columns.
#[tokio::test]
async fn ragnos_specs_from_firebird_tables() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let tables = [
        "INVOICES",
        "ORDERS",
        "CUSTOMERS",
        "PRODUCTS",
        "PRODUCTLINES",
    ];
    for table in tables {
        let _ = fb.execute_query(&format!("DROP TABLE {table}"), None).await;
    }
    let _ = fb.execute_query("DROP SEQUENCE GEN_INVOICES", None).await;
    for sql in [
        "CREATE TABLE productlines (\"productLine\" VARCHAR(50) NOT NULL PRIMARY KEY, \
         \"textDescription\" VARCHAR(4000))",
        "CREATE TABLE products (\
           \"productCode\" VARCHAR(15) NOT NULL PRIMARY KEY, \
           \"productName\" VARCHAR(70) NOT NULL, \
           \"productLine\" VARCHAR(50) NOT NULL REFERENCES productlines (\"productLine\"), \
           \"productScale\" VARCHAR(10) NOT NULL, \
           \"productVendor\" VARCHAR(50) NOT NULL, \
           \"productDescription\" BLOB SUB_TYPE TEXT NOT NULL, \
           \"quantityInStock\" SMALLINT NOT NULL, \
           \"buyPrice\" NUMERIC(10,2) NOT NULL, \
           MSRP NUMERIC(10,2) NOT NULL)",
        "CREATE TABLE customers (\
           id INTEGER GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
           name VARCHAR(80) NOT NULL, \
           active BOOLEAN DEFAULT TRUE NOT NULL, \
           size VARCHAR(6), \
           created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL, \
           credit NUMERIC(10,2) DEFAULT 0 NOT NULL, \
           visits INTEGER, \
           birthday DATE, \
           notes BLOB SUB_TYPE TEXT)",
        "COMMENT ON COLUMN customers.name IS 'Nombre del cliente'",
        "CREATE TABLE orders (\
           id INTEGER GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
           customer_id INTEGER NOT NULL REFERENCES customers (id))",
        "CREATE SEQUENCE GEN_INVOICES",
        "CREATE TABLE invoices (\
           inv_id INTEGER NOT NULL PRIMARY KEY, \
           paid SMALLINT DEFAULT 0 NOT NULL CHECK (paid IN (0, 1)), \
           price NUMERIC(10,2) NOT NULL, \
           total COMPUTED BY (price * 2))",
        "CREATE TRIGGER invoices_bi FOR invoices ACTIVE BEFORE INSERT POSITION 0 AS \
         BEGIN IF (NEW.inv_id IS NULL) THEN NEW.inv_id = NEXT VALUE FOR GEN_INVOICES; END",
    ] {
        fb.execute_query(sql, None)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    let password = test_config(false).unwrap().password.unwrap_or_default();
    crate::db::ragnos::tests::check_fixture_specs(&fb, "pyro.fdb", &[&password]).await;

    let draft = crate::db::ragnos::draft_from_database(&fb, "pyro.fdb", "INVOICES")
        .await
        .expect("draft INVOICES");
    let spec = &draft.spec;
    assert_eq!(crate::db::ragnos::validate_spec(spec), vec![]);
    assert_eq!(spec["table"], "invoices");
    assert_eq!(spec["primaryKey"]["name"], "inv_id");
    assert_eq!(spec["primaryKey"]["autoIncrement"], true);
    let fields = spec["fields"].as_array().unwrap();
    let names: Vec<&str> = fields.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["paid", "price"]);
    assert_eq!(fields[0]["type"], "switch");
    assert_eq!(fields[0]["default"], 0);

    for table in tables {
        fb.execute_query(&format!("DROP TABLE {table}"), None)
            .await
            .expect(table);
    }
    fb.execute_query("DROP SEQUENCE GEN_INVOICES", None)
        .await
        .expect("drop sequence");
}
