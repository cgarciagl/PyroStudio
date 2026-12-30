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

/// Drops every object of `schema` and the schema itself.
const DROP_SCHEMA: &str = "DECLARE @s sysname = @@SCHEMA@@, @sql nvarchar(max) = N'';
SELECT @sql += N'ALTER TABLE ' + QUOTENAME(SCHEMA_NAME(o.schema_id)) + N'.' + QUOTENAME(o.name) + N' DROP CONSTRAINT ' + QUOTENAME(f.name) + N'; '
  FROM sys.foreign_keys f JOIN sys.objects o ON o.object_id = f.parent_object_id
  WHERE SCHEMA_NAME(f.schema_id) = @s OR OBJECT_SCHEMA_NAME(f.referenced_object_id) = @s;
SELECT @sql += N'DROP VIEW ' + QUOTENAME(@s) + N'.' + QUOTENAME(name) + N'; ' FROM sys.views WHERE SCHEMA_NAME(schema_id) = @s;
SELECT @sql += N'DROP PROCEDURE ' + QUOTENAME(@s) + N'.' + QUOTENAME(name) + N'; ' FROM sys.procedures WHERE SCHEMA_NAME(schema_id) = @s;
SELECT @sql += N'DROP TABLE ' + QUOTENAME(@s) + N'.' + QUOTENAME(name) + N'; ' FROM sys.tables WHERE SCHEMA_NAME(schema_id) = @s;
SELECT @sql += N'DROP FUNCTION ' + QUOTENAME(@s) + N'.' + QUOTENAME(name) + N'; ' FROM sys.objects WHERE SCHEMA_NAME(schema_id) = @s AND type IN ('FN', 'IF', 'TF');
SELECT @sql += N'DROP SEQUENCE ' + QUOTENAME(@s) + N'.' + QUOTENAME(name) + N'; ' FROM sys.sequences WHERE SCHEMA_NAME(schema_id) = @s;
IF SCHEMA_ID(@s) IS NOT NULL SET @sql += N'DROP SCHEMA ' + QUOTENAME(@s) + N';';
EXEC sys.sp_executesql @sql;";

const DUMP_FIXTURE: &str = r#"
CREATE SCHEMA pyro_dump_src
GO
CREATE SEQUENCE pyro_dump_src.ticket AS int START WITH 100 INCREMENT BY 5
GO
CREATE FUNCTION pyro_dump_src.double_it(@x int) RETURNS int AS BEGIN RETURN @x * 2 END
GO
CREATE TABLE pyro_dump_src.people (
    id int IDENTITY(10, 3) NOT NULL CONSTRAINT pk_people PRIMARY KEY,
    name nvarchar(50) NOT NULL,
    qty int NOT NULL CONSTRAINT df_people_qty DEFAULT 1,
    doubled AS pyro_dump_src.double_it(qty),
    total AS (qty * 10) PERSISTED,
    price decimal(12, 4) NULL,
    ratio float NULL,
    born datetime NULL,
    stamp datetime2(3) NULL,
    photo varbinary(max) NULL,
    flag bit NOT NULL CONSTRAINT df_people_flag DEFAULT 0,
    uid uniqueidentifier NULL,
    doc xml NULL,
    ticket int NOT NULL CONSTRAINT df_people_ticket DEFAULT (NEXT VALUE FOR pyro_dump_src.ticket),
    rv rowversion,
    CONSTRAINT ck_people_qty CHECK (qty >= 0)
)
GO
CREATE UNIQUE INDEX ux_people_name ON pyro_dump_src.people (name DESC) INCLUDE (qty) WHERE name <> N''
GO
CREATE TABLE pyro_dump_src.[order's items] (
    owner int NOT NULL,
    line int NOT NULL,
    label nvarchar(20) NULL,
    CONSTRAINT pk_items PRIMARY KEY (owner, line DESC),
    CONSTRAINT fk_items_people FOREIGN KEY (owner) REFERENCES pyro_dump_src.people (id) ON DELETE CASCADE,
    CONSTRAINT uq_items_label UNIQUE (label)
)
GO
CREATE TABLE pyro_dump_src.notes (body nvarchar(max) NULL, n int NULL)
GO
CREATE TABLE pyro_dump_src.audit (msg nvarchar(100) NOT NULL)
GO
CREATE VIEW pyro_dump_src.v_people AS SELECT id, name FROM pyro_dump_src.people WHERE flag = 1
GO
CREATE VIEW pyro_dump_src.v_people_names AS SELECT name FROM pyro_dump_src.v_people
GO
CREATE PROCEDURE pyro_dump_src.add_person @name nvarchar(50) AS
    INSERT INTO pyro_dump_src.people (name) VALUES (@name)
GO
CREATE TRIGGER pyro_dump_src.people_audit ON pyro_dump_src.people AFTER INSERT AS
    INSERT INTO pyro_dump_src.audit (msg) SELECT N'nuevo ' + name FROM inserted
GO
EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'Gente',
    @level0type = N'SCHEMA', @level0name = N'pyro_dump_src', @level1type = N'TABLE', @level1name = N'people'
GO
EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'Nombre ''completo''',
    @level0type = N'SCHEMA', @level0name = N'pyro_dump_src', @level1type = N'TABLE', @level1name = N'people',
    @level2type = N'COLUMN', @level2name = N'name'
GO
INSERT INTO pyro_dump_src.people (name, qty, price, ratio, born, stamp, photo, flag, uid, doc) VALUES
    (N'Ana ñ', 2, 12.3456, 0.5, '2024-02-29T13:45:00.997', '2024-01-02T03:04:05.678', 0xDEADBEEF, 1,
     'B5D3C1A0-1111-2222-3333-444455556666', N'<a b="1"/>'),
    (N'O''Neil [x]', 3, NULL, NULL, NULL, NULL, NULL, 0, NULL, NULL),
    (N'Borrada', 1, NULL, NULL, NULL, NULL, NULL, 0, NULL, NULL)
