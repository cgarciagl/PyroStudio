//! SQL Server sequences (`sys.sequences`, Phase 6).

use serde_json::Value;

use super::introspector::{
    fetch_rows, flag, literal, optional_integer, optional_text, schema_expr, text,
};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, SQLSERVER_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{SequenceDetail, SequenceMetadata};

fn sequences_sql(database: &str, name: Option<&str>) -> String {
    let name_filter = name
        .map(|n| format!(" AND seq.name = {}", literal(n)))
        .unwrap_or_default();
    format!(
        "SELECT seq.name, \
                CAST(seq.current_value AS bigint), \
                CAST(seq.minimum_value AS bigint), \
                CAST(seq.maximum_value AS bigint), \
                CAST(seq.start_value AS bigint), \
                CAST(seq.increment AS bigint), \
                CAST(seq.cache_size AS bigint), \
                seq.is_cycling, \
                CAST(ep.value AS nvarchar(4000)) \
         FROM sys.sequences seq \
         JOIN sys.schemas s ON s.schema_id = seq.schema_id \
         LEFT JOIN sys.extended_properties ep \
           ON ep.major_id = seq.object_id AND ep.minor_id = 0 AND ep.class = 1 AND ep.name = N'MS_Description' \
         WHERE s.name = {}{name_filter} \
         ORDER BY seq.name",
        schema_expr(database)
    )
}

fn metadata(row: &[Value]) -> SequenceMetadata {
    SequenceMetadata {
        name: text(row, 0),
        next_value: optional_integer(row, 1),
        min_value: optional_integer(row, 2),
        max_value: optional_integer(row, 3),
        start: optional_integer(row, 4),
        increment: optional_integer(row, 5),
        cache_size: optional_integer(row, 6),
        cycle: flag(row, 7),
        comment: optional_text(row, 8),
    }
}

pub async fn list_sequences(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<Vec<SequenceMetadata>, PyroError> {
    Ok(fetch_rows(backend, &sequences_sql(database, None))
        .await?
        .iter()
        .map(|r| metadata(r))
        .collect())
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
    let q_seq = SQLSERVER_DIALECT.qualify_table(Some(database), sequence_name)?;
    let mut ddl = format!(
        "CREATE SEQUENCE {q_seq}\n  START WITH {}\n  INCREMENT BY {}",
        properties.start.unwrap_or(1),
        properties.increment.unwrap_or(1)
    );
    if let Some(min) = properties.min_value {
        ddl.push_str(&format!("\n  MINVALUE {min}"));
    }
    if let Some(max) = properties.max_value {
        ddl.push_str(&format!("\n  MAXVALUE {max}"));
    }
    if properties.cycle {
        ddl.push_str("\n  CYCLE");
    } else {
        ddl.push_str("\n  NO CYCLE");
    }
    if let Some(cache) = properties.cache_size {
        ddl.push_str(&format!("\n  CACHE {cache}"));
    }
    ddl.push(';');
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
    let q_seq = SQLSERVER_DIALECT.qualify_table(Some(database), sequence_name)?;
    backend
        .execute_query(&format!("DROP SEQUENCE IF EXISTS {q_seq};"), None)
        .await?;
    Ok(())
}
