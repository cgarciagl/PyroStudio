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

fn test_config(read_only: bool) -> Option<ConnectionConfig> {
    let url = std::env::var("PYRO_TEST_ORACLE_URL").ok()?;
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
