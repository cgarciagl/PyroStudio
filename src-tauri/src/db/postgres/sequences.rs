//! PostgreSQL sequences. Identity columns keep an internal sequence that the
//! column owns; those are managed through the column and are not listed.

use super::introspector::{fetch_rows, literal, optional_text, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, POSTGRES_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{SequenceDetail, SequenceMetadata};
use crate::db::query::value_to_i64;
use crate::db::row_filter::target_database;
use serde_json::Value;

fn schema_literal(database: &str) -> String {
    match target_database(database) {
        Some(schema) => literal(schema),
        None => "current_schema()".into(),
    }
}

/// Columns: name, comment, next value, min, max, start, increment, cache,
/// cycle, data type.
fn sequences_sql(database: &str, name: Option<&str>) -> String {
    let name_filter = name
        .map(|n| format!(" AND s.sequencename = {}", literal(n)))
        .unwrap_or_default();
    format!(
        "SELECT s.sequencename::text, obj_description(c.oid, 'pg_class'), \
            CASE WHEN s.last_value IS NULL THEN s.start_value \
                 ELSE s.last_value + s.increment_by END, \
            s.min_value, s.max_value, s.start_value, s.increment_by, s.cache_size, \
            s.cycle::text, format_type(s.data_type, NULL) \
         FROM pg_sequences s \
         JOIN pg_namespace n ON n.nspname = s.schemaname \
         JOIN pg_class c ON c.relnamespace = n.oid AND c.relname = s.sequencename \
         WHERE s.schemaname = {}{name_filter} \
            AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass \
                AND d.objid = c.oid AND d.deptype = 'i') \
         ORDER BY s.sequencename",
        schema_literal(database)
    )
}

fn metadata(row: &[Value]) -> SequenceMetadata {
    let int = |i: usize| row.get(i).and_then(value_to_i64);
    SequenceMetadata {
        name: text(row, 0),
        comment: optional_text(row, 1),
        next_value: int(2),
        min_value: int(3),
        max_value: int(4),
        start: int(5),
        increment: int(6),
        cache_size: int(7),
        cycle: matches!(text(row, 8).as_str(), "t" | "true"),
    }
}

pub async fn list_sequences(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<Vec<SequenceMetadata>, PyroError> {
    let rows = fetch_rows(backend, &sequences_sql(database, None)).await?;
    Ok(rows.iter().map(|row| metadata(row)).collect())
}

pub async fn sequence_definition(
    backend: &dyn DatabaseBackend,
    database: &str,
    sequence_name: &str,
) -> Result<SequenceDetail, PyroError> {
    let rows = fetch_rows(backend, &sequences_sql(database, Some(sequence_name))).await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!(
            "db.sequences.notFound",
            sequence_name = sequence_name
        ))
    })?;
    let properties = metadata(row);
    let reference = POSTGRES_DIALECT.qualify_table(target_database(database), sequence_name)?;
    let number = |v: Option<i64>| v.map(|n| n.to_string()).unwrap_or_default();
    let ddl = format!(
        "CREATE SEQUENCE {reference}\n    AS {}\n    INCREMENT BY {}\n    MINVALUE {}\n    MAXVALUE {}\n    START WITH {}\n    CACHE {}\n    {};",
        text(row, 9),
        number(properties.increment),
        number(properties.min_value),
        number(properties.max_value),
        number(properties.start),
        number(properties.cache_size),
        if properties.cycle { "CYCLE" } else { "NO CYCLE" }
    );
    Ok(SequenceDetail {
        name: sequence_name.to_string(),
        ddl,
        properties,
    })
}

pub async fn drop_sequence(
    backend: &dyn DatabaseBackend,
    database: &str,
    sequence_name: &str,
) -> Result<(), PyroError> {
    let reference = POSTGRES_DIALECT.qualify_table(target_database(database), sequence_name)?;
    backend
        .execute_query(
            &format!("DROP SEQUENCE IF EXISTS {reference}"),
            target_database(database),
        )
        .await?;
    Ok(())
}
