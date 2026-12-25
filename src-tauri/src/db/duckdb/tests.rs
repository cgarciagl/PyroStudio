//! Integration tests against real DuckDB files in the temporary directory.

use serde_json::{json, Value};
use tempfile::TempDir;

use super::connect::{claim_file, create_database_file, open_backend, probe_file};
use super::DuckDbBackend;
use crate::db::backend::DatabaseBackend;
use crate::db::backend_contract::{run_database_backend_contract, ContractSpec};
use crate::db::engine::DbEngine;
use crate::db::introspect::introspector;
use crate::db::models::{
    CellUpdateRequest, CreateIndexRequest, DeleteRowRequest, PrimaryKeyCondition, SqlDumpRequest,
    SqlRestoreRequest, TableDataRequest,
};
use crate::db::restore::execute_sql_restore;
use crate::db::schema_design::{
    build_migration, fetch_design_schema, plan_migration, run_migration, DesignColumn,
    DesignForeignKey, DesignTable, DesignedSchema,
};
use crate::db::sql_dump::export_sql_dump;
use crate::db::transfer::{
    run_transfer, TableTransferItem, TableTransferMode, TransferOptions, TransferRequest,
};
use crate::db::{database, index, sequence, table, trigger};

/// Database file removed when the test ends.
pub struct TempDatabase {
    pub backend: DuckDbBackend,
    pub path: String,
    _folder: TempDir,
}

impl TempDatabase {
    pub async fn with_schema(schema: &str) -> Self {
        Self::named("tienda.duckdb", schema).await
    }

    pub async fn named(file: &str, schema: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(file).to_str().unwrap().to_string();
        create_database_file(&path).await.unwrap();
        let (backend, _) = open_backend(&path, false).await.unwrap();
        if !schema.is_empty() {
            backend.execute_batch(&[schema], None).await.unwrap();
        }
        Self {
            backend,
            path,
            _folder: folder,
        }
    }

    pub async fn rows(&self, sql: &str) -> Vec<Vec<Value>> {
        match self.backend.execute_query(sql, None).await {
            Ok(result) => result.rows,
            Err(error) => panic!("{sql}\n{error}"),
        }
    }

    async fn design(&self) -> DesignedSchema {
        fetch_design_schema(&self.backend, "main").await.unwrap()
    }

    /// Migrates to `desired`, checks nothing is left to do, and undoes it.
    async fn migrate(&self, desired: &DesignedSchema) -> Vec<String> {
        self.apply(desired, true).await
    }

    async fn apply(&self, desired: &DesignedSchema, undo: bool) -> Vec<String> {
        let current = self.design().await;
        let migration = plan_migration(&self.backend, "main", desired)
            .await
            .unwrap();
        run_migration(&self.backend, "main", &migration)
            .await
            .unwrap_or_else(|error| panic!("{error}\n{}", migration.up_sql));
        let mut wanted = super::design::follow_renames(desired);
        for table in &mut wanted.tables {
            table.original_name = None;
            for column in &mut table.columns {
                column.original_name = None;
            }
        }
        let after = self.design().await;
        let again = build_migration("main", DbEngine::DuckDb, &after, &wanted).unwrap();
        assert!(!again.has_changes, "{}", again.up_sql);
        if !undo {
            return migration.warnings;
        }
        let mut down = migration.clone();
        down.up = migration.down.clone();
        run_migration(&self.backend, "main", &down)
            .await
            .unwrap_or_else(|error| panic!("{error}\n{}", migration.down_sql));
        let restored = self.design().await;
        let back = build_migration("main", DbEngine::DuckDb, &restored, &current).unwrap();
        assert!(!back.has_changes, "{}", back.up_sql);
        run_migration(&self.backend, "main", &migration)
            .await
            .unwrap();
        migration.warnings
    }
}

fn condition(column: &str, value: Value) -> PrimaryKeyCondition {
    PrimaryKeyCondition {
        column: column.into(),
        value,
    }
}

fn browse(table: &str) -> TableDataRequest {
    TableDataRequest {
        database: "main".into(),
        table: table.into(),
        limit: 100,
        offset: 0,
        order_by: None,
        order_dir: None,
        filter_sql: None,
    }
}

const SHOP: &str = r#"
CREATE SEQUENCE clientes_seq;
CREATE TABLE clientes (
    id INTEGER PRIMARY KEY DEFAULT nextval('clientes_seq'),
    nombre VARCHAR COLLATE nocase NOT NULL,
    correo VARCHAR UNIQUE,
    saldo DECIMAL(12, 2) DEFAULT 0,
    doble DECIMAL(13, 2) GENERATED ALWAYS AS (saldo * 2) VIRTUAL,
    alta TIMESTAMP DEFAULT now(),
    CHECK (saldo >= 0)
);
CREATE TABLE pedidos (
    id INTEGER PRIMARY KEY,
    cliente_id INTEGER REFERENCES clientes (id),
    "fecha de envío" DATE,
    nota VARCHAR DEFAULT 'sin nota'
);
CREATE INDEX pedidos_fecha ON pedidos ("fecha de envío", cliente_id);
CREATE TABLE bitacora (texto VARCHAR);
CREATE TRIGGER pedidos_tr AFTER INSERT ON pedidos REFERENCING NEW TABLE AS nuevos
    FOR EACH STATEMENT INSERT INTO bitacora SELECT nota FROM nuevos;
CREATE VIEW grandes AS SELECT * FROM clientes WHERE saldo > 100;
COMMENT ON TABLE clientes IS 'Quien compra';
COMMENT ON COLUMN clientes.saldo IS 'Lo que debe';
INSERT INTO clientes (nombre, correo, saldo) VALUES ('Ana', 'a@x.mx', 150.5), ('Beto', NULL, 0);
INSERT INTO pedidos VALUES (1, 1, DATE '2026-12-24', 'urgente');
"#;

#[tokio::test]
async fn satisfies_the_backend_contract() {
    let db = TempDatabase::with_schema("").await;
    let table = "contract_items";
    let spec = ContractSpec {
        engine: DbEngine::DuckDb,
        database: Some("main".into()),
        table: table.into(),
        create_table_sql: format!(
            "CREATE TABLE \"{table}\" (id INTEGER PRIMARY KEY, label VARCHAR NOT NULL)"
        ),
        drop_table_sql: format!("DROP TABLE IF EXISTS \"{table}\""),
        insert_row_sql: |t, id, label| {
            format!("INSERT INTO \"{t}\" (id, label) VALUES ({id}, '{label}')")
        },
        param_insert_prefix: format!("INSERT INTO \"{table}\" (id, label) VALUES ("),
        select_all_sql: format!("SELECT id, label FROM \"{table}\" ORDER BY id"),
        select_empty_sql: format!("SELECT id, label FROM \"{table}\" WHERE 1 = 0"),
        supports_transactions: true,
        supports_pinned_session: true,
        supports_snapshot_session: true,
        supports_dedicated_session: true,
        slow_query_sql: Some(
            "SELECT sum(a.range * b.range) FROM range(3000000) a, range(3000) b".into(),
        ),
    };
    run_database_backend_contract(&db.backend, &spec).await;
}

