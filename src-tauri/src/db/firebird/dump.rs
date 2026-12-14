//! Native Firebird SQL dump building blocks.
//!
//! The writer is intentionally not wired into the public SqlDump capability
//! yet. Data streaming, indexes, routines, triggers, generators and restore
//! round-trip validation must be completed before enabling that capability.

use std::collections::HashSet;
use std::time::Instant;

use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::models::SqlDumpRequest;
use crate::db::sql_dump::DumpWriter;

use super::introspector::{
    build_table_ddl, clean_default, fetch_rows, foreign_keys, format_firebird_type, integer,
    literal, optional_integer, optional_text, text,
};
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};

#[derive(Debug, Default)]
pub(crate) struct FirebirdStructureResult {
    pub domains: Vec<String>,
    pub generators: Vec<String>,
    pub tables: Vec<String>,
    pub foreign_keys: Vec<String>,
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

/// Writes user-defined sequences and preserves the next value and increment.
async fn write_generators(
    backend: &dyn DatabaseBackend,
    writer: &mut DumpWriter,
    result: &mut FirebirdStructureResult,
) -> Result<(), PyroError> {
    let rows = fetch_rows(
        backend,
        "SELECT TRIM(RDB$GENERATOR_NAME), COALESCE(RDB$GENERATOR_INCREMENT, 1) \
         FROM RDB$GENERATORS \
         WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
         ORDER BY RDB$GENERATOR_NAME",
    )
    .await?;

    if !rows.is_empty() {
        writer.write_str("-- Sequences\n").await?;
    }
    for row in rows {
        let name = text(&row, 0);
        let increment = integer(&row, 1);
        if name.is_empty() {
            continue;
        }
        if increment == 0 {
            return Err(PyroError::Database(format!(
                "El generador {name} tiene un incremento inválido de cero."
            )));
        }
        let quoted_name = FIREBIRD_DIALECT.quote_name(&name);
        let current_rows = fetch_rows(
            backend,
            &format!("SELECT GEN_ID({quoted_name}, 0) FROM RDB$DATABASE"),
        )
        .await?;
        let current = current_rows
            .first()
            .map(|value| integer(value, 0))
            .ok_or_else(|| {
                PyroError::Database(format!(
                    "No se pudo leer el valor actual del generador {name}."
                ))
            })?;
        // Firebird 4 sets the sequence's current value to START WITH - INCREMENT.
        // Adding the increment reproduces the next NEXT VALUE FOR result.
        let next_value = current.checked_add(increment).ok_or_else(|| {
            PyroError::Database(format!(
                "El siguiente valor del generador {name} desborda BIGINT."
            ))
        })?;
        writer
            .write_str(&format!(
                "CREATE SEQUENCE {quoted_name} START WITH {next_value} INCREMENT BY {increment};\n"
            ))
            .await?;
        result.generators.push(name);
    }
    if !result.generators.is_empty() {
        writer.write_str("\n").await?;
    }
    Ok(())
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
           AND f.RDB$FIELD_NAME NOT STARTING WITH 'RDB$' \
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

/// Writes foreign keys after tables and indexes, and only when both ends
/// of the relationship are part of the selected dump.
async fn write_foreign_keys(
    backend: &dyn DatabaseBackend,
    writer: &mut DumpWriter,
    result: &mut FirebirdStructureResult,
) -> Result<(), PyroError> {
    let all_keys = foreign_keys(backend).await?;
    let selected: HashSet<String> = result
        .tables
        .iter()
        .map(|table| table.to_ascii_uppercase())
        .collect();

    for table in &result.tables {
        let Some(table_keys) = all_keys.get(table) else {
            continue;
        };
        let mut grouped: Vec<(String, String, Vec<String>, Vec<String>, String, String)> =
            Vec::new();

        for key in table_keys {
            match grouped.iter_mut().find(|group| group.0 == key.name) {
                Some(group) => {
                    group.2.push(FIREBIRD_DIALECT.quote_name(&key.column_name));
                    group
                        .3
                        .push(FIREBIRD_DIALECT.quote_name(&key.referenced_column));
                }
                None => grouped.push((
                    key.name.clone(),
                    key.referenced_table.clone(),
                    vec![FIREBIRD_DIALECT.quote_name(&key.column_name)],
                    vec![FIREBIRD_DIALECT.quote_name(&key.referenced_column)],
                    key.update_rule.clone(),
                    key.delete_rule.clone(),
                )),
            }
        }

        for (name, referenced_table, columns, referenced_columns, update, delete) in grouped {
            if !selected.contains(&referenced_table.to_ascii_uppercase()) {
                result.warnings.push(format!(
                    "La clave foránea {name} de {table} se omitió porque la tabla referenciada {referenced_table} no está incluida en el dump."
                ));
                continue;
            }

            let mut ddl = format!(
                "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
                FIREBIRD_DIALECT.quote_name(table),
                FIREBIRD_DIALECT.quote_name(&name),
                columns.join(", "),
                FIREBIRD_DIALECT.quote_name(&referenced_table),
                referenced_columns.join(", ")
            );
            if !update.is_empty()
                && !update.eq_ignore_ascii_case("NO ACTION")
                && !update.eq_ignore_ascii_case("RESTRICT")
            {
                ddl.push_str(&format!(" ON UPDATE {update}"));
            }
            if !delete.is_empty()
                && !delete.eq_ignore_ascii_case("NO ACTION")
                && !delete.eq_ignore_ascii_case("RESTRICT")
            {
                ddl.push_str(&format!(" ON DELETE {delete}"));
            }
            ddl.push(';');
            writer.write_str(&ddl).await?;
            writer.write_str("\n\n").await?;
            result.foreign_keys.push(name);
        }
    }
    Ok(())
}

/// Orders selected views by their dependencies and excludes views whose
/// required tables/views are outside the selected dump.
async fn order_views(
    backend: &dyn DatabaseBackend,
    selected_views: &[String],
    selected_tables: &[String],
    warnings: &mut Vec<String>,
) -> Result<Vec<String>, PyroError> {
    use std::collections::{BTreeSet, HashMap};

    let view_names: HashMap<String, String> = selected_views
        .iter()
        .map(|name| (name.to_ascii_uppercase(), name.clone()))
        .collect();
    let table_names: HashSet<String> = selected_tables
        .iter()
        .map(|name| name.to_ascii_uppercase())
        .collect();
    if view_names.is_empty() {
        return Ok(Vec::new());
    }

    let rows = fetch_rows(
        backend,
        "SELECT TRIM(RDB$DEPENDENT_NAME), \
                TRIM(RDB$DEPENDED_ON_NAME), \
                RDB$DEPENDED_ON_TYPE \
         FROM RDB$DEPENDENCIES \
         WHERE RDB$DEPENDENT_TYPE = 1 \
           AND RDB$DEPENDED_ON_TYPE IN (0, 1)",
    )
    .await?;

    let mut dependencies: HashMap<String, HashSet<String>> = HashMap::new();
    let mut blocked: HashMap<String, String> = HashMap::new();

    for row in rows {
        let dependent = text(&row, 0).to_ascii_uppercase();
        let dependency = text(&row, 1);
        let dependency_upper = dependency.to_ascii_uppercase();
        if !view_names.contains_key(&dependent) || dependency.is_empty() {
            continue;
        }
        // System relations are present on every Firebird database and are
        // intentionally not part of a user-selected dump.
        if dependency_upper.starts_with("RDB$") {
            continue;
        }

        match integer(&row, 2) {
            0 if !table_names.contains(&dependency_upper) => {
                blocked
                    .entry(dependent)
                    .or_insert_with(|| format!("la tabla requerida {dependency} no está incluida"));
            }
            1 if !view_names.contains_key(&dependency_upper) => {
                blocked
                    .entry(dependent)
                    .or_insert_with(|| format!("la vista requerida {dependency} no está incluida"));
            }
            1 => {
                dependencies
                    .entry(dependent)
                    .or_default()
                    .insert(dependency_upper);
            }
            _ => {}
        }
    }

    // A view is also unusable when one of its selected view dependencies was
    // itself excluded because a lower-level dependency was missing.
    loop {
        let newly_blocked: Vec<(String, String)> = dependencies
            .iter()
            .filter(|(view, deps)| {
                !blocked.contains_key(*view)
                    && deps
                        .iter()
                        .any(|dependency| blocked.contains_key(dependency))
            })
            .map(|(view, deps)| {
                let dependency = deps
                    .iter()
                    .find(|dependency| blocked.contains_key(*dependency))
                    .expect("blocked dependency exists");
                (
                    view.clone(),
                    format!("depende de la vista {dependency}, que no se puede exportar"),
                )
            })
            .collect();
        if newly_blocked.is_empty() {
            break;
        }
        for (view, reason) in newly_blocked {
            blocked.insert(view, reason);
        }
    }

    for (view, reason) in &blocked {
        let display_name = view_names.get(view).map(String::as_str).unwrap_or(view);
        warnings.push(format!(
            "La vista {display_name} se omitió porque {reason}."
        ));
    }

    let eligible: Vec<String> = view_names
        .keys()
        .filter(|view| !blocked.contains_key(*view))
        .cloned()
        .collect();
    let eligible_set: HashSet<String> = eligible.iter().cloned().collect();
    let mut indegree: HashMap<String, usize> = eligible
        .iter()
        .map(|view| {
            let count = dependencies
                .get(view)
                .map(|deps| {
                    deps.iter()
                        .filter(|dep| eligible_set.contains(*dep))
                        .count()
                })
                .unwrap_or(0);
            (view.clone(), count)
        })
        .collect();
    let mut dependents: HashMap<String, Vec<String>> = HashMap::new();
    for (view, deps) in &dependencies {
        if !eligible_set.contains(view) {
            continue;
        }
        for dependency in deps {
            if eligible_set.contains(dependency) {
                dependents
                    .entry(dependency.clone())
                    .or_default()
                    .push(view.clone());
            }
        }
    }

    let mut ready: BTreeSet<String> = indegree
        .iter()
        .filter(|(_, degree)| **degree == 0)
        .map(|(view, _)| view.clone())
        .collect();
    let mut ordered = Vec::with_capacity(eligible.len());
    while let Some(view) = ready.iter().next().cloned() {
        ready.remove(&view);
        ordered.push(view.clone());
        if let Some(children) = dependents.get(&view) {
            for child in children {
                if let Some(degree) = indegree.get_mut(child) {
                    *degree -= 1;
                    if *degree == 0 {
                        ready.insert(child.clone());
                    }
                }
            }
        }
    }

    if ordered.len() != eligible.len() {
        let ordered_set: HashSet<String> = ordered.iter().cloned().collect();
        let cyclic: Vec<String> = eligible
            .iter()
            .filter(|view| !ordered_set.contains(*view))
            .cloned()
            .collect();
        for view in &cyclic {
            let display_name = view_names.get(view).map(String::as_str).unwrap_or(view);
            warnings.push(format!(
                "La vista {display_name} se omitió porque existe un ciclo de dependencias entre vistas."
            ));
        }
    }

    Ok(ordered
        .into_iter()
        .filter_map(|view| view_names.get(&view).cloned())
        .collect())
}

/// Writes the current structure-only dump using catalog-backed DDL builders.
/// Foreign keys are appended after relation and index DDL for this isolated
/// stage; once row export is connected, move them after data insertion.
async fn write_structure_inner(
    backend: &dyn DatabaseBackend,
    request: &SqlDumpRequest,
    writer: &mut DumpWriter,
    include_foreign_keys: bool,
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

    let mut selected_views = Vec::new();

    writer
        .write_str(
            "-- ----------------------------------------------------------------------\n\
             -- PyroStudio SQL Dump (Firebird)\n\
             -- Native Firebird DDL; data and programmable objects are separate stages.\n\
             -- ----------------------------------------------------------------------\n\n",
        )
        .await?;

    // Domains and sequences must exist before objects that may reference them.
    write_domains(backend, writer, &mut result).await?;
    write_generators(backend, writer, &mut result).await?;

    // Create all selected tables before views, regardless of their names.
    for relation in &relations {
        let name = text(relation, 0);
        let kind = text(relation, 1);
        if name.is_empty()
            || kind.eq_ignore_ascii_case("VIEW")
            || !selected_table(request.tables.as_deref(), &name)
        {
            continue;
        }
        let ddl = build_table_ddl(backend, &name, false).await?;
        writer.write_str(&ddl).await?;
        writer.write_str("\n\n").await?;
        result.tables.push(name);
    }

    if request.include_views {
        for relation in &relations {
            let name = text(relation, 0);
            let kind = text(relation, 1);
            if !name.is_empty()
                && kind.eq_ignore_ascii_case("VIEW")
                && selected_table(request.tables.as_deref(), &name)
            {
                selected_views.push(name);
            }
        }

        let ordered_views = order_views(
            backend,
            &selected_views,
            &result.tables,
            &mut result.warnings,
        )
        .await?;
        for name in ordered_views {
            let ddl = build_table_ddl(backend, &name, false).await?;
            writer.write_str(&ddl).await?;
            writer.write_str("\n\n").await?;
            result.views.push(name);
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

    // The combined dump defers foreign keys until after row insertion.
    if include_foreign_keys {
        write_foreign_keys(backend, writer, &mut result).await?;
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
    writer.flush().await?;
    result.duration_ms = started.elapsed().as_millis() as u64;
    Ok(result)
}

/// Writes a structure-only dump. Foreign keys are included after all table
/// definitions and indexes.
pub(crate) async fn write_structure(
    backend: &dyn DatabaseBackend,
    request: &SqlDumpRequest,
    writer: &mut DumpWriter,
) -> Result<FirebirdStructureResult, PyroError> {
    write_structure_inner(backend, request, writer, true).await
}

/// Restores identity generator state after explicit values have been inserted.
async fn write_identity_generators(
    backend: &dyn DatabaseBackend,
    writer: &mut DumpWriter,
    tables: &[String],
) -> Result<(), PyroError> {
    for table in tables {
        let rows = fetch_rows(
            backend,
            &format!(
                "SELECT TRIM(rf.RDB$FIELD_NAME), TRIM(rf.RDB$GENERATOR_NAME), \
                        COALESCE(g.RDB$GENERATOR_INCREMENT, 1) \
                 FROM RDB$RELATION_FIELDS rf \
                 LEFT JOIN RDB$GENERATORS g \
                   ON g.RDB$GENERATOR_NAME = rf.RDB$GENERATOR_NAME \
                 WHERE TRIM(rf.RDB$RELATION_NAME) = {} \
                   AND rf.RDB$IDENTITY_TYPE IS NOT NULL \
                   AND rf.RDB$GENERATOR_NAME IS NOT NULL \
                 ORDER BY rf.RDB$FIELD_POSITION",
                literal(table)
            ),
        )
        .await?;
        for row in rows {
            let column = text(&row, 0);
            let generator = text(&row, 1);
            if column.is_empty() || generator.is_empty() {
                continue;
            }
            let quoted_generator = FIREBIRD_DIALECT.quote_name(&generator);
            let current_rows = fetch_rows(
                backend,
                &format!("SELECT GEN_ID({quoted_generator}, 0) FROM RDB$DATABASE"),
            )
            .await?;
            let current = current_rows
                .first()
                .map(|value| integer(value, 0))
                .ok_or_else(|| {
                    PyroError::Database(format!(
                        "No se pudo leer el estado de identity {table}.{column}."
                    ))
                })?;
            let increment = integer(&row, 2);
            if increment == 0 {
                return Err(PyroError::Database(format!(
                    "El identity {table}.{column} tiene un incremento inválido de cero."
                )));
            }
            // Unlike CREATE SEQUENCE START WITH, ALTER COLUMN RESTART WITH
            // specifies the next generated value, not the current generator value.
            let next_value = current.checked_add(increment).ok_or_else(|| {
                PyroError::Database(format!(
                    "El siguiente valor de identity {table}.{column} desborda BIGINT."
                ))
            })?;
            writer
                .write_str(&format!(
                    "ALTER TABLE {} ALTER COLUMN {} RESTART WITH {next_value};\n",
                    FIREBIRD_DIALECT.quote_name(table),
                    FIREBIRD_DIALECT.quote_name(&column)
                ))
                .await?;
        }
    }
    Ok(())
}

/// Writes structure and scalar data from one mandatory snapshot session.
/// Foreign keys are emitted after data so restore does not depend on insert order.
pub(crate) async fn write_dump(
    backend: &dyn DatabaseBackend,
    request: &SqlDumpRequest,
    writer: &mut DumpWriter,
) -> Result<(FirebirdStructureResult, u64), PyroError> {
    use crate::db::backend::DedicatedSessionBackend;

    let snapshot = backend.open_snapshot_session().await?;
    let snapshot_backend = DedicatedSessionBackend::new(backend, snapshot);
    let mut structure = write_structure_inner(&snapshot_backend, request, writer, false).await?;
    let rows = super::data::write_data(&snapshot_backend, &structure.tables, writer).await?;
    write_identity_generators(&snapshot_backend, writer, &structure.tables).await?;
    write_foreign_keys(&snapshot_backend, writer, &mut structure).await?;
    writer.flush().await?;
    snapshot_backend.release().await;
    Ok((structure, rows))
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