GO
DELETE FROM pyro_dump_src.people WHERE name = N'Borrada'
GO
INSERT INTO pyro_dump_src.[order's items] (owner, line, label) VALUES (10, 1, N'uno'), (10, 2, NULL)
GO
INSERT INTO pyro_dump_src.[order's items] (owner, line, label)
    SELECT TOP (2500) 13, n, CONCAT(N'l', n)
    FROM (SELECT ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS n
          FROM sys.all_objects a CROSS JOIN sys.all_objects b) AS numbers
GO
INSERT INTO pyro_dump_src.notes (body, n) VALUES (N'sin clave', 1), (N'sin clave', 1), (NULL, NULL)
"#;

#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn sqlserver_dump_restores_into_another_schema() {
    use crate::db::models::{SqlDumpRequest, SqlRestoreRequest};
    use serde_json::json;

    let Some(cfg) = test_config() else {
        return;
    };
    let (backend, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    let drop = |schema: &str| DROP_SCHEMA.replace("@@SCHEMA@@", &format!("N'{schema}'"));
    for schema in ["pyro_dump_copy", "pyro_dump_src", "pyro_dump_missing"] {
        backend
            .execute_query(&drop(schema), None)
            .await
            .expect("clean up");
    }
    for batch in crate::db::sqlserver::sql::split_script(DUMP_FIXTURE) {
        backend
            .execute_query(&batch, None)
            .await
            .unwrap_or_else(|e| panic!("fixture: {e}\n{batch}"));
    }

    let dir = std::env::temp_dir().join(format!("pyro_mssql_dump_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dump.sql");
    let path_text = path.to_string_lossy().into_owned();
    let summary = crate::db::sql_dump::export_sql_dump(
        &backend,
        SqlDumpRequest {
            database: "pyro_dump_src".into(),
            tables: None,
            export_mode: "structure_and_data".into(),
            include_drop_table: true,
            include_routines: true,
            include_triggers: true,
            include_views: true,
            include_create_database: Some(true),
            insert_batch_size: Some(5000),
            output_file_path: Some(path_text.clone()),
            include_replication_coordinates: None,
            masking: None,
        },
    )
    .await
    .expect("dump");
    let sql = std::fs::read_to_string(&path).unwrap();
    assert!(summary.consistent_snapshot);
    assert_eq!(summary.total_tables, 4, "{sql}");
    assert_eq!(summary.total_views, 2);
    assert_eq!(summary.total_routines, 2);
    assert_eq!(summary.total_triggers, 1);
    assert_eq!(summary.total_rows_exported, 2 + 2502 + 3 + 3, "{sql}");
    assert!(summary.warnings.is_empty(), "{:?}", summary.warnings);
    assert!(sql.contains("-- Source schema: [pyro_dump_src]"), "{sql}");
    assert!(sql.contains("SET IDENTITY_INSERT [pyro_dump_src].[people] ON;"));
    assert!(sql.contains("RESEED, 16"), "{sql}");
    assert!(sql.contains("RESTART WITH 115"), "{sql}");
    assert!(sql.contains("N'2024-02-29T13:45:00.997'"), "{sql}");

    // Restore into a new schema, twice: the second run drops and recreates.
    for _ in 0..2 {
        let restore = crate::db::restore::execute_sql_restore(
            &backend,
            None,
            SqlRestoreRequest {
                file_path: path_text.clone(),
                target_database: "pyro_dump_copy".into(),
                create_database_if_not_exists: true,
                stop_on_error: true,
                disable_foreign_keys: false,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("restore: {e}\n{sql}"));
        assert_eq!(restore.failed_statements, 0, "{:?}", restore.errors);
    }

    let query = |sql: &'static str| {
        let backend = &backend;
        async move {
            backend
                .execute_query(sql, None)
                .await
                .unwrap_or_else(|e| panic!("{sql}: {e}"))
                .rows
        }
    };
    // Nothing was created outside the target schema, and the source is intact.
    assert_eq!(
        query("SELECT COUNT(*) FROM sys.objects WHERE SCHEMA_NAME(schema_id) = N'pyro_dump_copy' AND type IN ('U', 'V', 'P', 'FN', 'TR', 'SO')").await,
        vec![vec![json!(10)]]
    );
    assert_eq!(
        query("SELECT COUNT(*) FROM pyro_dump_src.[order's items]").await,
        vec![vec![json!(2502)]]
    );

    assert_eq!(
        query(
            "SELECT id, name, qty, doubled, total, CAST(price AS nvarchar(20)), ratio, \
             CONVERT(nvarchar(30), born, 126), CONVERT(nvarchar(30), stamp, 126), \
             CONVERT(nvarchar(20), photo, 1), flag, CAST(uid AS nvarchar(40)), CAST(doc AS nvarchar(40)), ticket \
             FROM pyro_dump_copy.people ORDER BY id"
        )
        .await,
        vec![
            vec![
                json!(10), json!("Ana ñ"), json!(2), json!(4), json!(20), json!("12.3456"), json!(0.5),
                json!("2024-02-29T13:45:00.997"), json!("2024-01-02T03:04:05.678"), json!("0xDEADBEEF"),
                json!(true), json!("B5D3C1A0-1111-2222-3333-444455556666"), json!("<a b=\"1\"/>"), json!(100)
            ],
            vec![
                json!(13), json!("O'Neil [x]"), json!(3), json!(6), json!(30), serde_json::Value::Null,
                serde_json::Value::Null, serde_json::Value::Null, serde_json::Value::Null,
                serde_json::Value::Null, json!(false), serde_json::Value::Null, serde_json::Value::Null,
                json!(105)
            ],
        ]
    );
    assert_eq!(
        query("SELECT COUNT(*), MAX(line), SUM(CASE WHEN label IS NULL THEN 0 ELSE 1 END) FROM pyro_dump_copy.[order's items]").await,
        vec![vec![json!(2502), json!(2500), json!(2501)]]
    );
    assert_eq!(
        query("SELECT COUNT(*) FROM pyro_dump_copy.notes").await,
        vec![vec![json!(3)]]
    );

    // The procedure, trigger, identity and sequence carry on where they were.
    query("EXEC pyro_dump_copy.add_person @name = N'Nueva'").await;
    assert_eq!(
        query("SELECT id, ticket FROM pyro_dump_copy.people WHERE name = N'Nueva'").await,
        vec![vec![json!(19), json!(115)]]
    );
    assert_eq!(
        query("SELECT msg FROM pyro_dump_copy.audit ORDER BY msg").await,
        vec![
            vec![json!("nuevo Ana ñ")],
            vec![json!("nuevo Borrada")],
            vec![json!("nuevo Nueva")],
            vec![json!("nuevo O'Neil [x]")],
        ]
    );
    assert_eq!(
        query("SELECT name FROM pyro_dump_copy.v_people_names").await,
        vec![vec![json!("Ana ñ")]]
    );
    // Constraints are enforced and point at the copy.
    assert!(backend
        .execute_query(
            "INSERT INTO pyro_dump_copy.[order's items] (owner, line) VALUES (999, 1)",
            None
        )
        .await
        .is_err());
    assert!(backend
        .execute_query(
            "INSERT INTO pyro_dump_copy.people (name, qty) VALUES (N'neg', -1)",
            None
        )
        .await
        .is_err());
    assert!(backend
        .execute_query(
            "INSERT INTO pyro_dump_copy.people (name) VALUES (N'Ana ñ')",
            None
        )
        .await
        .is_err());
    assert_eq!(
        query(
            "SELECT OBJECT_SCHEMA_NAME(referenced_object_id), delete_referential_action_desc \
             FROM sys.foreign_keys WHERE SCHEMA_NAME(schema_id) = N'pyro_dump_copy'"
        )
        .await,
        vec![vec![json!("pyro_dump_copy"), json!("CASCADE")]]
    );
    assert_eq!(
        query(
            "SELECT i.filter_definition, ic.is_included_column, ic.is_descending_key \
             FROM sys.indexes i JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             WHERE i.name = N'ux_people_name' AND OBJECT_SCHEMA_NAME(i.object_id) = N'pyro_dump_copy' \
             ORDER BY ic.index_column_id"
        )
        .await,
        vec![
            vec![json!("([name]<>N'')"), json!(false), json!(true)],
            vec![json!("([name]<>N'')"), json!(true), json!(false)],
        ]
    );
    let computed = query(
        "SELECT definition FROM sys.computed_columns WHERE OBJECT_SCHEMA_NAME(object_id) = N'pyro_dump_copy' AND name = N'doubled'",
    )
    .await;
    assert!(
        computed[0][0]
            .as_str()
            .unwrap()
            .contains("[pyro_dump_copy].[double_it]"),
        "{computed:?}"
    );
    assert_eq!(
        query(
            "SELECT CAST(ep.value AS nvarchar(100)) FROM sys.extended_properties ep \
             WHERE ep.major_id = OBJECT_ID(N'pyro_dump_copy.people') ORDER BY ep.minor_id"
        )
        .await,
        vec![vec![json!("Gente")], vec![json!("Nombre 'completo'")]]
    );

    // A missing target schema is refused instead of landing in `dbo`.
    let missing = crate::db::restore::execute_sql_restore(
        &backend,
        None,
        SqlRestoreRequest {
            file_path: path_text.clone(),
            target_database: "pyro_dump_missing".into(),
            create_database_if_not_exists: false,
            stop_on_error: true,
            disable_foreign_keys: false,
        },
    )
    .await;
    assert!(missing.is_err());

    for schema in ["pyro_dump_copy", "pyro_dump_src"] {
        backend
            .execute_query(&drop(schema), None)
            .await
            .expect("clean up");
    }
    let _ = std::fs::remove_dir_all(&dir);
    backend.close().await;
}

#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn routines_are_altered_in_place_and_run_with_their_kind() {
    let Some(cfg) = test_config() else {
        return;
    };
    let (b, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    for sql in [
        "IF SCHEMA_ID('pyro_rt') IS NOT NULL BEGIN \
           DROP PROCEDURE IF EXISTS pyro_rt.pr; DROP FUNCTION IF EXISTS pyro_rt.f; \
           DROP FUNCTION IF EXISTS pyro_rt.tvf; DROP FUNCTION IF EXISTS pyro_rt.tvf2; \
           DROP SCHEMA pyro_rt; END",
        "CREATE SCHEMA pyro_rt",
        "CREATE PROCEDURE pyro_rt.pr @a int, @b nvarchar(10) = N'x', @o int OUTPUT \
         AS BEGIN SET @o = @a * 2; SELECT @a AS a; END",
        "EXEC sp_addextendedproperty N'MS_Description', N'doubles', N'SCHEMA', N'pyro_rt', N'PROCEDURE', N'pr'",
        "IF USER_ID('pyro_rt_reader') IS NULL CREATE USER pyro_rt_reader WITHOUT LOGIN",
        "GRANT EXECUTE ON pyro_rt.pr TO pyro_rt_reader",
        "CREATE FUNCTION pyro_rt.f() RETURNS TABLE AS RETURN SELECT 1 AS a",
        "CREATE FUNCTION pyro_rt.tvf(@n int) RETURNS TABLE AS RETURN SELECT @n AS n",
    ] {
        b.execute_query(sql, None).await.expect(sql);
    }
    let scalar = |sql: &'static str| {
        let b = &b;
        async move { b.execute_query(sql, None).await.unwrap().rows[0][0].clone() }
    };

    // Saved unchanged (and with comments before the header): ALTER keeps the
    // comment and the grant.
    let detail = crate::db::routine::get_routine_definition(&b, "pyro_rt", "pr", "PROCEDURE")
        .await
        .unwrap();
    let ddl = format!("-- edited\n{}", detail.ddl);
    crate::db::routine::save_routine(&b, "pyro_rt", Some("pr"), "PROCEDURE", &ddl)
        .await
        .unwrap();
    assert_eq!(
        scalar("SELECT CAST(value AS nvarchar(50)) FROM sys.extended_properties WHERE major_id = OBJECT_ID('pyro_rt.pr')").await,
        serde_json::json!("doubles")
    );
    assert_eq!(
        scalar("SELECT COUNT(*) FROM sys.database_permissions WHERE major_id = OBJECT_ID('pyro_rt.pr')").await,
        serde_json::json!(1)
    );
    // A compile error leaves the procedure in place.
    assert!(crate::db::routine::save_routine(
        &b,
        "pyro_rt",
        Some("pr"),
        "PROCEDURE",
        "CREATE PROCEDURE pyro_rt.pr AS BEGIN SELEC 1 END",
    )
    .await
    .is_err());
    assert!(!scalar("SELECT OBJECT_ID('pyro_rt.pr')").await.is_null());
    // A table-valued function turned scalar: ALTER cannot, so it is replaced.
    crate::db::routine::save_routine(
        &b,
        "pyro_rt",
        Some("f"),
        "FUNCTION",
        "CREATE FUNCTION pyro_rt.f() RETURNS int AS BEGIN RETURN 7 END",
    )
    .await
    .unwrap();
    // Renamed: created first, then the old one dropped.
    crate::db::routine::save_routine(
        &b,
        "pyro_rt",
        Some("tvf"),
        "FUNCTION",
        "CREATE FUNCTION [pyro_rt].[tvf2](@n int) RETURNS TABLE AS RETURN SELECT @n + 1 AS n",
    )
    .await
    .unwrap();
    assert!(scalar("SELECT OBJECT_ID('pyro_rt.tvf')").await.is_null());

    let run = |name: &'static str, kind: &'static str, args: Vec<serde_json::Value>| {
        let b = &b;
        async move {
            let res = crate::db::routine::execute_routine(b, "pyro_rt", name, kind, &args)
                .await
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            (res.columns, res.rows)
        }
    };
    assert_eq!(
        run("f", "FUNCTION", vec![]).await,
        (vec!["result".to_string()], vec![vec![serde_json::json!(7)]])
    );
    assert_eq!(
        run("tvf2", "FUNCTION", vec![serde_json::json!(4)]).await,
        (vec!["n".to_string()], vec![vec![serde_json::json!(5)]])
    );
    // OUTPUT parameters come back after the procedure ran.
    assert_eq!(
        run(
            "pr",
            "PROCEDURE",
            vec![serde_json::json!(9), serde_json::json!("y")]
        )
        .await,
        (vec!["o".to_string()], vec![vec![serde_json::json!(18)]])
    );

    b.execute_query(
        "DROP PROCEDURE pyro_rt.pr; DROP FUNCTION pyro_rt.f; DROP FUNCTION pyro_rt.tvf2; DROP SCHEMA pyro_rt",
        None,
    )
    .await
    .unwrap();
    b.close().await;
}

#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn dashboard_ranks_tables_by_size() {
    let Some(cfg) = test_config() else {
        return;
    };
    let (b, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    for sql in [
        "DROP TABLE IF EXISTS dbo.pyro_dash_big, dbo.pyro_dash_small",
        "CREATE TABLE dbo.pyro_dash_big (id int PRIMARY KEY, pad char(500) NOT NULL DEFAULT 'x')",
        "CREATE TABLE dbo.pyro_dash_small (id int PRIMARY KEY)",
        "INSERT INTO dbo.pyro_dash_big (id) SELECT TOP (2000) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) FROM sys.all_objects a CROSS JOIN sys.all_objects b",
        "INSERT INTO dbo.pyro_dash_small VALUES (1)",
    ] {
        b.execute_query(sql, None).await.expect(sql);
    }
    let info = crate::db::sqlserver::monitor::dashboard(&b, "dbo")
        .await
        .unwrap();
    let names: Vec<&str> = info
        .top_tables_by_size
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    let big = names
        .iter()
        .position(|n| *n == "pyro_dash_big")
        .expect("big table listed");
    let small = names
        .iter()
        .position(|n| *n == "pyro_dash_small")
        .expect("small table listed");
    assert!(big < small, "{names:?}");
    assert_eq!(info.top_tables_by_size[big].rows_count, 2000);
    let summary = info.server_summary.expect("server summary");
    assert!(summary.innodb_buffer_pool_bytes > 0);
    b.execute_query("DROP TABLE dbo.pyro_dash_big, dbo.pyro_dash_small", None)
        .await
        .unwrap();
    b.close().await;
}

/// A whole account round trip: login and user, database, schema and table
/// privileges with and without the grant option, roles, a new password, a
/// user for an existing login, and the drop.
#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn accounts_are_created_granted_and_dropped() {
    use crate::db::sqlserver::users::{account_context, build_drop, build_plan, permissions};
    use crate::db::user::{
        AccountAttributes, NewAccount, PrivilegeScope, RoleRef, ScopeGrant, UserChangeRequest,
    };
    let Some(cfg) = test_config() else {
        return;
    };
    let (b, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    for sql in [
        "DROP USER IF EXISTS pyro_acc",
        "IF SUSER_ID('pyro_acc') IS NOT NULL DROP LOGIN pyro_acc",
        "DROP TABLE IF EXISTS pyro_acc_s.t",
        "DROP SCHEMA IF EXISTS pyro_acc_s",
        "CREATE SCHEMA pyro_acc_s",
        "CREATE TABLE pyro_acc_s.t (id int)",
    ] {
        b.execute_query(sql, None).await.expect(sql);
    }
    let run = |plan: Vec<crate::db::user::PlannedStatement>| {
        let b = &b;
        async move {
            for statement in plan {
                b.execute_query(&statement.sql, None)
                    .await
                    .unwrap_or_else(|e| panic!("{}: {e}", statement.display_sql));
            }
        }
    };
    let grant = |scope: PrivilegeScope, privileges: &[&str], option: bool| ScopeGrant {
        scope,
        privileges: privileges.iter().map(|p| p.to_string()).collect(),
        with_grant_option: option,
    };
    let schema = PrivilegeScope::Database {
        database: "pyro_acc_s".into(),
    };
    let table = PrivilegeScope::Table {
        database: "pyro_acc_s".into(),
        table: "t".into(),
    };
    let mut request = UserChangeRequest {
        user: "pyro_acc".into(),
        host: String::new(),
        create: Some(NewAccount {
            password: Some("Acc0unt!Pass".into()),
            plugin: None,
        }),
        new_password: None,
        attributes: AccountAttributes::default(),
        grants: vec![
            grant(PrivilegeScope::Global, &["SHOWPLAN"], false),
            grant(schema.clone(), &["EXECUTE", "SELECT"], true),
            grant(table.clone(), &["INSERT"], false),
        ],
        roles: vec![RoleRef {
            name: "db_datareader".into(),
            host: None,
        }],
    };

    let context = account_context(&b, "pyro_acc", true).await.unwrap();
    assert_eq!(context.login, None);
    let plan = build_plan(None, &request, &context).unwrap();
    let shown: Vec<&str> = plan.iter().map(|s| s.display_sql.as_str()).collect();
    assert_eq!(
        shown[0],
        "CREATE LOGIN [pyro_acc] WITH PASSWORD = N'••••••••'"
    );
    assert_eq!(shown[1], "CREATE USER [pyro_acc] FOR LOGIN [pyro_acc]");
    run(plan).await;

    let state = permissions(&b, "pyro_acc").await.unwrap();
    let mut want = request.grants.clone();
    want.sort_by(|a, b| a.scope.cmp(&b.scope));
    assert_eq!(state.grants, want);
    assert_eq!(state.roles[0].name, "db_datareader");
    // Nothing to do when the state already matches.
    request.create = None;
    let context = account_context(&b, "pyro_acc", false).await.unwrap();
    assert_eq!(context.login.as_deref(), Some("pyro_acc"));
    assert!(build_plan(Some(&state), &request, &context)
        .unwrap()
        .is_empty());

    // Drop the grant option and the table scope, add a privilege, a new password.
    request.grants = vec![
        grant(
            PrivilegeScope::Global,
            &["SHOWPLAN", "VIEW DEFINITION"],
            false,
        ),
        grant(schema.clone(), &["EXECUTE", "SELECT"], false),
    ];
    request.roles.clear();
    request.new_password = Some("N3w!Password".into());
    let plan = build_plan(Some(&state), &request, &context).unwrap();
    assert_eq!(
        plan[0].display_sql,
        "ALTER LOGIN [pyro_acc] WITH PASSWORD = N'••••••••'"
    );
    run(plan).await;
    let state = permissions(&b, "pyro_acc").await.unwrap();
    let mut want = request.grants.clone();
    want.sort_by(|a, b| a.scope.cmp(&b.scope));
    assert_eq!(state.grants, want);
    assert!(state.roles.is_empty());

    // Unknown privileges never reach the SQL.
    request.grants = vec![grant(table.clone(), &["SELECT; DROP TABLE x"], false)];
    assert!(build_plan(Some(&state), &request, &context).is_err());

    // Dropped user, login kept: the user comes back for that login.
    for sql in build_drop("pyro_acc").unwrap() {
        b.execute_query(&sql, None).await.unwrap();
    }
    let context = account_context(&b, "pyro_acc", true).await.unwrap();
    assert_eq!(context.login.as_deref(), Some("pyro_acc"));
    request.grants.clear();
    request.new_password = None;
    request.create = Some(NewAccount {
        password: None,
        plugin: None,
    });
    let plan = build_plan(None, &request, &context).unwrap();
    assert_eq!(
        plan[0].display_sql,
        "CREATE USER [pyro_acc] FOR LOGIN [pyro_acc]"
    );
    run(plan).await;
    // A password for a name a login already has is refused.
    request.create = Some(NewAccount {
        password: Some("x".into()),
        plugin: None,
    });
    assert!(build_plan(None, &request, &context).is_err());

    for sql in [
        "DROP USER IF EXISTS pyro_acc",
        "DROP LOGIN pyro_acc",
        "DROP TABLE pyro_acc_s.t",
        "DROP SCHEMA pyro_acc_s",
    ] {
        b.execute_query(sql, None).await.expect(sql);
    }
}

/// Actual plans: per-operator telemetry, the statement rolled back, the
/// session left clean, and only one query or DML statement accepted.
#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn actual_plans_report_operators_and_roll_back() {
    use crate::db::explain::execute_analyze_format_json;
    let Some(cfg) = test_config() else {
        return;
    };
    let (b, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    for sql in [
        "DROP TABLE IF EXISTS dbo.pyro_an",
        "CREATE TABLE dbo.pyro_an (id int PRIMARY KEY, grp int NOT NULL)",
        "INSERT INTO dbo.pyro_an SELECT TOP (3000) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)), 1 FROM sys.all_objects a CROSS JOIN sys.all_objects b",
    ] {
        b.execute_query(sql, None).await.expect(sql);
    }

    let r = execute_analyze_format_json(&b, None, "SELECT * FROM dbo.pyro_an WHERE grp = 1", false)
        .await
        .unwrap();
    assert_eq!(r.actual_total_rows, 3000.0);
    let scan = r
        .node_telemetry
        .iter()
        .find(|n| n.table_name.starts_with("pyro_an"))
        .expect("scan telemetry");
    assert_eq!(scan.actual_rows, Some(3000.0));
    assert_eq!(scan.loops, Some(1));

    // DML runs and is rolled back.
    let r = execute_analyze_format_json(&b, None, "UPDATE dbo.pyro_an SET grp = 2", false)
        .await
        .unwrap();
    assert!(!r.node_telemetry.is_empty());
    let left = b
        .execute_query("SELECT COUNT(*) FROM dbo.pyro_an WHERE grp = 2", None)
        .await
        .unwrap();
    assert_eq!(left.rows[0][0], serde_json::json!(0));

    // A failing statement leaves no transaction and no STATISTICS XML behind.
    assert!(
        execute_analyze_format_json(&b, None, "SELECT 1/0 FROM dbo.pyro_an", false)
            .await
            .is_err()
    );
    for _ in 0..4 {
        let plain = b.execute_query("SELECT @@TRANCOUNT", None).await.unwrap();
        assert_eq!(plain.columns.len(), 1);
        assert_eq!(plain.rows[0][0], serde_json::json!(0));
    }

    for refused in [
        "DROP TABLE dbo.pyro_an",
        "SELECT 1; SELECT 2",
        "EXEC sp_who",
    ] {
        assert!(
            execute_analyze_format_json(&b, None, refused, true)
                .await
                .is_err(),
            "{refused}"
        );
    }
    b.execute_query("DROP TABLE dbo.pyro_an", None)
        .await
        .unwrap();
}

/// The table designer on SQL Server: change a type, a default, nullability,
/// rename a column, add a column, a key, an index and a foreign key, apply
/// it to a schema other than dbo, and get no changes when read back.
#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn table_designer_changes_apply_in_the_schema() {
    use crate::db::schema_design::{
        build_migration, fetch_design_schema, run_migration, DesignColumn, DesignForeignKey,
        DesignTable, SchemaMigration,
    };
    let Some(cfg) = test_config() else {
        return;
    };
    let (b, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    for sql in [
        "DROP TABLE IF EXISTS pyro_dz.items, pyro_dz.orders, pyro_dz.customers",
        "DROP SCHEMA IF EXISTS pyro_dz",
        "CREATE SCHEMA pyro_dz",
        "CREATE TABLE pyro_dz.customers (id int IDENTITY(1,1) PRIMARY KEY, name nvarchar(80) NOT NULL DEFAULT N'sin nombre', note nvarchar(max) NULL, active bit NULL DEFAULT 1)",
        "CREATE TABLE pyro_dz.orders (code int NOT NULL, customer_id int NULL CONSTRAINT orders_customer REFERENCES pyro_dz.customers (id), total decimal(10,2) NULL DEFAULT 0)",
        "INSERT INTO pyro_dz.customers (name) VALUES (N'Ana'), (N'Luis')",
        "INSERT INTO pyro_dz.orders VALUES (10, 1, 5), (11, 2, 7)",
    ] {
        b.execute_query(sql, None).await.expect(sql);
    }
    let current = fetch_design_schema(&b, "pyro_dz").await.unwrap();
    let same = build_migration("pyro_dz", DbEngine::SqlServer, &current, &current).unwrap();
    assert!(!same.has_changes, "{}", same.up_sql);

    let mut desired = current.clone();
    {
        let customers = desired
            .tables
            .iter_mut()
            .find(|t| t.name == "customers")
            .unwrap();
        customers.columns[1].column_type = "nvarchar(120)".into();
        customers.columns[1].default_value = Some("anónimo".into());
        customers.columns[2].original_name = Some("note".into());
        customers.columns[2].name = "notes".into();
        customers.columns[2].comment = "nota libre".into();
        customers.columns[3].nullable = false;
        customers.columns.push(DesignColumn {
            name: "created".into(),
            column_type: "datetime2".into(),
            nullable: false,
            default_value: Some("sysdatetime()".into()),
            default_is_expression: true,
            ..Default::default()
        });
        let orders = desired
            .tables
            .iter_mut()
            .find(|t| t.name == "orders")
            .unwrap();
        orders.columns[0].primary_key = true;
        orders.columns[2].column_type = "decimal(12,2)".into();
        orders.columns[2].default_value = Some("1".into());
        orders.foreign_keys.clear();
        desired.tables.push(DesignTable {
            name: "items".into(),
            columns: vec![
                DesignColumn {
                    name: "id".into(),
                    column_type: "bigint".into(),
                    primary_key: true,
                    auto_increment: true,
                    ..Default::default()
                },
                DesignColumn {
                    name: "order_code".into(),
                    column_type: "int".into(),
                    nullable: true,
                    ..Default::default()
                },
            ],
            foreign_keys: vec![DesignForeignKey {
                name: "items_order".into(),
                columns: vec!["order_code".into()],
                referenced_table: "orders".into(),
                referenced_columns: vec!["code".into()],
                on_delete: "CASCADE".into(),
                on_update: "NO ACTION".into(),
                referenced_schema: None,
            }],
            ..Default::default()
        });
    }
    let migration = build_migration("pyro_dz", DbEngine::SqlServer, &current, &desired).unwrap();
    run_migration(&b, "pyro_dz", &migration)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{}", migration.up_sql));
    let dbo = b
        .execute_query(
            "SELECT COUNT(*) FROM sys.tables WHERE schema_id = SCHEMA_ID('dbo') AND name IN ('items', 'customers', 'orders')",
            None,
        )
        .await
        .unwrap();
    assert_eq!(dbo.rows[0][0], serde_json::json!(0), "{}", migration.up_sql);

    let after = fetch_design_schema(&b, "pyro_dz").await.unwrap();
    let redo = build_migration("pyro_dz", DbEngine::SqlServer, &after, &desired).unwrap();
    assert!(
        !redo.has_changes,
        "{}\n---\n{}",
        migration.up_sql, redo.up_sql
    );
    let names = b
        .execute_query(
            "SELECT name, notes FROM pyro_dz.customers ORDER BY id",
            None,
        )
        .await
        .unwrap();
    assert_eq!(names.rows.len(), 2);

    let down = SchemaMigration {
        up: migration.down.clone(),
        down: migration.up.clone(),
        up_sql: migration.down_sql.clone(),
        down_sql: migration.up_sql.clone(),
        warnings: Vec::new(),
        has_changes: true,
    };
    run_migration(&b, "pyro_dz", &down)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{}", down.up_sql));
    let back = fetch_design_schema(&b, "pyro_dz").await.unwrap();
    let again = build_migration("pyro_dz", DbEngine::SqlServer, &back, &current).unwrap();
    assert!(!again.has_changes, "{}", again.up_sql);

    for sql in [
        "DROP TABLE IF EXISTS pyro_dz.items, pyro_dz.orders, pyro_dz.customers",
        "DROP SCHEMA pyro_dz",
    ] {
        b.execute_query(sql, None).await.expect(sql);
    }
}

#[tokio::test]
#[ignore = "requires a SQL Server server (PYRO_TEST_MSSQL_HOST)"]
async fn schema_diff_migration_brings_the_target_in_line() {
    use crate::db::models::DiffType;
    let Some(cfg) = test_config() else {
        return;
    };
    let (b, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    let reset = [
        "DROP VIEW IF EXISTS pyro_da.v_big",
        "DROP VIEW IF EXISTS pyro_db.v_big",
        "DROP TABLE IF EXISTS pyro_da.orders, pyro_da.customers, pyro_da.notes",
        "DROP TABLE IF EXISTS pyro_db.orders, pyro_db.customers, pyro_db.old_stuff, pyro_db.notes",
        "DROP SCHEMA IF EXISTS pyro_da",
        "DROP SCHEMA IF EXISTS pyro_db",
    ];
    for sql in reset.iter().chain(&[
        "CREATE SCHEMA pyro_da",
        "CREATE SCHEMA pyro_db",
        "CREATE TABLE pyro_da.customers (id int IDENTITY(1,1) PRIMARY KEY, name nvarchar(120) NOT NULL DEFAULT N'sin nombre', email nvarchar(200) NULL)",
        "CREATE TABLE pyro_da.orders (id int NOT NULL PRIMARY KEY, customer_id int NULL CONSTRAINT fk_orders_customer REFERENCES pyro_da.customers (id), total decimal(12,2) NULL DEFAULT 0)",
        "CREATE INDEX ix_orders_customer ON pyro_da.orders (customer_id)",
        "CREATE TABLE pyro_da.notes (id int IDENTITY(1,1) PRIMARY KEY, body nvarchar(max) NULL)",
        "CREATE VIEW pyro_da.v_big AS SELECT o.id, o.total FROM pyro_da.orders o WHERE o.total > 10",
        "CREATE TABLE pyro_db.customers (id int IDENTITY(1,1) PRIMARY KEY, name nvarchar(80) NULL DEFAULT N'x', legacy int NULL DEFAULT 0)",
        "CREATE TABLE pyro_db.orders (id int NOT NULL, customer_id int NULL, total decimal(10,2) NULL)",
        "CREATE TABLE pyro_db.old_stuff (id int NULL)",
        "CREATE VIEW pyro_db.v_big AS SELECT o.id FROM pyro_db.orders o",
        "INSERT INTO pyro_db.customers (name) VALUES (N'Ana')",
        "INSERT INTO pyro_db.orders VALUES (1, 1, 20)",
    ]) {
        b.execute_query(sql, None).await.expect(sql);
    }

    let diff = crate::db::diff::compare_schemas(&b, "pyro_da", &b, "pyro_db")
        .await
        .unwrap();
    assert_eq!(diff.engine, DbEngine::SqlServer);
    let plan = crate::db::migration::generate_migration_plan(&diff);
    assert!(
        !plan.full_sql.contains("IF NOT EXISTS"),
        "{}",
        plan.full_sql
    );
    assert!(!plan.full_sql.contains("[pyro_da]"), "{}", plan.full_sql);
    let batches =
        crate::db::restore::split_sql_statements_for_engine(&plan.full_sql, DbEngine::SqlServer);
    let applied = b
        .execute_script(&batches, Some("pyro_db"), None, true)
        .await
        .unwrap();
    assert!(applied.success, "{:?}\n{}", applied.error, plan.full_sql);
    let dbo = b
        .execute_query(
            "SELECT COUNT(*) FROM sys.objects WHERE schema_id = SCHEMA_ID('dbo') AND name IN ('notes', 'v_big', 'orders', 'customers')",
            None,
        )
        .await
        .unwrap();
    assert_eq!(dbo.rows[0][0], serde_json::json!(0), "{}", plan.full_sql);

    let again = crate::db::diff::compare_schemas(&b, "pyro_da", &b, "pyro_db")
        .await
        .unwrap();
    let left: Vec<String> = again
        .tables
        .iter()
        .filter(|t| t.diff_type != DiffType::Identical)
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
        .chain(again.views.iter().map(|v| format!("vista {}", v.name)))
        .collect();
    assert!(left.is_empty(), "{left:#?}\n{}", plan.full_sql);
    let rows = b
        .execute_query("SELECT COUNT(*) FROM pyro_db.v_big", None)
        .await
        .unwrap();
    assert_eq!(rows.rows[0][0], serde_json::json!(1));

    for sql in reset {
        b.execute_query(sql, None).await.expect(sql);
    }
}

#[tokio::test]
#[ignore = "requires a SQL Server server (PYRO_TEST_MSSQL_HOST)"]
async fn cell_edits_and_deletes_touch_one_row() {
    use crate::db::models::{CellUpdateRequest, DeleteRowRequest, PrimaryKeyCondition};
    use serde_json::json;
    let Some(cfg) = test_config() else {
        return;
    };
    let (b, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    for sql in [
        "DROP TABLE IF EXISTS pyro_ge.items, pyro_ge.log",
        "DROP SCHEMA IF EXISTS pyro_ge",
        "CREATE SCHEMA pyro_ge",
        "CREATE TABLE pyro_ge.items (id int, part int, name nvarchar(80), price decimal(10,2), PRIMARY KEY (id, part))",
        "INSERT INTO pyro_ge.items VALUES (1, 1, N'uno', 1.5), (1, 2, N'dos', 2)",
        "CREATE TABLE pyro_ge.log (msg nvarchar(max), n int)",
        "INSERT INTO pyro_ge.log VALUES (N'dup', 1), (N'dup', 1), (N'solo', NULL)",
    ] {
        b.execute_query(sql, None).await.expect(sql);
    }
    let pk = |pairs: &[(&str, serde_json::Value)]| {
        pairs
            .iter()
            .map(|(c, v)| PrimaryKeyCondition {
                column: (*c).into(),
                value: v.clone(),
            })
            .collect::<Vec<_>>()
    };
    let update = |table: &str, keys, column: &str, value| CellUpdateRequest {
        database: "pyro_ge".into(),
        table: table.into(),
        primary_keys: keys,
        column_name: column.into(),
        new_value: value,
        primary_key_column: None,
        primary_key_value: None,
    };
    b.update_cell(&update(
        "items",
        pk(&[("id", json!(1)), ("part", json!(2))]),
        "name",
        json!("Ñandú O'Neil"),
    ))
    .await
    .unwrap();
    b.update_cell(&update(
        "items",
        pk(&[("id", json!(1)), ("part", json!(1))]),
        "price",
        serde_json::Value::Null,
    ))
    .await
    .unwrap();
    b.update_cell(&update(
        "log",
        pk(&[("msg", json!("dup")), ("n", json!(1))]),
        "msg",
        json!("cambiado"),
    ))
    .await
    .unwrap();
    b.delete_row(&DeleteRowRequest {
        database: "pyro_ge".into(),
        table: "log".into(),
        primary_keys: pk(&[("msg", json!("solo")), ("n", serde_json::Value::Null)]),
    })
    .await
    .unwrap();
    let items = b
        .execute_query("SELECT name, price FROM pyro_ge.items ORDER BY part", None)
        .await
        .unwrap();
    assert_eq!(items.rows[0][1], serde_json::Value::Null);
    assert_eq!(items.rows[1][0], json!("Ñandú O'Neil"));
    let log = b
        .execute_query(
            "SELECT CAST(msg AS nvarchar(20)), COUNT(*) FROM pyro_ge.log GROUP BY CAST(msg AS nvarchar(20)) ORDER BY 1",
            None,
        )
        .await
        .unwrap();
    assert_eq!(log.rows.len(), 2, "{:?}", log.rows);
    assert_eq!(log.rows[0][0], json!("cambiado"));
    assert_eq!(log.rows[0][1], json!(1));
    assert_eq!(log.rows[1][1], json!(1));
    for sql in [
        "DROP TABLE pyro_ge.items, pyro_ge.log",
        "DROP SCHEMA pyro_ge",
    ] {
        b.execute_query(sql, None).await.expect(sql);
    }
}

/// The Ragnos dataset of the shared fixture, plus what only SQL Server has:
/// schemas, computed columns and `rowversion`.
#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn ragnos_specs_from_sqlserver_tables() {
    use serde_json::json;
    let Some(cfg) = test_config() else {
        return;
    };
    let (backend, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    let cleanup = [
        "DROP TABLE IF EXISTS pyro_rg.invoices",
        "DROP TABLE IF EXISTS pyro_rg.series",
        "DROP TABLE IF EXISTS dbo.orders, dbo.customers, dbo.products, dbo.productlines",
        "DROP SCHEMA IF EXISTS pyro_rg",
    ];
    for sql in cleanup {
        backend.execute_query(sql, None).await.expect(sql);
    }
    for sql in [
        "CREATE TABLE dbo.productlines (productLine nvarchar(50) NOT NULL PRIMARY KEY, \
         textDescription nvarchar(4000))",
        "CREATE TABLE dbo.products (\
           productCode nvarchar(15) NOT NULL PRIMARY KEY, \
           productName nvarchar(70) NOT NULL, \
           productLine nvarchar(50) NOT NULL REFERENCES dbo.productlines (productLine), \
           productScale nvarchar(10) NOT NULL, \
           productVendor nvarchar(50) NOT NULL, \
           productDescription nvarchar(max) NOT NULL, \
           quantityInStock smallint NOT NULL, \
           buyPrice decimal(10,2) NOT NULL, \
           MSRP decimal(10,2) NOT NULL)",
        "CREATE TABLE dbo.customers (\
           id int IDENTITY(1,1) PRIMARY KEY, \
           name nvarchar(80) NOT NULL, \
           active bit NOT NULL DEFAULT 1, \
           size nvarchar(6), \
           created_at datetime2 NOT NULL DEFAULT SYSDATETIME(), \
           credit money NOT NULL DEFAULT 0, \
           visits int, \
           birthday date, \
           notes nvarchar(max))",
        "EXEC sp_addextendedproperty N'MS_Description', N'Nombre del cliente', \
           N'SCHEMA', N'dbo', N'TABLE', N'customers', N'COLUMN', N'name'",
        "CREATE TABLE dbo.orders (\
           id int IDENTITY(1,1) PRIMARY KEY, \
           customer_id int NOT NULL REFERENCES dbo.customers (id))",
        "CREATE SCHEMA pyro_rg",
        "CREATE TABLE pyro_rg.series (code nchar(3) NOT NULL PRIMARY KEY)",
        "CREATE TABLE pyro_rg.invoices (\
           id int IDENTITY(1,1) PRIMARY KEY, \
           serie nchar(3) NOT NULL REFERENCES pyro_rg.series (code), \
           customer_id int NOT NULL REFERENCES dbo.customers (id), \
           status nvarchar(10) NOT NULL DEFAULT N'nueva', \
           price money NOT NULL, \
           total AS price * 2, \
           version rowversion)",
    ] {
        backend.execute_query(sql, None).await.expect(sql);
    }

    let password = cfg.password.clone().unwrap_or_default();
    crate::db::ragnos::tests::check_fixture_specs(&backend, "dbo", &[&password]).await;

    let draft = crate::db::ragnos::draft_from_database(&backend, "pyro_rg", "invoices")
        .await
        .expect("draft invoices");
    let spec = &draft.spec;
    assert_eq!(crate::db::ragnos::validate_spec(spec), vec![]);
    assert_eq!(spec["table"], "pyro_rg.invoices");
    assert_eq!(spec["controller"], "Invoices");
    let fields = spec["fields"].as_array().unwrap();
    let names: Vec<&str> = fields.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["serie", "customer_id", "status", "price"]);
    assert_eq!(fields[0]["search"], json!({"table": "pyro_rg.series"}));
    assert_eq!(fields[1]["search"], json!({"table": "customers"}));
    assert_eq!(fields[2]["default"], "nueva");

    for sql in cleanup {
        backend.execute_query(sql, None).await.expect(sql);
    }
}

/// The rest of a large result is left unread, and the pool goes on with a new connection.
#[tokio::test]
#[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
async fn a_large_read_stops_at_the_limit() {
    let Some(cfg) = test_config() else {
        return;
    };
    let (backend, _) = open_backend(&cfg).await.expect("connect to SQL Server");
    // Reading its billions of rows would never end.
    let sql = "SELECT a.object_id FROM sys.all_objects a \
               CROSS JOIN sys.all_objects b CROSS JOIN sys.all_objects c";
    let limit = crate::db::query::DEFAULT_MAX_INTERACTIVE_ROWS;
    let script = [sql.to_string()];
    for _ in 0..3 {
        let result = backend
            .execute_script(&script, None, None, true)
            .await
            .expect("script");
        assert_eq!(result.statements[0].rows.len(), limit);
        let result = backend.execute_query(sql, None).await.expect("query");
        assert_eq!(result.rows.len(), limit);
        let result = backend.execute_query("SELECT 7", None).await.expect("next");
        assert_eq!(result.rows, vec![vec![serde_json::json!(7)]]);
    }
}