#[tokio::test]
async fn reads_the_catalog() {
    let db = TempDatabase::with_schema(SHOP).await;
    let backend = &db.backend;
    db.rows("CREATE SCHEMA \"otro esquema\"").await;
    let schemas = database::list_databases(backend).await.unwrap();
    let names: Vec<_> = schemas
        .iter()
        .map(|s| (s.name.as_str(), s.tables_count))
        .collect();
    assert_eq!(names, vec![("main", 3), ("otro esquema", 0)]);

    let tables = table::list_tables(backend, "main").await.unwrap();
    let kinds: Vec<_> = tables
        .iter()
        .map(|t| (t.name.as_str(), t.table_type.as_str(), t.rows_count))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("bitacora", "BASE TABLE", Some(1)),
            ("clientes", "BASE TABLE", Some(2)),
            ("pedidos", "BASE TABLE", Some(1)),
            ("grandes", "VIEW", None),
        ]
    );
    assert_eq!(tables[1].comment.as_deref(), Some("Quien compra"));

    let columns = table::get_table_columns(backend, "main", "clientes")
        .await
        .unwrap();
    assert_eq!(
        (columns[0].extra.as_str(), columns[0].column_key.as_str()),
        ("auto_increment", "PRI")
    );
    assert!(!columns[1].is_nullable);
    assert_eq!(
        (
            columns[3].column_type.as_str(),
            columns[3].data_type.as_str()
        ),
        ("DECIMAL(12,2)", "decimal")
    );
    assert_eq!(columns[3].comment, "Lo que debe");
    assert_eq!(columns[4].extra, "VIRTUAL GENERATED");

    let keyless = table::get_table_primary_key(backend, "main", "bitacora")
        .await
        .unwrap();
    assert_eq!(keyless.columns, vec!["rowid"]);
    assert!(table::get_table_primary_key(backend, "main", "grandes")
        .await
        .unwrap()
        .columns
        .is_empty());

    let indexes = index::list_indexes(backend, "main", "pedidos")
        .await
        .unwrap();
    assert_eq!(indexes[0].key_name, "PRIMARY");
    assert_eq!(indexes[1].key_name, "pedidos_fecha");
    let of_index: Vec<_> = indexes[1]
        .columns
        .iter()
        .map(|c| c.column_name.as_str())
        .collect();
    assert_eq!(of_index, vec!["fecha de envío", "cliente_id"]);

    let keys = crate::db::diff::fetch_schema_foreign_keys(backend, "main")
        .await
        .unwrap();
    assert_eq!(keys["pedidos"][0].referenced_table, "clientes");
    assert_eq!(keys["pedidos"][0].referenced_column, "id");

    let triggers = trigger::list_triggers(backend, "main", Some("pedidos"))
        .await
        .unwrap();
    assert_eq!(
        (
            triggers[0].name.as_str(),
            triggers[0].timing.as_str(),
            triggers[0].event.as_str()
        ),
        ("pedidos_tr", "AFTER", "INSERT")
    );
    let detail = trigger::get_trigger_definition(backend, "main", "pedidos_tr", None)
        .await
        .unwrap();
    assert!(detail.ddl.starts_with("CREATE TRIGGER"), "{}", detail.ddl);

    let storage = introspector(backend)
        .table_storage(backend, "main", "clientes")
        .await
        .unwrap();
    assert_eq!(storage.statistics.table_rows, 2);
    assert!(
        storage
            .ddl
            .starts_with("CREATE SEQUENCE IF NOT EXISTS clientes_seq"),
        "{}",
        storage.ddl
    );
    assert!(storage.ddl.contains("COMMENT ON COLUMN"), "{}", storage.ddl);

    let schema = table::get_database_completion_schema(backend, "main")
        .await
        .unwrap();
    assert_eq!(schema["bitacora"], vec!["texto"]);

    let sequences = sequence::list_sequences(backend, "main").await.unwrap();
    assert_eq!(
        (sequences[0].name.as_str(), sequences[0].next_value),
        ("clientes_seq", Some(3))
    );
}

#[tokio::test]
async fn edits_cells_with_and_without_a_key() {
    let db = TempDatabase::with_schema(SHOP).await;
    let update =
        |table: &str, column: &str, value: Value, key: PrimaryKeyCondition| CellUpdateRequest {
            database: "main".into(),
            table: table.into(),
            column_name: column.into(),
            new_value: value,
            primary_key_column: None,
            primary_key_value: None,
            primary_keys: vec![key],
        };
    let request = update(
        "clientes",
        "saldo",
        json!("99.95"),
        condition("id", json!(1)),
    );
    db.backend.update_cell(&request).await.unwrap();
    // DuckDB writes the whole row again when the column has an index.
    let request = update("clientes", "correo", Value::Null, condition("id", json!(1)));
    let error = db
        .backend
        .update_cell(&request)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("UNIQUE"), "{error}");
    let request = update(
        "clientes",
        "correo",
        json!("b@x.mx"),
        condition("id", json!(2)),
    );
    db.backend.update_cell(&request).await.unwrap();
    assert_eq!(
        db.rows("SELECT saldo::VARCHAR, correo FROM clientes WHERE id = 1")
            .await,
        vec![vec![json!("99.95"), json!("a@x.mx")]]
    );

    db.rows("INSERT INTO bitacora VALUES ('repetida'), ('repetida')")
        .await;
    let page = table::query_table_data(&db.backend, browse("bitacora"))
        .await
        .unwrap();
    assert_eq!(page.columns, vec!["rowid", "texto"]);
    let last = page.rows[2][0].clone();
    let request = update(
        "bitacora",
        "texto",
        json!("única"),
        condition("rowid", last.clone()),
    );
    db.backend.update_cell(&request).await.unwrap();
    let texts = db.rows("SELECT texto FROM bitacora ORDER BY rowid").await;
    assert_eq!(
        texts,
        vec![
            vec![json!("urgente")],
            vec![json!("repetida")],
            vec![json!("única")]
        ]
    );
    let request = DeleteRowRequest {
        database: "main".into(),
        table: "bitacora".into(),
        primary_keys: vec![condition("rowid", last)],
    };
    db.backend.delete_row(&request).await.unwrap();
    assert_eq!(
        db.rows("SELECT count(*) FROM bitacora").await[0][0],
        json!(2)
    );

    let request = update("clientes", "nombre", json!("x"), condition("id", json!(77)));
    assert!(db.backend.update_cell(&request).await.is_err());
}

#[tokio::test]
async fn special_types_are_shown_and_edited_as_text() {
    let db = TempDatabase::with_schema(
        "CREATE TABLE raros (id INTEGER PRIMARY KEY, lista INTEGER[], ficha STRUCT(a INTEGER, \"b c\" VARCHAR),
             mapa MAP(VARCHAR, INTEGER), humor ENUM('bien', 'mal'), grande HUGEINT, clave UUID,
             datos JSON, bytes BLOB, intervalo INTERVAL, hora TIMESTAMPTZ);
         INSERT INTO raros VALUES (1, [1, 2], {'a': 1, 'b c': 'x'}, MAP {'k': 1}, 'bien',
             170141183460469231731687303715884105727, '11111111-2222-3333-4444-555555555555',
             '{\"a\": 1}', '\\xAA\\x01'::BLOB, INTERVAL 3 DAY, '2026-12-25 10:00:00+00');",
    )
    .await;
    let page = table::query_table_data(&db.backend, browse("raros"))
        .await
        .unwrap();
    let row = &page.rows[0];
    assert_eq!(row[1], json!("[1, 2]"));
    assert_eq!(row[5], json!("170141183460469231731687303715884105727"));
    let edits = [
        ("lista", "[3, 4, 5]"),
        ("ficha", "{'a': 7, 'b c': 'y'}"),
        ("mapa", "{z=9}"),
        ("humor", "mal"),
    ];
    for (column, value) in edits {
        db.backend
            .update_cell(&CellUpdateRequest {
                database: "main".into(),
                table: "raros".into(),
                column_name: column.into(),
                new_value: json!(value),
                primary_key_column: None,
                primary_key_value: None,
                primary_keys: vec![condition("id", json!(1))],
            })
            .await
            .unwrap();
    }
    let sums = db.rows("SELECT list_sum(lista)::INTEGER, ficha.a, mapa['z']::INTEGER, humor::VARCHAR FROM raros").await;
    assert_eq!(sums[0], vec![json!(12), json!(7), json!(9), json!("mal")]);
    let values = table::get_column_enum_values(&db.backend, "main", "raros")
        .await
        .unwrap();
    assert_eq!(values["humor"], vec!["bien", "mal"]);
    // The designer reads and compares them without changes.
    let design = db.design().await;
    let same = build_migration("main", DbEngine::DuckDb, &design, &design).unwrap();
    assert!(!same.has_changes, "{}", same.up_sql);
}

