//! Oracle native sequences (`ALL_SEQUENCES`), excluding internal identity
//! sequences (`ISEQ$$_%` / `ALL_TAB_IDENTITY_COLS`).

use serde_json::Value;

use super::introspector::{fetch_rows, literal, owner_sql, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, ORACLE_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{SequenceDetail, SequenceMetadata};
use crate::db::query::value_to_i64;
use crate::db::row_filter::target_database;

fn sequences_sql(database: &str, name: Option<&str>) -> String {
    let owner = owner_sql(database);
    let name_filter = name
        .map(|n| format!(" AND s.sequence_name = {}", literal(n)))
        .unwrap_or_default();
    format!(
        "SELECT s.sequence_name, s.last_number, s.min_value, s.max_value, \
                s.increment_by, s.cache_size, s.cycle_flag \
         FROM all_sequences s \
         WHERE s.sequence_owner = {owner}{name_filter} \
           AND s.sequence_name NOT LIKE 'ISEQ$$\\_%' ESCAPE '\\' \
           AND NOT EXISTS (\
               SELECT 1 FROM all_tab_identity_cols i \
               WHERE i.owner = s.sequence_owner AND i.sequence_name = s.sequence_name\
           ) \
         ORDER BY s.sequence_name ASC"
    )
}

fn metadata(row: &[Value]) -> SequenceMetadata {
    let int = |i: usize| row.get(i).and_then(value_to_i64);
    SequenceMetadata {
        name: text(row, 0),
        next_value: int(1),
        min_value: int(2),
        max_value: int(3),
        start: int(2),
        increment: int(4),
        cache_size: int(5),
        cycle: text(row, 6).eq_ignore_ascii_case("Y"),
        comment: None,
    }
}

pub async fn list_sequences(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<Vec<SequenceMetadata>, PyroError> {
    let rows = fetch_rows(backend, &sequences_sql(database, None)).await?;
    Ok(rows.iter().map(|r| metadata(r)).collect())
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
    let reference = ORACLE_DIALECT.qualify_table(target_database(database), sequence_name)?;

    let mut lines = vec![format!("CREATE SEQUENCE {reference}")];
    if let Some(inc) = properties.increment {
        lines.push(format!("    INCREMENT BY {inc}"));
    }
    if let Some(min) = properties.min_value {
        lines.push(format!("    MINVALUE {min}"));
    }
    if let Some(max) = properties.max_value {
        lines.push(format!("    MAXVALUE {max}"));
    } else {
        lines.push("    NOMAXVALUE".to_string());
    }
    if let Some(next) = properties.next_value {
        lines.push(format!("    START WITH {next}"));
    }
    match properties.cache_size {
        Some(c) if c > 0 => lines.push(format!("    CACHE {c}")),
        _ => lines.push("    NOCACHE".to_string()),
    }
    lines.push(if properties.cycle {
        "    CYCLE;".to_string()
    } else {
        "    NOCYCLE;".to_string()
    });

    Ok(SequenceDetail {
        name: sequence_name.to_string(),
        ddl: lines.join("\n"),
        properties,
    })
}

pub async fn drop_sequence(
    backend: &dyn DatabaseBackend,
    database: &str,
    sequence_name: &str,
) -> Result<(), PyroError> {
    let db = target_database(database);
    let reference = ORACLE_DIALECT.qualify_table(db, sequence_name)?;
    match backend
        .execute_query(&format!("DROP SEQUENCE {reference}"), db)
        .await
    {
        Ok(_) => Ok(()),
        // ORA-02289: sequence does not exist.
        Err(err) if err.to_string().contains("ORA-02289") => Ok(()),
        Err(err) => Err(err),
    }
}
