//! Integration tests against a real server. They run only when
//! `PYRO_TEST_ORACLE_URL` is set (CI sets it for its Oracle services), e.g.
//! `PYRO_TEST_ORACLE_URL=pyro/PyroPass1@localhost:1521/FREEPDB1 cargo test oracle`.
//! Each test works on its own tables, so they can run in parallel.

use futures_util::StreamExt;
use serde_json::{json, Value};

use super::backend::OracleBackend;
use super::connect;
use crate::db::backend::{DatabaseBackend, RowStreamItem};
use crate::db::engine::DbEngine;
use crate::db::introspect::SchemaIntrospector;
use crate::db::models::{
    CellUpdateRequest, ConnectionConfig, DeleteRowRequest, PrimaryKeyCondition,
};

pub(crate) fn test_config(read_only: bool) -> Option<ConnectionConfig> {
    config_from_url(&std::env::var("PYRO_TEST_ORACLE_URL").ok()?, read_only)
}

/// `user/password@host:port/service`.
fn config_from_url(url: &str, read_only: bool) -> Option<ConnectionConfig> {
    let (credentials, address) = url.split_once('@')?;
    let (user, password) = credentials.split_once('/')?;
    let (host_port, service) = address.split_once('/')?;
    let (host, port) = host_port.split_once(':').unwrap_or((host_port, "1521"));
    Some(ConnectionConfig {
        engine: DbEngine::Oracle,
        file_path: None,
        host: host.into(),
        port: port.parse().ok()?,
        user: user.into(),
        password: Some(password.into()),
        credential_id: None,
        database: Some(service.into()),
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only,
        role: None,
        legacy_charset: None,
    })
}

async fn backend_with(read_only: bool) -> Option<OracleBackend> {
    let Some(config) = test_config(read_only) else {
        eprintln!("PYRO_TEST_ORACLE_URL no definida: se omite la prueba de Oracle");
        return None;
    };
    let (backend, info) = connect::open_backend(&config)
        .await
        .expect("no se pudo conectar a PYRO_TEST_ORACLE_URL");
    assert!(info.version.starts_with("Oracle "), "{}", info.version);
    assert_eq!(info.current_user, config.user.to_ascii_uppercase());
    Some(backend)
}

async fn backend() -> Option<OracleBackend> {
    backend_with(false).await
}

async fn run(backend: &OracleBackend, sql: &str) -> crate::db::models::QueryExecutionResult {
    backend
        .execute_query(sql, None)
        .await
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

async fn drop_table(backend: &OracleBackend, table: &str) {
    run(
        backend,
        &format!(
            "BEGIN EXECUTE IMMEDIATE 'DROP TABLE {table} CASCADE CONSTRAINTS PURGE'; \
             EXCEPTION WHEN OTHERS THEN IF SQLCODE != -942 THEN RAISE; END IF; END;"
        ),
    )
    .await;
}

async fn major_version(backend: &OracleBackend) -> u32 {
    let info = backend
        .server_info(std::time::Instant::now())
        .await
        .unwrap();
    connect::major_version(info.version.trim_start_matches("Oracle ")).unwrap_or(0)
}

#[tokio::test]
async fn reads_every_type_for_the_grid() {
    let Some(backend) = backend().await else {
        return;
    };
    drop_table(&backend, "PYRO_T_TYPES").await;
    run(
        &backend,
        "CREATE TABLE pyro_t_types (id NUMBER(10) PRIMARY KEY, big NUMBER(38,10), \
         n NUMBER, bd BINARY_DOUBLE, d DATE, ts TIMESTAMP(6), tz TIMESTAMP WITH TIME ZONE, \
         ids INTERVAL DAY TO SECOND, iym INTERVAL YEAR TO MONTH, r RAW(8), c CLOB, b BLOB, \
         nv NVARCHAR2(20), v VARCHAR2(20), x XMLTYPE)",
    )
    .await;
    let insert = run(
        &backend,
        "INSERT INTO pyro_t_types VALUES (1, 1234567890123456789012345678.0123456789, 3.5, 1.5, \
         TO_DATE('2026-12-08 13:45:10', 'YYYY-MM-DD HH24:MI:SS'), \
         TIMESTAMP '2026-12-08 13:45:10.123456', TIMESTAMP '2026-12-08 13:45:10 -06:00', \
         INTERVAL '3 04:05:06' DAY TO SECOND, INTERVAL '2-3' YEAR TO MONTH, HEXTORAW('DEADBEEF'), \
         'clob ñ', HEXTORAW('CAFE'), N'日本', '', XMLTYPE('<r a=\"1\"/>'))",
    )
    .await;
    assert_eq!(insert.affected_rows, 1);

    let select_list = backend
        .engine()
        .introspector()
        .browse_select_list(&backend, "", "PYRO_T_TYPES")
        .await
        .unwrap();
    assert!(select_list.contains("XMLSERIALIZE"), "{select_list}");
    let result = run(&backend, &format!("SELECT {select_list} FROM pyro_t_types")).await;
    assert_eq!(result.columns[0], "ID");
    let row = &result.rows[0];
    assert_eq!(row[0], json!(1));
    assert_eq!(row[1], json!("1234567890123456789012345678.0123456789"));
    // Exact decimals stay text; JavaScript would round them.
    assert_eq!(row[2], json!("3.5"));
    assert_eq!(row[4], json!("2026-12-08 13:45:10"));
    assert_eq!(row[5], json!("2026-12-08 13:45:10.123456"));
    // TIMESTAMP WITH TIME ZONE keeps the offset it was stored with.
    assert_eq!(row[6], json!("2026-12-08 13:45:10.0 -06:00"));
    assert_eq!(row[9], json!("DEADBEEF"));
    assert_eq!(row[10], json!("clob ñ"));
    assert_eq!(row[12], json!("日本"));
    // Oracle stores the empty string as NULL.
    assert_eq!(row[13], Value::Null);
    assert!(row[14].as_str().unwrap_or("").contains("<r a=\"1\"/>"));
    // The grid text of a TIMESTAMP WITH TIME ZONE and a RAW works as a key.
    backend
        .update_cell(&CellUpdateRequest {
            database: String::new(),
            table: "PYRO_T_TYPES".into(),
            primary_keys: vec![
                PrimaryKeyCondition {
                    column: "TZ".into(),
                    value: row[6].clone(),
                },
                PrimaryKeyCondition {
                    column: "R".into(),
                    value: row[9].clone(),
                },
            ],
            column_name: "V".into(),
            new_value: json!("tz"),
            primary_key_column: None,
            primary_key_value: None,
        })
        .await
        .unwrap();
    let edited = run(&backend, "SELECT v FROM pyro_t_types").await;
    assert_eq!(edited.rows[0][0], json!("tz"));
    drop_table(&backend, "PYRO_T_TYPES").await;
}

#[tokio::test]
async fn editor_statements_commit_and_report_output() {
    let Some(backend) = backend().await else {
        return;
    };
    drop_table(&backend, "PYRO_T_EDITOR").await;
    let script: Vec<String> = crate::db::restore::split_sql_statements_for_engine(
        "CREATE TABLE pyro_t_editor (id NUMBER PRIMARY KEY, name VARCHAR2(30));\n\
         INSERT INTO pyro_t_editor VALUES (1, 'uno;');\n\
         BEGIN\n  DBMS_OUTPUT.PUT_LINE('hola desde PL/SQL');\nEND;\n/\n\
         CREATE OR REPLACE PROCEDURE pyro_p_broken AS BEGIN nope; END;\n/\n\
         SELECT name FROM pyro_t_editor;",
        DbEngine::Oracle,
    );
    assert_eq!(script.len(), 5, "{script:?}");
    let result = backend
        .execute_script(&script, None, None, false)
        .await
        .unwrap();
    assert!(result.success, "{:?}", result.error);
    assert!(result.statements[2].message.contains("hola desde PL/SQL"));
    let warning = result.statements[3].warning.clone().unwrap_or_default();
    assert!(
        warning.contains("PLS-") || warning.contains("compil"),
        "{warning}"
    );
    assert_eq!(result.statements[4].rows, vec![vec![json!("uno;")]]);

    // Committed: another session sees the row.
    let other = backend_with(false).await.unwrap();
    let count = run(&other, "SELECT COUNT(*) FROM pyro_t_editor").await;
    assert_eq!(count.rows[0][0], json!(1));

    // A script with its own ROLLBACK is not committed statement by statement.
    let script = vec![
        "INSERT INTO pyro_t_editor VALUES (2, 'dos')".to_string(),
        "ROLLBACK".to_string(),
        "INSERT INTO pyro_t_editor VALUES (3, 'tres');".to_string(),
        "COMMIT".to_string(),
    ];
    assert!(
        backend
            .execute_script(&script, None, None, true)
            .await
            .unwrap()
            .success
    );
    let ids = run(&backend, "SELECT id FROM pyro_t_editor ORDER BY id").await;
    assert_eq!(ids.rows, vec![vec![json!(1)], vec![json!(3)]]);

    // Errors keep the connection usable and carry the ORA- code.
    let error = backend
        .execute_query("SELECT * FROM pyro_no_such_table", None)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("ORA-00942"), "{error}");
    run(&backend, "SELECT 1 FROM dual").await;

    run(&backend, "DROP PROCEDURE pyro_p_broken").await;
    drop_table(&backend, "PYRO_T_EDITOR").await;
    other.close().await;
}

#[tokio::test]
async fn interactive_results_are_limited() {
    let Some(backend) = backend().await else {
        return;
    };
    let result = run(
        &backend,
        "SELECT LEVEL AS n FROM dual CONNECT BY LEVEL <= 6000",
    )
    .await;
    assert_eq!(
        result.rows.len(),
        crate::db::query::DEFAULT_MAX_INTERACTIVE_ROWS
    );
    assert!(result.message.contains("5000"));

    let mut stream = backend
        .stream_rows("SELECT LEVEL AS n FROM dual CONNECT BY LEVEL <= 6000", None)
        .await
        .unwrap();
    let mut rows = 0;
    while let Some(item) = stream.next().await {
        match item.unwrap() {
            RowStreamItem::Columns(columns) => assert_eq!(columns, vec!["N"]),
            RowStreamItem::Row(_) => rows += 1,
        }
    }
    assert_eq!(rows, 6000);
}

