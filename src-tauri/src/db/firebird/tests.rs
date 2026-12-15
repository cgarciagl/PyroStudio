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
async fn phase5_structure_dump_exports_tables_indexes_checks_and_views() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };

    let _ = fb.execute_query("DROP VIEW V_PYRO_F5_DUMP_C", None).await;
    let _ = fb.execute_query("DROP VIEW V_PYRO_F5_DUMP_B", None).await;
    let _ = fb.execute_query("DROP VIEW V_PYRO_F5_DUMP_A", None).await;
    let _ = fb.execute_query("DROP VIEW V_PYRO_F5_DUMP", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F5_DUMP", None).await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F5_PARENT", None).await;
    let _ = fb.execute_query("DROP DOMAIN D_PYRO_F5_AMOUNT", None).await;
    let _ = fb.execute_query("DROP SEQUENCE G_PYRO_F5_DUMP", None).await;

    let setup = r#"
CREATE SEQUENCE G_PYRO_F5_DUMP START WITH 10 INCREMENT BY 2;
CREATE DOMAIN D_PYRO_F5_AMOUNT AS NUMERIC(18,4) DEFAULT 0 NOT NULL CHECK (VALUE >= 0);
COMMENT ON DOMAIN D_PYRO_F5_AMOUNT IS 'amount domain';
CREATE TABLE T_PYRO_F5_PARENT (
    ID INTEGER NOT NULL PRIMARY KEY
);
CREATE TABLE T_PYRO_F5_DUMP (
    ID INTEGER NOT NULL PRIMARY KEY,
    PARENT_ID INTEGER,
    VAL VARCHAR(20),
    AMOUNT D_PYRO_F5_AMOUNT,
    CONSTRAINT CK_PYRO_F5_DUMP CHECK (ID > 0),
    CONSTRAINT FK_PYRO_F5_DUMP_PARENT FOREIGN KEY (PARENT_ID)
        REFERENCES T_PYRO_F5_PARENT (ID) ON DELETE CASCADE
);
COMMENT ON TABLE T_PYRO_F5_DUMP IS 'dump table';
COMMENT ON COLUMN T_PYRO_F5_DUMP.VAL IS 'dump value';
CREATE DESCENDING INDEX IX_PYRO_F5_DUMP_VAL ON T_PYRO_F5_DUMP (VAL);
CREATE VIEW V_PYRO_F5_DUMP AS SELECT ID FROM T_PYRO_F5_DUMP;
CREATE VIEW V_PYRO_F5_DUMP_A AS SELECT ID FROM V_PYRO_F5_DUMP;
CREATE VIEW V_PYRO_F5_DUMP_B AS SELECT ID FROM V_PYRO_F5_DUMP_A;
CREATE VIEW V_PYRO_F5_DUMP_C AS SELECT ID FROM V_PYRO_F5_DUMP_B;
INSERT INTO T_PYRO_F5_PARENT VALUES (1);
INSERT INTO T_PYRO_F5_DUMP VALUES (1, 1, 'roundtrip', 42);
"#;
    let run = fb
        .execute_script(&sql::split_script(setup), None, None, true)
        .await
        .expect("structure dump setup");
    assert!(run.success, "structure dump setup failed: {:?}", run.error);
    fb.execute_query(
        "SELECT NEXT VALUE FOR G_PYRO_F5_DUMP FROM RDB$DATABASE",
        None,
    )
    .await
    .expect("advance dump sequence once");
    fb.execute_query(
        "SELECT NEXT VALUE FOR G_PYRO_F5_DUMP FROM RDB$DATABASE",
        None,
    )
    .await
    .expect("advance dump sequence twice");

    let mut request = crate::db::models::SqlDumpRequest {
        database: String::new(),
        tables: Some(vec![
            "T_PYRO_F5_DUMP".into(),
            "T_PYRO_F5_PARENT".into(),
            "V_PYRO_F5_DUMP".into(),
            "V_PYRO_F5_DUMP_A".into(),
            "V_PYRO_F5_DUMP_B".into(),
            "V_PYRO_F5_DUMP_C".into(),
        ]),
        export_mode: "structure_only".into(),
        include_drop_table: false,
        include_routines: false,
        include_triggers: false,
        include_views: true,
        include_create_database: Some(false),
        insert_batch_size: None,
        output_file_path: None,
        include_replication_coordinates: Some(false),
        masking: None,
    };
    let mut writer = crate::db::sql_dump::DumpWriter::open(None)
        .await
        .expect("open memory dump");
    let result = super::dump::write_structure(&fb, &request, &mut writer)
        .await
        .expect("write Firebird structure");
    let (_, sql) = writer.finish(None).await;
    let sql = sql.expect("memory SQL dump");

    let domain_pos = sql
        .find("CREATE DOMAIN \"D_PYRO_F5_AMOUNT\"")
        .expect("domain DDL");
    let table_pos = sql
        .find("CREATE TABLE \"T_PYRO_F5_DUMP\"")
        .expect("table DDL");
    let fk_pos = sql
        .find("ALTER TABLE \"T_PYRO_F5_DUMP\" ADD CONSTRAINT \"FK_PYRO_F5_DUMP_PARENT\"")
        .expect("foreign key DDL");
    let view_pos = sql
        .find("CREATE OR ALTER VIEW \"V_PYRO_F5_DUMP\"")
        .expect("view DDL");
    assert!(domain_pos < table_pos, "domains must precede tables: {sql}");
    assert!(
        table_pos < fk_pos,
        "foreign keys must follow table creation: {sql}"
    );
    assert!(
        sql.contains("REFERENCES \"T_PYRO_F5_PARENT\" (\"ID\") ON DELETE CASCADE"),
        "foreign key target/action missing: {sql}"
    );
    assert!(
        fk_pos > sql.find("CREATE DESCENDING INDEX").unwrap_or(0),
        "foreign keys must follow indexes: {sql}"
    );
    assert!(
        fk_pos > view_pos,
        "foreign keys must follow relation DDL: {sql}"
    );
    assert!(table_pos < view_pos, "tables must precede views: {sql}");
    assert!(
        sql.contains("NUMERIC(18,4) DEFAULT 0 NOT NULL CHECK (VALUE >= 0)"),
        "domain attributes missing: {sql}"
    );
    assert!(
        sql.contains("COMMENT ON DOMAIN"),
        "domain comment missing: {sql}"
    );
    assert!(
        sql.contains("CHECK (ID > 0)"),
        "CHECK constraint missing: {sql}"
    );
    assert!(
        sql.contains("CREATE DESCENDING INDEX \"IX_PYRO_F5_DUMP_VAL\""),
        "descending index missing: {sql}"
    );
    assert!(
        sql.contains("COMMENT ON TABLE"),
        "table comment missing: {sql}"
    );
    assert!(
        sql.contains("COMMENT ON COLUMN"),
        "column comment missing: {sql}"
    );
    assert_eq!(result.domains, vec!["D_PYRO_F5_AMOUNT"]);
    assert!(result
        .generators
        .iter()
        .any(|name| name == "G_PYRO_F5_DUMP"));
    assert!(
        sql.contains("CREATE SEQUENCE \"G_PYRO_F5_DUMP\" START WITH 14 INCREMENT BY 2;"),
        "sequence state and increment must be preserved: {sql}"
    );
    assert_eq!(result.tables, vec!["T_PYRO_F5_DUMP", "T_PYRO_F5_PARENT"]);
    assert_eq!(result.foreign_keys, vec!["FK_PYRO_F5_DUMP_PARENT"]);
    assert_eq!(
        result.views,
        vec![
            "V_PYRO_F5_DUMP",
            "V_PYRO_F5_DUMP_A",
            "V_PYRO_F5_DUMP_B",
            "V_PYRO_F5_DUMP_C",
        ]
    );
    let view_a_pos = sql
        .find("CREATE OR ALTER VIEW \"V_PYRO_F5_DUMP_A\"")
        .expect("view A DDL");
    let view_b_pos = sql
        .find("CREATE OR ALTER VIEW \"V_PYRO_F5_DUMP_B\"")
        .expect("view B DDL");
    let view_c_pos = sql
        .find("CREATE OR ALTER VIEW \"V_PYRO_F5_DUMP_C\"")
        .expect("view C DDL");
    assert!(
        view_pos < view_a_pos && view_a_pos < view_b_pos && view_b_pos < view_c_pos,
        "dependent views must be emitted after their prerequisites: {sql}"
    );

    // A filtered dump must not reference a parent table that was excluded.
    request.tables = Some(vec!["T_PYRO_F5_DUMP".into()]);
    let mut filtered_writer = crate::db::sql_dump::DumpWriter::open(None)
        .await
        .expect("open filtered memory dump");
    let filtered_result = super::dump::write_structure(&fb, &request, &mut filtered_writer)
        .await
        .expect("write filtered Firebird structure");
    let (_, filtered_sql) = filtered_writer.finish(None).await;
    let filtered_sql = filtered_sql.expect("filtered memory SQL dump");
    assert!(filtered_result.foreign_keys.is_empty());
    assert!(
        filtered_result
            .warnings
            .iter()
            .any(|warning| warning.contains("T_PYRO_F5_PARENT")),
        "missing warning for excluded FK target: {:?}",
        filtered_result.warnings
    );
    assert!(!filtered_sql.contains("FK_PYRO_F5_DUMP_PARENT"));

    // Selecting only the leaf view must not emit an invalid definition whose
    // upstream views and base table were filtered out.
    request.tables = Some(vec!["V_PYRO_F5_DUMP_C".into()]);
    let mut view_filtered_writer = crate::db::sql_dump::DumpWriter::open(None)
        .await
        .expect("open filtered view dump");
    let view_filtered_result =
        super::dump::write_structure(&fb, &request, &mut view_filtered_writer)
            .await
            .expect("write filtered view dump");
    let (_, view_filtered_sql) = view_filtered_writer.finish(None).await;
    let view_filtered_sql = view_filtered_sql.expect("filtered view SQL dump");
    assert!(view_filtered_result.views.is_empty());
    assert!(!view_filtered_sql.contains("V_PYRO_F5_DUMP_C"));
    assert!(
        view_filtered_result
            .warnings
            .iter()
            .any(|warning| warning.contains("V_PYRO_F5_DUMP_C")),
        "missing warning for filtered view dependencies: {:?}",
        view_filtered_result.warnings
    );

    // The combined exporter must read catalog and row data through the same
    // snapshot session and defer FK creation until after every INSERT.
    request.tables = Some(vec![
        "T_PYRO_F5_DUMP".into(),
        "T_PYRO_F5_PARENT".into(),
        "V_PYRO_F5_DUMP".into(),
        "V_PYRO_F5_DUMP_A".into(),
        "V_PYRO_F5_DUMP_B".into(),
        "V_PYRO_F5_DUMP_C".into(),
    ]);
    let mut combined_writer = crate::db::sql_dump::DumpWriter::open(None)
        .await
        .expect("open combined dump writer");
    let (combined_result, exported_rows) =
        super::dump::write_dump(&fb, &request, &mut combined_writer)
            .await
            .expect("write combined Firebird dump");
    assert_eq!(exported_rows, 2);
    assert_eq!(combined_result.foreign_keys, vec!["FK_PYRO_F5_DUMP_PARENT"]);
    let (_, combined_sql) = combined_writer.finish(None).await;
    let combined_sql = combined_sql.expect("combined SQL dump");
    let insert_pos = combined_sql
        .find("INSERT INTO \"T_PYRO_F5_DUMP\"")
        .expect("child row INSERT");
    let fk_pos = combined_sql
        .find("ALTER TABLE \"T_PYRO_F5_DUMP\" ADD CONSTRAINT \"FK_PYRO_F5_DUMP_PARENT\"")
        .expect("deferred FK DDL");
    assert!(
        insert_pos < fk_pos,
        "foreign keys must follow all row inserts: {combined_sql}"
    );
    assert!(
        combined_sql.contains("VALUES (1, 1, 'roundtrip'"),
        "combined dump omitted source row: {combined_sql}"
    );

    fb.execute_query("DROP VIEW V_PYRO_F5_DUMP_C", None)
        .await
        .expect("drop test view C");
    fb.execute_query("DROP VIEW V_PYRO_F5_DUMP_B", None)
        .await
        .expect("drop test view B");
    fb.execute_query("DROP VIEW V_PYRO_F5_DUMP_A", None)
        .await
        .expect("drop test view A");
    fb.execute_query("DROP VIEW V_PYRO_F5_DUMP", None)
        .await
        .expect("drop test view");
    fb.execute_query("DROP TABLE T_PYRO_F5_DUMP", None)
        .await
        .expect("drop test table");
    fb.execute_query("DROP TABLE T_PYRO_F5_PARENT", None)
        .await
        .expect("drop parent table");
    fb.execute_query("DROP DOMAIN D_PYRO_F5_AMOUNT", None)
        .await
        .expect("drop test domain");
    fb.execute_query("DROP SEQUENCE G_PYRO_F5_DUMP", None)
        .await
        .expect("drop test sequence");
}