fn column<'a>(design: &'a mut DesignedSchema, table: &str, column: &str) -> &'a mut DesignColumn {
    design
        .tables
        .iter_mut()
        .find(|t| t.name == table)
        .unwrap()
        .columns
        .iter_mut()
        .find(|c| c.name == column)
        .unwrap()
}

fn table_mut<'a>(design: &'a mut DesignedSchema, table: &str) -> &'a mut DesignTable {
    design.tables.iter_mut().find(|t| t.name == table).unwrap()
}

#[tokio::test]
async fn simple_changes_alter_the_table_in_place() {
    let db = TempDatabase::with_schema(SHOP).await;
    let mut design = db.design().await;
    let nota = column(&mut design, "pedidos", "nota");
    nota.default_value = Some("it's".into());
    nota.nullable = false;
    nota.comment = "Para el repartidor".into();
    table_mut(&mut design, "pedidos")
        .columns
        .push(DesignColumn {
            name: "peso".into(),
            column_type: "DOUBLE".into(),
            nullable: true,
            default_value: Some("1.5".into()),
            ..Default::default()
        });
    let current = db.design().await;
    let plan = build_migration("main", DbEngine::DuckDb, &current, &design).unwrap();
    assert!(!plan.up_sql.contains("CREATE TABLE"), "{}", plan.up_sql);
    db.migrate(&design).await;
    let row = &db.rows("SELECT nota, peso FROM pedidos").await[0];
    assert_eq!(row[0], json!("urgente"));
    // The index and the trigger are still there.
    assert_eq!(
        index::list_indexes(&db.backend, "main", "pedidos")
            .await
            .unwrap()
            .len(),
        2
    );
    db.rows("INSERT INTO pedidos (id) VALUES (2)").await;
    assert_eq!(
        db.rows("SELECT texto FROM bitacora ORDER BY rowid DESC LIMIT 1")
            .await[0][0],
        json!("it's")
    );
}

#[tokio::test]
async fn tables_with_keys_and_references_are_created_again_without_losing_anything() {
    let db = TempDatabase::with_schema(SHOP).await;
    let mut design = db.design().await;
    // A key that another table points at, its new name, and the names around it.
    let id = column(&mut design, "clientes", "id");
    id.name = "clave cliente".into();
    id.column_type = "BIGINT".into();
    column(&mut design, "pedidos", "cliente_id").column_type = "BIGINT".into();
    column(&mut design, "pedidos", "fecha de envío").name = "fecha".into();
    column(&mut design, "clientes", "nombre").name = "nombre completo".into();
    table_mut(&mut design, "clientes").name = "personas".into();
    db.migrate(&design).await;

    let people = db.rows("SELECT \"clave cliente\", \"nombre completo\", saldo::VARCHAR, doble::VARCHAR FROM personas ORDER BY 1").await;
    assert_eq!(
        people[0],
        vec![json!(1), json!("Ana"), json!("150.50"), json!("301.00")]
    );
    // Everything that was attached to the table is back.
    assert_eq!(
        db.rows("SELECT count(*) FROM personas WHERE \"nombre completo\" = 'ANA'")
            .await[0][0],
        json!(1)
    );
    let refused = [
        "INSERT INTO personas (\"nombre completo\", saldo) VALUES ('x', -1)",
        "INSERT INTO personas (\"nombre completo\", correo) VALUES ('x', 'a@x.mx')",
        "INSERT INTO pedidos (id, cliente_id) VALUES (5, 999)",
    ];
    for sql in refused {
        assert!(db.backend.execute_query(sql, None).await.is_err(), "{sql}");
    }
    db.rows("INSERT INTO personas (\"nombre completo\") VALUES ('Carla')")
        .await;
    let indexes = index::list_indexes(&db.backend, "main", "pedidos")
        .await
        .unwrap();
    assert_eq!(indexes[1].columns[0].column_name, "fecha");
    db.rows("INSERT INTO pedidos (id, cliente_id, nota) VALUES (6, 1, 'otra')")
        .await;
    // The trigger did not run when the rows came back.
    assert_eq!(
        db.rows("SELECT texto FROM bitacora").await,
        vec![vec![json!("urgente")], vec![json!("otra")]]
    );
    let tables = table::list_tables(&db.backend, "main").await.unwrap();
    assert!(tables
        .iter()
        .any(|t| t.name == "personas" && t.comment.as_deref() == Some("Quien compra")));
    assert!(!tables.iter().any(|t| t.name.starts_with("pyro_rebuild_")));
}

