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

#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn insert_rows_batch_copies_identity_values_past_1000_rows() {
    let Some(cfg) = test_config() else {
        return;
    };
    let (backend, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    let table = "[dbo].[pyro_identity_batch]";
    backend
        .execute_query(
            "IF OBJECT_ID(N'dbo.pyro_identity_batch') IS NOT NULL DROP TABLE dbo.pyro_identity_batch; \
             CREATE TABLE dbo.pyro_identity_batch (id int IDENTITY(1,1) PRIMARY KEY, name nvarchar(20) NOT NULL)",
            None,
        )
        .await
        .expect("create table");

    let rows: Vec<String> = (1..=1500)
        .map(|i| format!("({}, N'fila ñ {i}')", i * 10))
        .collect();
    let names = vec!["id".to_string(), "name".to_string()];
    let sql = crate::db::sqlserver::sql::insert_rows_batch(table, "[id], [name]", &names, &rows);
    backend
        .execute_query(&sql, None)
        .await
        .expect("batch insert");

    let res = backend
        .execute_query(
            "SELECT COUNT(*), MIN(id), MAX(id), MAX(CASE WHEN id = 30 THEN name END) FROM dbo.pyro_identity_batch",
            None,
        )
        .await
        .expect("count");
    assert_eq!(res.rows[0][0], 1500);
    assert_eq!(res.rows[0][1], 10);
    assert_eq!(res.rows[0][2], 15000);
    assert_eq!(res.rows[0][3], "fila ñ 3");

    // A failed batch rolls back and leaves IDENTITY_INSERT off, so a later
    // batch for another table in the same session still works.
    let dup = crate::db::sqlserver::sql::insert_rows_batch(
        table,
        "[id], [name]",
        &names,
        &[
            "(99999, N'nueva')".to_string(),
            "(10, N'repetida')".to_string(),
        ],
    );
    assert!(backend.execute_query(&dup, None).await.is_err());
    let res = backend
        .execute_query("SELECT COUNT(*) FROM dbo.pyro_identity_batch", None)
        .await
        .expect("count after failure");
    assert_eq!(res.rows[0][0], 1500);
    backend
        .execute_query(
            "INSERT INTO dbo.pyro_identity_batch (name) VALUES (N'auto')",
            None,
        )
        .await
        .expect("plain insert after failed batch");

    // Without the identity column the batch inserts normally.
    let plain = crate::db::sqlserver::sql::insert_rows_batch(
        table,
        "[name]",
        &["name".to_string()],
        &["(N'sin id')".to_string()],
    );
    backend
        .execute_query(&plain, None)
        .await
        .expect("insert without id");

    backend
        .execute_query("DROP TABLE dbo.pyro_identity_batch", None)
        .await
        .expect("drop table");
    backend.close().await;
}

/// Excel/CSV import into a new and an existing SQL Server table, with
/// explicit identity values, upsert and append-without-update, then export.
#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn excel_import_new_table_upsert_ignore_and_identity_values() {
    use crate::excel::models::{
        ColumnMapping, ExportRequest, ImportErrorStrategy, ImportMode, ImportRequest,
        NewTableColumnDef, NewTableConfig,
    };
    let Some(cfg) = test_config() else {
        return;
    };
    let (backend, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    let _ = backend
        .execute_query("DROP TABLE IF EXISTS dbo.XL_PEOPLE", None)
        .await;
    let dir = std::env::temp_dir().join(format!("pyro_mssql_xl_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("people.csv");
    std::fs::write(
        &csv,
        "NAME,SALARY,BORN,ACTIVE\nAna,1200.50,2024-02-29 10:00:00,1\nBob,,1999-12-31 00:00:00,0\nCé 東京 O'Neil,3,,1\n",
    )
    .unwrap();
    let state = crate::db::state::DbState::new();
    crate::db::connection::connect(cfg.clone(), &state)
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
    let request = |path: &std::path::Path,
                   mode: ImportMode,
                   new_table: Option<NewTableConfig>,
                   columns: &[&str]| ImportRequest {
        file_path: path.to_string_lossy().into_owned(),
        sheet_name: None,
        database: "dbo".into(),
        table: "XL_PEOPLE".into(),
        mappings: columns.iter().map(|c| mapping(c)).collect(),
        mode,
        batch_size: Some(2),
        new_table_config: new_table,
        error_strategy: ImportErrorStrategy::Strict,
        dry_run: false,
        truncate_before_import: false,
    };
    let people = ["NAME", "SALARY", "BORN", "ACTIVE"];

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
            &people,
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
            &people,
        ),
        &state,
        None,
        None,
    )
    .await
    .expect("upsert into existing table");
    assert_eq!(upsert.successful_rows, 2, "{upsert:?}");

    // Append without update keyed by NAME: Ana is skipped, Eve is new.
    let ignore = dir.join("ignore.csv");
    std::fs::write(
        &ignore,
        "NAME,SALARY,BORN,ACTIVE\nAna,1,2024-01-01 00:00:00,1\nEve,7.5,2002-02-02 00:00:00,0\n",
    )
    .unwrap();
    let mut ignore_request = request(&ignore, ImportMode::AppendWithoutUpdate, None, &people);
    ignore_request.mappings[0].is_key = true;
    let ignored = crate::excel::importer::import_excel(ignore_request, &state, None, None)
        .await
        .expect("append without update");
    assert_eq!(ignored.successful_rows, 1, "{ignored:?}");

    // Explicit values for the identity column.
    let with_ids = dir.join("ids.csv");
    std::fs::write(&with_ids, "ID,NAME\n100,Zoe\n101,Yan\n").unwrap();
    let explicit = crate::excel::importer::import_excel(
        request(&with_ids, ImportMode::Append, None, &["ID", "NAME"]),
        &state,
        None,
        None,
    )
    .await
    .expect("append with identity values");
    assert_eq!(explicit.successful_rows, 2, "{explicit:?}");

    let rows = backend
        .execute_query(
            "SELECT ID, NAME, SALARY, ACTIVE FROM dbo.XL_PEOPLE ORDER BY ID",
            None,
        )
        .await
        .expect("read imported rows")
        .rows;
    assert_eq!(rows.len(), 7, "{rows:?}");
    assert_eq!(rows[0][1], serde_json::json!("Ana"));
    assert_eq!(rows[0][2], serde_json::json!("999.99"));
    assert_eq!(rows[1][2], serde_json::Value::Null);
    assert_eq!(rows[2][1], serde_json::json!("Cé 東京 O'Neil"));
    assert_eq!(rows[3][1], serde_json::json!("Dee"));
    assert_eq!(rows[4][1], serde_json::json!("Eve"));
    assert_eq!(rows[4][3], serde_json::json!(false));
    assert_eq!(rows[5][0], serde_json::json!(100));
    assert_eq!(rows[6][1], serde_json::json!("Yan"));
    // IDENTITY_INSERT is off again: a plain insert gets the next value.
    backend
        .execute_query("INSERT INTO dbo.XL_PEOPLE (NAME) VALUES (N'auto')", None)
        .await
        .expect("insert after identity import");

    let out = dir.join("export.csv");
    let summary = crate::excel::exporter::export_to_excel(
        ExportRequest {
            database: "dbo".into(),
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
    .expect("export csv");
    assert_eq!(summary.total_rows, 8);
    let exported = std::fs::read_to_string(&out).unwrap();
    assert!(exported.contains("Cé 東京 O'Neil"), "{exported}");

    let _ = backend
        .execute_query("DROP TABLE dbo.XL_PEOPLE", None)
        .await;
    let _ = std::fs::remove_dir_all(&dir);
    backend.close().await;
}