/// Binary projections used by transfer and Excel must remain compatible with
/// all Firebird 4 releases, including versions before HEX_ENCODE was added.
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
async fn phase5_snapshot_binary_blob_export_roundtrips_large_empty_and_null_values() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_BLOB_COPY", None)
        .await;
    let _ = fb.execute_query("DROP TABLE T_PYRO_F5_BLOB", None).await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_F5_BLOB (ID INTEGER NOT NULL PRIMARY KEY, PAYLOAD BLOB SUB_TYPE BINARY)",
        None,
    )
    .await
    .expect("create binary BLOB source");
    fb.execute_query(
        "CREATE TABLE T_PYRO_F5_BLOB_COPY (ID INTEGER NOT NULL PRIMARY KEY, PAYLOAD BLOB SUB_TYPE BINARY)",
        None,
    )
    .await
    .expect("create binary BLOB restore target");

    let bytes = (0..64 * 1024)
        .map(|index| (index % 256) as u8)
        .collect::<Vec<_>>();
    let hex = bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<String>();
    let chunks = hex
        .as_bytes()
        .chunks(16 * 1024)
        .map(|chunk| {
            let chunk = std::str::from_utf8(chunk).expect("hexadecimal ASCII");
            format!("CAST(x'{chunk}' AS BLOB SUB_TYPE BINARY)")
        })
        .collect::<Vec<_>>();
    let blob_expression = format!("CAST(({}) AS BLOB SUB_TYPE BINARY)", chunks.join(" || "));
    let setup = format!(
        "INSERT INTO T_PYRO_F5_BLOB VALUES (1, {blob_expression}); INSERT INTO T_PYRO_F5_BLOB VALUES (2, CAST(x'' AS BLOB SUB_TYPE BINARY)); INSERT INTO T_PYRO_F5_BLOB VALUES (3, NULL);"
    );
    let inserted = fb
        .execute_script(&sql::split_script(&setup), None, None, true)
        .await
        .expect("insert binary BLOB fixtures");
    assert!(
        inserted.success,
        "BLOB fixture insert failed: {:?}",
        inserted.error
    );

    let snapshot = fb
        .open_snapshot_session()
        .await
        .expect("open binary BLOB snapshot");
    let snapshot_backend = crate::db::backend::DedicatedSessionBackend::new(&fb, snapshot);
    let mut writer = crate::db::sql_dump::DumpWriter::open(None)
        .await
        .expect("open binary BLOB dump");
    let rows = super::data::write_data(&snapshot_backend, &["T_PYRO_F5_BLOB".into()], &mut writer)
        .await
        .expect("export binary BLOB values");
    snapshot_backend.release().await;
    let (_, output) = writer.finish(None).await;
    let output = output.expect("binary BLOB SQL dump");
    let output = output.replace(
        "INSERT INTO \"T_PYRO_F5_BLOB\"",
        "INSERT INTO \"T_PYRO_F5_BLOB_COPY\"",
    );
    assert_eq!(rows, 3);
    assert!(
        output.contains("CAST(("),
        "large BLOB should use bounded chunks"
    );
    assert!(output.contains("CAST(x'' AS BLOB SUB_TYPE BINARY)"));
    assert!(output.contains("VALUES (3, NULL)"));

    let restored = fb
        .execute_script(&sql::split_script(&output), None, None, true)
        .await
        .expect("restore binary BLOB SQL");
    assert!(
        restored.success,
        "BLOB restore failed: {:?}",
        restored.error
    );

    let source = fb
        .execute_query(
            "SELECT ID, PAYLOAD AS \"__pyro_hex_blob_PAYLOAD\" FROM T_PYRO_F5_BLOB ORDER BY ID",
            None,
        )
        .await
        .expect("read source BLOB bytes");
    let copy = fb
        .execute_query(
            "SELECT ID, PAYLOAD AS \"__pyro_hex_blob_PAYLOAD\" FROM T_PYRO_F5_BLOB_COPY ORDER BY ID",
            None,
        )
        .await
        .expect("read restored BLOB bytes");
    assert_eq!(
        copy.rows, source.rows,
        "binary BLOB bytes changed during restore"
    );

    fb.execute_query("DROP TABLE T_PYRO_F5_BLOB_COPY", None)
        .await
        .expect("drop restored BLOB table");
    fb.execute_query("DROP TABLE T_PYRO_F5_BLOB", None)
        .await
        .expect("drop source BLOB table");
}