#[tokio::test]
async fn keys_foreign_keys_and_numbering_can_change() {
    let db = TempDatabase::with_schema(
        "CREATE TABLE a (id INTEGER, t VARCHAR); INSERT INTO a VALUES (4, 'x'), (9, 'y');
         CREATE TABLE b (id INTEGER PRIMARY KEY, a_id INTEGER); INSERT INTO b VALUES (1, 4);",
    )
    .await;
    let mut design = db.design().await;
    let id = column(&mut design, "a", "id");
    id.primary_key = true;
    id.nullable = false;
    id.auto_increment = true;
    table_mut(&mut design, "b")
        .foreign_keys
        .push(DesignForeignKey {
            name: String::new(),
            columns: vec!["a_id".into()],
            referenced_table: "a".into(),
            referenced_columns: vec!["id".into()],
            on_delete: "CASCADE".into(),
            on_update: String::new(),
            referenced_schema: None,
        });
    design.tables.push(DesignTable {
        name: "c".into(),
        columns: vec![DesignColumn {
            name: "id".into(),
            column_type: "BIGINT".into(),
            primary_key: true,
            auto_increment: true,
            comment: "Número".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let warnings = db.migrate(&design).await;
    assert!(
        warnings.iter().any(|w| w.contains("b.a_id")),
        "{warnings:?}"
    );
    db.rows("INSERT INTO a (t) VALUES ('z')").await;
    assert_eq!(db.rows("SELECT max(id) FROM a").await[0][0], json!(10));
    assert!(db
        .backend
        .execute_query("DELETE FROM a WHERE id = 4", None)
        .await
        .is_err());

    // Without the reference, the table can go.
    let mut design = db.design().await;
    table_mut(&mut design, "b").foreign_keys.clear();
    design.tables.retain(|t| t.name != "a");
    db.apply(&design, false).await;
    assert_eq!(
        table::list_tables(&db.backend, "main").await.unwrap().len(),
        2
    );
}

#[tokio::test]
async fn indexes_keys_and_unique_constraints_are_dropped() {
    let db = TempDatabase::with_schema(SHOP).await;
    let names = || async {
        let indexes = index::list_indexes(&db.backend, "main", "clientes")
            .await
            .unwrap();
        indexes
            .into_iter()
            .map(|index| index.key_name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names().await, vec!["PRIMARY", "clientes_correo_key"]);
    index::create_index(
        &db.backend,
        CreateIndexRequest {
            database: "main".into(),
            table: "clientes".into(),
            index_name: "por nombre".into(),
            index_type: "INDEX".into(),
            columns: vec!["nombre".into()],
            comment: Some("Para buscar".into()),
        },
    )
    .await
    .unwrap();
    index::drop_index(&db.backend, "main", "clientes", "clientes_correo_key")
        .await
        .unwrap();
    assert_eq!(names().await, vec!["PRIMARY", "por nombre"]);
    db.rows("INSERT INTO clientes (nombre, correo) VALUES ('Otra', 'a@x.mx')")
        .await;
    // Another table needs the key.
    assert!(
        index::drop_index(&db.backend, "main", "clientes", "PRIMARY")
            .await
            .is_err()
    );
    db.rows("DROP TABLE pedidos").await;
    index::drop_index(&db.backend, "main", "clientes", "PRIMARY")
        .await
        .unwrap();
    index::drop_index(&db.backend, "main", "clientes", "por nombre")
        .await
        .unwrap();
    assert!(names().await.is_empty());
    db.rows("INSERT INTO clientes (nombre) VALUES ('Más')")
        .await;
    assert_eq!(
        db.rows("SELECT max(id) FROM clientes").await[0][0],
        json!(4)
    );
}

#[tokio::test]
async fn a_failed_migration_changes_nothing() {
    let db = TempDatabase::with_schema(SHOP).await;
    let mut design = db.design().await;
    column(&mut design, "clientes", "correo").nullable = false;
    let current = db.design().await;
    let migration = build_migration("main", DbEngine::DuckDb, &current, &design).unwrap();
    assert!(run_migration(&db.backend, "main", &migration)
        .await
        .is_err());
    assert_eq!(db.design().await, current);
    assert_eq!(
        db.rows("SELECT count(*) FROM clientes").await[0][0],
        json!(2)
    );
}

#[tokio::test]
async fn tables_are_renamed_and_duplicated() {
    let db = TempDatabase::with_schema(SHOP).await;
    table::rename_table(&db.backend, "main", "clientes", "gente")
        .await
        .unwrap();
    assert!(db
        .backend
        .execute_query("INSERT INTO pedidos (id, cliente_id) VALUES (5, 999)", None)
        .await
        .is_err());
    table::duplicate_table(&db.backend, "main", "gente", "gente 2", true)
        .await
        .unwrap();
    db.rows("INSERT INTO \"gente 2\" (nombre) VALUES ('Nueva')")
        .await;
    let copied = db
        .rows("SELECT id, nombre FROM \"gente 2\" ORDER BY id")
        .await;
    assert_eq!(copied[2], vec![json!(3), json!("Nueva")]);
    table::duplicate_table(&db.backend, "main", "gente", "vacía", false)
        .await
        .unwrap();
    assert_eq!(
        db.rows("SELECT count(*) FROM \"vacía\"").await[0][0],
        json!(0)
    );
    table::truncate_table(&db.backend, "main", "gente 2")
        .await
        .unwrap();
    table::drop_table(&db.backend, "main", "gente 2")
        .await
        .unwrap();
}

#[tokio::test]
async fn a_schema_named_like_the_file_and_other_schemas_work() {
    let db = TempDatabase::named("ventas.duckdb", "CREATE TABLE t (id INTEGER PRIMARY KEY);").await;
    db.rows("CREATE SCHEMA ventas").await;
    db.backend
        .execute_query("CREATE TABLE x (a INTEGER, b VARCHAR)", Some("ventas"))
        .await
        .unwrap();
    db.backend.close().await;
    let (backend, _) = open_backend(&db.path, false).await.unwrap();
    backend
        .execute_query("INSERT INTO ventas.x VALUES (1, 'a')", None)
        .await
        .unwrap();
    let mut design = fetch_design_schema(&backend, "ventas").await.unwrap();
    column(&mut design, "x", "a").primary_key = true;
    column(&mut design, "x", "a").nullable = false;
    let current = fetch_design_schema(&backend, "ventas").await.unwrap();
    let migration = build_migration("ventas", DbEngine::DuckDb, &current, &design).unwrap();
    run_migration(&backend, "ventas", &migration).await.unwrap();
    let key = table::get_table_primary_key(&backend, "ventas", "x")
        .await
        .unwrap();
    assert_eq!(key.columns, vec!["a"]);
    let page = backend
        .execute_query("SELECT * FROM x", Some("ventas"))
        .await
        .unwrap();
    assert_eq!(page.rows, vec![vec![json!(1), json!("a")]]);
    backend.close().await;
}

#[tokio::test]
async fn files_are_checked_and_shared() {
    let db = TempDatabase::with_schema("CREATE TABLE t (a INTEGER)").await;
    // Another connection of the app sees the same data.
    let (other, info) = open_backend(&db.path, false).await.unwrap();
    assert_eq!(info.version, "DuckDB 2.0.1");
    other
        .execute_query("INSERT INTO t VALUES (1)", None)
        .await
        .unwrap();
    assert_eq!(db.rows("SELECT count(*) FROM t").await[0][0], json!(1));
    probe_file(&db.path).await.unwrap();
    assert!(claim_file(db.path.as_ref()).is_err());
    other.close().await;
    db.backend.close().await;
    assert!(db.backend.execute_query("SELECT 1", None).await.is_err());

    let claim = claim_file(db.path.as_ref()).unwrap();
    assert!(open_backend(&db.path, false).await.is_err());
    drop(claim);
    let (reader, _) = open_backend(&db.path, true).await.unwrap();
    assert!(reader
        .execute_query("INSERT INTO t VALUES (2)", None)
        .await
        .is_err());
    assert!(open_backend(&db.path, false).await.is_err());
    reader.close().await;

    let folder = std::path::Path::new(&db.path).parent().unwrap();
    let error_for = |name: &str, bytes: &[u8]| {
        let path = folder.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_string()
    };
    let sqlite = error_for("a.db", b"SQLite format 3\0 and more");
    let error = probe_file(&sqlite).await.unwrap_err().to_string();
    assert!(error.contains("SQLite"), "{error}");
    let text = error_for("b.db", b"hola");
    assert!(probe_file(&text).await.is_err());
    assert!(probe_file("/no/existe.duckdb").await.is_err());
    assert!(create_database_file(&db.path).await.is_err());
}

/// Objects of every kind, with rows that reference each other.
const COMPANY: &str = r#"
CREATE SCHEMA ventas;
SET schema = 'ventas';
CREATE TYPE estado AS ENUM ('alta', 'baja''s');
CREATE TYPE domicilio AS STRUCT(calle VARCHAR, numero INTEGER);
CREATE MACRO iva(monto, tasa := 0.16) AS monto * tasa;
CREATE SEQUENCE folio START 100 INCREMENT 10;
CREATE TABLE empleados (
    id INTEGER PRIMARY KEY DEFAULT nextval('folio'),
    jefe INTEGER REFERENCES empleados (id),
    nombre VARCHAR UNIQUE,
    estado estado,
    casa domicilio,
    idiomas VARCHAR[],
    medidas MAP(VARCHAR, DOUBLE),
    foto BLOB,
    sueldo DECIMAL(12, 2),
    impuesto DOUBLE GENERATED ALWAYS AS (ventas.iva(sueldo)) VIRTUAL,
    alta TIMESTAMP,
    CHECK (sueldo > 0)
);
CREATE TABLE "a; ventas" (
    empleado INTEGER REFERENCES empleados (id),
    ventas DOUBLE,
    nota VARCHAR DEFAULT 'ventas.empleados; --'
);
CREATE INDEX por_empleado ON "a; ventas" (empleado);
CREATE TABLE bitacora (texto VARCHAR);
CREATE TRIGGER avisa AFTER INSERT ON empleados
    FOR EACH STATEMENT INSERT INTO bitacora VALUES ('otro');
CREATE VIEW zz AS SELECT nombre, ventas.ventas FROM empleados JOIN "a; ventas" ventas ON empleado = id;
CREATE VIEW resumen AS SELECT count(*) AS cuantos FROM ventas.zz;
CREATE MACRO de_jefe(j) AS TABLE SELECT * FROM empleados WHERE jefe = j;
COMMENT ON TABLE empleados IS 'Los que trabajan; aquí';
COMMENT ON COLUMN empleados.jefe IS 'A quién reporta';
COMMENT ON INDEX por_empleado IS 'rápido';
INSERT INTO empleados (jefe, nombre, estado, casa, idiomas, medidas, foto, sueldo, alta) VALUES
    (NULL, 'Ana', 'alta', {calle: 'It''s 5', numero: 3}, ['es', NULL, 'NULL'], MAP {'peso': 60.5},
     '\xAA\x00b'::BLOB, 1000.5, '2026-12-25 10:00:00.123');
INSERT INTO empleados (id, jefe, nombre, sueldo) VALUES (50, 100, 'Beto', 10);
INSERT INTO empleados (id, jefe, nombre, sueldo) VALUES (40, 50, 'Carla', 10), (60, 50, 'Dora', 10);
INSERT INTO empleados (id, jefe, nombre, sueldo) VALUES (30, 60, 'Eva', 10);
INSERT INTO "a; ventas" VALUES (30, 'nan', 'x'), (40, 1e300, NULL), (50, '-inf', E'dos\nlíneas');
"#;

const COMPANY_CHECKS: [&str; 7] = [
    "SELECT * FROM empleados ORDER BY id",
    "SELECT * FROM \"a; ventas\" ORDER BY empleado",
    "SELECT * FROM resumen",
    "SELECT id FROM de_jefe(50) ORDER BY id",
    "SELECT iva(100), iva(100, 0.08)",
    "SELECT table_name, comment FROM duckdb_tables() WHERE schema_name = current_schema() ORDER BY 1",
    "SELECT index_name, comment, (SELECT count(*) FROM duckdb_triggers() WHERE database_name = current_database() \
            AND schema_name = current_schema()) FROM duckdb_indexes() \
        WHERE schema_name = current_schema()",
];

async fn company(backend: &DuckDbBackend, schema: &str) -> Vec<Vec<Vec<Value>>> {
    let mut found = Vec::new();
    for sql in COMPANY_CHECKS {
        let result = backend.execute_query(sql, Some(schema)).await;
        found.push(result.unwrap_or_else(|error| panic!("{sql}\n{error}")).rows);
    }
    found
}

fn dump_request(database: &str, path: &str) -> SqlDumpRequest {
    SqlDumpRequest {
        database: database.into(),
        tables: None,
        export_mode: "structure_and_data".into(),
        include_drop_table: true,
        include_routines: true,
        include_triggers: true,
        include_views: true,
        include_create_database: None,
        insert_batch_size: None,
        output_file_path: Some(path.into()),
        include_replication_coordinates: None,
        masking: None,
    }
}

async fn restore_into(backend: &DuckDbBackend, database: &str, path: &str) {
    let request = SqlRestoreRequest {
        target_database: database.into(),
        file_path: path.into(),
        create_database_if_not_exists: true,
        disable_foreign_keys: true,
        stop_on_error: true,
    };
    let summary = execute_sql_restore(backend, None, request).await.unwrap();
    assert_eq!(summary.failed_statements, 0, "{:?}", summary.errors);
}

#[tokio::test]
async fn a_dump_is_restored_into_any_schema_and_again() {
    let db = TempDatabase::with_schema(COMPANY).await;
    let path = format!("{}.sql", db.path);
    let summary = export_sql_dump(&db.backend, dump_request("ventas", &path))
        .await
        .unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(
        summary.warnings.is_empty(),
        "{:?}\n{script}",
        summary.warnings
    );
    assert!(summary.consistent_snapshot);
    assert_eq!((summary.total_tables, summary.total_views), (3, 2));
    assert_eq!((summary.total_routines, summary.total_triggers), (2, 1));
    let expected = company(&db.backend, "ventas").await;

    let other = TempDatabase::with_schema(
        "CREATE TABLE empleados (de_main INTEGER); INSERT INTO empleados VALUES (1);",
    )
    .await;
    for schema in ["copia", "copia", "main"] {
        restore_into(&other.backend, schema, &path).await;
        assert_eq!(
            company(&other.backend, schema).await[..5],
            expected[..5],
            "{script}"
        );
        assert_eq!(company(&other.backend, schema).await[5], expected[5]);
        if schema == "copia" {
            assert_eq!(
                other.rows("SELECT * FROM main.empleados").await,
                [[json!(1)]]
            );
        }
    }
    // A dump that also creates its schema goes to the chosen one, not to its own.
    let own = TempDatabase::with_schema(COMPANY).await;
    let mut whole = dump_request("ventas", &path);
    whole.include_create_database = Some(true);
    export_sql_dump(&own.backend, whole).await.unwrap();
    own.rows("INSERT INTO ventas.bitacora VALUES ('después')")
        .await;
    restore_into(&own.backend, "otra", &path).await;
    assert_eq!(company(&own.backend, "otra").await[..5], expected[..5]);
    let kept = own
        .rows("SELECT count(*) FROM ventas.bitacora WHERE texto = 'después'")
        .await;
    assert_eq!(kept[0][0], json!(1));

    // The sequence goes on from where it was: 100 was taken.
    other
        .backend
        .execute_query(
            "INSERT INTO empleados (nombre, sueldo) VALUES ('Fin', 1)",
            Some("copia"),
        )
        .await
        .unwrap();
    assert_eq!(
        other.rows("SELECT max(id) FROM copia.empleados").await[0][0],
        json!(110)
    );

    // Some tables, without dropping, only rows…
    let mut partial = dump_request("ventas", &path);
    partial.tables = Some(vec!["empleados".into()]);
    partial.include_drop_table = false;
    partial.include_create_database = Some(true);
    let summary = export_sql_dump(&db.backend, partial.clone()).await.unwrap();
    // The trigger writes to a table left out, and the generated column uses a macro.
    assert_eq!((summary.warnings.len(), summary.total_triggers), (2, 0));
    let empty = TempDatabase::with_schema("").await;
    empty
        .rows("CREATE MACRO iva(monto, tasa := 0.16) AS monto * tasa")
        .await;
    restore_into(&empty.backend, "", &path).await;
    assert_eq!(
        empty.rows("SELECT count(*) FROM ventas.empleados").await[0][0],
        json!(5)
    );
    partial.export_mode = "data_only".into();
    export_sql_dump(&db.backend, partial).await.unwrap();
    table::truncate_table(&empty.backend, "ventas", "empleados")
        .await
        .unwrap();
    assert!(empty
        .rows("SELECT * FROM ventas.empleados")
        .await
        .is_empty());
    restore_into(&empty.backend, "ventas", &path).await;
    assert_eq!(
        empty.rows("SELECT count(*) FROM ventas.empleados").await[0][0],
        json!(5)
    );
}

#[tokio::test]
async fn the_file_is_copied_even_if_a_table_references_itself() {
    for script in [COMPANY, SHOP] {
        let db = TempDatabase::with_schema(script).await;
        let target = format!("{}.copia", db.path);
        db.backend.copy_to_file(&target).await.unwrap();
        // The connection still works on the original.
        db.rows("CREATE TABLE despues (id INTEGER)").await;
        let (copy, _) = open_backend(&target, false).await.unwrap();
        if script == COMPANY {
            assert_eq!(
                company(&copy, "ventas").await,
                company(&db.backend, "ventas").await
            );
        } else {
            let names = table::list_tables(&copy, "main").await.unwrap();
            assert_eq!(names.len(), 4);
            let rows = copy
                .execute_query("SELECT * FROM pedidos", None)
                .await
                .unwrap()
                .rows;
            assert_eq!(rows, db.rows("SELECT * FROM pedidos").await);
        }
    }
}

#[tokio::test]
async fn a_table_that_references_itself_can_change() {
    let db = TempDatabase::with_schema(
        "CREATE TABLE nodos (id INTEGER PRIMARY KEY, padre INTEGER REFERENCES nodos (id), t VARCHAR);
         INSERT INTO nodos VALUES (9, NULL, 'a'); INSERT INTO nodos VALUES (5, 9, 'b');
         INSERT INTO nodos VALUES (7, 5, 'c'), (1, 5, 'd'); INSERT INTO nodos VALUES (2, 1, 'e');
         CREATE TABLE sueltos (id INTEGER PRIMARY KEY, padre INTEGER);
         INSERT INTO sueltos VALUES (1, 2), (2, 3), (3, NULL);",
    )
    .await;
    let mut design = db.design().await;
    let padre = column(&mut design, "nodos", "padre");
    padre.original_name = Some("padre".into());
    padre.name = "arriba".into();
    table_mut(&mut design, "nodos").foreign_keys[0].columns = vec!["arriba".into()];
    column(&mut design, "nodos", "id").column_type = "BIGINT".into();
    column(&mut design, "nodos", "arriba").column_type = "BIGINT".into();
    table_mut(&mut design, "sueltos")
        .foreign_keys
        .push(DesignForeignKey {
            columns: vec!["padre".into()],
            referenced_table: "sueltos".into(),
            referenced_columns: vec!["id".into()],
            ..Default::default()
        });
    db.migrate(&design).await;
    assert_eq!(
        db.rows("SELECT id, arriba, t FROM nodos ORDER BY id").await,
        db.rows("VALUES (1, 5, 'd'), (2, 1, 'e'), (5, 9, 'b'), (7, 5, 'c'), (9, NULL, 'a')")
            .await
    );
    table::duplicate_table(&db.backend, "main", "nodos", "copia", true)
        .await
        .unwrap();
    assert_eq!(db.rows("SELECT count(*) FROM copia").await[0][0], json!(5));
    assert!(db
        .backend
        .execute_query("INSERT INTO copia VALUES (50, 51, '')", None)
        .await
        .is_err());

    // A trigger of another table writes to the one that changes.
    db.rows(
        "CREATE TABLE a (id INTEGER); CREATE TABLE b (n INTEGER, x INTEGER);
         CREATE TRIGGER tr AFTER INSERT ON a FOR EACH STATEMENT INSERT INTO b (n) VALUES (1)",
    )
    .await;
    let mut design = db.design().await;
    table_mut(&mut design, "b")
        .columns
        .retain(|c| c.name != "x");
    db.migrate(&design).await;
    db.rows("INSERT INTO a VALUES (1)").await;
    assert_eq!(db.rows("SELECT * FROM b").await, [[json!(1)]]);

    // Rows that reference themselves fit in no order: the table stays as it was.
    db.rows("CREATE TABLE circulo AS SELECT 1 AS id, 1 AS padre")
        .await;
    let mut design = db.design().await;
    let id = column(&mut design, "circulo", "id");
    id.primary_key = true;
    id.nullable = false;
    table_mut(&mut design, "circulo")
        .foreign_keys
        .push(DesignForeignKey {
            columns: vec!["padre".into()],
            referenced_table: "circulo".into(),
            referenced_columns: vec!["id".into()],
            ..Default::default()
        });
    let migration = plan_migration(&db.backend, "main", &design).await.unwrap();
    assert!(run_migration(&db.backend, "main", &migration)
        .await
        .is_err());
    assert_eq!(db.rows("SELECT * FROM circulo").await.len(), 1);
}

const TREE: &str = r#"
CREATE TABLE nodos (
    id INTEGER PRIMARY KEY,
    padre INTEGER REFERENCES nodos (id),
    clave VARCHAR(20) NOT NULL UNIQUE,
    monto DECIMAL(12, 2) DEFAULT 1.5,
    medida DOUBLE,
    activo BOOLEAN,
    fecha DATE,
    momento TIMESTAMP,
    foto BLOB,
    grande BIGINT
);
CREATE SEQUENCE hojas_id_seq;
CREATE TABLE hojas (
    id INTEGER PRIMARY KEY DEFAULT nextval('hojas_id_seq'),
    nodo INTEGER REFERENCES nodos (id),
    texto VARCHAR
);
CREATE INDEX hojas_nodo ON hojas (nodo);
INSERT INTO nodos VALUES
    (9, NULL, 'raíz', -10.25, 1e-7, true, '2024-02-29', '2024-02-29 23:59:58', '\x00\xFFa'::BLOB, 9007199254740993);
INSERT INTO nodos VALUES (5, 9, 'it''s \n', 0, NULL, false, NULL, NULL, NULL, -1);
INSERT INTO nodos VALUES (1, 5, 'hoja', 5, 2.5, NULL, '1999-12-31', '1999-12-31 00:00:00', '', 0);
INSERT INTO hojas (nodo, texto) VALUES (1, 'uno'), (5, ''), (9, 'dos');
"#;

fn transfer_request(source: &str, target: &str, tables: &[&str]) -> TransferRequest {
    TransferRequest {
        transfer_id: "duckdb".into(),
        source_connection: None,
        source_database: source.into(),
        target_connection: None,
        target_database: target.into(),
        tables: tables
            .iter()
            .map(|name| TableTransferItem {
                name: (*name).into(),
                mode: TableTransferMode::StructureAndData,
            })
            .collect(),
        views: Vec::new(),
        routines: Vec::new(),
        triggers: Vec::new(),
        events: Vec::new(),
        options: TransferOptions {
            batch_size: 2,
            drop_existing: true,
            disable_foreign_keys: true,
            ..Default::default()
        },
    }
}

async fn transfer(
    source: &dyn DatabaseBackend,
    target: &dyn DatabaseBackend,
    request: &TransferRequest,
) {
    let result = run_transfer(source, target, request).await.unwrap();
    assert_eq!(result.failed, 0, "{:#?}", result.items);
}

/// DuckDB → each engine → another DuckDB: the rows, the keys and the numbering must
/// be the ones it had. The servers come from `PYRO_TEST_ANALYSIS_<ENGINE>`.
#[tokio::test(flavor = "multi_thread")]
async fn transfers_to_and_from_every_engine() {
    let origin = TempDatabase::with_schema(TREE).await;
    let folder = tempfile::tempdir().unwrap();
    let sqlite = folder.path().join("a.db");
    std::fs::File::create(&sqlite).unwrap();
    let sqlite = json!({"engine": "sqlite", "file_path": sqlite}).to_string();
    for (variable, database) in [
        ("SQLITE", "main"),
        ("MYSQL", "duckprobe"),
        ("POSTGRES", "public"),
        ("SQLSERVER", "dbo"),
        ("FIREBIRD", ""),
        ("ORACLE", "PYRO"),
    ] {
        let config = match std::env::var(format!("PYRO_TEST_ANALYSIS_{variable}")) {
            Ok(config) => config,
            Err(_) if variable == "SQLITE" => sqlite.clone(),
            Err(_) => {
                eprintln!("PYRO_TEST_ANALYSIS_{variable} is not set: skipped");
                continue;
            }
        };
        println!("== {variable}");
        let config = serde_json::from_str(&config).unwrap();
        let session = crate::db::connection::create_standalone_session(config)
            .await
            .unwrap();
        let middle: &dyn DatabaseBackend = &session.backend;
        if variable == "MYSQL" {
            middle
                .execute_query("CREATE DATABASE IF NOT EXISTS duckprobe", None)
                .await
                .unwrap();
        }
        let upper = matches!(variable, "ORACLE" | "FIREBIRD");
        let names = if upper {
            ["HOJAS", "NODOS"]
        } else {
            ["hojas", "nodos"]
        };
        for table in names {
            let _ = table::drop_table(middle, database, table).await;
        }
        transfer(
            &origin.backend,
            middle,
            &transfer_request("main", database, &["hojas", "nodos"]),
        )
        .await;
        let last = TempDatabase::with_schema("").await;
        let back = transfer_request(database, "main", &names);
        for _ in 0..2 {
            transfer(middle, &last.backend, &back).await;
        }
        let sql = "SELECT * REPLACE (CAST(monto AS DECIMAL(12, 2)) AS monto, \
                       CAST(CAST(activo AS INTEGER) AS BOOLEAN) AS activo, \
                       CAST(fecha AS DATE) AS fecha, CAST(momento AS TIMESTAMP) AS momento, \
                       nullif(hex(foto), '') AS foto) \
                   FROM nodos ORDER BY id";
        assert_eq!(last.rows(sql).await, origin.rows(sql).await, "{variable}");
        // Oracle stores an empty text as NULL.
        let sql = "SELECT * REPLACE (nullif(texto, '') AS texto) FROM hojas ORDER BY id";
        assert_eq!(last.rows(sql).await, origin.rows(sql).await, "{variable}");
        last.rows(&format!("INSERT INTO hojas (nodo) VALUES ({})", 9))
            .await;
        assert_eq!(
            last.rows("SELECT max(id) FROM hojas").await[0][0],
            json!(4),
            "{variable}"
        );
        for wrong in [
            "DELETE FROM nodos WHERE id = 9",
            "INSERT INTO hojas VALUES (90, 77, '')",
        ] {
            let result = last.backend.execute_query(wrong, None).await;
            assert!(result.is_err(), "{variable}: {wrong}");
        }
        for table in names {
            table::drop_table(middle, database, table).await.unwrap();
        }
    }
}

#[tokio::test]
async fn transfers_between_duckdb_schemas_and_only_rows() {
    let db = TempDatabase::with_schema(COMPANY).await;
    let other = TempDatabase::with_schema(
        "CREATE SCHEMA copia; CREATE SCHEMA vacio; CREATE MACRO copia.iva(m, tasa := 0.16) AS m * tasa",
    )
    .await;
    let mut request = transfer_request("ventas", "copia", &["a; ventas", "empleados", "bitacora"]);
    request.views = vec!["zz".into()];
    request.triggers = vec!["avisa".into()];
    for _ in 0..2 {
        transfer(&db.backend, &other.backend, &request).await;
    }
    let sql = "SELECT * EXCLUDE (impuesto) FROM ventas.empleados ORDER BY id";
    let expected = db.rows(sql).await;
    assert_eq!(expected.len(), 5);
    let copied = "SELECT * FROM copia.empleados ORDER BY id";
    assert_eq!(other.rows(copied).await, expected);

    // Only rows, emptying the tables first.
    request
        .tables
        .iter_mut()
        .for_each(|item| item.mode = TableTransferMode::DataOnly);
    request.views.clear();
    request.triggers.clear();
    request.options.drop_existing = false;
    request.options.truncate_before_insert = true;
    transfer(&db.backend, &other.backend, &request).await;
    assert_eq!(other.rows(copied).await, expected);
    // The trigger ran with the rows, as in any other insert.
    assert_eq!(
        other.rows("SELECT count(*) FROM duckdb_tables()").await[0][0],
        json!(3)
    );

    // Without the table it references, the foreign key is left out with a warning.
    let alone = transfer_request("ventas", "vacio", &["a; ventas"]);
    let result = run_transfer(&db.backend, &other.backend, &alone)
        .await
        .unwrap();
    assert!(
        result.items[0].message.contains("empleados"),
        "{:?}",
        result.items
    );
    assert_eq!(
        other.rows("SELECT count(*) FROM vacio.\"a; ventas\"").await[0][0],
        json!(3)
    );
}

#[tokio::test]
async fn excel_goes_out_and_comes_back() {
    use crate::excel::exporter::export_to_excel;
    use crate::excel::importer::import_excel;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("a.duckdb");
    ::duckdb::Connection::open(&file).unwrap();
    let config = json!({"engine": "duckdb", "file_path": file});
    let session =
        crate::db::connection::create_standalone_session(serde_json::from_value(config).unwrap())
            .await
            .unwrap();
    let backend = session.backend.clone();
    let state = crate::db::state::DbState::new();
    *state.session.write().await = Some(session);
    let rows = |sql: &'static str| {
        let backend = &backend;
        async move { backend.execute_query(sql, None).await.unwrap().rows }
    };
    let script = "CREATE SCHEMA ventas; \
        CREATE TABLE ventas.sin_llave (texto VARCHAR, monto DECIMAL(10, 2), activo BOOLEAN, alta DATE); \
        INSERT INTO ventas.sin_llave VALUES ('uno', 1.25, true, '2024-02-29'), (NULL, NULL, false, NULL), ('dos', -3, NULL, '1999-12-31'); \
        CREATE TABLE ventas.nodos (id INTEGER PRIMARY KEY, padre INTEGER REFERENCES ventas.nodos (id), nombre VARCHAR); \
        INSERT INTO ventas.nodos VALUES (1, NULL, 'a'); INSERT INTO ventas.nodos VALUES (2, 1, 'b'); INSERT INTO ventas.nodos VALUES (3, 2, 'c');";
    backend.execute_batch(&[script], None).await.unwrap();

    let path = |name: &str| {
        folder
            .path()
            .join(format!("{name}.xlsx"))
            .display()
            .to_string()
    };
    for table in ["sin_llave", "nodos"] {
        let request = json!({"database": "ventas", "table": table, "file_path": path(table)});
        let summary = export_to_excel(serde_json::from_value(request).unwrap(), &state, None, None)
            .await
            .unwrap();
        assert_eq!(summary.total_rows, 3, "{table}");
    }

    let import = |table: &str, source: &str, columns: &[&str], extra: Value| {
        let mappings: Vec<Value> = columns
            .iter()
            .map(|name| json!({"excel_column": name, "db_column": name, "ignored": false, "is_key": *name == "id"}))
            .collect();
        let mut request = json!({
            "file_path": path(source), "database": "ventas", "table": table,
            "mappings": mappings, "mode": {"type": "Append"},
        });
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        import_excel(serde_json::from_value(request).unwrap(), &state, None, None)
    };

    // A new table with numbers of its own.
    let columns = ["texto", "monto", "activo", "alta"];
    let column = |name: &str, kind: &str, numbered: bool| {
        json!({"name": name, "data_type": kind, "is_nullable": !numbered,
               "is_primary_key": numbered, "auto_increment": numbered})
    };
    let new_table = json!({"new_table_config": {"table_name": "nueva", "columns": [
        column("id", "INT", true), column("texto", "VARCHAR(255)", false),
        column("monto", "DECIMAL(10,2)", false), column("activo", "TINYINT(1)", false),
        column("alta", "DATE", false)
    ]}, "error_strategy": "strict"});
    let summary = import("nueva", "sin_llave", &columns, new_table)
        .await
        .unwrap();
    assert_eq!(
        (summary.successful_rows, summary.failed_rows),
        (3, 0),
        "{:?}",
        summary.errors
    );
    assert_eq!(
        rows("SELECT * EXCLUDE (id) FROM ventas.nueva ORDER BY id").await,
        rows("SELECT * FROM ventas.sin_llave").await
    );
    assert_eq!(
        rows("SELECT max(id) FROM ventas.nueva").await[0][0],
        json!(3)
    );

    // Rows that reference each other, emptying the table first, in every mode.
    let update = json!({"primary_key_db": "id", "primary_key_excel": "id"});
    for mode in [
        json!({"type": "Replace"}),
        json!({"type": "AppendWithoutUpdate"}),
        json!({"type": "AppendUpdate", "config": update}),
        json!({"type": "Update", "config": update}),
    ] {
        // DuckDB cannot change the reference of a row that others reference.
        let updates = mode["config"].is_object();
        let columns: &[&str] = if updates {
            &["id", "nombre"]
        } else {
            &["id", "padre", "nombre"]
        };
        let extra = json!({ "mode": mode });
        let summary = import("nodos", "nodos", columns, extra).await.unwrap();
        assert_eq!(summary.failed_rows, 0, "{mode} {:?}", summary.errors);
        assert_eq!(
            rows("SELECT count(*), sum(padre) FROM ventas.nodos").await[0][0],
            json!(3)
        );
    }

    // Updating by a column that is not a key stops before it starts.
    let extra = json!({"mode": {"type": "AppendUpdate", "config":
        {"primary_key_db": "texto", "primary_key_excel": "texto"}}});
    let error = import("sin_llave", "sin_llave", &columns, extra)
        .await
        .unwrap_err();
    assert!(error.contains("texto"), "{error}");
}

#[tokio::test]
async fn plans_test_data_and_triggers() {
    use crate::db::explain::{analyze_slow_query, execute_analyze_format_json};
    use crate::db::test_data::{generate_test_data, plan_test_data, TestDataRequest};
    use crate::db::trigger::{drop_trigger, list_triggers, save_trigger};
    let db = TempDatabase::with_schema(
        "CREATE SCHEMA s; CREATE TYPE s.nivel AS ENUM ('alto', 'bajo');
         CREATE TABLE s.cliente (id INTEGER PRIMARY KEY, nombre VARCHAR NOT NULL, activo BOOLEAN NOT NULL, nivel s.nivel, saldo DECIMAL(8, 2), alta TIMESTAMP);
         CREATE TABLE s.pedido (id INTEGER PRIMARY KEY, cliente_id INTEGER NOT NULL REFERENCES s.cliente (id), total DOUBLE);
         CREATE TABLE s.nota (texto VARCHAR);",
    )
    .await;
    for (table, rows) in [("cliente", 450), ("pedido", 300)] {
        let plan = plan_test_data(&db.backend, "s", table).await.unwrap();
        let request = TestDataRequest {
            database: "s".into(),
            table: table.into(),
            rows,
            columns: plan.columns,
        };
        let summary = generate_test_data(&db.backend, &request).await.unwrap();
        assert_eq!(summary.inserted, u64::from(rows), "{table}");
    }

    let joined = "SELECT c.nombre, sum(p.total) FROM s.cliente c JOIN s.pedido p ON p.cliente_id = c.id WHERE p.total > 1 GROUP BY 1 ORDER BY 2";
    let plan = analyze_slow_query(&db.backend, Some("s"), joined)
        .await
        .unwrap();
    let mut tables: Vec<&str> = plan
        .execution_plan
        .iter()
        .map(|row| row.table.as_str())
        .collect();
    tables.sort_unstable();
    assert_eq!(tables, ["s.cliente", "s.pedido"]);
    assert_eq!(plan.join_strategy.as_deref(), Some("HASH_JOIN"));
    assert!(plan.bottlenecks.is_empty() && plan.tree_plan.unwrap().contains("Scan"));
    let every_pair = "FROM cliente a, pedido b WHERE a.id + b.id > a.saldo * b.total";
    let plan = analyze_slow_query(&db.backend, Some("s"), every_pair)
        .await
        .unwrap();
    assert_eq!(
        (plan.bottlenecks.len(), plan.potential_optimizations.len()),
        (1, 1)
    );

    let real = execute_analyze_format_json(&db.backend, Some("s"), joined, false)
        .await
        .unwrap();
    assert!(real
        .node_telemetry
        .iter()
        .any(|node| node.table_name == "s.pedido"));
    let delete = "DELETE FROM pedido";
    execute_analyze_format_json(&db.backend, Some("s"), delete, false)
        .await
        .unwrap();
    assert_eq!(
        db.rows("SELECT count(*) FROM s.pedido").await[0][0],
        json!(300)
    );
    let drop = "DROP TABLE pedido";
    assert!(
        execute_analyze_format_json(&db.backend, Some("s"), drop, true)
            .await
            .is_err()
    );

    let trigger = |name: &str| {
        format!("CREATE TRIGGER {name} AFTER INSERT ON pedido REFERENCING NEW TABLE AS nuevos FOR EACH STATEMENT INSERT INTO nota SELECT id FROM nuevos")
    };
    save_trigger(&db.backend, "s", None, None, &trigger("uno"))
        .await
        .unwrap();
    save_trigger(
        &db.backend,
        "s",
        Some("uno"),
        Some("pedido"),
        &trigger("dos"),
    )
    .await
    .unwrap();
    // The one there was comes back when the new one is wrong.
    let wrong = "CREATE TRIGGER tres AFTER INSERT ON no_existe FOR EACH STATEMENT SELECT 1";
    assert!(
        save_trigger(&db.backend, "s", Some("dos"), Some("pedido"), wrong)
            .await
            .is_err()
    );
    let names: Vec<String> = list_triggers(&db.backend, "s", None)
        .await
        .unwrap()
        .into_iter()
        .map(|trigger| trigger.name)
        .collect();
    assert_eq!(names, ["dos"]);
    drop_trigger(&db.backend, "s", "dos", None).await.unwrap();
    assert!(list_triggers(&db.backend, "s", None)
        .await
        .unwrap()
        .is_empty());
}

/// Profile, charts and pivots of a table with and without a key.
#[tokio::test]
async fn profiles_large_tables() {
    use crate::db::profile::{chart_rows, profile_table};
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("a.duckdb");
    ::duckdb::Connection::open(&file).unwrap();
    let config = json!({"engine": "duckdb", "file_path": file});
    let session =
        crate::db::connection::create_standalone_session(serde_json::from_value(config).unwrap())
            .await
            .unwrap();
    let script = "CREATE TABLE llave AS SELECT i AS id, i % 7 AS grupo, i / 3 AS monto, DATE '2024-01-01' + CAST(i % 366 AS INTEGER) AS dia FROM range(300000) r(i); \
        ALTER TABLE llave ADD PRIMARY KEY (id); CREATE TABLE suelta AS SELECT * EXCLUDE (id) FROM llave;";
    session
        .backend
        .execute_batch(&[script], None)
        .await
        .unwrap();
    for table in ["llave", "suelta"] {
        for complete in [false, true] {
            let request =
                json!({"operationId": "x", "database": "main", "table": table, "full": complete});
            let request = serde_json::from_value(request).unwrap();
            let profile = profile_table(&session.backend, &request, |_| {})
                .await
                .unwrap();
            let group = profile
                .columns
                .iter()
                .find(|column| column.name == "grupo")
                .unwrap();
            let group = serde_json::to_value(group).unwrap();
            assert_eq!(
                (&group["distinct"], &group["max"]),
                (&json!(7), &json!(6.0)),
                "{table}"
            );
        }
        let request = json!({"operationId": "x", "database": "main", "table": table, "columns": ["monto", "dia"]});
        let rows = chart_rows(&session.backend, &serde_json::from_value(request).unwrap())
            .await
            .unwrap();
        assert!(rows.rows.len() > 10_000, "{table}: {}", rows.rows.len());
    }
}
