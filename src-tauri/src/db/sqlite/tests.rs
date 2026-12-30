//! Integration tests against real SQLite files in the temporary directory.

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::connect::{create_database_file, open_backend};
use super::SqliteBackend;
use crate::db::backend::DatabaseBackend;
use crate::db::index;
use crate::db::models::{
    CellUpdateRequest, CreateIndexRequest, DeleteRowRequest, PrimaryKeyCondition, TableDataRequest,
};
use crate::db::{database, table, trigger};

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

/// Database file removed when the test ends.
pub struct TempDatabase {
    pub path: PathBuf,
    pub backend: SqliteBackend,
}

impl TempDatabase {
    pub async fn with_schema(schema: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "pyrostudio-sqlite-{}-{}.db",
            std::process::id(),
            NEXT_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        create_database_file(path.to_str().unwrap()).await.unwrap();
        let (backend, _) = open_backend(path.to_str().unwrap(), false).await.unwrap();
        if !schema.is_empty() {
            backend.execute_query(schema, None).await.unwrap();
        }
        Self { path, backend }
    }

    pub async fn rows(&self, sql: &str) -> Vec<Vec<Value>> {
        self.backend.execute_query(sql, None).await.unwrap().rows
    }
}

impl Drop for TempDatabase {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn condition(column: &str, value: Value) -> PrimaryKeyCondition {
    PrimaryKeyCondition {
        column: column.into(),
        value,
    }
}

#[tokio::test]
async fn converts_every_storage_class_by_value() {
    let db = TempDatabase::with_schema("CREATE TABLE t (a, b, c, d, e)").await;
    db.rows("INSERT INTO t VALUES (42, 2.5, 'texto', x'00FF', NULL)")
        .await;
    db.rows("INSERT INTO t VALUES ('mixto', 7, 3, x'4869', 1.0)")
        .await;
    let rows = db.rows("SELECT a, b, c, d, e FROM t ORDER BY rowid").await;
    assert_eq!(
        rows[0],
        vec![
            json!(42),
            json!(2.5),
            json!("texto"),
            json!("0x00FF"),
            Value::Null
        ]
    );
    // Mixed affinity: each cell keeps its own storage class.
    assert_eq!(
        rows[1],
        vec![json!("mixto"), json!(7), json!(3), json!("Hi"), json!(1.0)]
    );
}

#[tokio::test]
async fn introspects_tables_columns_keys_indexes_foreign_keys_and_views() {
    let db = TempDatabase::with_schema(
        "CREATE TABLE customer (id INTEGER PRIMARY KEY, name VARCHAR(40) NOT NULL);
         CREATE TABLE line (order_id INTEGER, line_no INTEGER, customer_id INTEGER REFERENCES customer(id) ON DELETE CASCADE,
                            qty REAL DEFAULT 1, PRIMARY KEY (order_id, line_no));
         CREATE UNIQUE INDEX idx_line_customer ON line (customer_id, qty);
         CREATE VIEW big_lines AS SELECT * FROM line WHERE qty > 10;
         CREATE TRIGGER line_audit AFTER UPDATE ON line BEGIN SELECT 1; END;",
    )
    .await;
    let backend = &db.backend;

    let schemas = database::list_databases(backend).await.unwrap();
    assert_eq!(schemas[0].name, "main");
    assert_eq!(schemas[0].tables_count, 2);

    let tables = table::list_tables(backend, "main").await.unwrap();
    let kinds: Vec<_> = tables
        .iter()
        .map(|t| (t.name.as_str(), t.table_type.as_str()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("customer", "BASE TABLE"),
            ("line", "BASE TABLE"),
            ("big_lines", "VIEW")
        ]
    );

    let columns = table::get_table_columns(backend, "main", "customer")
        .await
        .unwrap();
    assert_eq!(columns[0].extra, "auto_increment");
    assert_eq!(columns[1].column_type, "VARCHAR(40)");
    assert_eq!(columns[1].data_type, "varchar");
    assert!(!columns[1].is_nullable);

    let key = table::get_table_primary_key(backend, "main", "line")
        .await
        .unwrap();
    assert_eq!(key.columns, vec!["order_id", "line_no"]);

    let indexes = index::list_indexes(backend, "main", "line").await.unwrap();
    assert_eq!(indexes[0].key_name, "PRIMARY");
    assert_eq!(indexes[1].key_name, "idx_line_customer");
    assert!(indexes[1].is_unique);
    assert_eq!(indexes[1].columns.len(), 2);

    let foreign_keys = crate::db::diff::fetch_schema_foreign_keys(backend, "main")
        .await
        .unwrap();
    let line_fk = &foreign_keys["line"][0];
    assert_eq!(line_fk.referenced_table, "customer");
    assert_eq!(line_fk.delete_rule, "CASCADE");

    let triggers = trigger::list_triggers(backend, "main", Some("line"))
        .await
        .unwrap();
    assert_eq!(triggers[0].timing, "AFTER");
    assert_eq!(triggers[0].event, "UPDATE");

    let view_key = table::get_table_primary_key(backend, "main", "big_lines")
        .await
        .unwrap();
    assert!(view_key.columns.is_empty(), "views are not editable");
}

#[tokio::test]
async fn edits_rows_by_primary_key() {
    let db = TempDatabase::with_schema(
        "CREATE TABLE item (a INTEGER, b TEXT, v TEXT, PRIMARY KEY (a, b));
         INSERT INTO item VALUES (1, 'x', 'old'), (1, 'y', 'keep');",
    )
    .await;
    db.backend
        .update_cell(&CellUpdateRequest {
            database: "main".into(),
            table: "item".into(),
            primary_keys: vec![condition("a", json!(1)), condition("b", json!("x"))],
            column_name: "v".into(),
            new_value: json!("new"),
            primary_key_column: None,
            primary_key_value: None,
        })
        .await
        .unwrap();
    assert_eq!(
        db.rows("SELECT v FROM item ORDER BY b").await,
        vec![vec![json!("new")], vec![json!("keep")]]
    );

    db.backend
        .delete_row(&DeleteRowRequest {
            database: "main".into(),
            table: "item".into(),
            primary_keys: vec![condition("a", json!(1)), condition("b", json!("y"))],
        })
        .await
        .unwrap();
    assert_eq!(
        db.rows("SELECT count(*) FROM item").await,
        vec![vec![json!(1)]]
    );
}

#[tokio::test]
async fn tables_without_primary_key_are_edited_through_rowid() {
    let db = TempDatabase::with_schema(
        "CREATE TABLE note (body TEXT);
         INSERT INTO note VALUES ('same'), ('same');",
    )
    .await;
    let backend = &db.backend;
    let key = table::get_table_primary_key(backend, "main", "note")
        .await
        .unwrap();
    assert_eq!(key.columns, vec!["rowid"]);

    let page = table::query_table_data(
        backend,
        TableDataRequest {
            database: "main".into(),
            table: "note".into(),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(page.columns, vec!["rowid", "body"]);
    assert_eq!(page.total_rows, Some(2));
    let second_rowid = page.rows[1][0].clone();

    backend
        .update_cell(&CellUpdateRequest {
            database: "main".into(),
            table: "note".into(),
            primary_keys: vec![condition("rowid", second_rowid.clone())],
            column_name: "body".into(),
            new_value: json!("changed"),
            primary_key_column: None,
            primary_key_value: None,
        })
        .await
        .unwrap();
    backend
        .delete_row(&DeleteRowRequest {
            database: "main".into(),
            table: "note".into(),
            primary_keys: vec![condition("rowid", json!(1))],
        })
        .await
        .unwrap();
    assert_eq!(
        db.rows("SELECT rowid, body FROM note").await,
        vec![vec![second_rowid, json!("changed")]]
    );
}

#[tokio::test]
async fn query_table_data_paginates_without_blocking_count() {
    let db = TempDatabase::with_schema(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO items VALUES (1, 'a'), (2, 'b'), (3, 'c'), (4, 'd'), (5, 'e');",
    )
    .await;

    // First page: more rows exist, so total_rows is deferred (None on SQLite) and has_more is true.
    let first = table::query_table_data(
        &db.backend,
        TableDataRequest {
            database: "main".into(),
            table: "items".into(),
            limit: 2,
            offset: 0,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(first.rows.len(), 2);
    assert!(first.has_more);
    assert_eq!(first.total_rows, None);
    assert!(!first.total_rows_estimated);

    // Final page: fewer than limit rows returned, so exact total is known without COUNT(*).
    let last = table::query_table_data(
        &db.backend,
        TableDataRequest {
            database: "main".into(),
            table: "items".into(),
            limit: 2,
            offset: 4,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(last.rows.len(), 1);
    assert!(!last.has_more);
    assert_eq!(last.total_rows, Some(5));
    assert!(!last.total_rows_estimated);
}

#[tokio::test]
async fn shadowed_rowid_falls_back_to_another_alias() {
    let db = TempDatabase::with_schema("CREATE TABLE odd (rowid TEXT, v TEXT)").await;
    let key = table::get_table_primary_key(&db.backend, "main", "odd")
        .await
        .unwrap();
    assert_eq!(key.columns, vec!["_rowid_"]);
}

#[tokio::test]
async fn script_keeps_first_result_set_and_stops_at_failing_statement() {
    let db =
        TempDatabase::with_schema("CREATE TABLE t (v INTEGER); INSERT INTO t VALUES (1);").await;
    let result = db
        .backend
        .execute_query(
            "SELECT v FROM t; SELECT * FROM missing; INSERT INTO t VALUES (2);",
            None,
        )
        .await
        .unwrap();
    assert_eq!(result.rows, vec![vec![json!(1)]]);
    assert!(result.warning.unwrap().contains("missing"));
    assert_eq!(
        db.rows("SELECT count(*) FROM t").await,
        vec![vec![json!(1)]]
    );

    let error = db
        .backend
        .execute_query(
            "INSERT INTO t VALUES (3); INSERT INTO missing VALUES (1); INSERT INTO t VALUES (4);",
            None,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("missing"));
    assert_eq!(
        db.rows("SELECT v FROM t ORDER BY v").await,
        vec![vec![json!(1)], vec![json!(3)]],
        "statements after the failure must not run"
    );
}

#[tokio::test]
async fn transactions_roll_back_on_failure() {
    let db = TempDatabase::with_schema("CREATE TABLE t (v INTEGER UNIQUE)").await;
    let statements = vec![
        "INSERT INTO t VALUES (1)".to_string(),
        "INSERT INTO t VALUES (1)".to_string(),
    ];
    assert!(db
        .backend
        .execute_transaction(&statements, Some("main"))
        .await
        .is_err());
    assert_eq!(
        db.rows("SELECT count(*) FROM t").await,
        vec![vec![json!(0)]]
    );
}

#[tokio::test]
async fn creates_and_drops_indexes_with_sqlite_syntax() {
    let db = TempDatabase::with_schema("CREATE TABLE t (a INTEGER, b TEXT)").await;
    index::create_index(
        &db.backend,
        CreateIndexRequest {
            database: "main".into(),
            table: "t".into(),
            index_name: "idx_ab".into(),
            index_type: "UNIQUE".into(),
            columns: vec!["a".into(), "b".into()],
            comment: None,
        },
    )
    .await
    .unwrap();
    let indexes = index::list_indexes(&db.backend, "main", "t").await.unwrap();
    assert_eq!(indexes[0].key_name, "idx_ab");
    index::drop_index(&db.backend, "main", "t", "idx_ab")
        .await
        .unwrap();
    assert!(index::list_indexes(&db.backend, "main", "t")
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn cancel_interrupts_a_running_query() {
    let db = TempDatabase::with_schema("").await;
    let backend = db.backend.clone();
    let running = tokio::spawn(async move {
        backend
            .execute_query_cancellable(
                "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT count(*) FROM c",
                None,
                Some("q1"),
            )
            .await
    });
    let mut cancelled = false;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        if db.backend.cancel_query("q1").await.unwrap() {
            cancelled = true;
            break;
        }
    }
    assert!(cancelled, "the query was registered for cancellation");
    let error = running.await.unwrap().unwrap_err();
    assert!(error.to_string().to_lowercase().contains("interrupt"));
}

#[tokio::test]
async fn inspector_reports_rows_and_stored_ddl() {
    let db = TempDatabase::with_schema(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT);
         CREATE INDEX idx_v ON t (v);
         INSERT INTO t (v) VALUES ('a'), ('b');",
    )
    .await;
    let details = crate::db::inspector::get_table_inspector_details(&db.backend, "main", "t")
        .await
        .unwrap();
    assert_eq!(details.statistics.engine, "SQLite");
    assert_eq!(details.statistics.table_rows, 2);
    assert!(details.ddl.starts_with("CREATE TABLE t"));
    assert!(details.ddl.contains("CREATE INDEX idx_v ON t (v);"));
    assert_eq!(details.structure.len(), 2);
}

mod column_changes {
    use super::*;
    use crate::db::sqlite::alter::{apply_script, plan_column_change, ColumnChangeRequest};

    const SCHEMA: &str = "CREATE TABLE customer (id INTEGER PRIMARY KEY);
        INSERT INTO customer VALUES (1);
        CREATE TABLE line (
            id INTEGER PRIMARY KEY,
            customer_id INTEGER REFERENCES customer(id),
            qty TEXT NOT NULL DEFAULT '1' CHECK (length(qty) < 10)
        );
        INSERT INTO line VALUES (10, 1, '3'), (11, 1, '4');
        CREATE INDEX idx_line_qty ON line (qty);
        CREATE TABLE audit (msg TEXT);
        CREATE TRIGGER line_audit AFTER UPDATE ON line BEGIN INSERT INTO audit VALUES ('changed'); END;
        CREATE VIEW big_lines AS SELECT * FROM line WHERE qty > 3;";

    fn change_qty(new_type: &str, nullable: bool, default: Option<&str>) -> ColumnChangeRequest {
        ColumnChangeRequest {
            database: "main".into(),
            table: "line".into(),
            column: "qty".into(),
            new_name: "qty".into(),
            new_type: new_type.into(),
            nullable,
            default_value: default.map(str::to_string),
        }
    }

    #[tokio::test]
    async fn rebuild_changes_the_type_and_keeps_data_indexes_triggers_and_views() {
        let db = TempDatabase::with_schema(SCHEMA).await;
        let req = change_qty("INTEGER", false, Some("1"));
        let script = plan_column_change(&db.backend, &req).await.unwrap();
        assert_eq!(script.first().unwrap(), "PRAGMA foreign_keys = OFF;");
        assert!(script
            .iter()
            .any(|s| s.starts_with("PRAGMA foreign_key_check")
                || s.contains("pragma_foreign_key_check")));
        assert_eq!(script.last().unwrap(), "PRAGMA foreign_keys = ON;");

        apply_script(&db.backend, &script).await.unwrap();

        let columns = table::get_table_columns(&db.backend, "main", "line")
            .await
            .unwrap();
        assert_eq!(columns[2].column_type, "INTEGER");
        assert_eq!(
            db.rows("SELECT id, qty, typeof(qty) FROM line ORDER BY id")
                .await,
            vec![
                vec![json!(10), json!(3), json!("integer")],
                vec![json!(11), json!(4), json!("integer")],
            ]
        );
        let indexes = index::list_indexes(&db.backend, "main", "line")
            .await
            .unwrap();
        assert!(indexes.iter().any(|index| index.key_name == "idx_line_qty"));
        assert_eq!(
            trigger::list_triggers(&db.backend, "main", Some("line"))
                .await
                .unwrap()
                .len(),
            1
        );
        db.rows("UPDATE line SET qty = 5 WHERE id = 10").await;
        assert_eq!(
            db.rows("SELECT count(*) FROM audit").await,
            vec![vec![json!(1)]]
        );
        assert_eq!(
            db.rows("SELECT count(*) FROM big_lines").await,
            vec![vec![json!(2)]]
        );
        // CHECK and REFERENCES survive the rebuild; foreign keys are back on.
        assert!(db
            .backend
            .execute_query("INSERT INTO line VALUES (12, 1, 12345678901)", None)
            .await
            .is_err());
        assert!(db
            .backend
            .execute_query("INSERT INTO line VALUES (13, 99, 1)", None)
            .await
            .is_err());
        assert_eq!(db.rows("PRAGMA foreign_key_check").await.len(), 0);
    }

    #[tokio::test]
    async fn rebuild_rolls_back_when_foreign_keys_would_break() {
        let db = TempDatabase::with_schema(SCHEMA).await;
        // A dangling reference that the rebuild's foreign_key_check detects.
        db.rows("PRAGMA foreign_keys = OFF").await;
        db.rows("INSERT INTO line VALUES (20, 99, '1')").await;
        db.rows("PRAGMA foreign_keys = ON").await;

        let script = plan_column_change(&db.backend, &change_qty("INTEGER", false, Some("1")))
            .await
            .unwrap();
        let error = apply_script(&db.backend, &script).await.unwrap_err();
        assert!(error.to_string().contains("foreign_key_check"), "{error}");

        let columns = table::get_table_columns(&db.backend, "main", "line")
            .await
            .unwrap();
        assert_eq!(
            columns[2].column_type, "TEXT",
            "the original table is untouched"
        );
        assert_eq!(
            db.rows("SELECT count(*) FROM line").await,
            vec![vec![json!(3)]]
        );
        assert_eq!(db.rows("PRAGMA foreign_keys").await, vec![vec![json!(1)]]);
    }

    #[tokio::test]
    async fn renaming_only_uses_alter_table_rename_column() {
        let db = TempDatabase::with_schema(SCHEMA).await;
        let mut req = change_qty("TEXT", false, Some("'1'"));
        req.new_name = "quantity".into();
        let script = plan_column_change(&db.backend, &req).await.unwrap();
        assert_eq!(
            script,
            vec!["ALTER TABLE \"main\".\"line\" RENAME COLUMN \"qty\" TO \"quantity\";"]
        );
        apply_script(&db.backend, &script).await.unwrap();
        assert_eq!(
            db.rows("SELECT quantity FROM line WHERE id = 10").await,
            vec![vec![json!("3")]]
        );

        let mut same = change_qty("TEXT", false, Some("'1'"));
        same.column = "quantity".into();
        same.new_name = "quantity".into();
        assert!(plan_column_change(&db.backend, &same)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn vacuum_into_creates_a_consistent_copy_of_database() {
        let db = TempDatabase::with_schema(
            "CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT); INSERT INTO t VALUES (1, 'hello');",
        )
        .await;
        let backup_path = std::env::temp_dir().join(format!(
            "pyrostudio-backup-{}-{}.db",
            std::process::id(),
            NEXT_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&backup_path);
        let backup_str = backup_path.to_str().unwrap();

        let escaped = crate::db::sql_utils::sql_string_literal(
            &crate::db::dialect::SQLITE_DIALECT,
            backup_str,
        );
        db.backend
            .execute_query(&format!("VACUUM INTO {escaped};"), None)
            .await
            .unwrap();

        assert!(backup_path.exists());
        let (backup_backend, _) = open_backend(backup_str, false).await.unwrap();
        let res = backup_backend
            .execute_query("SELECT v FROM t WHERE id = 1;", None)
            .await
            .unwrap();
        assert_eq!(res.rows[0][0], "hello");
        let _ = std::fs::remove_file(&backup_path);
    }

    #[tokio::test]
    async fn runs_multiple_statements_in_script() {
        let db = TempDatabase::with_schema("").await;
        let script = "CREATE TABLE a (id INT); INSERT INTO a VALUES (1); SELECT * FROM a;";
        let res = db.backend.execute_query(script, None).await.unwrap();
        assert_eq!(res.rows.len(), 1);

        // The first result set is returned.
        let res2 = db
            .backend
            .execute_query("SELECT 1; SELECT 2;", None)
            .await
            .unwrap();
        assert_eq!(res2.rows[0][0], 1);

        // A leading DML statement does not hide the trailing SELECT.
        let script3 = "INSERT INTO a VALUES (2); SELECT id FROM a;";
        let res3 = db.backend.execute_query(script3, None).await.unwrap();
        assert_eq!(res3.rows.len(), 2);

        let script_error = "INSERT INTO a VALUES (3); INSERT INTO nonexistent_table VALUES (4);";
        let res_err = db.backend.execute_query(script_error, None).await;
        assert!(res_err.is_err());
        assert!(res_err
            .unwrap_err()
            .to_string()
            .contains("nonexistent_table"));
    }
}

#[tokio::test]
async fn read_only_connection_is_enforced_by_sqlite_itself() {
    let db = TempDatabase::with_schema("CREATE TABLE t (id INTEGER PRIMARY KEY);").await;
    // Also switch journal_mode to DELETE (the default for external SQLite files)
    // to verify read_only(true) does not fail trying to switch to WAL.
    db.backend
        .execute_query("PRAGMA journal_mode = DELETE;", None)
        .await
        .unwrap();
    let (read_only, _) = open_backend(db.path.to_str().unwrap(), true).await.unwrap();
    // Straight to the engine, bypassing the `read_only` SQL filter and attempting to disable query_only.
    assert!(read_only
        .execute_query(
            "PRAGMA query_only = OFF; INSERT INTO t (id) VALUES (1)",
            None
        )
        .await
        .is_err());
    assert!(read_only
        .execute_query("INSERT INTO t (id) VALUES (1)", None)
        .await
        .is_err());
    assert!(read_only
        .execute_query("SELECT COUNT(*) FROM t", None)
        .await
        .is_ok());
    read_only.close().await;
}

// ── Schema designer migrations against a real file ──────────────────────────

mod designer {
    use super::TempDatabase;
    use crate::db::backend::DatabaseBackend;
    use crate::db::engine::DbEngine;
    use crate::db::schema_design::{build_migration, fetch_design_schema, DesignedSchema};

    async fn migrate(
        db: &TempDatabase,
        edit: impl FnOnce(&mut DesignedSchema),
    ) -> Result<(), String> {
        let current = fetch_design_schema(&db.backend, "main").await.unwrap();
        let mut desired = current.clone();
        edit(&mut desired);
        let migration = build_migration("main", DbEngine::Sqlite, &current, &desired)
            .map_err(|e| e.to_string())?;
        let statements: Vec<String> = migration.up.iter().map(|s| s.sql.clone()).collect();
        let result = db
            .backend
            .execute_script(&statements, None, None, true)
            .await
            .map_err(|e| e.to_string())?;
        if result.success {
            Ok(())
        } else {
            Err(result.error.unwrap_or_default())
        }
    }

    fn table<'a>(
        schema: &'a mut DesignedSchema,
        name: &str,
    ) -> &'a mut crate::db::schema_design::DesignTable {
        schema.tables.iter_mut().find(|t| t.name == name).unwrap()
    }

    #[tokio::test]
    async fn rebuild_keeps_unique_check_indexes_triggers_and_data() {
        let db = TempDatabase::with_schema(
            "CREATE TABLE productos (
                id INTEGER PRIMARY KEY,
                sku TEXT NOT NULL UNIQUE,
                precio REAL CHECK (precio >= 0),
                creado TEXT DEFAULT (datetime('now'))
            );
            CREATE INDEX idx_precio ON productos(precio);
            CREATE TABLE log (msg TEXT);
            CREATE TRIGGER trg_log AFTER INSERT ON productos BEGIN INSERT INTO log VALUES ('nuevo'); END;
            INSERT INTO productos (id, sku, precio) VALUES (1, 'A-1', 10.5);",
        )
        .await;

        migrate(&db, |s| {
            let t = table(s, "productos");
            t.columns
                .iter_mut()
                .find(|c| c.name == "precio")
                .unwrap()
                .column_type = "NUMERIC".into();
            let mut nota = t.columns[1].clone();
            nota.name = "nota".into();
            nota.original_name = None;
            nota.column_type = "TEXT".into();
            nota.nullable = true;
            t.columns.push(nota);
        })
        .await
        .unwrap();

        let create = db
            .rows("SELECT sql FROM sqlite_master WHERE name = 'productos'")
            .await[0][0]
            .to_string();
        assert!(
            create.contains("UNIQUE") && create.contains("CHECK"),
            "{create}"
        );
        assert!(
            create.contains("NUMERIC") && create.contains("nota"),
            "{create}"
        );
        assert!(create.contains("datetime('now')"), "{create}");
        let objects = db
            .rows("SELECT name FROM sqlite_master WHERE name IN ('idx_precio', 'trg_log')")
            .await;
        assert_eq!(objects.len(), 2);
        assert_eq!(db.rows("SELECT sku FROM productos").await[0][0], "A-1");
        // UNIQUE still enforced and the trigger still fires.
        assert!(db
            .backend
            .execute_query(
                "INSERT INTO productos (sku, precio) VALUES ('A-1', 1)",
                None
            )
            .await
            .is_err());
        db.backend
            .execute_query(
                "INSERT INTO productos (sku, precio) VALUES ('B-2', 1)",
                None,
            )
            .await
            .unwrap();
        // One row from the setup insert, one from this insert.
        assert_eq!(db.rows("SELECT count(*) FROM log").await[0][0], 2);
    }

    #[tokio::test]
    async fn broken_foreign_keys_abort_and_roll_back() {
        let db = TempDatabase::with_schema(
            "CREATE TABLE padres (id INTEGER PRIMARY KEY);
            CREATE TABLE hijos (id INTEGER PRIMARY KEY, padre_id INTEGER REFERENCES padres(id), nombre TEXT);
            PRAGMA foreign_keys = OFF;
            INSERT INTO hijos VALUES (1, 99, 'huérfano');",
        )
        .await;

        let error = migrate(&db, |s| {
            let t = table(s, "hijos");
            t.columns
                .iter_mut()
                .find(|c| c.name == "nombre")
                .unwrap()
                .column_type = "VARCHAR(20)".into();
        })
        .await
        .unwrap_err();
        assert!(error.contains("foreign_key_check"), "{error}");
        let create = db
            .rows("SELECT sql FROM sqlite_master WHERE name = 'hijos'")
            .await[0][0]
            .to_string();
        assert!(!create.contains("VARCHAR"), "rolled back: {create}");
        let leftovers = db
            .rows("SELECT name FROM sqlite_master WHERE name LIKE 'pyro_rebuild_%'")
            .await;
        assert!(leftovers.is_empty());
    }

    #[tokio::test]
    async fn renames_keep_rows() {
        let db = TempDatabase::with_schema(
            "CREATE TABLE clientes (id INTEGER PRIMARY KEY, nombre TEXT);
            INSERT INTO clientes VALUES (1, 'Ana');",
        )
        .await;
        migrate(&db, |s| {
            let t = table(s, "clientes");
            t.name = "personas".into();
            t.columns[1].name = "nombre_completo".into();
        })
        .await
        .unwrap();
        assert_eq!(
            db.rows("SELECT nombre_completo FROM personas").await[0][0],
            "Ana"
        );
    }

    #[tokio::test]
    async fn primary_key_can_be_set_on_existing_columns() {
        let db = TempDatabase::with_schema(
            "CREATE TABLE lineas (pedido INTEGER NOT NULL, producto INTEGER NOT NULL, cantidad INTEGER);
            INSERT INTO lineas VALUES (1, 10, 2);",
        )
        .await;
        migrate(&db, |s| {
            for c in &mut table(s, "lineas").columns {
                c.primary_key = c.name != "cantidad";
            }
        })
        .await
        .unwrap();
        let keys = db
            .rows("SELECT name FROM pragma_table_info('lineas') WHERE pk > 0 ORDER BY pk")
            .await;
        assert_eq!(keys.len(), 2);
        assert_eq!(db.rows("SELECT cantidad FROM lineas").await[0][0], 2);
    }

    #[tokio::test]
    async fn autoincrement_is_read_as_declared_and_can_be_turned_on() {
        let db = TempDatabase::with_schema(
            "CREATE TABLE notas (id INTEGER PRIMARY KEY, texto TEXT);
            INSERT INTO notas VALUES (5, 'hola');",
        )
        .await;
        let current = fetch_design_schema(&db.backend, "main").await.unwrap();
        assert!(
            !current.tables[0].columns[0].auto_increment,
            "rowid alias without AUTOINCREMENT"
        );
        migrate(&db, |s| table(s, "notas").columns[0].auto_increment = true)
            .await
            .unwrap();
        let create = db
            .rows("SELECT sql FROM sqlite_master WHERE name = 'notas'")
            .await[0][0]
            .to_string();
        assert!(create.contains("AUTOINCREMENT"), "{create}");
        assert_eq!(
            db.rows("SELECT texto FROM notas WHERE id = 5").await[0][0],
            "hola"
        );
    }

    #[tokio::test]
    async fn autoincrement_requires_a_single_integer_key() {
        let db = TempDatabase::with_schema("CREATE TABLE t (id BIGINT PRIMARY KEY, a TEXT);").await;
        let error = migrate(&db, |s| table(s, "t").columns[0].auto_increment = true)
            .await
            .unwrap_err();
        assert!(error.contains("INTEGER"), "{error}");
    }

    #[tokio::test]
    async fn indexed_column_can_be_dropped_through_a_rebuild() {
        let db = TempDatabase::with_schema(
            "CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT, b TEXT);
            CREATE INDEX idx_a ON t(a);
            CREATE INDEX idx_b ON t(b);
            INSERT INTO t VALUES (1, 'x', 'y');",
        )
        .await;
        // Plain DROP COLUMN refuses an indexed column.
        assert!(db
            .backend
            .execute_query("ALTER TABLE t DROP COLUMN a", None)
            .await
            .is_err());
        migrate(&db, |s| table(s, "t").columns.retain(|c| c.name != "a"))
            .await
            .unwrap();
        let columns = db.rows("SELECT name FROM pragma_table_info('t')").await;
        assert_eq!(columns.len(), 2);
        let indexes = db
            .rows("SELECT name FROM sqlite_master WHERE type = 'index' AND name LIKE 'idx_%'")
            .await;
        assert_eq!(indexes, vec![vec![serde_json::json!("idx_b")]]);
        assert_eq!(db.rows("SELECT b FROM t").await[0][0], "y");
    }
}

#[tokio::test]
async fn failing_trigger_edit_restores_the_original_trigger() {
    // #33: the DROP used to run first and a broken new version destroyed the trigger.
    let db = TempDatabase::with_schema("CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER)").await;
    db.rows("CREATE TABLE audit (n INTEGER)").await;
    db.rows("CREATE TRIGGER trg_t AFTER INSERT ON t BEGIN INSERT INTO audit VALUES (NEW.n); END")
        .await;

    let broken = "CREATE TRIGGER trg_t AFTER INSERT ON missing_table BEGIN SELECT 1; END";
    let error = trigger::save_trigger(&db.backend, "main", Some("trg_t"), None, broken)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("restauró"), "{error}");

    let triggers = trigger::list_triggers(&db.backend, "main", Some("t"))
        .await
        .unwrap();
    assert_eq!(triggers.len(), 1);
    db.rows("INSERT INTO t (n) VALUES (7)").await;
    assert_eq!(db.rows("SELECT n FROM audit").await, vec![vec![json!(7)]]);
}

/// The query never ends: it answers because reading stops with enough rows, and
/// the next query does not wait for the rest.
#[tokio::test]
async fn an_endless_query_answers_with_the_first_rows() {
    let database = TempDatabase::with_schema("").await;
    let backend = &database.backend;
    let sql = "WITH RECURSIVE n AS (SELECT 1 AS x UNION ALL SELECT x + 1 FROM n) SELECT x FROM n";
    let limit = crate::db::query::DEFAULT_MAX_INTERACTIVE_ROWS;
    let script = [sql.to_string()];
    for _ in 0..3 {
        let result = backend
            .execute_script(&script, None, None, true)
            .await
            .unwrap();
        assert_eq!(result.statements[0].rows.len(), limit);
        let result = backend.execute_query(sql, None).await.unwrap();
        assert_eq!(result.rows.len(), limit);
        backend.execute_query("SELECT 1", None).await.unwrap();
    }
}