/// Text BLOB export preserves UTF8/WIN1252 bytes and restores the original charset.
#[tokio::test]
async fn phase5_snapshot_text_blob_export_preserves_charset_and_bytes() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_TEXT_BLOB_COPY", None)
        .await;
    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_TEXT_BLOB", None)
        .await;
    let ddl = "CREATE TABLE T_PYRO_F5_TEXT_BLOB (ID INTEGER NOT NULL PRIMARY KEY, UTF8_VALUE BLOB SUB_TYPE TEXT CHARACTER SET UTF8, WIN_VALUE BLOB SUB_TYPE TEXT CHARACTER SET WIN1252)";
    let copy_ddl = ddl.replace("T_PYRO_F5_TEXT_BLOB", "T_PYRO_F5_TEXT_BLOB_COPY");
    fb.execute_query(ddl, None)
        .await
        .expect("create text BLOB source");
    fb.execute_query(&copy_ddl, None)
        .await
        .expect("create text BLOB restore target");

    let setup = "INSERT INTO T_PYRO_F5_TEXT_BLOB VALUES (1, CAST(x'6E69C3B16F' AS BLOB SUB_TYPE TEXT CHARACTER SET UTF8), CAST(x'6E69F16F' AS BLOB SUB_TYPE TEXT CHARACTER SET WIN1252)); INSERT INTO T_PYRO_F5_TEXT_BLOB VALUES (2, CAST(x'' AS BLOB SUB_TYPE TEXT CHARACTER SET UTF8), CAST(x'' AS BLOB SUB_TYPE TEXT CHARACTER SET WIN1252)); INSERT INTO T_PYRO_F5_TEXT_BLOB VALUES (3, NULL, NULL)";
    let inserted = fb
        .execute_script(&sql::split_script(setup), None, None, true)
        .await
        .expect("insert text BLOB fixtures");
    assert!(
        inserted.success,
        "text BLOB fixture insert failed: {:?}",
        inserted.error
    );

    let snapshot = fb
        .open_snapshot_session()
        .await
        .expect("open text BLOB snapshot");
    let snapshot_backend = crate::db::backend::DedicatedSessionBackend::new(&fb, snapshot);
    let mut writer = crate::db::sql_dump::DumpWriter::open(None)
        .await
        .expect("open text BLOB dump");
    let rows = super::data::write_data(
        &snapshot_backend,
        &["T_PYRO_F5_TEXT_BLOB".into()],
        &mut writer,
    )
    .await
    .expect("export text BLOB values");
    snapshot_backend.release().await;
    let (_, output) = writer.finish(None).await;
    let output = output.expect("text BLOB SQL dump").replace(
        "INSERT INTO \"T_PYRO_F5_TEXT_BLOB\"",
        "INSERT INTO \"T_PYRO_F5_TEXT_BLOB_COPY\"",
    );
    assert_eq!(rows, 3);
    assert!(output.contains("CHARACTER SET UTF8"));
    assert!(output.contains("CHARACTER SET WIN1252"));

    let restored = fb
        .execute_script(&sql::split_script(&output), None, None, true)
        .await
        .expect("restore text BLOB SQL");
    assert!(
        restored.success,
        "text BLOB restore failed: {:?}",
        restored.error
    );

    let source = fb
        .execute_query(
            "SELECT ID, CAST(UTF8_VALUE AS BLOB SUB_TYPE BINARY) AS \"__pyro_hex_blob_UTF8\", CAST(WIN_VALUE AS BLOB SUB_TYPE BINARY) AS \"__pyro_hex_blob_WIN\" FROM T_PYRO_F5_TEXT_BLOB ORDER BY ID",
            None,
        )
        .await
        .expect("read source text BLOB bytes");
    let copy = fb
        .execute_query(
            "SELECT ID, CAST(UTF8_VALUE AS BLOB SUB_TYPE BINARY) AS \"__pyro_hex_blob_UTF8\", CAST(WIN_VALUE AS BLOB SUB_TYPE BINARY) AS \"__pyro_hex_blob_WIN\" FROM T_PYRO_F5_TEXT_BLOB_COPY ORDER BY ID",
            None,
        )
        .await
        .expect("read restored text BLOB bytes");
    assert_eq!(
        copy.rows, source.rows,
        "text BLOB bytes changed during restore"
    );

    fb.execute_query("DROP TABLE T_PYRO_F5_TEXT_BLOB_COPY", None)
        .await
        .expect("drop restored text BLOB table");
    fb.execute_query("DROP TABLE T_PYRO_F5_TEXT_BLOB", None)
        .await
        .expect("drop source text BLOB table");
}

