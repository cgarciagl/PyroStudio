//! DuckDB catalog queries (the `duckdb_*()` functions), always limited to the
//! database of the file: attached ones are reached by their full name.

use futures_util::FutureExt;
use serde_json::Value;
use std::collections::HashMap;

use super::backend::schema_or_main;
use super::connect::SYSTEM_SCHEMAS;
use super::design::same_type;
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, DUCKDB_DIALECT};
use crate::db::error::PyroError;
use crate::db::introspect::{IntrospectFuture, SchemaIntrospector, TableStorage};
use crate::db::models::{
    ColumnMetadata, DatabaseSchema, ForeignKeyMetadata, IndexColumn, IndexMetadata, PrimaryKey,
    TableExtendedStats, TableMetadata, TriggerDetail, TriggerMetadata,
};
use crate::db::query::value_to_i64;

/// Address of a row in a table without a primary key.
pub const ROW_ID: &str = "rowid";

/// Rows of the catalog that belong to the open file.
const HERE: &str = "database_name = current_database()";

pub struct DuckDbIntrospector;

pub static DUCKDB_INTROSPECTOR: DuckDbIntrospector = DuckDbIntrospector;

impl SchemaIntrospector for DuckDbIntrospector {
    fn list_databases<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
    ) -> IntrospectFuture<'a, Vec<DatabaseSchema>> {
        list_databases(backend).boxed()
    }

    fn list_tables<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
    ) -> IntrospectFuture<'a, Vec<TableMetadata>> {
        list_tables(backend, database).boxed()
    }

    fn table_columns<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, Vec<ColumnMetadata>> {
        table_columns(backend, database, table).boxed()
    }

    fn primary_key<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, PrimaryKey> {
        primary_key(backend, database, table).boxed()
    }

    fn completion_schema<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
    ) -> IntrospectFuture<'a, HashMap<String, Vec<String>>> {
        completion_schema(backend, database).boxed()
    }

    fn list_indexes<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, Vec<IndexMetadata>> {
        list_indexes(backend, database, table).boxed()
    }

    fn list_triggers<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: Option<&'a str>,
    ) -> IntrospectFuture<'a, Vec<TriggerMetadata>> {
        list_triggers(backend, database, table).boxed()
    }

    fn trigger_definition<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        name: &'a str,
        table: Option<&'a str>,
    ) -> IntrospectFuture<'a, TriggerDetail> {
        trigger_definition(backend, database, name, table).boxed()
    }

    fn foreign_keys<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
    ) -> IntrospectFuture<'a, HashMap<String, Vec<ForeignKeyMetadata>>> {
        foreign_keys(backend, database).boxed()
    }

    fn table_storage<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, TableStorage> {
        table_storage(backend, database, table).boxed()
    }

    fn browse_select_list<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, String> {
        browse_select_list(backend, database, table).boxed()
    }
}

async fn list_databases(backend: &dyn DatabaseBackend) -> Result<Vec<DatabaseSchema>, PyroError> {
    let system = SYSTEM_SCHEMAS.map(literal).join(", ");
    let sql = format!(
        "SELECT s.schema_name, (SELECT count(*) FROM duckdb_tables() t \
             WHERE t.database_oid = s.database_oid AND t.schema_oid = s.oid AND NOT t.internal) \
         FROM duckdb_schemas() s WHERE {HERE} AND schema_name NOT IN ({system}) \
         ORDER BY schema_name <> 'main', schema_name"
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| DatabaseSchema {
            name: text(row, 0),
            tables_count: integer(row, 1).max(0) as usize,
        })
        .collect())
}

async fn list_tables(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<Vec<TableMetadata>, PyroError> {
    let schema = literal(schema_or_main(database));
    let sql = format!(
        "SELECT table_name, 'BASE TABLE', estimated_size, comment FROM duckdb_tables() \
         WHERE {HERE} AND schema_name = {schema} AND NOT internal \
         UNION ALL \
         SELECT view_name, 'VIEW', NULL, comment FROM duckdb_views() \
         WHERE {HERE} AND schema_name = {schema} AND NOT internal \
         ORDER BY 2, 1"
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| TableMetadata {
            name: text(row, 0),
            table_type: text(row, 1),
            engine: None,
            rows_count: row.get(2).and_then(value_to_i64),
            data_length: None,
            collation: None,
            comment: optional_text(row, 3),
        })
        .collect())
}

