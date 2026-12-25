//! Loading rows that reference each other. DuckDB cannot switch its foreign keys
//! off, nor see the rows of the statement that is running: a row must arrive in a
//! later statement than the one it references, also inside the same table.

use std::collections::{HashMap, HashSet};

use super::backend::schema_or_main;
use super::introspector::fetch_rows;
use super::value::quote_ident;
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, DUCKDB_DIALECT};
use crate::db::error::PyroError;
use crate::db::introspect::introspector;
use crate::db::models::ForeignKeyMetadata;
use crate::db::query::value_to_i64;

/// Column with the level of each row, while they are moved.
const LEVEL: &str = "pyro level";
/// Steps to follow when a row has several references, which could form a circle.
const LONGEST_CHAIN: usize = 10_000;

/// Foreign key of a table to itself: columns, and the ones they reference.
#[derive(Debug, Clone, PartialEq)]
pub struct SelfReference {
    pub columns: Vec<String>,
    pub referenced: Vec<String>,
}

/// References of `table` to itself, from its foreign keys.
pub fn self_references(table: &str, keys: &[ForeignKeyMetadata]) -> Vec<SelfReference> {
    let mut found: Vec<(&str, SelfReference)> = Vec::new();
    for key in keys {
        let itself = key.referenced_schema.is_none() && same(&key.referenced_table, table);
        if !itself {
            continue;
        }
        let index = found
            .iter()
            .position(|(name, _)| *name == key.name)
            .unwrap_or_else(|| {
                let reference = SelfReference {
                    columns: Vec::new(),
                    referenced: Vec::new(),
                };
                found.push((&key.name, reference));
                found.len() - 1
            });
        let reference = &mut found[index].1;
        reference.columns.push(key.column_name.clone());
        reference.referenced.push(key.referenced_column.clone());
    }
    found.into_iter().map(|(_, reference)| reference).collect()
}

pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Condition that joins each row with the one it references.
fn joined(reference: &SelfReference, referenced_alias: &str, alias: &str) -> String {
    let pairs: Vec<String> = reference
        .columns
        .iter()
        .zip(&reference.referenced)
        .map(|(column, referenced)| {
            format!(
                "{referenced_alias}.{} = {alias}.{}",
                quote_ident(referenced),
                quote_ident(column)
            )
        })
        .collect();
    pairs.join(" AND ")
}

/// Query with the `id` (`rowid`) and the `level` of each row: 0 when it references
/// no other, and one more than the highest it references. Rows that reference
/// themselves, directly or in a circle, are missing: DuckDB does not take them.
pub fn levels_query(table_ref: &str, references: &[SelfReference]) -> String {
    let links: Vec<String> = references
        .iter()
        .map(|reference| {
            let on = joined(reference, "p", "c");
            format!("SELECT c.rowid, p.rowid FROM {table_ref} c JOIN {table_ref} p ON {on}")
        })
        .collect();
    let limit = if references.len() > 1 {
        format!(" WHERE s.level < {LONGEST_CHAIN}")
    } else {
        String::new()
    };
    format!(
        "WITH RECURSIVE links(child, parent) AS ({}), \
         steps(id, level) AS (\
            SELECT rowid, 0 FROM {table_ref} WHERE rowid NOT IN (SELECT child FROM links) \
            UNION ALL SELECT l.child, s.level + 1 FROM steps s JOIN links l ON l.parent = s.id{limit}) \
         SELECT id, max(level) AS level FROM steps GROUP BY id",
        links.join(" UNION ALL ")
    )
}

/// Query with the rows of a table and their levels.
pub fn rows_with_levels(table_ref: &str, references: &[SelfReference]) -> String {
    format!(
        "SELECT t.*, l.level AS {} FROM {table_ref} t \
         LEFT JOIN ({}) l ON l.id = t.rowid",
        quote_ident(LEVEL),
        levels_query(table_ref, references)
    )
}

/// One `INSERT` for each level of a copy made with [`rows_with_levels`].
pub fn insert_each_level(insert: &str, copy_ref: &str, last_level: usize) -> Vec<String> {
    let level = quote_ident(LEVEL);
    (0..=last_level)
        .map(|at| {
            let rows = if at == last_level {
                // Nothing is left behind: what does not fit has to fail.
                format!("{level} >= {at} OR {level} IS NULL")
            } else {
                format!("{level} = {at}")
            };
            format!("{insert} FROM {copy_ref} WHERE {rows};")
        })
        .collect()
}

/// Highest level of the rows of a table.
pub async fn last_level(
    backend: &dyn DatabaseBackend,
    table_ref: &str,
    references: &[SelfReference],
) -> Result<usize, PyroError> {
    if references.is_empty() {
        return Ok(0);
    }
    let sql = format!(
        "SELECT coalesce(max(level), 0) FROM ({})",
        levels_query(table_ref, references)
    );
    let rows = fetch_rows(backend, &sql).await?;
    Ok(rows
        .first()
        .and_then(|row| row.first())
        .and_then(value_to_i64)
        .map_or(0, |level| level.max(0) as usize))
}

