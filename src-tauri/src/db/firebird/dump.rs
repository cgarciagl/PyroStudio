//! Native Firebird SQL dump building blocks.
//!
//! The writer is intentionally not wired into the public SqlDump capability
//! yet. Data streaming, indexes, routines, triggers, generators and restore
//! round-trip validation must be completed before enabling that capability.

use std::time::Instant;

use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::models::SqlDumpRequest;
use crate::db::sql_dump::DumpWriter;

use super::introspector::{
    build_table_ddl, clean_default, fetch_rows, format_firebird_type, integer, literal,
    optional_integer, optional_text, text,
};
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};

#[derive(Debug, Default)]
pub(crate) struct FirebirdStructureResult {
    pub domains: Vec<String>,
    pub tables: Vec<String>,
    pub views: Vec<String>,
    pub warnings: Vec<String>,
    pub duration_ms: u64,
}

async fn catalog_field_exists(
    backend: &dyn DatabaseBackend,
    relation: &str,
    field: &str,
) -> Result<bool, PyroError> {
    let sql = format!(
        "SELECT COUNT(*) FROM RDB$RELATION_FIELDS \
         WHERE TRIM(RDB$RELATION_NAME) = {} \
           AND TRIM(RDB$FIELD_NAME) = {}",
        literal(relation),
        literal(field)
    );
    let rows = fetch_rows(backend, &sql).await?;
    Ok(rows.first().is_some_and(|row| integer(row, 0) > 0))
}

fn selected_table(selection: Option<&[String]>, name: &str) -> bool {
    selection.is_none_or(|items| {
        items.is_empty() || items.iter().any(|item| item.eq_ignore_ascii_case(name))
    })
}

