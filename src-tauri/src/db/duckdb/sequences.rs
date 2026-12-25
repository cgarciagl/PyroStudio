//! DuckDB sequences (`duckdb_sequences()`).

use serde_json::Value;

use super::backend::schema_or_main;
use super::introspector::{boolean, fetch_rows, optional_text, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, DUCKDB_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{SequenceDetail, SequenceMetadata};
use crate::db::query::value_to_i64;

fn sequences_sql(schema: &str, name: Option<&str>) -> String {
    let name_filter = name
        .map(|name| {
            format!(
                " AND sequence_name = {}",
                DUCKDB_DIALECT.string_literal(name)
            )
        })
        .unwrap_or_default();
    format!(
        "SELECT sequence_name, start_value, min_value, max_value, increment_by, cycle, last_value, \
             comment, sql \
         FROM duckdb_sequences() \
         WHERE database_name = current_database() AND NOT temporary AND schema_name = {}{name_filter} \
         ORDER BY sequence_name",
        DUCKDB_DIALECT.string_literal(schema_or_main(schema))
    )
}

fn metadata(row: &[Value]) -> SequenceMetadata {
    let integer = |index: usize| row.get(index).and_then(value_to_i64);
    let start = integer(1);
    let increment = integer(4);
    SequenceMetadata {
        name: text(row, 0),
        // `last_value` is empty until the first number is taken.
        next_value: match integer(6) {
            Some(last) => Some(last.saturating_add(increment.unwrap_or(1))),
            None => start,
        },
        min_value: integer(2),
        max_value: integer(3),
        start,
        increment,
        cache_size: None,
        cycle: boolean(row, 5),
        comment: optional_text(row, 7),
    }
}

pub async fn list_sequences(
    backend: &dyn DatabaseBackend,
    schema: &str,
) -> Result<Vec<SequenceMetadata>, PyroError> {
    let rows = fetch_rows(backend, &sequences_sql(schema, None)).await?;
    Ok(rows.iter().map(|row| metadata(row)).collect())
}

pub async fn sequence_definition(
    backend: &dyn DatabaseBackend,
    schema: &str,
    name: &str,
) -> Result<SequenceDetail, PyroError> {
    let rows = fetch_rows(backend, &sequences_sql(schema, Some(name))).await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!("db.duckdb.sequenceNotFound", name = name))
    })?;
    let properties = metadata(row);
    let mut ddl = text(row, 8);
    if let Some(comment) = &properties.comment {
        let sequence = DUCKDB_DIALECT.qualify_table(Some(schema_or_main(schema)), name)?;
        ddl.push_str(&format!(
            "\nCOMMENT ON SEQUENCE {sequence} IS {};",
            DUCKDB_DIALECT.string_literal(comment)
        ));
    }
    Ok(SequenceDetail {
        name: name.to_string(),
        ddl,
        properties,
    })
}

pub async fn drop_sequence(
    backend: &dyn DatabaseBackend,
    schema: &str,
    name: &str,
) -> Result<(), PyroError> {
    let sequence = DUCKDB_DIALECT.qualify_table(Some(schema_or_main(schema)), name)?;
    backend
        .execute_query(&format!("DROP SEQUENCE IF EXISTS {sequence};"), None)
        .await?;
    Ok(())
}
