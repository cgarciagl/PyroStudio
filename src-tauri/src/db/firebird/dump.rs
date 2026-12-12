//! Native Firebird SQL dump building blocks.
//!
//! The writer is intentionally not wired into the public SqlDump capability
//! yet. Data streaming, indexes, routines, triggers, generators and restore
//! round-trip validation must be completed before enabling that capability.

use std::time::Instant;

use crate::db::backend::DatabaseBackend;
use crate::db::dialect::FIREBIRD_DIALECT;
use crate::db::error::PyroError;
use crate::db::models::SqlDumpRequest;
use crate::db::sql_dump::DumpWriter;

use super::introspector::{build_table_ddl, fetch_rows, text};

#[derive(Debug, Default)]
pub struct FirebirdStructureResult {
    pub tables: Vec<String>,
    pub views: Vec<String>,
    pub warnings: Vec<String>,
    pub duration_ms: u64,
}

fn selected_table(selection: Option<&[String]>, name: &str) -> bool {
    selection.is_none_or(|items| {
        items.is_empty() || items.iter().any(|item| item.eq_ignore_ascii_case(name))
    })
}

/// Writes table and view definitions using the catalog-backed DDL builder.
/// Foreign keys are deliberately omitted here: they will be emitted after
/// data in a later stage, avoiding dependency-order failures during restore.
pub async fn write_structure(
    backend: &dyn DatabaseBackend,
    request: &SqlDumpRequest,
    writer: &mut DumpWriter,
) -> Result<FirebirdStructureResult, PyroError> {
    let started = Instant::now();
    let mut result = FirebirdStructureResult::default();
    let relations = fetch_rows(
        backend,
        "SELECT TRIM(RDB$RELATION_NAME), \
                CASE WHEN RDB$VIEW_BLR IS NOT NULL THEN 'VIEW' ELSE 'TABLE' END \
         FROM RDB$RELATIONS \
         WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
         ORDER BY RDB$RELATION_NAME",
    )
    .await?;

    writer
        .write_str(
            "-- ----------------------------------------------------------------------\\n\
             -- PyroStudio SQL Dump (Firebird)\\n\
             -- Native Firebird DDL; data and programmable objects are separate stages.\\n\
             -- ----------------------------------------------------------------------\\n\\n",
        )
        .await?;

    for relation in relations {
        let name = text(&relation, 0);
        let kind = text(&relation, 1);
        if name.is_empty() || !selected_table(request.tables.as_deref(), &name) {
            continue;
        }
        let is_view = kind.eq_ignore_ascii_case("VIEW");
        if is_view && !request.include_views {
            continue;
        }

        let ddl = build_table_ddl(backend, &name, false).await?;
        if request.include_drop_table {
            let quoted = FIREBIRD_DIALECT.quote_name(&name);
            let drop = if is_view {
                format!("DROP VIEW {quoted};\\n")
            } else {
                format!("DROP TABLE {quoted};\\n")
            };
            writer.write_str(&drop).await?;
        }
        writer.write_str(&ddl).await?;
        writer.write_str("\\n\\n").await?;

        if is_view {
            result.views.push(name);
        } else {
            result.tables.push(name);
        }
    }

    if !request.include_routines {
        result
            .warnings
            .push("Los procedimientos y funciones aún no se incluyen en esta etapa.".into());
    } else {
        result
            .warnings
            .push("La exportación de procedimientos y funciones está pendiente.".into());
    }
    if !request.include_triggers {
        result
            .warnings
            .push("Los triggers aún no se incluyen en esta etapa.".into());
    } else {
        result
            .warnings
            .push("La exportación de triggers está pendiente.".into());
    }
    result
        .warnings
        .push("Los índices independientes y las claves foráneas se emitirán en una etapa posterior.".into());

    writer.flush().await?;
    result.duration_ms = started.elapsed().as_millis() as u64;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relation_selection_is_case_insensitive_and_empty_means_all() {
        assert!(selected_table(None, "CUSTOMERS"));
        assert!(selected_table(Some(&[]), "CUSTOMERS"));
        assert!(selected_table(
            Some(&["customers".to_string(), "orders".to_string()]),
            "CUSTOMERS"
        ));
        assert!(!selected_table(
            Some(&["orders".to_string()]),
            "CUSTOMERS"
        ));
    }
}