/// Writes user-defined domains before tables that may reference them.
async fn write_domains(
    backend: &dyn DatabaseBackend,
    writer: &mut DumpWriter,
    result: &mut FirebirdStructureResult,
) -> Result<(), PyroError> {
    let rows = fetch_rows(
        backend,
        "SELECT TRIM(f.RDB$FIELD_NAME), \
                f.RDB$FIELD_TYPE, \
                COALESCE(f.RDB$FIELD_SUB_TYPE, 0), \
                COALESCE(f.RDB$FIELD_LENGTH, 0), \
                f.RDB$CHARACTER_LENGTH, \
                f.RDB$FIELD_PRECISION, \
                COALESCE(f.RDB$FIELD_SCALE, 0), \
                COALESCE(f.RDB$NULL_FLAG, 0), \
                f.RDB$DEFAULT_SOURCE, \
                f.RDB$VALIDATION_SOURCE, \
                TRIM(cs.RDB$CHARACTER_SET_NAME), \
                TRIM(co.RDB$COLLATION_NAME), \
                f.RDB$DESCRIPTION, \
                COALESCE(f.RDB$DIMENSIONS, 0) \
         FROM RDB$FIELDS f \
         LEFT JOIN RDB$CHARACTER_SETS cs \
           ON cs.RDB$CHARACTER_SET_ID = f.RDB$CHARACTER_SET_ID \
         LEFT JOIN RDB$COLLATIONS co \
           ON co.RDB$COLLATION_ID = f.RDB$COLLATION_ID \
          AND co.RDB$CHARACTER_SET_ID = f.RDB$CHARACTER_SET_ID \
         WHERE COALESCE(f.RDB$SYSTEM_FLAG, 0) = 0 \
           AND f.RDB$FIELD_NAME NOT STARTING WITH 'RDB
/// Foreign keys are deliberately omitted here: they will be emitted after
/// data in a later stage, avoiding dependency-order failures during restore.
pub(crate) async fn write_structure(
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

    // Views can reference tables, so create every table before any view.
    // View-to-view dependency ordering remains a separate topological step.
    let mut relations = relations;
    relations.sort_by_key(|relation| text(relation, 1).eq_ignore_ascii_case("VIEW"));

    writer
        .write_str(
            "-- ----------------------------------------------------------------------\n\
             -- PyroStudio SQL Dump (Firebird)\n\
             -- Native Firebird DDL; data and programmable objects are separate stages.\n\
             -- ----------------------------------------------------------------------\n\n",
        )
        .await?;

    // Domains must exist before CREATE TABLE statements that reference them.
    write_domains(backend, writer, &mut result).await?;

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
        // DROP statements are deferred until dependency-aware ordering is
        // implemented. Emitting them alphabetically can fail on FK/view edges.
        writer.write_str(&ddl).await?;
        writer.write_str("\n\n").await?;

        if is_view {
            result.views.push(name);
        } else {
            result.tables.push(name);
        }
    }

    // Independent indexes are emitted after all table definitions. Indexes
    // backing PRIMARY KEY / UNIQUE / FOREIGN KEY constraints are excluded:
    // those constraints are already represented in CREATE TABLE.
    for table in &result.tables {
        // Firebird 5 adds conditional (partial) indexes. Fall back to the
        // Firebird 4 catalog shape, where RDB$CONDITION_SOURCE does not exist.
        let index_sql = |condition: &str| {
            format!(
                "SELECT TRIM(i.RDB$INDEX_NAME), \
                        COALESCE(i.RDB$UNIQUE_FLAG, 0), \
                        COALESCE(i.RDB$INDEX_TYPE, 0), \
                        COALESCE(i.RDB$INDEX_INACTIVE, 0), \
                        TRIM(rc.RDB$CONSTRAINT_TYPE), \
                        TRIM(s.RDB$FIELD_NAME), \
                        i.RDB$EXPRESSION_SOURCE, \
                        {condition} \
                 FROM RDB$INDICES i \
                 LEFT JOIN RDB$RELATION_CONSTRAINTS rc ON rc.RDB$INDEX_NAME = i.RDB$INDEX_NAME \
                 LEFT JOIN RDB$INDEX_SEGMENTS s ON s.RDB$INDEX_NAME = i.RDB$INDEX_NAME \
                 WHERE TRIM(i.RDB$RELATION_NAME) = {} \
                   AND COALESCE(i.RDB$SYSTEM_FLAG, 0) = 0 \
                 ORDER BY i.RDB$INDEX_NAME, s.RDB$FIELD_POSITION",
                literal(table)
            )
        };
        let has_condition_source =
            catalog_field_exists(backend, "RDB$INDICES", "RDB$CONDITION_SOURCE").await?;
        let condition_expression = if has_condition_source {
            "i.RDB$CONDITION_SOURCE"
        } else {
            "CAST(NULL AS VARCHAR(1))"
        };
        let rows = fetch_rows(backend, &index_sql(condition_expression)).await?;
        let mut groups: Vec<(String, bool, bool, bool, Vec<String>, bool, bool)> = Vec::new();
        for row in rows {
            let constraint_type = optional_text(&row, 4);
            if constraint_type.is_some() {
                continue;
            }
            let name = text(&row, 0);
            if name.is_empty() {
                continue;
            }
            let expression = optional_text(&row, 6);
            let position = groups.iter().position(|entry| entry.0 == name);
            let entry = if let Some(position) = position {
                &mut groups[position]
            } else {
                groups.push((
                    name,
                    integer(&row, 1) == 1,
                    integer(&row, 2) == 1,
                    integer(&row, 3) == 1,
                    Vec::new(),
                    expression.is_some(),
                    optional_text(&row, 7).is_some(),
                ));
                groups.last_mut().expect("just inserted")
            };
            if let Some(expression) = expression {
                entry.5 = true;
                let _ = expression;
            }
            if optional_text(&row, 7).is_some() {
                entry.6 = true;
            }
            if let Some(column) = optional_text(&row, 5) {
                entry.4.push(FIREBIRD_DIALECT.quote_name(&column));
            }
        }

        for (name, unique, descending, inactive, columns, expression_index, partial_index) in groups
        {
            if inactive || expression_index || partial_index || columns.is_empty() {
                result.warnings.push(format!(
                    "El índice {name} de {table} no se exportó: los índices inactivos, basados en expresiones o parciales requieren una etapa específica."
                ));
                continue;
            }
            let unique_sql = if unique { "UNIQUE " } else { "" };
            let direction = if descending {
                "DESCENDING "
            } else {
                "ASCENDING "
            };
            let ddl = format!(
                "CREATE {unique_sql}{direction}INDEX {} ON {} ({});",
                FIREBIRD_DIALECT.quote_name(&name),
                FIREBIRD_DIALECT.quote_name(table),
                columns.join(", ")
            );
            writer.write_str(&ddl).await?;
            writer.write_str("\n\n").await?;
        }
    }

    if request.include_drop_table {
        result.warnings.push(
            "DROP TABLE/DROP VIEW se omiten temporalmente para evitar fallos por dependencias."
                .into(),
        );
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
    result.warnings.push(
        "Las claves foráneas se emitirán en una etapa posterior, después de los datos.".into(),
    );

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
        assert!(!selected_table(Some(&["orders".to_string()]), "CUSTOMERS"));
    }
}
 \
         ORDER BY f.RDB$FIELD_NAME",
    )
    .await?;

    for row in rows {
        let name = text(&row, 0);
        if name.is_empty() {
            continue;
        }
        let field_type = integer(&row, 1);
        let charset = optional_text(&row, 10);
        let mut data_type = format_firebird_type(
            field_type,
            integer(&row, 2),
            integer(&row, 3),
            optional_integer(&row, 4),
            optional_integer(&row, 5),
            integer(&row, 6),
            charset.as_deref(),
            integer(&row, 13),
        );
        if matches!(field_type, 14 | 37) {
            if let Some(charset_name) = charset.as_deref() {
                if !data_type.to_ascii_uppercase().contains("CHARACTER SET") {
                    data_type.push_str(&format!(" CHARACTER SET {charset_name}"));
                }
            }
            if let Some(collation) = optional_text(&row, 11) {
                data_type.push_str(&format!(" COLLATE {collation}"));
            }
        }

        let quoted_name = FIREBIRD_DIALECT.quote_name(&name);
        let mut ddl = format!("CREATE DOMAIN {quoted_name} AS {data_type}");
        if let Some(default) = clean_default(optional_text(&row, 8)) {
            ddl.push_str(&format!(" DEFAULT {default}"));
        }
        if integer(&row, 7) != 0 {
            ddl.push_str(" NOT NULL");
        }
        if let Some(validation) = optional_text(&row, 9) {
            ddl.push_str(&format!(" {validation}"));
        }
        ddl.push(';');
        writer.write_str(&ddl).await?;
        writer.write_str("\n").await?;

        if let Some(comment) = optional_text(&row, 12) {
            writer
                .write_str(&format!(
                    "COMMENT ON DOMAIN {quoted_name} IS {};\n",
                    literal(&comment)
                ))
                .await?;
        }
        writer.write_str("\n").await?;
        result.domains.push(name);
    }
    Ok(())
}