async fn table_columns(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<ColumnMetadata>, PyroError> {
    let key = declared_key(backend, database, table).await?;
    let sql = format!(
        "SELECT column_name, column_index, column_default, is_nullable, data_type, comment, \
             is_generated, generation_expression \
         FROM duckdb_columns() WHERE {} ORDER BY column_index",
        of_table(database, table)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| {
            let name = text(row, 0);
            let column_type = text(row, 4);
            let default = optional_text(row, 2);
            let extra = if boolean(row, 6) {
                "VIRTUAL GENERATED"
            } else if key.contains(&name) && default.as_deref().is_some_and(is_sequence_default) {
                "auto_increment"
            } else {
                ""
            };
            ColumnMetadata {
                ordinal_position: integer(row, 1) as i32,
                column_default: if boolean(row, 6) {
                    optional_text(row, 7).map(|expression| without_cast(expression, &column_type))
                } else {
                    default
                },
                is_nullable: boolean(row, 3),
                data_type: base_type(&column_type),
                column_key: if key.contains(&name) { "PRI" } else { "" }.into(),
                extra: extra.into(),
                comment: text(row, 5),
                collation: None,
                character_set: None,
                column_type,
                name,
            }
        })
        .collect())
}

/// Expression of a generated column as it was written: DuckDB wraps it in a
/// conversion to the type of the column.
fn without_cast(mut expression: String, column_type: &str) -> String {
    while let Some((inner, target)) = expression
        .strip_prefix("CAST(")
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|rest| rest.rsplit_once(" AS "))
    {
        if !same_type(target, column_type) {
            break;
        }
        expression = inner.to_string();
    }
    expression
}

/// DuckDB numbers rows with a sequence in the default of the column.
pub fn is_sequence_default(default: &str) -> bool {
    default
        .trim_start_matches('(')
        .to_ascii_lowercase()
        .starts_with("nextval(")
}

/// `DECIMAL(10,2)` → `decimal`; `INTEGER[]` stays a list.
fn base_type(column_type: &str) -> String {
    if column_type.ends_with(']') {
        return "list".into();
    }
    column_type
        .split('(')
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase()
}

