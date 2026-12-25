//! Copy of a whole database into a new file.

use ::duckdb::{Connection, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

use super::references::{
    insert_each_level, levels_query, referenced_first, rows_with_levels, self_references,
};
use super::value::{path_literal, quote_ident, quote_text, read_rows, text_cell};
use crate::db::models::ForeignKeyMetadata;

/// Name of the new file while it is written.
const COPY: &str = "pyro copy";
/// Rows of a table that references itself, before they reach the copy.
const STAGING: &str = "pyro rows";

pub fn copy_database(conn: &Connection, target: &Path) -> Result<()> {
    let copy = quote_ident(COPY);
    let source = quote_ident(&text_cell(conn, "SELECT current_database()")?);
    conn.execute_batch(&format!("ATTACH {} AS {copy}", path_literal(target)))?;
    let copied = if references_itself(conn)? {
        in_steps(conn, &source, &copy)
    } else {
        whole(conn, &source, &copy)
    };
    if copied.is_err() {
        let _ = conn.execute_batch("ROLLBACK");
    }
    let detached = conn.execute_batch(&format!("USE {source}; DETACH {copy}"));
    copied.and(detached)
}

fn rows(conn: &Connection, sql: &str) -> Result<Vec<Vec<String>>> {
    let (_, rows) = read_rows(conn, sql)?;
    let text = |cell: Value| cell.as_str().unwrap_or_default().to_string();
    Ok(rows
        .into_iter()
        .map(|row| row.into_iter().map(text).collect())
        .collect())
}

/// `COPY FROM DATABASE` fails when a table has a foreign key to itself.
fn references_itself(conn: &Connection) -> Result<bool> {
    conn.query_row(
        "SELECT count(*) > 0 FROM duckdb_constraints() \
         WHERE database_name = current_database() AND constraint_type = 'FOREIGN KEY' \
           AND referenced_table = table_name",
        [],
        |row| row.get(0),
    )
}

fn whole(conn: &Connection, source: &str, copy: &str) -> Result<()> {
    conn.execute_batch(&format!("BEGIN; COPY FROM DATABASE {source} TO {copy}"))?;
    finish(conn, copy)
}

/// Adds the triggers, which `COPY FROM DATABASE` leaves out, once the rows are there.
fn finish(conn: &Connection, copy: &str) -> Result<()> {
    let triggers = rows(
        conn,
        "SELECT schema_name, sql FROM duckdb_triggers() \
         WHERE database_name = current_database() ORDER BY trigger_oid",
    )?;
    for row in triggers {
        let [schema, create] = <[String; 2]>::try_from(row).unwrap_or_default();
        conn.execute_batch(&format!("USE {copy}.{}; {create}", quote_ident(&schema)))?;
    }
    conn.execute_batch("COMMIT")
}

/// Copies the structure and then the rows of each table, the referenced ones first.
fn in_steps(conn: &Connection, source: &str, copy: &str) -> Result<()> {
    let tables = rows(
        conn,
        "SELECT schema_name, table_name FROM duckdb_tables() \
         WHERE database_name = current_database() AND NOT internal ORDER BY table_oid",
    )?;
    let mut schemas: HashMap<String, Vec<String>> = HashMap::new();
    for row in tables {
        let [schema, table] = <[String; 2]>::try_from(row).unwrap_or_default();
        schemas.entry(schema).or_default().push(table);
    }
    let foreign_keys = foreign_keys(conn)?;
    conn.execute_batch(&format!(
        "BEGIN; COPY FROM DATABASE {source} TO {copy} (SCHEMA)"
    ))?;
    for (schema, tables) in &schemas {
        let empty = HashMap::new();
        let keys = foreign_keys.get(schema).unwrap_or(&empty);
        for table in referenced_first(tables, keys) {
            let keys = keys.get(&table).map_or(&[][..], Vec::as_slice);
            copy_rows(conn, source, copy, schema, &table, keys)?;
        }
    }
    finish(conn, copy)
}

fn foreign_keys(
    conn: &Connection,
) -> Result<HashMap<String, HashMap<String, Vec<ForeignKeyMetadata>>>> {
    let sql = "SELECT schema_name, table_name, constraint_name, referenced_table, \
                   unnest(constraint_column_names), unnest(referenced_column_names) \
               FROM duckdb_constraints() \
               WHERE database_name = current_database() AND constraint_type = 'FOREIGN KEY'";
    let mut found: HashMap<String, HashMap<String, Vec<ForeignKeyMetadata>>> = HashMap::new();
    for row in rows(conn, sql)? {
        let [schema, table, name, referenced_table, column_name, referenced_column] =
            <[String; 6]>::try_from(row).unwrap_or_default();
        let keys = found.entry(schema).or_default().entry(table).or_default();
        keys.push(ForeignKeyMetadata {
            name,
            column_name,
            referenced_table,
            referenced_column,
            update_rule: String::new(),
            delete_rule: String::new(),
            referenced_schema: None,
        });
    }
    Ok(found)
}

fn copy_rows(
    conn: &Connection,
    source: &str,
    copy: &str,
    schema: &str,
    table: &str,
    foreign_keys: &[ForeignKeyMetadata],
) -> Result<()> {
    let name = format!("{}.{}", quote_ident(schema), quote_ident(table));
    let columns: Vec<String> = rows(
        conn,
        &format!(
            "SELECT column_name FROM information_schema.columns \
             WHERE table_catalog = current_database() AND table_schema = {} AND table_name = {} \
               AND is_generated <> 'ALWAYS' ORDER BY ordinal_position",
            quote_text(schema),
            quote_text(table)
        ),
    )?
    .into_iter()
    .flatten()
    .map(|column| quote_ident(&column))
    .collect();
    let columns = columns.join(", ");
    let insert = format!("INSERT INTO {copy}.{name} ({columns}) SELECT {columns}");
    let references = self_references(table, foreign_keys);
    let source = format!("{source}.{name}");
    if references.is_empty() {
        return conn.execute_batch(&format!("{insert} FROM {source}"));
    }
    let last_level: i64 = conn.query_row(
        &format!(
            "SELECT coalesce(max(level), 0)::BIGINT FROM ({})",
            levels_query(&source, &references)
        ),
        [],
        |row| row.get(0),
    )?;
    let staging = format!("temp.{}", quote_ident(STAGING));
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE {} AS {}",
        quote_ident(STAGING),
        rows_with_levels(&source, &references)
    ))?;
    for statement in insert_each_level(&insert, &staging, last_level as usize) {
        conn.execute_batch(&statement)?;
    }
    conn.execute_batch(&format!("DROP TABLE {staging}"))
}