/// Moves the rows of a staging table to the one that references itself, and drops
/// the staging table.
pub async fn move_rows(
    backend: &dyn DatabaseBackend,
    schema: &str,
    staging_ref: &str,
    table_ref: &str,
    columns: &str,
    references: &[SelfReference],
) -> Result<(), PyroError> {
    let last = last_level(backend, staging_ref, references).await?;
    let level = quote_ident(LEVEL);
    let insert = format!("INSERT INTO {table_ref} ({columns}) SELECT {columns}");
    let mut statements = vec![
        format!("ALTER TABLE {staging_ref} ADD COLUMN {level} BIGINT;"),
        format!(
            "UPDATE {staging_ref} t SET {level} = l.level FROM ({}) l WHERE l.id = t.rowid;",
            levels_query(staging_ref, references)
        ),
    ];
    statements.extend(insert_each_level(&insert, staging_ref, last));
    statements.push(format!("DROP TABLE {staging_ref};"));
    for statement in statements {
        // The triggers of the table look for the others in the current schema.
        backend.execute_query(&statement, Some(schema)).await?;
    }
    Ok(())
}

/// Deletes every row of a table. When they reference each other, first those that
/// no other references, and so on: DuckDB refuses to do it in one statement, and
/// in one transaction.
pub async fn empty_table(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &str,
) -> Result<(), PyroError> {
    let schema = schema_or_main(schema);
    let table_ref = DUCKDB_DIALECT.qualify_table(Some(schema), table)?;
    let keys = introspector(backend).foreign_keys(backend, schema).await?;
    let references = keys
        .iter()
        .find(|(name, _)| same(name, table))
        .map(|(name, keys)| self_references(name, keys))
        .unwrap_or_default();
    if references.is_empty() {
        let sql = DUCKDB_DIALECT.truncate_table(&table_ref);
        backend.execute_query(&sql, Some(schema)).await?;
        return Ok(());
    }
    let unreferenced: Vec<String> = references
        .iter()
        .map(|reference| {
            let on = joined(reference, "t", "c");
            format!("NOT EXISTS (SELECT 1 FROM {table_ref} c WHERE {on})")
        })
        .collect();
    let sql = format!(
        "DELETE FROM {table_ref} t WHERE {}",
        unreferenced.join(" AND ")
    );
    while backend
        .execute_query(&sql, Some(schema))
        .await?
        .affected_rows
        > 0
    {}
    // Reports the rows left, if any.
    backend
        .execute_query(&format!("DELETE FROM {table_ref}"), Some(schema))
        .await?;
    Ok(())
}

/// The tables with the referenced ones first. References in a circle, which DuckDB
/// cannot create, are left for the end in the order they came.
pub fn referenced_first(
    tables: &[String],
    keys: &HashMap<String, Vec<ForeignKeyMetadata>>,
) -> Vec<String> {
    let lower = |name: &str| name.to_lowercase();
    let known: HashSet<String> = tables.iter().map(|name| lower(name)).collect();
    let mut needs: HashMap<String, HashSet<String>> = HashMap::new();
    for (table, keys) in keys {
        let table = lower(table);
        let needed = keys
            .iter()
            .filter(|key| key.referenced_schema.is_none())
            .map(|key| lower(&key.referenced_table))
            .filter(|name| *name != table && known.contains(name));
        needs.entry(table.clone()).or_default().extend(needed);
    }
    let mut done: HashSet<String> = HashSet::new();
    let mut pending: Vec<&String> = tables.iter().collect();
    let mut ordered = Vec::with_capacity(tables.len());
    while !pending.is_empty() {
        let ready = pending
            .iter()
            .position(|name| {
                needs
                    .get(&lower(name))
                    .is_none_or(|needed| needed.is_subset(&done))
            })
            .unwrap_or(0);
        let table = pending.remove(ready);
        done.insert(lower(table));
        ordered.push(table.clone());
    }
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str, column: &str, table: &str) -> ForeignKeyMetadata {
        ForeignKeyMetadata {
            name: name.into(),
            column_name: column.into(),
            referenced_table: table.into(),
            referenced_column: "id".into(),
            update_rule: String::new(),
            delete_rule: String::new(),
            referenced_schema: None,
        }
    }

    #[test]
    fn referenced_tables_come_first() {
        let tables = ["c", "B", "a", "x", "y"].map(String::from);
        let keys = HashMap::from([
            (
                "c".to_string(),
                vec![key("1", "b_id", "b"), key("2", "c_id", "c")],
            ),
            (
                "B".to_string(),
                vec![key("1", "a_id", "a"), key("2", "z_id", "elsewhere")],
            ),
            ("x".to_string(), vec![key("1", "y_id", "y")]),
            ("y".to_string(), vec![key("1", "x_id", "x")]),
        ]);
        assert_eq!(referenced_first(&tables, &keys), ["a", "B", "c", "x", "y"]);
    }
}