async fn declared_key(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<String>, PyroError> {
    let sql = format!(
        "SELECT unnest(constraint_column_names) FROM duckdb_constraints() \
         WHERE {} AND constraint_type = 'PRIMARY KEY'",
        of_table(database, table)
    );
    let rows = fetch_rows(backend, &sql).await?;
    Ok(rows.iter().map(|row| text(row, 0)).collect())
}

/// Declared primary key or, for tables without one, the row address.
async fn primary_key(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<PrimaryKey, PyroError> {
    let columns = declared_key(backend, database, table).await?;
    if !columns.is_empty() {
        return Ok(PrimaryKey { columns });
    }
    let sql = format!(
        "SELECT (SELECT count(*) FROM duckdb_tables() WHERE {table}), \
                (SELECT count(*) FROM duckdb_columns() WHERE {table} AND lower(column_name) = '{ROW_ID}')",
        table = of_table(database, table)
    );
    let rows = fetch_rows(backend, &sql).await?;
    let has_row_id = rows
        .first()
        .is_some_and(|row| integer(row, 0) > 0 && integer(row, 1) == 0);
    Ok(PrimaryKey {
        columns: has_row_id.then(|| ROW_ID.to_string()).into_iter().collect(),
    })
}

/// Tables without a primary key show the row address as their first column.
async fn browse_select_list(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<String, PyroError> {
    if !declared_key(backend, database, table).await?.is_empty() {
        return Ok("*".into());
    }
    let key = primary_key(backend, database, table).await?;
    Ok(if key.columns.is_empty() {
        "*".into()
    } else {
        format!("{ROW_ID}, *")
    })
}

async fn completion_schema(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, Vec<String>>, PyroError> {
    let sql = format!(
        "SELECT table_name, to_json(list(column_name ORDER BY column_index)) FROM duckdb_columns() \
         WHERE {HERE} AND schema_name = {} AND NOT internal GROUP BY table_name",
        literal(schema_or_main(database))
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| {
            let columns = serde_json::from_str(&text(row, 1)).unwrap_or_default();
            (text(row, 0), columns)
        })
        .collect())
}

/// `PRIMARY`, the `UNIQUE` constraints and the indexes, in that order.
async fn list_indexes(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<IndexMetadata>, PyroError> {
    let of_table = of_table(database, table);
    let sql = format!(
        "SELECT 1, constraint_type = 'PRIMARY KEY', true, constraint_name, \
             to_json(constraint_column_names), NULL \
         FROM duckdb_constraints() WHERE {of_table} AND constraint_type IN ('PRIMARY KEY', 'UNIQUE') \
         UNION ALL \
         SELECT 2, false, is_unique, index_name, to_json(CAST(expressions AS VARCHAR[])), comment \
         FROM duckdb_indexes() WHERE {of_table} \
         ORDER BY 1, 2 DESC, 4"
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| {
            let is_primary = boolean(row, 1);
            let names: Vec<String> = serde_json::from_str(&text(row, 4)).unwrap_or_default();
            IndexMetadata {
                key_name: if is_primary {
                    "PRIMARY".into()
                } else {
                    text(row, 3)
                },
                is_primary,
                is_unique: boolean(row, 2),
                index_type: "ART".into(),
                columns: names
                    .iter()
                    .enumerate()
                    .map(|(index, name)| IndexColumn {
                        seq_in_index: index as u32 + 1,
                        column_name: unquoted(name),
                        sub_part: None,
                        collation: None,
                    })
                    .collect(),
                comment: optional_text(row, 5),
            }
        })
        .collect())
}

/// Name of a column as the catalog of indexes writes it.
fn unquoted(name: &str) -> String {
    match name
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
    {
        Some(inner) => inner.replace("\"\"", "\""),
        None => name.to_string(),
    }
}

async fn list_triggers(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: Option<&str>,
) -> Result<Vec<TriggerMetadata>, PyroError> {
    let filter = table
        .filter(|table| !table.is_empty())
        .map(|table| format!(" AND table_name = {}", literal(table)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT trigger_name, table_name, action_timing, event_manipulation FROM duckdb_triggers() \
         WHERE {HERE} AND schema_name = {}{filter} ORDER BY table_name, trigger_name",
        literal(schema_or_main(database))
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| TriggerMetadata {
            name: text(row, 0),
            table_name: text(row, 1),
            timing: text(row, 2),
            event: text(row, 3),
            definer: None,
            created: None,
        })
        .collect())
}

async fn trigger_definition(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    table: Option<&str>,
) -> Result<TriggerDetail, PyroError> {
    let filter = table
        .filter(|table| !table.is_empty())
        .map(|table| format!(" AND table_name = {}", literal(table)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT table_name, action_timing, event_manipulation, sql FROM duckdb_triggers() \
         WHERE {HERE} AND schema_name = {} AND trigger_name = {}{filter}",
        literal(schema_or_main(database)),
        literal(name)
    );
    let rows = fetch_rows(backend, &sql).await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!("common.db_trigger___1", name = name))
    })?;
    Ok(TriggerDetail {
        name: name.to_string(),
        table_name: text(row, 0),
        timing: text(row, 1),
        event: text(row, 2),
        ddl: text(row, 3),
    })
}

/// DuckDB only has foreign keys that refuse the change.
async fn foreign_keys(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, Vec<ForeignKeyMetadata>>, PyroError> {
    let sql = format!(
        "SELECT table_name, constraint_name, referenced_table, \
             to_json(constraint_column_names), to_json(referenced_column_names) \
         FROM duckdb_constraints() WHERE {HERE} AND schema_name = {} \
             AND constraint_type = 'FOREIGN KEY' ORDER BY table_name, constraint_index",
        literal(schema_or_main(database))
    );
    let mut result: HashMap<String, Vec<ForeignKeyMetadata>> = HashMap::new();
    for row in fetch_rows(backend, &sql).await? {
        let columns: Vec<String> = serde_json::from_str(&text(&row, 3)).unwrap_or_default();
        let referenced: Vec<String> = serde_json::from_str(&text(&row, 4)).unwrap_or_default();
        let keys = result.entry(text(&row, 0)).or_default();
        for (column_name, referenced_column) in columns.into_iter().zip(referenced) {
            keys.push(ForeignKeyMetadata {
                name: text(&row, 1),
                column_name,
                referenced_table: text(&row, 2),
                referenced_column,
                update_rule: "NO ACTION".into(),
                delete_rule: "NO ACTION".into(),
                referenced_schema: None,
            });
        }
    }
    Ok(result)
}

/// Row count, approximate size on disk and the DDL of the table, with the
/// sequences its columns take their numbers from, its indexes and triggers.
async fn table_storage(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<TableStorage, PyroError> {
    let schema = schema_or_main(database);
    let mut statistics = TableExtendedStats::empty(schema, table, "DuckDB");
    let table_ref = DUCKDB_DIALECT.qualify_table(Some(schema), table)?;
    let count = format!("SELECT count(*) FROM {table_ref}");
    statistics.table_rows = fetch_rows(backend, &count)
        .await?
        .first()
        .map_or(0, |row| integer(row, 0));
    let statements = table_statements(backend, schema, table).await?;
    if statements.is_view {
        return Ok(TableStorage {
            statistics,
            ddl: statements.table,
        });
    }
    let size = format!(
        "SELECT count(DISTINCT block_id) * (SELECT max(block_size) FROM pragma_database_size()) \
         FROM pragma_storage_info({}) WHERE persistent",
        literal(&table_ref)
    );
    // The size is only a hint: without it the rest is still useful.
    statistics.data_length = fetch_rows(backend, &size)
        .await
        .ok()
        .and_then(|rows| rows.first().map(|row| integer(row, 0)))
        .unwrap_or(0);
    if statistics.table_rows > 0 {
        statistics.avg_row_length = statistics.data_length / statistics.table_rows;
    }
    let ddl = [
        statements.sequences,
        vec![statements.table],
        statements.dependents,
        statements.triggers,
    ]
    .concat()
    .join("\n\n");
    Ok(TableStorage { statistics, ddl })
}

/// `CREATE` statements of a table, as DuckDB writes them.
#[derive(Debug, Default)]
pub struct TableStatements {
    pub is_view: bool,
    /// Sequences its columns take their numbers from, to create before it.
    pub sequences: Vec<String>,
    pub table: String,
    /// Comments and indexes, to create after it.
    pub dependents: Vec<String>,
    pub triggers: Vec<String>,
}

pub async fn table_statements(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &str,
) -> Result<TableStatements, PyroError> {
    let of_table = of_table(schema, table);
    let sql = format!(
        "SELECT 1, table_name, sql, comment FROM duckdb_tables() WHERE {of_table} \
         UNION ALL SELECT 2, view_name, sql, comment FROM duckdb_views() \
             WHERE {HERE} AND schema_name = {schema_name} AND view_name = {name} \
         UNION ALL SELECT 3, column_name, NULL, comment FROM duckdb_columns() \
             WHERE {of_table} AND comment IS NOT NULL \
         UNION ALL SELECT 4, index_name, sql, comment FROM duckdb_indexes() WHERE {of_table} \
         UNION ALL SELECT 5, trigger_name, sql, comment FROM duckdb_triggers() WHERE {of_table} \
         ORDER BY 1, 2",
        schema_name = literal(schema_or_main(schema)),
        name = literal(table)
    );
    let table_ref = DUCKDB_DIALECT.qualify_table(Some(schema_or_main(schema)), table)?;
    let mut found = TableStatements::default();
    for row in fetch_rows(backend, &sql).await? {
        let name = text(&row, 1);
        let create = with_semicolon(&text(&row, 2));
        let comment = optional_text(&row, 3).map(|comment| literal(&comment));
        match integer(&row, 0) {
            kind @ (1 | 2) => {
                found.is_view = kind == 2;
                found.table = create;
                if let Some(comment) = comment {
                    let object = if kind == 2 { "VIEW" } else { "TABLE" };
                    found
                        .dependents
                        .push(format!("COMMENT ON {object} {table_ref} IS {comment};"));
                }
            }
            3 => {
                let column = DUCKDB_DIALECT.quote_name(&name);
                let comment = comment.unwrap_or_default();
                found.dependents.push(format!(
                    "COMMENT ON COLUMN {table_ref}.{column} IS {comment};"
                ));
            }
            4 => {
                found.dependents.push(create);
                if let Some(comment) = comment {
                    let index =
                        DUCKDB_DIALECT.qualify_table(Some(schema_or_main(schema)), &name)?;
                    found
                        .dependents
                        .push(format!("COMMENT ON INDEX {index} IS {comment};"));
                }
            }
            _ => found.triggers.push(create),
        }
    }
    if found.table.is_empty() {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "common.db_table___2",
            table = table
        )));
    }
    if !found.is_view {
        found.sequences = sequences_of(backend, schema, table).await?;
    }
    Ok(found)
}