#[tokio::test]
async fn introspects_a_schema() {
    let Some(backend) = backend().await else {
        return;
    };
    drop_table(&backend, "PYRO_T_CHILD").await;
    drop_table(&backend, "PYRO_T_PARENT").await;
    for sql in [
        "CREATE TABLE pyro_t_parent (id NUMBER(10) GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
         code VARCHAR2(10 CHAR) NOT NULL UNIQUE, amount NUMBER(12,2) DEFAULT 0, notes CLOB)",
        "COMMENT ON TABLE pyro_t_parent IS 'Padres'",
        "COMMENT ON COLUMN pyro_t_parent.code IS 'Código'",
        "CREATE TABLE pyro_t_child (id NUMBER PRIMARY KEY, parent_id NUMBER(10) \
         REFERENCES pyro_t_parent (id) ON DELETE CASCADE, created DATE DEFAULT SYSDATE)",
        "CREATE INDEX pyro_i_child_parent ON pyro_t_child (parent_id, created)",
        "CREATE OR REPLACE TRIGGER pyro_tr_child BEFORE INSERT ON pyro_t_child FOR EACH ROW \
         BEGIN :NEW.created := SYSDATE; END;",
    ] {
        run(&backend, sql).await;
    }
    let introspector = backend.engine().introspector();
    let schema = backend
        .server_info(std::time::Instant::now())
        .await
        .unwrap();
    let schema = schema.current_database.unwrap();

    let schemas = introspector.list_databases(&backend).await.unwrap();
    assert!(schemas.iter().any(|s| s.name == schema), "{schemas:?}");
    assert!(!schemas.iter().any(|s| s.name == "SYS"));

    let tables = introspector.list_tables(&backend, &schema).await.unwrap();
    let parent = tables.iter().find(|t| t.name == "PYRO_T_PARENT").unwrap();
    assert_eq!(parent.comment.as_deref(), Some("Padres"));

    let columns = introspector
        .table_columns(&backend, &schema, "PYRO_T_PARENT")
        .await
        .unwrap();
    assert_eq!(columns[0].column_key, "PRI");
    assert!(columns[0].extra.contains("IDENTITY"));
    assert_eq!(columns[1].column_type, "VARCHAR2(10 CHAR)");
    assert_eq!(columns[1].column_key, "UNI");
    assert_eq!(columns[1].comment, "Código");
    assert!(!columns[1].is_nullable);
    assert_eq!(columns[2].column_type, "NUMBER(12,2)");
    assert_eq!(columns[2].column_default.as_deref(), Some("0"));

    let pk = introspector
        .primary_key(&backend, &schema, "PYRO_T_PARENT")
        .await
        .unwrap();
    assert_eq!(pk.columns, vec!["ID"]);

    let indexes = introspector
        .list_indexes(&backend, &schema, "PYRO_T_CHILD")
        .await
        .unwrap();
    let index = indexes
        .iter()
        .find(|i| i.key_name == "PYRO_I_CHILD_PARENT")
        .unwrap();
    assert_eq!(index.columns.len(), 2);
    assert!(indexes[0].is_primary);

    let keys = introspector.foreign_keys(&backend, &schema).await.unwrap();
    let fk = &keys["PYRO_T_CHILD"][0];
    assert_eq!(fk.referenced_table, "PYRO_T_PARENT");
    assert_eq!(fk.delete_rule, "CASCADE");

    let triggers = introspector
        .list_triggers(&backend, &schema, Some("PYRO_T_CHILD"))
        .await
        .unwrap();
    assert_eq!(triggers[0].timing, "BEFORE");
    let detail = introspector
        .trigger_definition(&backend, &schema, "PYRO_TR_CHILD", None)
        .await
        .unwrap();
    assert!(
        detail.ddl.starts_with("CREATE OR REPLACE TRIGGER"),
        "{}",
        detail.ddl
    );

    let completion = introspector
        .completion_schema(&backend, &schema)
        .await
        .unwrap();
    assert_eq!(
        completion["PYRO_T_CHILD"],
        vec!["ID", "PARENT_ID", "CREATED"]
    );
    run(
        &backend,
        "CREATE OR REPLACE SYNONYM pyro_s_child FOR pyro_t_child",
    )
    .await;
    let completion = introspector
        .completion_schema(&backend, &schema)
        .await
        .unwrap();
    assert_eq!(
        completion["PYRO_S_CHILD"],
        vec!["ID", "PARENT_ID", "CREATED"]
    );
    run(&backend, "DROP SYNONYM pyro_s_child").await;

    let storage = introspector
        .table_storage(&backend, &schema, "PYRO_T_PARENT")
        .await
        .unwrap();
    assert!(storage.ddl.contains("CREATE TABLE"), "{}", storage.ddl);
    assert!(!storage.ddl.contains("TABLESPACE"), "{}", storage.ddl);

    drop_table(&backend, "PYRO_T_CHILD").await;
    drop_table(&backend, "PYRO_T_PARENT").await;
}

#[tokio::test]
async fn grid_edits_touch_exactly_one_row() {
    let Some(backend) = backend().await else {
        return;
    };
    drop_table(&backend, "PYRO_T_EDIT").await;
    run(
        &backend,
        "CREATE TABLE pyro_t_edit (d DATE, ts TIMESTAMP, name VARCHAR2(20), notes CLOB)",
    )
    .await;
    run(
        &backend,
        "INSERT INTO pyro_t_edit SELECT TIMESTAMP '2026-12-08 10:00:00', \
         TIMESTAMP '2026-12-08 10:00:00.25', 'a', 'nota' FROM dual \
         UNION ALL SELECT TIMESTAMP '2026-12-09 10:00:00', TIMESTAMP '2026-12-09 10:00:00', \
         'b', 'nota' FROM dual",
    )
    .await;
    let rows = run(
        &backend,
        "SELECT d, ts, name, notes FROM pyro_t_edit ORDER BY d",
    )
    .await;
    let row = &rows.rows[0];
    // The whole row as key (table without primary key), as the grid sends it.
    let keys = |row: &Vec<Value>| {
        ["D", "TS", "NAME", "NOTES"]
            .iter()
            .zip(row)
            .map(|(column, value)| PrimaryKeyCondition {
                column: column.to_string(),
                value: value.clone(),
            })
            .collect::<Vec<_>>()
    };
    backend
        .update_cell(&CellUpdateRequest {
            database: String::new(),
            table: "PYRO_T_EDIT".into(),
            primary_keys: keys(row),
            column_name: "NAME".into(),
            new_value: json!("editado"),
            primary_key_column: None,
            primary_key_value: None,
        })
        .await
        .unwrap();
    backend
        .update_cell(&CellUpdateRequest {
            database: String::new(),
            table: "PYRO_T_EDIT".into(),
            primary_keys: vec![PrimaryKeyCondition {
                column: "NAME".into(),
                value: json!("editado"),
            }],
            column_name: "TS".into(),
            new_value: json!("2027-01-02 03:04:05.5"),
            primary_key_column: None,
            primary_key_value: None,
        })
        .await
        .unwrap();
    let names = run(&backend, "SELECT name, ts FROM pyro_t_edit ORDER BY d").await;
    assert_eq!(
        names.rows[0],
        vec![json!("editado"), json!("2027-01-02 03:04:05.5")]
    );
    assert_eq!(names.rows[1][0], json!("b"));

    // Without a primary key, ROWID narrows a key that matches both rows
    // to one of them, like LIMIT 1.
    backend
        .delete_row(&DeleteRowRequest {
            database: String::new(),
            table: "PYRO_T_EDIT".into(),
            primary_keys: vec![PrimaryKeyCondition {
                column: "NOTES".into(),
                value: json!("nota"),
            }],
        })
        .await
        .unwrap();
    let count = run(&backend, "SELECT COUNT(*) FROM pyro_t_edit").await;
    assert_eq!(count.rows[0][0], json!(1));
    // On a view (no ROWID) the same key is rolled back instead.
    run(
        &backend,
        "INSERT INTO pyro_t_edit (name, notes) VALUES ('c', 'nota')",
    )
    .await;
    run(
        &backend,
        "CREATE OR REPLACE VIEW pyro_v_edit AS SELECT * FROM pyro_t_edit",
    )
    .await;
    let error = backend
        .delete_row(&DeleteRowRequest {
            database: String::new(),
            table: "PYRO_V_EDIT".into(),
            primary_keys: vec![PrimaryKeyCondition {
                column: "NOTES".into(),
                value: json!("nota"),
            }],
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("2 filas"), "{error}");
    run(&backend, "DROP VIEW pyro_v_edit").await;
    drop_table(&backend, "PYRO_T_EDIT").await;
}

#[tokio::test]
async fn sessions_and_transactions() {
    let Some(backend) = backend().await else {
        return;
    };
    drop_table(&backend, "PYRO_T_TX").await;
    run(&backend, "CREATE TABLE pyro_t_tx (n NUMBER)").await;

    // Manual-commit session: released without COMMIT, nothing stays.
    let mut session = backend.open_pinned_session().await.unwrap();
    session
        .query("INSERT INTO pyro_t_tx VALUES (1)", None)
        .await
        .unwrap();
    let inside = session
        .query("SELECT COUNT(*) FROM pyro_t_tx", None)
        .await
        .unwrap();
    assert_eq!(inside.rows[0][0], json!(1));
    let outside = run(&backend, "SELECT COUNT(*) FROM pyro_t_tx").await;
    assert_eq!(outside.rows[0][0], json!(0));
    session.release().await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let after = run(&backend, "SELECT COUNT(*) FROM pyro_t_tx").await;
    assert_eq!(after.rows[0][0], json!(0));

    // Bound-parameter transaction.
    let mut tx = backend.begin_transaction().await.unwrap();
    let mut query = crate::db::param_query::ParamQuery::new("INSERT INTO pyro_t_tx VALUES (");
    query
        .push_bind(crate::db::param_query::SqlParam::Int(7))
        .push(")");
    assert_eq!(tx.execute(&query).await.unwrap(), 1);
    tx.rollback().await.unwrap();
    let mut tx = backend.begin_transaction().await.unwrap();
    tx.execute(&query).await.unwrap();
    tx.commit().await.unwrap();
    let after = run(&backend, "SELECT n FROM pyro_t_tx").await;
    assert_eq!(after.rows, vec![vec![json!(7)]]);

    // Batch in one transaction: a failing statement undoes the DML before it.
    let error = backend
        .execute_transaction(
            &[
                "INSERT INTO pyro_t_tx VALUES (8)".into(),
                "INSERT INTO pyro_t_tx VALUES ('x')".into(),
            ],
            None,
        )
        .await;
    assert!(error.is_err());
    let after = run(&backend, "SELECT COUNT(*) FROM pyro_t_tx").await;
    assert_eq!(after.rows[0][0], json!(1));
    drop_table(&backend, "PYRO_T_TX").await;
}

#[tokio::test]
async fn read_only_connections_reject_writes_on_the_server() {
    let Some(writer) = backend().await else {
        return;
    };
    drop_table(&writer, "PYRO_T_RO").await;
    run(&writer, "CREATE TABLE pyro_t_ro (n NUMBER)").await;
    let reader = backend_with(true).await.unwrap();
    run(&reader, "SELECT COUNT(*) FROM pyro_t_ro").await;
    let error = reader
        .execute_query("INSERT INTO pyro_t_ro VALUES (1)", None)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("ORA-01456"), "{error}");
    let count = run(&writer, "SELECT COUNT(*) FROM pyro_t_ro").await;
    assert_eq!(count.rows[0][0], json!(0));
    drop_table(&writer, "PYRO_T_RO").await;
    reader.close().await;
}

#[tokio::test]
async fn reads_23ai_types() {
    let Some(backend) = backend().await else {
        return;
    };
    if major_version(&backend).await < 23 {
        return;
    }
    let result = run(
        &backend,
        "SELECT TRUE AS b, JSON('{\"a\":[1,2]}') AS j, TO_VECTOR('[1.5,2,3]', 3, FLOAT32) AS v \
         FROM dual",
    )
    .await;
    assert_eq!(result.rows[0][0], json!(true));
    // JSON travels as text, like MariaDB JSON columns.
    assert_eq!(result.rows[0][1], json!("{\"a\":[1,2]}"));
    assert_eq!(result.rows[0][2], json!("[1.5,2,3]"));
}