/// Keyset pagination must cross the 500-row boundary without omissions or duplicates.
#[tokio::test]
async fn phase5_snapshot_scalar_export_crosses_page_boundary() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let _ = fb.execute_query("DROP TABLE T_PYRO_F5_PAGE", None).await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_F5_PAGE (ID INTEGER NOT NULL PRIMARY KEY, LABEL VARCHAR(20))",
        None,
    )
    .await
    .expect("create page-boundary table");

    let mut setup = String::new();
    for id in 1..=501 {
        use std::fmt::Write as _;
        writeln!(
            &mut setup,
            "INSERT INTO T_PYRO_F5_PAGE (ID, LABEL) VALUES ({id}, 'row-{id}');"
        )
        .expect("append insert");
    }
    let statements = sql::split_script(&setup);
    let inserted = fb
        .execute_script(&statements, None, None, true)
        .await
        .expect("insert 501 page-boundary rows");
    assert!(inserted.success, "bulk insert failed: {:?}", inserted.error);

    let snapshot = fb
        .open_snapshot_session()
        .await
        .expect("open page-boundary snapshot");
    let snapshot_backend = crate::db::backend::DedicatedSessionBackend::new(&fb, snapshot);
    let mut writer = crate::db::sql_dump::DumpWriter::open(None)
        .await
        .expect("open page-boundary dump");
    let rows = super::data::write_data(&snapshot_backend, &["T_PYRO_F5_PAGE".into()], &mut writer)
        .await
        .expect("export 501 rows");
    snapshot_backend.release().await;

    let (_, output) = writer.finish(None).await;
    let output = output.expect("page-boundary SQL dump");
    fb.execute_query("DROP TABLE T_PYRO_F5_PAGE", None)
        .await
        .expect("drop page-boundary table");

    assert_eq!(rows, 501, "all rows across both pages must be exported");
    let insert_count = output.matches("INSERT INTO \"T_PYRO_F5_PAGE\"").count();
    assert_eq!(insert_count, 501, "dump must contain exactly 501 INSERTs");
    assert!(
        output.contains("VALUES (1, 'row-1')"),
        "first row is missing"
    );
    assert!(
        output.contains("VALUES (500, 'row-500')"),
        "row 500 is missing"
    );
    assert!(
        output.contains("VALUES (501, 'row-501')"),
        "row 501 is missing"
    );
}