/// `CREATE SEQUENCE` of each sequence in the defaults of a table.
async fn sequences_of(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &str,
) -> Result<Vec<String>, PyroError> {
    let sql = format!(
        "SELECT DISTINCT s.sequence_name, s.sql \
         FROM (SELECT column_default FROM duckdb_columns() WHERE {}) c, \
              (SELECT sequence_name, sql FROM duckdb_sequences() WHERE {HERE}) s \
         WHERE c.column_default ILIKE '%nextval(%' \
             AND (contains(c.column_default, '''' || s.sequence_name || '''') \
               OR contains(c.column_default, '.' || s.sequence_name || '''') \
               OR contains(c.column_default, '\"' || s.sequence_name || '\"''')) \
         ORDER BY 1",
        of_table(schema, table)
    );
    let rows = fetch_rows(backend, &sql).await?;
    Ok(rows
        .iter()
        .map(|row| {
            with_semicolon(&text(row, 1)).replacen(
                "CREATE SEQUENCE ",
                "CREATE SEQUENCE IF NOT EXISTS ",
                1,
            )
        })
        .collect())
}

fn with_semicolon(sql: &str) -> String {
    let sql = sql.trim().trim_end_matches(';');
    if sql.is_empty() {
        String::new()
    } else {
        format!("{sql};")
    }
}

/// Condition that keeps the catalog rows of one table.
fn of_table(database: &str, table: &str) -> String {
    format!(
        "{HERE} AND schema_name = {} AND table_name = {}",
        literal(schema_or_main(database)),
        literal(table)
    )
}

fn literal(text: &str) -> String {
    DUCKDB_DIALECT.string_literal(text)
}

pub async fn fetch_rows(
    backend: &dyn DatabaseBackend,
    sql: &str,
) -> Result<Vec<Vec<Value>>, PyroError> {
    Ok(backend.execute_query(sql, None).await?.rows)
}

pub fn optional_text(row: &[Value], index: usize) -> Option<String> {
    match row.get(index)? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

pub fn text(row: &[Value], index: usize) -> String {
    optional_text(row, index).unwrap_or_default()
}

fn integer(row: &[Value], index: usize) -> i64 {
    row.get(index).and_then(value_to_i64).unwrap_or(0)
}

pub fn boolean(row: &[Value], index: usize) -> bool {
    row.get(index).and_then(Value::as_bool).unwrap_or(false)
}