/// Writes table and view definitions using the catalog-backed DDL builder.
/// Foreign keys are deliberately omitted here: they will be emitted after
/// data in a later stage, avoiding dependency-order failures during restore.
pub(crate) async fn write_structure(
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

    // Views can reference tables, so create every table before any view.
    // View-to-view dependency ordering remains a separate topological step.
    let mut relations = relations;
    relations.sort_by_key(|relation| text(relation, 1).eq_ignore_ascii_case("VIEW"));

    writer
        .write_str(
            "-- ----------------------------------------------------------------------\n\
             -- PyroStudio SQL Dump (Firebird)\n\
             -- Native Firebird DDL; data and programmable objects are separate stages.\n\
             -- ----------------------------------------------------------------------\n\n",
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
        // DROP statements are deferred until dependency-aware ordering is
        // implemented. Emitting them alphabetically can fail on FK/view edges.
        writer.write_str(&ddl).await?;
        writer.write_str("\n\n").await?;

        if is_view {
            result.views.push(name);
        } else {
            result.tables.push(name);
        }
    }

    // Independent indexes are emitted after all table definitions. Indexes
    // backing PRIMARY KEY / UNIQUE / FOREIGN KEY constraints are excluded:
    // those constraints are already represented in CREATE TABLE.
    for table in &result.tables {
        // Firebird 5 adds conditional (partial) indexes. Fall back to the
        // Firebird 4 catalog shape, where RDB$CONDITION_SOURCE does not exist.
        let index_sql = |condition: &str| {
            format!(
                "SELECT TRIM(i.RDB$INDEX_NAME), \
                        COALESCE(i.RDB$UNIQUE_FLAG, 0), \
                        COALESCE(i.RDB$INDEX_TYPE, 0), \
                        COALESCE(i.RDB$INDEX_INACTIVE, 0), \
                        TRIM(rc.RDB$CONSTRAINT_TYPE), \
                        TRIM(s.RDB$FIELD_NAME), \
                        i.RDB$EXPRESSION_SOURCE, \
                        {condition} \
                 FROM RDB$INDICES i \
                 LEFT JOIN RDB$RELATION_CONSTRAINTS rc ON rc.RDB$INDEX_NAME = i.RDB$INDEX_NAME \
                 LEFT JOIN RDB$INDEX_SEGMENTS s ON s.RDB$INDEX_NAME = i.RDB$INDEX_NAME \
                 WHERE TRIM(i.RDB$RELATION_NAME) = {} \
                   AND COALESCE(i.RDB$SYSTEM_FLAG, 0) = 0 \
                 ORDER BY i.RDB$INDEX_NAME, s.RDB$FIELD_POSITION",
                literal(table)
            )
        };
        let has_condition_source =
            catalog_field_exists(backend, "RDB$INDICES", "RDB$CONDITION_SOURCE").await?;
        let condition_expression = if has_condition_source {
            "i.RDB$CONDITION_SOURCE"
        } else {
            "CAST(NULL AS VARCHAR(1))"
        };
        let rows = fetch_rows(backend, &index_sql(condition_expression)).await?;
        let mut groups: Vec<(String, bool, bool, bool, Vec<String>, bool, bool)> = Vec::new();
        for row in rows {
            let constraint_type = optional_text(&row, 4);
            if constraint_type.is_some() {
                continue;
            }
            let name = text(&row, 0);
            if name.is_empty() {
                continue;
            }
            let expression = optional_text(&row, 6);
            let position = groups.iter().position(|entry| entry.0 == name);
            let entry = if let Some(position) = position {
                &mut groups[position]
            } else {
                groups.push((
                    name,
                    integer(&row, 1) == 1,
                    integer(&row, 2) == 1,
                    integer(&row, 3) == 1,
                    Vec::new(),
                    expression.is_some(),
                    optional_text(&row, 7).is_some(),
                ));
                groups.last_mut().expect("just inserted")
            };
            if let Some(expression) = expression {
                entry.5 = true;
                let _ = expression;
            }
            if optional_text(&row, 7).is_some() {
                entry.6 = true;
            }
            if let Some(column) = optional_text(&row, 5) {
                entry.4.push(FIREBIRD_DIALECT.quote_name(&column));
            }
        }

        for (name, unique, descending, inactive, columns, expression_index, partial_index) in groups
        {
            if inactive || expression_index || partial_index || columns.is_empty() {
                result.warnings.push(format!(
                    "El índice {name} de {table} no se exportó: los índices inactivos, basados en expresiones o parciales requieren una etapa específica."
                ));
                continue;
            }
            let unique_sql = if unique { "UNIQUE " } else { "" };
            let direction = if descending {
                "DESCENDING "
            } else {
                "ASCENDING "
            };
            let ddl = format!(
                "CREATE {unique_sql}{direction}INDEX {} ON {} ({});",
                FIREBIRD_DIALECT.quote_name(&name),
                FIREBIRD_DIALECT.quote_name(table),
                columns.join(", ")
            );
            writer.write_str(&ddl).await?;
            writer.write_str("\n\n").await?;
        }
    }

    if request.include_drop_table {
        result.warnings.push(
            "DROP TABLE/DROP VIEW se omiten temporalmente para evitar fallos por dependencias."
                .into(),
        );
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
    result.warnings.push(
        "Las claves foráneas se emitirán en una etapa posterior, después de los datos.".into(),
    );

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
        assert!(!selected_table(Some(&["orders".to_string()]), "CUSTOMERS"));
    }
}
