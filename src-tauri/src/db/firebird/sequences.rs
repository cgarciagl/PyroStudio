//! Firebird generators (`RDB$GENERATORS`) as sequences. Identity generators
//! (`RDB$SYSTEM_FLAG = 6`) and system ones are left out.

use serde_json::Value;

use super::introspector::{fetch_rows, literal, optional_integer, optional_text, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{SequenceDetail, SequenceMetadata};
use crate::db::query::value_to_i64;

fn generators_sql(name: Option<&str>) -> String {
    let name_filter = name
        .map(|n| format!(" AND TRIM(g.RDB$GENERATOR_NAME) = {}", literal(n)))
        .unwrap_or_default();
    format!(
        "SELECT TRIM(g.RDB$GENERATOR_NAME), g.RDB$INITIAL_VALUE, g.RDB$GENERATOR_INCREMENT, \
                CAST(g.RDB$DESCRIPTION AS VARCHAR(8191)) \
         FROM RDB$GENERATORS g \
         WHERE COALESCE(g.RDB$SYSTEM_FLAG, 0) = 0{name_filter} \
         ORDER BY 1"
    )
}

/// Current values, read with `GEN_ID(g, 0)` one generator at a time so a
/// generator without `USAGE` does not hide the others.
async fn current_value(backend: &dyn DatabaseBackend, name: &str) -> Option<i64> {
    let quoted = FIREBIRD_DIALECT.quote_identifier(name).ok()?;
    let rows = fetch_rows(
        backend,
        &format!("SELECT GEN_ID({quoted}, 0) FROM RDB$DATABASE"),
    )
    .await
    .ok()?;
    rows.first()
        .and_then(|row| row.first())
        .and_then(value_to_i64)
}

async fn metadata(backend: &dyn DatabaseBackend, row: &[Value]) -> SequenceMetadata {
    let name = text(row, 0);
    let start = optional_integer(row, 1);
    let increment = optional_integer(row, 2).or(Some(1));
    let next_value = current_value(backend, &name)
        .await
        .map(|current| current.saturating_add(increment.unwrap_or(1)));
    SequenceMetadata {
        name,
        next_value,
        min_value: None,
        max_value: None,
        start,
        increment,
        cache_size: None,
        cycle: false,
        comment: optional_text(row, 3),
    }
}

pub async fn list_sequences(
    backend: &dyn DatabaseBackend,
    _database: &str,
) -> Result<Vec<SequenceMetadata>, PyroError> {
    let mut sequences = Vec::new();
    for row in fetch_rows(backend, &generators_sql(None)).await? {
        sequences.push(metadata(backend, &row).await);
    }
    Ok(sequences)
}

pub async fn sequence_definition(
    backend: &dyn DatabaseBackend,
    _database: &str,
    sequence_name: &str,
) -> Result<SequenceDetail, PyroError> {
    let rows = fetch_rows(backend, &generators_sql(Some(sequence_name))).await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!(
            "db.firebird.generatorNotFound",
            sequence_name = sequence_name
        ))
    })?;
    let properties = metadata(backend, row).await;
    let quoted = FIREBIRD_DIALECT.quote_identifier(sequence_name)?;
    let mut ddl = format!(
        "CREATE SEQUENCE {quoted} START WITH {} INCREMENT BY {};",
        properties.start.unwrap_or(0),
        properties.increment.unwrap_or(1)
    );
    if let Some(next) = properties.next_value {
        // RESTART WITH n makes n the next value (Firebird 4+).
        ddl.push_str(&format!("\nALTER SEQUENCE {quoted} RESTART WITH {next};"));
    }
    if let Some(comment) = &properties.comment {
        ddl.push_str(&format!(
            "\nCOMMENT ON SEQUENCE {quoted} IS {};",
            literal(comment)
        ));
    }
    Ok(SequenceDetail {
        name: sequence_name.to_string(),
        ddl,
        properties,
    })
}

pub async fn drop_sequence(
    backend: &dyn DatabaseBackend,
    _database: &str,
    sequence_name: &str,
) -> Result<(), PyroError> {
    let exists = !fetch_rows(backend, &generators_sql(Some(sequence_name)))
        .await?
        .is_empty();
    if !exists {
        return Ok(());
    }
    let quoted = FIREBIRD_DIALECT.quote_identifier(sequence_name)?;
    backend
        .execute_query(&format!("DROP SEQUENCE {quoted}"), None)
        .await?;
    Ok(())
}