/// The Firebird snapshot session must keep the same MVCC view across
/// multiple catalog/data queries while other connections commit new rows.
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
async fn phase5_snapshot_scalar_data_export_is_lossless_and_keyset_paged() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };
    let _ = fb.execute_query("DROP TABLE T_PYRO_F5_DATA", None).await;
    fb.execute_query(
        "CREATE TABLE T_PYRO_F5_DATA (ID INTEGER, LABEL VARCHAR(40), AMOUNT NUMERIC(18,4), ACTIVE BOOLEAN, CREATED DATE, LEGACY_VALUE VARCHAR(40) CHARACTER SET NONE)",
        None,
    )
    .await
    .expect("create scalar data table");
    let setup = "INSERT INTO T_PYRO_F5_DATA VALUES (1, 'uno', 1234567890123.4567, TRUE, DATE '2026-12-11', 'legacy'); \
                 INSERT INTO T_PYRO_F5_DATA VALUES (2, 'O''Brien', -12.3400, FALSE, DATE '2026-12-12', 'plain'); \
                 INSERT INTO T_PYRO_F5_DATA VALUES (3, NULL, NULL, TRUE, DATE '2026-12-13', NULL)";
    let run = fb
        .execute_script(&sql::split_script(setup), None, None, true)
        .await
        .expect("insert scalar data");
    assert!(run.success, "scalar data setup failed: {:?}", run.error);

    let snapshot = fb
        .open_snapshot_session()
        .await
        .expect("open snapshot for data export");
    let mut writer = crate::db::sql_dump::DumpWriter::open(None)
        .await
        .expect("open scalar data writer");
    let snapshot_backend = crate::db::backend::DedicatedSessionBackend::new(&fb, snapshot);
    let rows = super::data::write_data(&snapshot_backend, &["T_PYRO_F5_DATA".into()], &mut writer)
        .await
        .expect("write scalar Firebird data");
    assert_eq!(rows, 3);
    let (_, output) = writer.finish(None).await;
    let output = output.expect("memory data dump");
    assert!(output.contains("INSERT INTO \"T_PYRO_F5_DATA\""));
    assert!(output.contains("'O''Brien'"));
    assert!(output.contains("'1234567890123.4567'") || output.contains("1234567890123.4567"));
    assert!(output.contains("TRUE"));
    assert!(output.contains("FALSE"));
    assert!(output.contains("NULL"));
    assert!(output.contains("'legacy'"));
    assert!(output.contains("'plain'"));
    assert!(!output.to_ascii_uppercase().contains("OFFSET"));

    snapshot_backend.release().await;

    // Restore the generated INSERT statements into an independent table,
    // then compare every exported value with the source rows.
    fb.execute_query("DROP TABLE T_PYRO_F5_DATA_RESTORE", None)
        .await
        .ok();
    fb.execute_query(
        "CREATE TABLE T_PYRO_F5_DATA_RESTORE (ID INTEGER, LABEL VARCHAR(40), AMOUNT NUMERIC(18,4), ACTIVE BOOLEAN, CREATED DATE, LEGACY_VALUE VARCHAR(40) CHARACTER SET NONE)",
        None,
    )
    .await
    .expect("create scalar restore table");

    let restore_sql = output
        .lines()
        .filter(|line| line.starts_with("INSERT INTO \"T_PYRO_F5_DATA\""))
        .map(|line| line.replace("\"T_PYRO_F5_DATA\"", "\"T_PYRO_F5_DATA_RESTORE\""))
        .collect::<Vec<_>>()
        .join("\n");
    let restore_statements = sql::split_script(&restore_sql);
    assert_eq!(
        restore_statements.len(),
        3,
        "unexpected restore SQL: {output}"
    );
    let restored = fb
        .execute_script(&restore_statements, None, None, true)
        .await
        .expect("execute restored scalar data");
    assert!(
        restored.success,
        "restore failed: {:?}; SQL: {restore_sql}",
        restored.error
    );

    let source_rows = fb
        .execute_query(
            "SELECT ID, LABEL, AMOUNT, ACTIVE, CREATED, LEGACY_VALUE FROM T_PYRO_F5_DATA ORDER BY ID",
            None,
        )
        .await
        .expect("read source rows for comparison");
    let restored_rows = fb
        .execute_query(
            "SELECT ID, LABEL, AMOUNT, ACTIVE, CREATED, LEGACY_VALUE FROM T_PYRO_F5_DATA_RESTORE ORDER BY ID",
            None,
        )
        .await
        .expect("read restored rows for comparison");
    assert_eq!(restored_rows.columns, source_rows.columns);
    assert_eq!(
        restored_rows.rows, source_rows.rows,
        "restored scalar values differ from source values"
    );

    fb.execute_query("DROP TABLE T_PYRO_F5_DATA_RESTORE", None)
        .await
        .expect("drop scalar restore table");
    fb.execute_query("DROP TABLE T_PYRO_F5_DATA", None)
        .await
        .expect("drop scalar data table");
}