#[tokio::test]
async fn pages_table_data_with_fetch_first() {
    let Some(backend) = backend().await else {
        return;
    };
    drop_table(&backend, "PYRO_T_PAGE").await;
    run(
        &backend,
        "CREATE TABLE pyro_t_page AS SELECT LEVEL AS id, 'fila ' || LEVEL AS name \
         FROM dual CONNECT BY LEVEL <= 25",
    )
    .await;
    run(&backend, "ALTER TABLE pyro_t_page ADD PRIMARY KEY (id)").await;
    let page = crate::db::table::query_table_data(
        &backend,
        crate::db::models::TableDataRequest {
            database: String::new(),
            table: "PYRO_T_PAGE".into(),
            limit: 10,
            offset: 20,
            order_by: None,
            order_dir: None,
            filter_sql: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(page.columns, vec!["ID", "NAME"]);
    assert_eq!(page.rows.len(), 5);
    assert_eq!(page.rows[0][0], json!(21));
    assert!(!page.has_more);
    let first = crate::db::table::query_table_data(
        &backend,
        crate::db::models::TableDataRequest {
            database: String::new(),
            table: "PYRO_T_PAGE".into(),
            limit: 10,
            offset: 0,
            order_by: Some("NAME".into()),
            order_dir: Some("DESC".into()),
            filter_sql: Some("ID < 15".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(first.rows.len(), 10);
    assert_eq!(first.rows[0][1], json!("fila 9"));
    assert!(first.has_more);
    drop_table(&backend, "PYRO_T_PAGE").await;
}

/// The designer's tables only: other tests create tables in the same schema.
fn designer_tables(
    mut schema: crate::db::schema_design::DesignedSchema,
) -> crate::db::schema_design::DesignedSchema {
    schema.tables.retain(|t| t.name.starts_with("PYRO_D_"));
    schema
}

#[tokio::test]
async fn schema_designer_migrates_step_by_step() {
    use crate::db::schema_design::{
        build_migration, fetch_design_schema, run_migration, DesignColumn, DesignForeignKey,
        DesignTable, SchemaMigration,
    };
    let Some(backend) = backend().await else {
        return;
    };
    for table in ["PYRO_D_ITEMS", "PYRO_D_ORDERS", "PYRO_D_CUSTOMERS"] {
        drop_table(&backend, table).await;
    }
    run(
        &backend,
        "CREATE TABLE pyro_d_customers (id NUMBER(10) GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
         name VARCHAR2(80) DEFAULT 'sin nombre' NOT NULL, note CLOB, created DATE DEFAULT SYSDATE)",
    )
    .await;
    run(
        &backend,
        "CREATE TABLE pyro_d_orders (code NUMBER(10), customer_id NUMBER(10) \
         CONSTRAINT pyro_d_orders_customer REFERENCES pyro_d_customers (id) ON DELETE CASCADE, \
         total NUMBER(10,2) DEFAULT 0)",
    )
    .await;
    run(
        &backend,
        "INSERT INTO pyro_d_customers (name) SELECT 'Ana' FROM dual UNION ALL SELECT 'Luis' FROM dual",
    )
    .await;
    run(
        &backend,
        "INSERT INTO pyro_d_orders SELECT 10, 1, 5 FROM dual UNION ALL SELECT 11, 2, 7 FROM dual",
    )
    .await;
    let schema = "PYRO";
    let fetch = || async { designer_tables(fetch_design_schema(&backend, schema).await.unwrap()) };

    let current = fetch().await;
    let customers = &current.tables[0];
    assert_eq!(customers.name, "PYRO_D_CUSTOMERS");
    let id = &customers.columns[0];
    assert!(
        id.auto_increment && id.primary_key && id.default_value.is_none(),
        "{id:?}"
    );
    assert_eq!(customers.columns[1].column_type, "VARCHAR2(80)");
    assert_eq!(
        customers.columns[1].default_value.as_deref(),
        Some("sin nombre")
    );
    assert!(!customers.columns[1].default_is_expression);
    assert_eq!(
        customers.columns[3].default_value.as_deref(),
        Some("SYSDATE")
    );
    assert!(customers.columns[3].default_is_expression);
    let orders = &current.tables[1];
    assert_eq!(orders.columns[2].default_value.as_deref(), Some("0"));
    assert_eq!(orders.foreign_keys[0].on_delete, "CASCADE");

    // Unchanged design: nothing to do, aliases included.
    let mut same = current.clone();
    same.tables[0].columns[1].column_type = "varchar2(80)".into();
    same.tables[1].columns[0].column_type = "NUMBER(10,0)".into();
    let unchanged = build_migration(schema, DbEngine::Oracle, &current, &same).unwrap();
    assert!(!unchanged.has_changes, "{}", unchanged.up_sql);

    // An existing column cannot become an identity in Oracle.
    let mut identity = current.clone();
    identity.tables[1].columns[0].auto_increment = true;
    identity.tables[1].columns[0].primary_key = true;
    identity.tables[1].columns[0].nullable = false;
    let error = build_migration(schema, DbEngine::Oracle, &current, &identity).unwrap_err();
    assert!(error.to_string().contains("identidad"), "{error}");

    let mut desired = current.clone();
    {
        let customers = &mut desired.tables[0];
        customers.columns[1].column_type = "VARCHAR2(120)".into();
        customers.columns[1].default_value = Some("anónimo".into());
        customers.columns[2].name = "NOTES".into();
        customers.columns[2].comment = "Notas".into();
        customers.columns[3].default_value = None;
        customers.columns[3].default_is_expression = false;
        customers.columns.push(DesignColumn {
            name: "active".into(),
            column_type: "NUMBER(1)".into(),
            nullable: false,
            default_value: Some("1".into()),
            comment: "Activo".into(),
            ..Default::default()
        });
        let orders = &mut desired.tables[1];
        // The keyless table gets a new identity key, numbered by Oracle.
        orders.columns.insert(
            0,
            DesignColumn {
                name: "ORDER_ID".into(),
                column_type: "NUMBER(10)".into(),
                primary_key: true,
                auto_increment: true,
                ..Default::default()
            },
        );
        orders.columns[1].nullable = false;
        // Oracle widens a NUMBER with data, but only narrows an empty one.
        orders.columns[3].default_value = Some("1".into());
        orders.foreign_keys[0].on_delete = "SET NULL".into();
        desired.tables.push(DesignTable {
            name: "pyro_d_items".into(),
            columns: vec![
                DesignColumn {
                    name: "id".into(),
                    column_type: "NUMBER(19)".into(),
                    primary_key: true,
                    auto_increment: true,
                    comment: "Clave".into(),
                    ..Default::default()
                },
                DesignColumn {
                    name: "order_code".into(),
                    column_type: "NUMBER(10)".into(),
                    nullable: true,
                    ..Default::default()
                },
                DesignColumn {
                    name: "created".into(),
                    column_type: "TIMESTAMP".into(),
                    nullable: false,
                    default_value: Some("SYSTIMESTAMP".into()),
                    default_is_expression: true,
                    ..Default::default()
                },
            ],
            foreign_keys: vec![DesignForeignKey {
                name: "PYRO_D_ITEMS_ORDER".into(),
                columns: vec!["order_code".into()],
                referenced_table: "PYRO_D_ORDERS".into(),
                referenced_columns: vec!["ORDER_ID".into()],
                on_delete: "CASCADE".into(),
                on_update: "CASCADE".into(),
                referenced_schema: None,
            }],
            ..Default::default()
        });
    }
    let migration = build_migration(schema, DbEngine::Oracle, &current, &desired).unwrap();
    assert!(
        migration.warnings.iter().any(|w| w.contains("MAYÚSCULAS")),
        "{:?}",
        migration.warnings
    );
    assert!(
        !migration.up_sql.contains("ON UPDATE"),
        "{}",
        migration.up_sql
    );
    assert!(
        !migration.up_sql.contains("ADD COLUMN"),
        "{}",
        migration.up_sql
    );
    run_migration(&backend, schema, &migration)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{}", migration.up_sql));

    let after = fetch().await;
    let mut upper = desired.clone();
    upper.tables[0].columns[4].name = "ACTIVE".into();
    let items = &mut upper.tables[2];
    items.name = "PYRO_D_ITEMS".into();
    for column in &mut items.columns {
        column.name = column.name.to_ascii_uppercase();
    }
    items.foreign_keys[0].columns = vec!["ORDER_CODE".into()];
    items.foreign_keys[0].on_update = "NO ACTION".into();
    upper.tables[1].foreign_keys[0].on_update = "NO ACTION".into();
    let redo = build_migration(schema, DbEngine::Oracle, &after, &upper).unwrap();
    assert!(!redo.has_changes, "{}", redo.up_sql);
    let customers = &after.tables[0];
    assert_eq!(customers.columns[2].name, "NOTES");
    assert_eq!(customers.columns[2].comment, "Notas");
    assert_eq!(customers.columns[4].comment, "Activo");
    let items = after
        .tables
        .iter()
        .find(|t| t.name == "PYRO_D_ITEMS")
        .unwrap();
    assert_eq!(items.columns[0].comment, "Clave");
    // Oracle numbered the existing orders.
    let ids = run(&backend, "SELECT order_id FROM pyro_d_orders ORDER BY code").await;
    assert_eq!(ids.rows, vec![vec![json!(1)], vec![json!(2)]]);

    // DOWN restores the original structure (drops the new identity column).
    let down = SchemaMigration {
        up: migration.down.clone(),
        down: migration.up.clone(),
        up_sql: migration.down_sql.clone(),
        down_sql: migration.up_sql.clone(),
        warnings: Vec::new(),
        has_changes: true,
    };
    run_migration(&backend, schema, &down)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{}", migration.down_sql));
    let restored = fetch().await;
    let back = build_migration(schema, DbEngine::Oracle, &restored, &current).unwrap();
    assert!(!back.has_changes, "{}", back.up_sql);

    // DDL is not transactional: a failing step says how far it got.
    let mut broken = current.clone();
    broken.tables[0].columns[2].name = "RENAMED".into();
    broken.tables[0].columns[1].column_type = "NUMBER".into(); // has data
    let failing = build_migration(schema, DbEngine::Oracle, &current, &broken).unwrap();
    let error = run_migration(&backend, schema, &failing).await.unwrap_err();
    assert!(
        error.to_string().contains("Ya se aplicaron 1 de"),
        "{error}"
    );

    for table in ["PYRO_D_ITEMS", "PYRO_D_ORDERS", "PYRO_D_CUSTOMERS"] {
        drop_table(&backend, table).await;
    }
}

#[tokio::test]
async fn indexes_and_table_drops() {
    use crate::db::models::CreateIndexRequest;
    let Some(backend) = backend().await else {
        return;
    };
    drop_table(&backend, "PYRO_X_CHILD").await;
    drop_table(&backend, "PYRO_X_PARENT").await;
    run(
        &backend,
        "CREATE TABLE pyro_x_parent (id NUMBER PRIMARY KEY, name VARCHAR2(20), kind CHAR(1))",
    )
    .await;
    run(
        &backend,
        "CREATE TABLE pyro_x_child (id NUMBER, parent_id NUMBER REFERENCES pyro_x_parent (id))",
    )
    .await;
    for (name, index_type, columns) in [
        ("PYRO_X_UPPER", "INDEX", vec!["UPPER(\"NAME\")".to_string()]),
        ("PYRO_X_KIND", "BITMAP", vec!["KIND".to_string()]),
    ] {
        crate::db::index::create_index(
            &backend,
            CreateIndexRequest {
                database: "PYRO".into(),
                table: "PYRO_X_PARENT".into(),
                index_name: name.into(),
                index_type: index_type.into(),
                columns,
                comment: None,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let indexes = run(
        &backend,
        "SELECT index_name, index_type FROM user_indexes \
         WHERE table_name = 'PYRO_X_PARENT' AND index_name LIKE 'PYRO_X_%' ORDER BY 1",
    )
    .await;
    assert_eq!(
        indexes.rows,
        vec![
            vec![json!("PYRO_X_KIND"), json!("BITMAP")],
            vec![json!("PYRO_X_UPPER"), json!("FUNCTION-BASED NORMAL")],
        ]
    );
    // A table other tables reference is dropped with their foreign keys.
    crate::db::table::drop_table(&backend, "PYRO", "PYRO_X_PARENT")
        .await
        .unwrap();
    let fks = run(
        &backend,
        "SELECT COUNT(*) FROM user_constraints WHERE table_name = 'PYRO_X_CHILD' AND constraint_type = 'R'",
    )
    .await;
    assert_eq!(fks.rows[0][0], json!(0));
    drop_table(&backend, "PYRO_X_CHILD").await;
}

/// The Ragnos dataset of the shared fixture, with Oracle types and names.
#[tokio::test]
async fn ragnos_specs_from_oracle_tables() {
    let Some(backend) = backend().await else {
        return;
    };
    for table in ["ORDERS", "CUSTOMERS", "PRODUCTS", "PRODUCTLINES"] {
        drop_table(&backend, table).await;
    }
    for sql in [
        "CREATE TABLE productlines (\"productLine\" VARCHAR2(50) NOT NULL PRIMARY KEY, \
         \"textDescription\" VARCHAR2(4000))",
        "CREATE TABLE products (\
           \"productCode\" VARCHAR2(15) NOT NULL PRIMARY KEY, \
           \"productName\" VARCHAR2(70) NOT NULL, \
           \"productLine\" VARCHAR2(50) NOT NULL REFERENCES productlines (\"productLine\"), \
           \"productScale\" VARCHAR2(10) NOT NULL, \
           \"productVendor\" VARCHAR2(50) NOT NULL, \
           \"productDescription\" CLOB NOT NULL, \
           \"quantityInStock\" NUMBER(5) NOT NULL, \
           \"buyPrice\" NUMBER(10,2) NOT NULL, \
           \"MSRP\" NUMBER(10,2) NOT NULL)",
        "CREATE TABLE customers (\
           id NUMBER(10) GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
           name VARCHAR2(80 CHAR) NOT NULL, \
           active NUMBER(1) DEFAULT 1 NOT NULL, \
           \"size\" VARCHAR2(6), \
           created_at TIMESTAMP DEFAULT SYSTIMESTAMP NOT NULL, \
           credit NUMBER(10,2) DEFAULT 0 NOT NULL, \
           visits NUMBER(10), \
           birthday DATE, \
           notes CLOB)",
        "COMMENT ON COLUMN customers.name IS 'Nombre del cliente'",
        "CREATE TABLE orders (\
           id NUMBER(10) GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
           customer_id NUMBER(10) NOT NULL REFERENCES customers (id))",
    ] {
        run(&backend, sql).await;
    }
    let config = test_config(false).unwrap();
    let password = config.password.clone().unwrap_or_default();
    crate::db::ragnos::tests::check_fixture_specs(
        &backend,
        "PYRO",
        &[&config.host, &config.user, &password],
    )
    .await;
    for table in ["ORDERS", "CUSTOMERS", "PRODUCTS", "PRODUCTLINES"] {
        drop_table(&backend, table).await;
    }
}

#[tokio::test]
async fn er_diagram_and_ai_context() {
    let Some(backend) = backend().await else {
        return;
    };
    drop_table(&backend, "PYRO_ER_PAYMENT").await;
    drop_table(&backend, "PYRO_ER_CUSTOMER").await;
    run(
        &backend,
        "CREATE TABLE pyro_er_customer (id NUMBER(10) PRIMARY KEY, name VARCHAR2(40))",
    )
    .await;
    run(
        &backend,
        "CREATE TABLE pyro_er_payment (id NUMBER(10) PRIMARY KEY, \
         customer_id NUMBER(10) REFERENCES pyro_er_customer (id), paid DATE NOT NULL)",
    )
    .await;
    let er = crate::db::er::fetch_er_schema(&backend, "PYRO")
        .await
        .unwrap();
    assert!(er.tables.iter().any(|t| t.name == "PYRO_ER_PAYMENT"));
    let relation = er
        .relations
        .iter()
        .find(|r| r.table == "PYRO_ER_PAYMENT")
        .unwrap_or_else(|| panic!("{:?}", er.relations));
    assert_eq!(relation.foreign_key.referenced_table, "PYRO_ER_CUSTOMER");
    assert_eq!(relation.foreign_key.column_name, "CUSTOMER_ID");
    let referencing =
        crate::db::er::fetch_referencing_relations(&backend, "PYRO", "PYRO_ER_CUSTOMER")
            .await
            .unwrap();
    assert_eq!(referencing.len(), 1);

    // The SQL assistant context carries the DDL.
    let context = crate::db::assistant::build_sanitized_ai_context(
        &backend,
        "PYRO",
        &["PYRO_ER_PAYMENT".to_string()],
        None,
        None,
        true,
    )
    .await
    .unwrap();
    assert_eq!(context.selected_tables_ddl.len(), 1);
    assert!(
        context.selected_tables_ddl[0].contains("CREATE TABLE"),
        "{:?}",
        context.selected_tables_ddl
    );
    assert!(!context.selected_tables_ddl[0].contains("STORAGE"));
    drop_table(&backend, "PYRO_ER_PAYMENT").await;
    drop_table(&backend, "PYRO_ER_CUSTOMER").await;
}

#[tokio::test]
async fn explains_queries_with_dbms_xplan() {
    let Some(backend) = backend().await else {
        return;
    };
    drop_table(&backend, "PYRO_EXPLAIN").await;
    run(
        &backend,
        "CREATE TABLE pyro_explain (id NUMBER PRIMARY KEY, name VARCHAR2(20))",
    )
    .await;
    let analysis = crate::db::explain::analyze_slow_query(
        &backend,
        Some("PYRO"),
        "SELECT * FROM pyro_explain WHERE name = 'x'",
    )
    .await
    .unwrap();
    let plan = analysis.tree_plan.unwrap_or_default();
    assert!(plan.contains("TABLE ACCESS FULL"), "{plan}");
    assert!(analysis
        .execution_plan
        .iter()
        .any(|row| row.table == "PYRO_EXPLAIN" && row.r#type == "ALL"));
    let by_key = crate::db::explain::analyze_slow_query(
        &backend,
        None,
        "SELECT name FROM pyro_explain WHERE id = 1",
    )
    .await
    .unwrap();
    assert!(!by_key.indexes_involved.is_empty(), "{by_key:?}");
    // Statements that write are refused before EXPLAIN PLAN.
    assert!(
        crate::db::explain::analyze_slow_query(&backend, None, "DELETE FROM pyro_explain")
            .await
            .is_err()
    );
    // Read-only connections can explain too.
    let read_only = backend_with(true).await.unwrap();
    let analysis =
        crate::db::explain::analyze_slow_query(&read_only, None, "SELECT * FROM pyro_explain")
            .await
            .unwrap_or_else(|e| panic!("read-only: {e}"));
    assert!(analysis.tree_plan.is_some());
    drop_table(&backend, "PYRO_EXPLAIN").await;
}

#[tokio::test]
async fn dump_and_restore_round_trip() {
    use crate::db::models::{SqlDumpRequest, SqlRestoreRequest};
    let Some(backend) = backend().await else {
        return;
    };
    let modern = major_version(&backend).await >= 23;
    drop_table(&backend, "dmp_child").await;
    drop_table(&backend, "dmp_parent").await;
    let extra_columns = if modern {
        ", flag BOOLEAN, vec VECTOR(3, FLOAT32)"
    } else {
        ""
    };
    run(
        &backend,
        "CREATE TABLE dmp_parent (id NUMBER GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
         name VARCHAR2(40 CHAR) NOT NULL UNIQUE CHECK (LENGTH(name) > 0), born DATE DEFAULT SYSDATE)",
    )
    .await;
    run(
        &backend,
        &format!(
            "CREATE TABLE dmp_child (id NUMBER(10) GENERATED BY DEFAULT ON NULL AS IDENTITY PRIMARY KEY, \
             parent_id NUMBER REFERENCES dmp_parent (id) ON DELETE CASCADE, amount NUMBER(12,2), \
             big NUMBER, ts TIMESTAMP(6), tz TIMESTAMP(3) WITH TIME ZONE, ds INTERVAL DAY TO SECOND, \
             ym INTERVAL YEAR TO MONTH, r RAW(8), small_b BLOB, big_b BLOB, note CLOB, \
             f BINARY_DOUBLE, txt VARCHAR2(4000), x XMLTYPE{extra_columns})"
        ),
    )
    .await;
    run(
        &backend,
        "CREATE INDEX dmp_child_ix ON dmp_child (parent_id, amount DESC)",
    )
    .await;
    run(
        &backend,
        "COMMENT ON TABLE dmp_parent IS 'Padres de ''prueba'''",
    )
    .await;
    run(&backend, "COMMENT ON COLUMN dmp_child.note IS 'Nota'").await;
    run(
        &backend,
        "INSERT INTO dmp_parent (name, born) VALUES ('Ana & Luis', DATE '2020-02-29')",
    )
    .await;
    run(
        &backend,
        "INSERT INTO dmp_parent (name) VALUES ('línea 1\n\n/\nlínea 4')",
    )
    .await;
    let extra_values = if modern { ", TRUE, '[1,2.5,3]'" } else { "" };
    run(
        &backend,
        &format!(
            "INSERT INTO dmp_child (id, parent_id, amount, big, ts, tz, ds, ym, r, small_b, big_b, note, f, txt, x{}) \
             SELECT 7, 1, -12.5, 123456789012345678901234567890, TIMESTAMP '2024-01-02 03:04:05.123456', \
             TIMESTAMP '2024-06-01 10:00:00.5 -05:00', INTERVAL '1 02:03:04.5' DAY TO SECOND, \
             INTERVAL '3-4' YEAR TO MONTH, HEXTORAW('00FF10'), TO_BLOB(HEXTORAW('CAFE')), \
             TO_BLOB(UTL_RAW.CAST_TO_RAW(RPAD('z', 2000, 'q'))), \
             TO_CLOB(RPAD('a', 4000, 'b')) || TO_CLOB(RPAD('c', 1500, 'd')) || 'fin', \
             1.25, RPAD('t', 3000, 'u'), XMLTYPE('<a x=\"1\">uno</a>'){} FROM dual",
            if modern { ", flag, vec" } else { "" },
            extra_values
        ),
    )
    .await;
    // Make the long BLOB 5000 bytes, past the 2000-byte SQL literal limit.
    run(
        &backend,
        "DECLARE b BLOB; BEGIN SELECT big_b INTO b FROM dmp_child WHERE id = 7 FOR UPDATE; \
         DBMS_LOB.WRITEAPPEND(b, 3000, UTL_RAW.CAST_TO_RAW(RPAD('k', 3000, 'm'))); END;",
    )
    .await;
    run(
        &backend,
        "INSERT INTO dmp_child (parent_id, f) VALUES (2, BINARY_DOUBLE_NAN)",
    )
    .await;
    run(
        &backend,
        "CREATE OR REPLACE TRIGGER dmp_child_bi BEFORE INSERT ON dmp_child FOR EACH ROW \
         WHEN (new.amount IS NULL) BEGIN :new.amount := 0; END;",
    )
    .await;

    let fingerprint = "SELECT p.id, p.name, TO_CHAR(p.born, 'YYYY-MM-DD'), c.id, c.amount, \
         TO_CHAR(c.big), TO_CHAR(c.ts, 'YYYY-MM-DD HH24:MI:SS.FF6'), \
         TO_CHAR(c.tz, 'YYYY-MM-DD HH24:MI:SS.FF3 TZH:TZM'), TO_CHAR(c.ds), TO_CHAR(c.ym), \
         RAWTOHEX(c.r), RAWTOHEX(DBMS_LOB.SUBSTR(c.small_b, 10, 1)), DBMS_LOB.GETLENGTH(c.big_b), \
         RAWTOHEX(DBMS_LOB.SUBSTR(c.big_b, 6, 1998)), DBMS_LOB.GETLENGTH(c.note), \
         DBMS_LOB.SUBSTR(c.note, 10, 5495), TO_CHAR(c.f), LENGTH(c.txt), \
         XMLSERIALIZE(CONTENT c.x AS VARCHAR2(100)) \
         FROM dmp_parent p LEFT JOIN dmp_child c ON c.parent_id = p.id ORDER BY p.id, c.id";
    let before = run(&backend, fingerprint).await.rows;
    // A read-only transaction refuses tables changed in its last seconds
    // (ORA-01466): let the new DDL age before the snapshot starts.
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;

    let dir = std::env::temp_dir().join(format!("pyro_ora_dump_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dump.sql");
    let summary = crate::db::sql_dump::export_sql_dump(
        &backend,
        SqlDumpRequest {
            database: String::new(),
            tables: Some(vec!["DMP_PARENT".into(), "DMP_CHILD".into()]),
            export_mode: "structure_and_data".into(),
            include_drop_table: true,
            include_routines: true,
            include_triggers: true,
            include_views: true,
            include_create_database: Some(false),
            insert_batch_size: Some(100),
            output_file_path: Some(path.to_string_lossy().into_owned()),
            include_replication_coordinates: None,
            masking: None,
        },
    )
    .await
    .unwrap();
    let sql = std::fs::read_to_string(&path).unwrap();
    assert!(summary.consistent_snapshot);
    assert_eq!(summary.total_tables, 2, "{sql}");
    assert_eq!(summary.total_rows_exported, 4, "{sql}");
    assert_eq!(summary.total_triggers, 1, "{sql}");
    assert!(summary.warnings.is_empty(), "{:?}", summary.warnings);
    assert!(
        !sql.contains("\"PYRO\"."),
        "the dump names its schema:\n{sql}"
    );
    assert!(!sql.contains("TABLESPACE"), "{sql}");
    assert!(sql.contains("DBMS_LOB.WRITEAPPEND"), "{sql}");
    assert!(sql.contains("START WITH LIMIT VALUE"), "{sql}");

    // Restoring over the same tables drops and recreates them.
    let restore = crate::db::restore::execute_sql_restore(
        &backend,
        None,
        SqlRestoreRequest {
            file_path: path.to_string_lossy().into_owned(),
            target_database: String::new(),
            create_database_if_not_exists: false,
            stop_on_error: true,
            disable_foreign_keys: false,
        },
    )
    .await
    .unwrap_or_else(|error| panic!("{error}\n{sql}"));
    assert_eq!(restore.failed_statements, 0, "{:?}", restore.errors);
    assert_eq!(run(&backend, fingerprint).await.rows, before);
    if modern {
        let typed = run(
            &backend,
            "SELECT CASE WHEN flag THEN 'T' ELSE 'F' END, FROM_VECTOR(vec) FROM dmp_child WHERE id = 7",
        )
        .await;
        assert_eq!(typed.rows[0][0], json!("T"));
        assert!(typed.rows[0][1].as_str().unwrap().starts_with("[1"));
    }

    // Identity columns continue after the restored values; the trigger,
    // index and comments came back.
    run(&backend, "INSERT INTO dmp_parent (name) VALUES ('nuevo')").await;
    run(&backend, "INSERT INTO dmp_child (parent_id) VALUES (1)").await;
    let after = run(
        &backend,
        "SELECT (SELECT MAX(id) FROM dmp_parent), (SELECT amount FROM dmp_child WHERE id > 7), \
         (SELECT COUNT(*) FROM user_indexes WHERE index_name = 'DMP_CHILD_IX'), \
         (SELECT comments FROM user_tab_comments WHERE table_name = 'DMP_PARENT'), \
         (SELECT generation_type FROM user_tab_identity_cols WHERE table_name = 'DMP_PARENT') FROM dual",
    )
    .await;
    assert_eq!(
        after.rows[0],
        vec![
            json!(3),
            json!(0),
            json!(1),
            json!("Padres de 'prueba'"),
            json!("ALWAYS")
        ]
    );
    drop_table(&backend, "dmp_child").await;
    drop_table(&backend, "dmp_parent").await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whole-schema dump (sequences, PL/SQL, views, materialized views) restored
/// into another schema. Needs an administrator to create both users:
/// `PYRO_TEST_ORACLE_ADMIN_URL=system/OraPass1@localhost:1521/FREEPDB1`.
#[tokio::test]
async fn dumps_a_whole_schema_into_another() {
    use crate::db::models::{SqlDumpRequest, SqlRestoreRequest};
    let Ok(admin_url) = std::env::var("PYRO_TEST_ORACLE_ADMIN_URL") else {
        eprintln!("PYRO_TEST_ORACLE_ADMIN_URL no definida: se omite la prueba");
        return;
    };
    let (admin, _) = connect::open_backend(&config_from_url(&admin_url, false).unwrap())
        .await
        .unwrap();
    let address = admin_url.split_once('@').unwrap().1;
    for user in ["PYRO_DUMP_SRC", "PYRO_DUMP_DST"] {
        run(
            &admin,
            &format!(
                "BEGIN EXECUTE IMMEDIATE 'DROP USER {user} CASCADE'; \
                 EXCEPTION WHEN OTHERS THEN IF SQLCODE != -1918 THEN RAISE; END IF; END;"
            ),
        )
        .await;
        run(
            &admin,
            &format!("CREATE USER {user} IDENTIFIED BY PyroPass1 QUOTA UNLIMITED ON USERS"),
        )
        .await;
        run(
            &admin,
            &format!(
                "GRANT CREATE SESSION, CREATE TABLE, CREATE VIEW, CREATE SEQUENCE, CREATE PROCEDURE, \
                 CREATE TRIGGER, CREATE TYPE, CREATE MATERIALIZED VIEW TO {user}"
            ),
        )
        .await;
    }
    let open = |user: &str| {
        let config = config_from_url(&format!("{user}/PyroPass1@{address}"), false).unwrap();
        async move { connect::open_backend(&config).await.unwrap().0 }
    };
    let source = open("pyro_dump_src").await;
    let script = "CREATE SEQUENCE invoice_seq START WITH 100 INCREMENT BY 5;
CREATE OR REPLACE TYPE money_t AS OBJECT (amount NUMBER, currency VARCHAR2(3));
/
CREATE OR REPLACE FUNCTION net(p NUMBER) RETURN NUMBER DETERMINISTIC IS BEGIN RETURN p * 0.84; END;
/
CREATE TABLE invoice (id NUMBER DEFAULT invoice_seq.NEXTVAL PRIMARY KEY, total NUMBER(10,2), net_total AS (total * 0.84));
CREATE INDEX invoice_net_ix ON invoice (net(total));
CREATE OR REPLACE PACKAGE billing AS FUNCTION count_invoices RETURN NUMBER; END billing;
/
CREATE OR REPLACE PACKAGE BODY billing AS
  FUNCTION count_invoices RETURN NUMBER IS n NUMBER;
  BEGIN SELECT COUNT(*) INTO n FROM invoice; RETURN n; END;
END billing;
/
CREATE VIEW big_invoices AS SELECT id, total FROM invoice WHERE total > 100;
CREATE MATERIALIZED VIEW invoice_totals AS SELECT COUNT(*) n, SUM(total) s FROM invoice;
INSERT INTO invoice (total) VALUES (50);
INSERT INTO invoice (total) VALUES (500);
";
    let statements = crate::db::restore::split_sql_statements_for_engine(script, DbEngine::Oracle);
    for statement in &statements {
        run(&source, statement).await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;

    let dir = std::env::temp_dir().join(format!("pyro_ora_schema_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("schema.sql");
    let summary = crate::db::sql_dump::export_sql_dump(
        &source,
        SqlDumpRequest {
            database: String::new(),
            tables: None,
            export_mode: "structure_and_data".into(),
            include_drop_table: false,
            include_routines: true,
            include_triggers: true,
            include_views: true,
            include_create_database: Some(false),
            insert_batch_size: None,
            output_file_path: Some(path.to_string_lossy().into_owned()),
            include_replication_coordinates: None,
            masking: None,
        },
    )
    .await
    .unwrap();
    let sql = std::fs::read_to_string(&path).unwrap();
    assert_eq!(summary.total_tables, 1, "{sql}");
    assert_eq!(summary.total_views, 2, "{sql}");
    assert_eq!(summary.total_routines, 3, "{sql}");
    assert!(!sql.contains("\"PYRO_DUMP_SRC\"."), "{sql}");
    assert!(!sql.contains("STORAGE("), "{sql}");

    let target = open("pyro_dump_dst").await;
    let restore = crate::db::restore::execute_sql_restore(
        &target,
        None,
        SqlRestoreRequest {
            file_path: path.to_string_lossy().into_owned(),
            target_database: String::new(),
            create_database_if_not_exists: false,
            stop_on_error: true,
            disable_foreign_keys: false,
        },
    )
    .await
    .unwrap_or_else(|error| panic!("{error}\n{sql}"));
    assert_eq!(restore.failed_statements, 0, "{:?}", restore.errors);
    let check = run(
        &target,
        "SELECT billing.count_invoices, (SELECT COUNT(*) FROM big_invoices), \
         (SELECT n FROM invoice_totals), \
         (SELECT COUNT(*) FROM user_objects WHERE status <> 'VALID'), \
         (SELECT COUNT(*) FROM user_indexes WHERE index_name = 'INVOICE_NET_IX') FROM dual",
    )
    .await;
    assert_eq!(
        check.rows[0],
        vec![json!(2), json!(1), json!(2), json!(0), json!(1)],
        "{sql}"
    );
    // The sequence goes on past the values the source handed out.
    let next = run(&target, "SELECT invoice_seq.NEXTVAL FROM dual").await;
    assert!(next.rows[0][0].as_i64().unwrap() > 105, "{sql}");

    // Oracle → Oracle between schemas: the copy replaces the restored table.
    let copy = crate::db::transfer::run_transfer(
        &admin,
        &admin,
        &transfer_request(&["INVOICE"], "PYRO_DUMP_SRC", "PYRO_DUMP_DST"),
    )
    .await
    .unwrap();
    assert_eq!(copy.failed, 0, "{:?}", copy.items);
    assert_eq!(copy.total_rows_transferred, 2);
    // Generated columns are left out, as between the other engines.
    assert!(
        copy.items[0].message.contains("NET_TOTAL"),
        "{:?}",
        copy.items
    );
    let copied = run(&target, "SELECT id, total FROM invoice ORDER BY id").await;
    assert_eq!(
        copied.rows,
        vec![vec![json!(100), json!(50)], vec![json!(105), json!(500)]]
    );
    let index = run(
        &target,
        "SELECT COUNT(*) FROM user_ind_expressions WHERE index_name = 'INVOICE_NET_IX'",
    )
    .await;
    assert_eq!(index.rows[0][0], json!(1));
    for user in ["PYRO_DUMP_SRC", "PYRO_DUMP_DST"] {
        let _ = admin
            .execute_query(&format!("DROP USER {user} CASCADE"), None)
            .await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn transfer_request(
    tables: &[&str],
    source_database: &str,
    target_database: &str,
) -> crate::db::transfer::TransferRequest {
    use crate::db::transfer::{
        TableTransferItem, TableTransferMode, TransferOptions, TransferRequest,
    };
    TransferRequest {
        transfer_id: "oracle-test".into(),
        source_connection: None,
        source_database: source_database.into(),
        target_connection: None,
        target_database: target_database.into(),
        tables: tables
            .iter()
            .map(|name| TableTransferItem {
                name: (*name).into(),
                mode: TableTransferMode::StructureAndData,
            })
            .collect(),
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions {
            drop_existing: true,
            batch_size: 2,
            continue_on_error: false,
            ..Default::default()
        },
    }
}

/// SQLite → Oracle → SQLite: types, long text and binary values, and the
/// identity that continues after the copied keys.
#[tokio::test]
async fn transfers_tables_to_and_from_sqlite() {
    use crate::db::sqlite::connect::{create_database_file, open_backend};
    let Some(oracle) = backend().await else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("pyro_ora_xfer_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source_path = dir.join("source.db");
    let back_path = dir.join("back.db");
    for path in [&source_path, &back_path] {
        let _ = std::fs::remove_file(path);
        create_database_file(path.to_str().unwrap()).await.unwrap();
    }
    let (sqlite, _) = open_backend(source_path.to_str().unwrap(), false)
        .await
        .unwrap();
    let long_text = "ñ".repeat(3000);
    sqlite
        .execute_query(
            &format!(
                "CREATE TABLE xfer_items (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, \
                 price DECIMAL(10,2), born DATE, seen DATETIME, photo BLOB, notes TEXT, flag BOOLEAN); \
                 INSERT INTO xfer_items (name, price, born, seen, photo, notes, flag) VALUES \
                 ('O''Reilly', 12.5, '2024-02-29', '2024-03-01 10:11:12', X'00FF10', '{long_text}', 1), \
                 ('Bob', NULL, NULL, NULL, randomblob(5000), NULL, 0), \
                 ('Ana', 3, '1999-12-31', '1999-12-31 23:59:59', NULL, 'línea', NULL);"
            ),
            None,
        )
        .await
        .unwrap();
    drop_table(&oracle, "xfer_items").await;

    let to_oracle = crate::db::transfer::run_transfer(
        &sqlite,
        &oracle,
        &transfer_request(&["xfer_items"], "main", ""),
    )
    .await
    .unwrap();
    assert_eq!(to_oracle.failed, 0, "{:?}", to_oracle.items);
    assert_eq!(to_oracle.total_rows_transferred, 3);
    let copied = run(
        &oracle,
        // Lowercase names arrive in Oracle's UPPERCASE, so they need no quotes.
        "SELECT id, name, price, TO_CHAR(born, 'YYYY-MM-DD'), \
         TO_CHAR(seen, 'YYYY-MM-DD HH24:MI:SS'), DBMS_LOB.GETLENGTH(photo), \
         DBMS_LOB.GETLENGTH(notes) FROM xfer_items ORDER BY id",
    )
    .await;
    assert_eq!(
        copied.rows,
        vec![
            vec![
                json!(1),
                json!("O'Reilly"),
                json!("12.5"),
                json!("2024-02-29"),
                json!("2024-03-01 10:11:12"),
                json!(3),
                json!(3000)
            ],
            vec![
                json!(2),
                json!("Bob"),
                Value::Null,
                Value::Null,
                Value::Null,
                json!(5000),
                Value::Null
            ],
            vec![
                json!(3),
                json!("Ana"),
                json!(3),
                json!("1999-12-31"),
                json!("1999-12-31 23:59:59"),
                Value::Null,
                json!(5)
            ],
        ]
    );
    // New rows continue after the copied ids.
    run(&oracle, "INSERT INTO xfer_items (name) VALUES ('nuevo')").await;
    let next = run(&oracle, "SELECT MAX(id) FROM xfer_items").await;
    assert_eq!(next.rows[0][0], json!(4));

    let (back, _) = open_backend(back_path.to_str().unwrap(), false)
        .await
        .unwrap();
    let to_sqlite = crate::db::transfer::run_transfer(
        &oracle,
        &back,
        &transfer_request(&["XFER_ITEMS"], "", "main"),
    )
    .await
    .unwrap();
    assert_eq!(to_sqlite.failed, 0, "{:?}", to_sqlite.items);
    let original = sqlite
        .execute_query(
            "SELECT id, name, hex(photo), notes FROM xfer_items ORDER BY id",
            None,
        )
        .await
        .unwrap()
        .rows;
    let round_trip = back
        .execute_query(
            "SELECT id, name, hex(photo), notes FROM xfer_items WHERE id < 4 ORDER BY id",
            None,
        )
        .await
        .unwrap()
        .rows;
    assert_eq!(round_trip, original);

    drop_table(&oracle, "xfer_items").await;
    sqlite.close().await;
    back.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Oracle → PostgreSQL / MariaDB → Oracle. Runs for each server whose URL is
/// set (`PYRO_TEST_PG_URL`, `PYRO_TEST_MYSQL_URL`) next to the Oracle one.
#[tokio::test]
async fn transfers_tables_through_other_servers() {
    let Some(oracle) = backend().await else {
        return;
    };
    let fingerprint =
        "SELECT \"ID\", \"NAME\", \"PRICE\", TO_CHAR(\"BORN\", 'YYYY-MM-DD HH24:MI:SS'), \
         TO_CHAR(\"SEEN\", 'YYYY-MM-DD HH24:MI:SS.FF3'), DBMS_LOB.GETLENGTH(\"NOTES\"), \
         DBMS_LOB.SUBSTR(\"NOTES\", 5, 4996), DBMS_LOB.GETLENGTH(\"PHOTO\"), \
         RAWTOHEX(DBMS_LOB.SUBSTR(\"PHOTO\", 4, 4997)), TO_CHAR(\"RATIO\"), \"ACTIVE\" \
         FROM \"XFER_SRV\" ORDER BY \"ID\"";
    let mut targets: Vec<(Box<dyn DatabaseBackend>, &str)> = Vec::new();
    if let Ok(url) = std::env::var("PYRO_TEST_PG_URL") {
        let url = reqwest::Url::parse(&url).unwrap();
        let config = ConnectionConfig {
            engine: DbEngine::Postgres,
            host: url.host_str().unwrap().into(),
            port: url.port().unwrap_or(5432),
            user: url.username().into(),
            password: url.password().map(str::to_string),
            database: Some(url.path().trim_start_matches('/').into()),
            ..test_config(false).unwrap()
        };
        let (pg, _) = crate::db::postgres::connect::open_backend(&config)
            .await
            .unwrap();
        pg.execute_query("DROP SCHEMA IF EXISTS pyro_ora_xfer CASCADE", None)
            .await
            .unwrap();
        pg.execute_query("CREATE SCHEMA pyro_ora_xfer", None)
            .await
            .unwrap();
        targets.push((Box::new(pg), "pyro_ora_xfer"));
    }
    if let Ok(url) = std::env::var("PYRO_TEST_MYSQL_URL") {
        let url = reqwest::Url::parse(&url).unwrap();
        let config = ConnectionConfig {
            engine: DbEngine::MySql,
            host: url.host_str().unwrap().into(),
            port: url.port().unwrap_or(3306),
            user: url.username().into(),
            password: url.password().map(str::to_string),
            database: None,
            ..test_config(false).unwrap()
        };
        let (mysql, _) = crate::db::mysql::connect::open_backend(&config)
            .await
            .unwrap();
        mysql
            .execute_query("DROP DATABASE IF EXISTS pyro_ora_xfer", None)
            .await
            .unwrap();
        mysql
            .execute_query("CREATE DATABASE pyro_ora_xfer", None)
            .await
            .unwrap();
        targets.push((Box::new(mysql), "pyro_ora_xfer"));
    }
    for (server, database) in &targets {
        drop_table(&oracle, "xfer_srv").await;
        run(
            &oracle,
            "CREATE TABLE xfer_srv (id NUMBER(10) GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
             name VARCHAR2(50) NOT NULL, price NUMBER(10,2), born DATE, seen TIMESTAMP(3), \
             notes CLOB, photo BLOB, ratio BINARY_DOUBLE, active NUMBER(1))",
        )
        .await;
        run(
            &oracle,
            "INSERT INTO xfer_srv (name, price, born, seen, notes, photo, ratio, active) \
             SELECT 'Ana ''A''', 12.5, DATE '2024-02-29' + 1/24, TIMESTAMP '2024-03-01 10:11:12.345', \
             TO_CLOB(RPAD('x', 4000, 'y')) || RPAD('z', 1000, 'w'), \
             TO_BLOB(UTL_RAW.CAST_TO_RAW(RPAD('a', 2000, 'b'))), 0.25, 1 FROM dual",
        )
        .await;
        run(
            &oracle,
            "DECLARE b BLOB; BEGIN SELECT photo INTO b FROM xfer_srv WHERE id = 1 FOR UPDATE; \
             DBMS_LOB.WRITEAPPEND(b, 3000, HEXTORAW(RPAD('00FF', 6000, '7F'))); END;",
        )
        .await;
        run(&oracle, "INSERT INTO xfer_srv (name) VALUES ('Bob')").await;
        let before = run(&oracle, fingerprint).await.rows;

        let out = crate::db::transfer::run_transfer(
            &oracle,
            server.as_ref(),
            &transfer_request(&["XFER_SRV"], "", database),
        )
        .await
        .unwrap();
        assert_eq!(out.failed, 0, "{:?}", out.items);
        // UPPERCASE Oracle names arrive in lowercase.
        let copied = server
            .execute_query(
                &format!("SELECT COUNT(name) FROM {database}.xfer_srv"),
                Some(database),
            )
            .await
            .unwrap();
        assert_eq!(copied.rows[0][0], json!(2), "{:?}", server.engine());
        drop_table(&oracle, "xfer_srv").await;
        let back = crate::db::transfer::run_transfer(
            server.as_ref(),
            &oracle,
            &transfer_request(&["xfer_srv"], database, ""),
        )
        .await
        .unwrap();
        assert_eq!(back.failed, 0, "{:?}", back.items);
        assert_eq!(
            run(&oracle, fingerprint).await.rows,
            before,
            "{:?}",
            server.engine()
        );
        // The identity continues after the copied ids.
        run(
            &oracle,
            "INSERT INTO \"XFER_SRV\" (\"NAME\") VALUES ('nuevo')",
        )
        .await;
        let next = run(&oracle, "SELECT MAX(\"ID\") FROM \"XFER_SRV\"").await;
        assert_eq!(next.rows[0][0], json!(3), "{:?}", server.engine());
        drop_table(&oracle, "\"XFER_SRV\"").await;
    }
}

/// The Excel/CSV import creates an Oracle table with Oracle types and loads
/// it with `INSERT ALL` batches.
#[tokio::test]
async fn imports_a_sheet_into_a_new_table() {
    use crate::excel::models::{
        ColumnMapping, ImportErrorStrategy, ImportMode, ImportRequest, NewTableColumnDef,
        NewTableConfig,
    };
    let Some(config) = test_config(false) else {
        return;
    };
    let Some(oracle) = backend().await else {
        return;
    };
    drop_table(&oracle, "\"xl_people\"").await;
    let dir = std::env::temp_dir().join(format!("pyro_ora_xl_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("people.csv");
    std::fs::write(
        &path,
        "name,salary,born,active\nAna,1200.50,2024-02-29 10:00:00,1\nBob,,1999-12-31 00:00:00,0\nCé,3,,1\n",
    )
    .unwrap();
    let state = crate::db::state::DbState::new();
    crate::db::connection::connect(config, &state)
        .await
        .unwrap();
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
    let summary = crate::excel::importer::import_excel(
        ImportRequest {
            file_path: path.to_string_lossy().into_owned(),
            sheet_name: None,
            database: String::new(),
            table: "xl_people".into(),
            mappings: vec![
                mapping("name"),
                mapping("salary"),
                mapping("born"),
                mapping("active"),
            ],
            mode: ImportMode::Append,
            batch_size: Some(2),
            new_table_config: Some(NewTableConfig {
                table_name: "xl_people".into(),
                engine: None,
                collation: None,
                columns: vec![
                    column("id", "INT", true),
                    column("name", "VARCHAR(100)", false),
                    column("salary", "DECIMAL(12,2)", false),
                    column("born", "DATETIME", false),
                    column("active", "TINYINT(1)", false),
                ],
            }),
            error_strategy: ImportErrorStrategy::Strict,
            dry_run: false,
            truncate_before_import: false,
        },
        &state,
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(summary.successful_rows, 3, "{summary:?}");
    let types = run(
        &oracle,
        "SELECT column_name, data_type FROM user_tab_columns WHERE table_name = 'xl_people' ORDER BY column_id",
    )
    .await;
    assert_eq!(
        types
            .rows
            .iter()
            .map(|r| r[1].as_str().unwrap().to_string())
            .collect::<Vec<_>>(),
        vec!["NUMBER", "VARCHAR2", "NUMBER", "TIMESTAMP(6)", "NUMBER"]
    );
    let rows = run(
        &oracle,
        "SELECT \"id\", \"name\", \"salary\", TO_CHAR(\"born\", 'YYYY-MM-DD HH24:MI'), \"active\" \
         FROM \"xl_people\" ORDER BY \"id\"",
    )
    .await;
    assert_eq!(
        rows.rows,
        vec![
            vec![
                json!(1),
                json!("Ana"),
                json!("1200.5"),
                json!("2024-02-29 10:00"),
                json!(1)
            ],
            vec![
                json!(2),
                json!("Bob"),
                Value::Null,
                json!("1999-12-31 00:00"),
                json!(0)
            ],
            vec![json!(3), json!("Cé"), json!(3), Value::Null, json!(1)],
        ]
    );

    // Keyed modes use a one-row MERGE (Oracle has no upsert suffix).
    let keyed = |file: &str, csv: &str, mode: ImportMode| {
        let path = dir.join(file);
        std::fs::write(&path, csv).unwrap();
        let mut name = mapping("name");
        name.is_key = true;
        ImportRequest {
            file_path: path.to_string_lossy().into_owned(),
            sheet_name: None,
            database: String::new(),
            table: "xl_people".into(),
            mappings: vec![name, mapping("salary"), mapping("born"), mapping("active")],
            mode,
            batch_size: Some(2),
            new_table_config: None,
            error_strategy: ImportErrorStrategy::Strict,
            dry_run: false,
            truncate_before_import: false,
        }
    };
    let upsert = crate::excel::importer::import_excel(
        keyed(
            "upsert.csv",
            "name,salary,born,active\nAna,999.99,2024-02-29 10:00:00,0\nDee,10,2001-01-01 00:00:00,1\n",
            ImportMode::AppendUpdate {
                primary_key_db: None,
                primary_key_excel: None,
            },
        ),
        &state,
        None,
        None,
    )
    .await
    .expect("append/update");
    assert_eq!(upsert.successful_rows, 2, "{upsert:?}");
    let ignored = crate::excel::importer::import_excel(
        keyed(
            "ignore.csv",
            "name,salary,born,active\nAna,1,2024-01-01 00:00:00,1\nEve,7.5,2002-02-02 00:00:00,0\n",
            ImportMode::AppendWithoutUpdate,
        ),
        &state,
        None,
        None,
    )
    .await
    .expect("append without update");
    assert_eq!(ignored.successful_rows, 1, "{ignored:?}");
    let rows = run(
        &oracle,
        // MERGE draws an identity value even when it does not insert, so
        // ids may have gaps.
        "SELECT \"name\", \"salary\", \"active\" FROM \"xl_people\" ORDER BY \"id\"",
    )
    .await;
    assert_eq!(
        rows.rows,
        vec![
            vec![json!("Ana"), json!("999.99"), json!(0)],
            vec![json!("Bob"), Value::Null, json!(0)],
            vec![json!("Cé"), json!(3), json!(1)],
            vec![json!("Dee"), json!(10), json!(1)],
            vec![json!("Eve"), json!("7.5"), json!(0)],
        ],
        "Ana updated once, then left alone"
    );
    drop_table(&oracle, "\"xl_people\"").await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Data comparison over a composite key spanning several chunks: Oracle has
/// no row-value comparison, so the ranges are spelled out.
#[tokio::test]
async fn compares_table_data_with_composite_keys() {
    use crate::db::data_compare::{compare_table_data, DataCompareRequest, DataCompareSide};
    let Some(oracle) = backend().await else {
        return;
    };
    for table in ["cmp_src", "cmp_tgt"] {
        drop_table(&oracle, table).await;
        run(
            &oracle,
            &format!(
                "CREATE TABLE {table} (a NUMBER, b VARCHAR2(10), v VARCHAR2(20), PRIMARY KEY (a, b))"
            ),
        )
        .await;
        run(
            &oracle,
            &format!(
                "INSERT INTO {table} SELECT TRUNC((LEVEL - 1) / 2), CASE MOD(LEVEL, 2) WHEN 0 THEN 'x' ELSE 'y' END, \
                 'v' || LEVEL FROM dual CONNECT BY LEVEL <= 2500"
            ),
        )
        .await;
    }
    run(
        &oracle,
        "UPDATE cmp_tgt SET v = 'changed' WHERE a = 700 AND b = 'x'",
    )
    .await;
    run(&oracle, "DELETE FROM cmp_tgt WHERE a = 1100").await;
    run(&oracle, "INSERT INTO cmp_tgt VALUES (5000, 'z', 'extra')").await;
    let side = |table: &str| DataCompareSide {
        connection: None,
        database: String::new(),
        table: table.to_ascii_uppercase(),
    };
    let result = compare_table_data(
        &oracle,
        &oracle,
        &DataCompareRequest {
            source: side("cmp_src"),
            target: side("cmp_tgt"),
            max_differences: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(result.source_rows, 2500);
    assert_eq!(
        (result.inserted, result.deleted, result.modified),
        (2, 1, 1)
    );
    drop_table(&oracle, "cmp_src").await;
    drop_table(&oracle, "cmp_tgt").await;
}

/// Phase 6: privilege detection adapts the dynamic `EngineFeature` list for
/// unprivileged users vs DBA users.
#[tokio::test]
async fn detects_oracle_privileges_and_dynamic_features() {
    use crate::db::capabilities::detect_server_capabilities;
    use crate::db::features::EngineFeature;

    let Some(user_backend) = backend().await else {
        return;
    };
    let user_caps = detect_server_capabilities(&user_backend).await.unwrap();
    assert!(user_caps.features.contains(&EngineFeature::Routines));
    assert!(user_caps.features.contains(&EngineFeature::Sequences));
    assert!(user_caps
        .features
        .contains(&EngineFeature::TableMaintenance));
    assert!(user_caps.features.contains(&EngineFeature::Partitions));
    assert!(!user_caps.features.contains(&EngineFeature::Users));
    assert!(!user_caps
        .features
        .contains(&EngineFeature::DatabaseManagement));

    let Ok(admin_url) = std::env::var("PYRO_TEST_ORACLE_ADMIN_URL") else {
        return;
    };
    let (admin, _) = connect::open_backend(&config_from_url(&admin_url, false).unwrap())
        .await
        .unwrap();
    let admin_caps = detect_server_capabilities(&admin).await.unwrap();
    for feat in [
        EngineFeature::AnalyzeExecution,
        EngineFeature::ProcessList,
        EngineFeature::LocksInspector,
        EngineFeature::SlowQueryAnalyzer,
        EngineFeature::Dashboard,
        EngineFeature::HealthMonitor,
        EngineFeature::Users,
        EngineFeature::DatabaseManagement,
        EngineFeature::Routines,
        EngineFeature::Sequences,
        EngineFeature::TableMaintenance,
        EngineFeature::Partitions,
    ] {
        assert!(
            admin_caps.features.contains(&feat),
            "admin should have {feat:?}, got {:?}",
            admin_caps.features
        );
    }
    assert!(admin_caps.analyze_format_json.status.is_available());
    assert!(admin_caps.partitions.status.is_available());
}

/// Phase 6: procedures, functions and packages (spec + body with `/`).
#[tokio::test]
async fn manages_routines_including_packages() {
    use crate::db::routine::{
        drop_routine, execute_routine, get_routine_definition, list_routines, save_routine,
    };

    let Some(oracle) = backend().await else {
        return;
    };
    let schema = "";
    let _ = drop_routine(&oracle, schema, "P6_FN_DOUBLE", "FUNCTION").await;
    let _ = drop_routine(&oracle, schema, "P6_SP_NOOP", "PROCEDURE").await;
    let _ = drop_routine(&oracle, schema, "P6_PKG_MATH", "PACKAGE").await;

    save_routine(
        &oracle,
        schema,
        None,
        "FUNCTION",
        "CREATE OR REPLACE FUNCTION p6_fn_double(p_x IN NUMBER) RETURN NUMBER AS BEGIN RETURN p_x * 2; END;",
    )
    .await
    .unwrap();
    save_routine(
        &oracle,
        schema,
        None,
        "PROCEDURE",
        "CREATE OR REPLACE PROCEDURE p6_sp_noop(p_msg IN VARCHAR2) AS BEGIN DBMS_OUTPUT.PUT_LINE(p_msg); END;",
    )
    .await
    .unwrap();
    save_routine(
        &oracle,
        schema,
        None,
        "PACKAGE",
        "CREATE OR REPLACE PACKAGE p6_pkg_math AS FUNCTION inc(v NUMBER) RETURN NUMBER; END;\n/\n\
         CREATE OR REPLACE PACKAGE BODY p6_pkg_math AS FUNCTION inc(v NUMBER) RETURN NUMBER IS BEGIN RETURN v + 1; END; END;\n/",
    )
    .await
    .unwrap();

    let all = list_routines(&oracle, schema, None).await.unwrap();
    assert!(all
        .iter()
        .any(|r| r.name == "P6_FN_DOUBLE" && r.routine_type == "FUNCTION"));
    assert!(all
        .iter()
        .any(|r| r.name == "P6_SP_NOOP" && r.routine_type == "PROCEDURE"));
    assert!(all
        .iter()
        .any(|r| r.name == "P6_PKG_MATH" && r.routine_type == "PACKAGE"));

    let fn_def = get_routine_definition(&oracle, schema, "P6_FN_DOUBLE", "FUNCTION")
        .await
        .unwrap();
    assert_eq!(fn_def.params.len(), 1);
    assert_eq!(fn_def.return_type.as_deref(), Some("NUMBER"));

    let pkg_def = get_routine_definition(&oracle, schema, "P6_PKG_MATH", "PACKAGE")
        .await
        .unwrap();
    assert!(pkg_def.ddl.contains("PACKAGE BODY"));

    let res = execute_routine(&oracle, schema, "P6_FN_DOUBLE", "FUNCTION", &[json!(21)])
        .await
        .unwrap();
    assert_eq!(res.rows[0][0], json!(42));

    drop_routine(&oracle, schema, "P6_FN_DOUBLE", "FUNCTION")
        .await
        .unwrap();
    drop_routine(&oracle, schema, "P6_SP_NOOP", "PROCEDURE")
        .await
        .unwrap();
    drop_routine(&oracle, schema, "P6_PKG_MATH", "PACKAGE")
        .await
        .unwrap();
}

/// Phase 6: native sequences listed while hiding internal identity sequences.
#[tokio::test]
async fn lists_native_sequences_without_identity() {
    use crate::db::sequence::{drop_sequence, get_sequence_definition, list_sequences};

    let Some(oracle) = backend().await else {
        return;
    };
    drop_table(&oracle, "p6_ident_tbl").await;
    let _ = drop_sequence(&oracle, "", "P6_SEQ_MANUAL").await;

    run(
        &oracle,
        "CREATE TABLE p6_ident_tbl (id NUMBER GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, v VARCHAR2(10))",
    )
    .await;
    run(
        &oracle,
        "CREATE SEQUENCE p6_seq_manual START WITH 10 INCREMENT BY 5 CACHE 20 NOCYCLE",
    )
    .await;

    let seqs = list_sequences(&oracle, "").await.unwrap();
    assert!(seqs.iter().any(|s| s.name == "P6_SEQ_MANUAL"));
    assert!(
        seqs.iter().all(|s| !s.name.starts_with("ISEQ$$_")),
        "identity sequences must be hidden: {seqs:?}"
    );

    let def = get_sequence_definition(&oracle, "", "P6_SEQ_MANUAL")
        .await
        .unwrap();
    assert_eq!(def.properties.increment, Some(5));
    assert!(def.ddl.contains("CREATE SEQUENCE"));

    drop_sequence(&oracle, "", "P6_SEQ_MANUAL").await.unwrap();
    drop_table(&oracle, "p6_ident_tbl").await;
}

/// Phase 6: table maintenance (`DBMS_STATS`, `REBUILD`, `VALIDATE`) and native partitions.
#[tokio::test]
async fn runs_table_maintenance_and_inspects_partitions() {
    use crate::db::operations::execute_table_operation;
    use crate::db::partition::get_table_partitions;

    let Some(oracle) = backend().await else {
        return;
    };
    drop_table(&oracle, "p6_part_sales").await;
    run(
        &oracle,
        "CREATE TABLE p6_part_sales (id NUMBER PRIMARY KEY, sale_year NUMBER NOT NULL, amount NUMBER) \
         PARTITION BY RANGE (sale_year) (\
           PARTITION p_2025 VALUES LESS THAN (2026), \
           PARTITION p_2026 VALUES LESS THAN (2027), \
           PARTITION p_max VALUES LESS THAN (MAXVALUE)\
         )",
    )
    .await;
    run(&oracle, "INSERT INTO p6_part_sales VALUES (1, 2025, 100)").await;
    run(&oracle, "INSERT INTO p6_part_sales VALUES (2, 2026, 200)").await;

    let stats = execute_table_operation(&oracle, "", "P6_PART_SALES", "ANALYZE")
        .await
        .unwrap();
    assert_eq!(stats.msg_type, "status");
    let reindex = execute_table_operation(&oracle, "", "P6_PART_SALES", "REINDEX")
        .await
        .unwrap();
    assert_eq!(reindex.msg_type, "status");
    let check = execute_table_operation(&oracle, "", "P6_PART_SALES", "CHECK")
        .await
        .unwrap();
    assert_eq!(check.msg_type, "status");

    let parts = get_table_partitions(&oracle, "", "P6_PART_SALES")
        .await
        .unwrap();
    assert!(parts.is_partitioned);
    assert_eq!(parts.partition_method.as_deref(), Some("RANGE"));
    assert_eq!(parts.partition_expression.as_deref(), Some("SALE_YEAR"));
    assert_eq!(parts.partitions.len(), 3);
    assert_eq!(parts.partitions[0].partition_name, "P_2025");

    drop_table(&oracle, "p6_part_sales").await;
}

/// Phase 6: V$-backed server tools (Dashboard, LiveMetrics, Health, SlowQueries,
/// LocksInspector, and AnalyzeExecution with guaranteed ROLLBACK).
#[tokio::test]
async fn monitors_dashboard_health_slow_queries_locks_and_analyze_execution() {
    use crate::db::explain::{analyze_slow_query, execute_analyze_format_json};
    use crate::db::health::{
        get_database_dashboard, get_health_report, get_live_engine_metrics, get_server_slow_queries,
    };
    use crate::db::locks::get_active_locks_and_transactions;

    let Ok(admin_url) = std::env::var("PYRO_TEST_ORACLE_ADMIN_URL") else {
        return;
    };
    let (admin, _) = connect::open_backend(&config_from_url(&admin_url, false).unwrap())
        .await
        .unwrap();

    let dash = get_database_dashboard(&admin, "PYRO").await.unwrap();
    assert!(dash.server_summary.is_some());
    let live = get_live_engine_metrics(&admin).await.unwrap();
    assert!(live.max_connections > 0);
    let health = get_health_report(&admin, "PYRO").await.unwrap();
    assert!(!health.issues.is_empty());
    let slow = get_server_slow_queries(&admin, None).await.unwrap();
    assert_eq!(slow.log_output, "V$SQL");
    let locks = get_active_locks_and_transactions(&admin).await.unwrap();
    assert!(locks.current_connection_id.is_some());

    // AnalyzeExecution must gather actual rows and always ROLLBACK DML.
    drop_table(&admin, "p6_analyze_t").await;
    run(
        &admin,
        "CREATE TABLE p6_analyze_t (id NUMBER PRIMARY KEY, v VARCHAR2(20))",
    )
    .await;
    run(&admin, "INSERT INTO p6_analyze_t VALUES (1, 'keep_me')").await;

    let plan = analyze_slow_query(&admin, None, "SELECT * FROM p6_analyze_t WHERE id = 1")
        .await
        .unwrap();
    assert!(!plan.visual_nodes.is_empty());
    assert!(plan.is_analyze_supported);

    let exec =
        execute_analyze_format_json(&admin, None, "DELETE FROM p6_analyze_t WHERE id = 1", true)
            .await
            .unwrap();
    assert!(!exec.node_telemetry.is_empty());
    // Verify ROLLBACK kept the row intact!
    let after = run(&admin, "SELECT COUNT(*) FROM p6_analyze_t").await;
    assert_eq!(after.rows[0][0], json!(1));
    drop_table(&admin, "p6_analyze_t").await;
}

/// Phase 6: Oracle user creation, system/object grants, inspection and `DROP USER CASCADE`.
#[tokio::test]
async fn manages_users_roles_and_privileges() {
    use crate::db::oracle::users::{build_drop, build_plan};
    use crate::db::user::{
        get_user_permissions, list_database_users, AccountAttributes, NewAccount, PrivilegeScope,
        RoleRef, ScopeGrant, UserChangeRequest,
    };

    let Ok(admin_url) = std::env::var("PYRO_TEST_ORACLE_ADMIN_URL") else {
        return;
    };
    let (admin, _) = connect::open_backend(&config_from_url(&admin_url, false).unwrap())
        .await
        .unwrap();

    let test_user = "PYRO_P6_TMP_USER";
    let _ = admin
        .execute_query(&format!("DROP USER \"{test_user}\" CASCADE"), None)
        .await;

    let req = UserChangeRequest {
        user: test_user.into(),
        host: String::new(),
        create: Some(NewAccount {
            password: Some("PyroTmp123".into()),
            plugin: None,
        }),
        new_password: None,
        attributes: AccountAttributes::default(),
        grants: vec![ScopeGrant {
            scope: PrivilegeScope::Global,
            privileges: vec!["CREATE SESSION".into()],
            with_grant_option: false,
        }],
        roles: vec![RoleRef {
            name: "CONNECT".into(),
            host: None,
        }],
    };
    for step in build_plan(None, &req).unwrap() {
        admin.execute_query(&step.sql, None).await.unwrap();
    }

    let users = list_database_users(&admin).await.unwrap();
    assert!(users.iter().any(|u| u.user == test_user));

    let perms = get_user_permissions(&admin, test_user, "").await.unwrap();
    assert!(perms
        .grants
        .iter()
        .any(|g| g.scope == PrivilegeScope::Global
            && g.privileges.contains(&"CREATE SESSION".into())));
    assert!(perms.roles.iter().any(|r| r.name == "CONNECT"));

    for sql in build_drop(test_user).unwrap() {
        admin.execute_query(&sql, None).await.unwrap();
    }
    let users_after = list_database_users(&admin).await.unwrap();
    assert!(!users_after.iter().any(|u| u.user == test_user));
}