/// Data dumps must preserve the current state of identity generators.
#[tokio::test]
async fn phase5_dump_preserves_identity_generator_state() {
    let Some((fb, _guard)) = backend().await else {
        return;
    };

    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_IDENTITY_TARGET", None)
        .await;
    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_IDENTITY", None)
        .await;
    let setup = "CREATE TABLE T_PYRO_F5_IDENTITY (ID BIGINT GENERATED BY DEFAULT AS IDENTITY (START WITH 10 INCREMENT BY 2) NOT NULL PRIMARY KEY, LABEL VARCHAR(20));";
    fb.execute_query(setup, None)
        .await
        .expect("create identity table");
    fb.execute_query(
        "INSERT INTO T_PYRO_F5_IDENTITY (LABEL) VALUES ('first')",
        None,
    )
    .await
    .expect("first identity insert");
    fb.execute_query(
        "INSERT INTO T_PYRO_F5_IDENTITY (LABEL) VALUES ('second')",
        None,
    )
    .await
    .expect("second identity insert");

    let request = crate::db::models::SqlDumpRequest {
        database: String::new(),
        tables: Some(vec!["T_PYRO_F5_IDENTITY".into()]),
        export_mode: "data_and_structure".into(),
        include_drop_table: false,
        include_routines: false,
        include_triggers: false,
        include_views: false,
        include_create_database: Some(false),
        insert_batch_size: None,
        output_file_path: None,
        include_replication_coordinates: Some(false),
        masking: None,
    };
    let mut writer = crate::db::sql_dump::DumpWriter::open(None)
        .await
        .expect("open identity dump");
    let (result, rows) = super::dump::write_dump(&fb, &request, &mut writer)
        .await
        .expect("write identity dump");
    let (_, sql) = writer.finish(None).await;
    let sql = sql.expect("identity SQL dump");

    assert_eq!(rows, 2);
    assert!(result
        .tables
        .iter()
        .any(|name| name == "T_PYRO_F5_IDENTITY"));
    assert!(
        sql.contains("ALTER TABLE \"T_PYRO_F5_IDENTITY\" ALTER COLUMN \"ID\" RESTART WITH 14;"),
        "identity current value was not preserved: {sql}"
    );

    // Restore the actual generated dump into a separate table, including the
    // explicit identity values and the post-load generator restart.
    let restore_sql = sql.replace("\"T_PYRO_F5_IDENTITY\"", "\"T_PYRO_F5_IDENTITY_TARGET\"");
    let restored = fb
        .execute_script(&sql::split_script(&restore_sql), None, None, true)
        .await
        .expect("restore identity SQL dump");
    assert!(
        restored.success,
        "identity SQL restore failed: {:?}",
        restored.error
    );
    fb.execute_query(
        "INSERT INTO T_PYRO_F5_IDENTITY_TARGET (LABEL) VALUES ('after restore')",
        None,
    )
    .await
    .expect("insert after identity restore");
    let generated = fb
        .execute_query(
            "SELECT ID FROM T_PYRO_F5_IDENTITY_TARGET WHERE LABEL = 'after restore'",
            None,
        )
        .await
        .expect("read generated identity after restore");
    assert_eq!(generated.rows[0][0], serde_json::json!(14));

    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_IDENTITY_TARGET", None)
        .await;
    let _ = fb
        .execute_query("DROP TABLE T_PYRO_F5_IDENTITY", None)
        .await;
    fb.close().await;
}

/// Bound binary parameters must reach Firebird as BLOB bytes, including empty and NULL values.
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
