//! Oracle stored procedures, functions and packages via `ALL_OBJECTS`,
//! `ALL_SOURCE` and `ALL_ARGUMENTS`.

use std::collections::HashMap;

use serde_json::Value;

use super::introspector::{fetch_rows, literal, optional_text, owner_sql, text};
use super::sql::split_script;
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, ORACLE_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{QueryExecutionResult, RoutineDetail, RoutineMetadata, RoutineParam};
use crate::db::row_filter::target_database;

fn normalized_type(routine_type: &str) -> &'static str {
    if routine_type.eq_ignore_ascii_case("FUNCTION") {
        "FUNCTION"
    } else if routine_type.eq_ignore_ascii_case("PACKAGE")
        || routine_type.eq_ignore_ascii_case("PACKAGE BODY")
    {
        "PACKAGE"
    } else {
        "PROCEDURE"
    }
}

/// Lists procedures, functions and packages in `database` (Oracle schema).
pub async fn list_routines(
    backend: &dyn DatabaseBackend,
    database: &str,
    routine_type: Option<&str>,
) -> Result<Vec<RoutineMetadata>, PyroError> {
    let owner = owner_sql(database);
    let type_filter = match routine_type.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => format!("AND object_type = '{}'", normalized_type(t)),
        None => "AND object_type IN ('PROCEDURE', 'FUNCTION', 'PACKAGE')".into(),
    };

    let sql = format!(
        "SELECT object_name, object_type, owner, \
                TO_CHAR(created, 'YYYY-MM-DD HH24:MI:SS'), \
                TO_CHAR(last_ddl_time, 'YYYY-MM-DD HH24:MI:SS'), \
                status \
         FROM all_objects \
         WHERE owner = {owner} {type_filter} \
         ORDER BY object_type ASC, object_name ASC"
    );
    let rows = fetch_rows(backend, &sql).await?;

    // Fetch return types for standalone functions in one query.
    let ret_rows = fetch_rows(
        backend,
        &format!(
            "SELECT object_name, data_type FROM all_arguments \
             WHERE owner = {owner} AND package_name IS NULL \
               AND position = 0 AND sequence = 1"
        ),
    )
    .await
    .unwrap_or_default();
    let mut return_types: HashMap<String, String> = HashMap::new();
    for r in &ret_rows {
        let name = text(r, 0);
        let dt = text(r, 1);
        if !name.is_empty() && !dt.is_empty() {
            return_types.entry(name).or_insert(dt);
        }
    }

    Ok(rows
        .iter()
        .filter_map(|row| {
            let name = text(row, 0);
            if name.is_empty() {
                return None;
            }
            let r_type = text(row, 1);
            let status = text(row, 5);
            let data_type = if r_type == "FUNCTION" {
                return_types.get(&name).cloned()
            } else {
                None
            };
            Some(RoutineMetadata {
                name,
                routine_type: r_type,
                data_type,
                definer: optional_text(row, 2),
                created: optional_text(row, 3),
                last_altered: optional_text(row, 4),
                security_type: Some("DEFINER".into()),
                comment: (status != "VALID").then(|| format!("Estado: {status}")),
            })
        })
        .collect())
}

async fn read_source(
    backend: &dyn DatabaseBackend,
    owner: &str,
    name: &str,
    object_type: &str,
) -> Result<Option<String>, PyroError> {
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT text FROM all_source \
             WHERE owner = {owner} AND name = {} AND type = {} \
             ORDER BY line ASC",
            literal(name),
            literal(object_type)
        ),
    )
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let body: String = rows.iter().map(|r| text(r, 0)).collect();
    let trimmed = body.trim_start();
    let ddl = if trimmed.to_ascii_uppercase().starts_with("CREATE ") {
        body.trim_end().to_string()
    } else {
        format!("CREATE OR REPLACE {}", body.trim_end())
    };
    Ok(Some(ddl))
}

/// Retrieves the DDL (from `ALL_SOURCE`) and parameters (from `ALL_ARGUMENTS`)
/// for an Oracle procedure, function or package.
pub async fn routine_definition(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
) -> Result<RoutineDetail, PyroError> {
    let owner = owner_sql(database);
    let r_type = normalized_type(routine_type);

    let spec = read_source(backend, &owner, name, r_type)
        .await?
        .ok_or_else(|| {
            PyroError::InvalidOperation(format!("No existe la rutina '{name}' en este esquema."))
        })?;

    let ddl = if r_type == "PACKAGE" {
        if let Some(body) = read_source(backend, &owner, name, "PACKAGE BODY").await? {
            format!("{spec}\n/\n\n{body}\n/")
        } else {
            format!("{spec}\n/")
        }
    } else {
        spec
    };

    let mut params = Vec::new();
    let mut return_type = None;

    if r_type != "PACKAGE" {
        let arg_rows = fetch_rows(
            backend,
            &format!(
                "SELECT position, in_out, argument_name, data_type \
                 FROM all_arguments \
                 WHERE owner = {owner} AND object_name = {} AND package_name IS NULL \
                   AND data_level = 0 AND (overload IS NULL OR overload = '1') \
                 ORDER BY position ASC",
                literal(name)
            ),
        )
        .await
        .unwrap_or_default();

        for row in &arg_rows {
            let pos = row
                .first()
                .and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .unwrap_or(0);
            let mode = optional_text(row, 1).unwrap_or_else(|| "IN".into());
            let arg_name = text(row, 2);
            let data_type = text(row, 3);
            if pos == 0 && arg_name.is_empty() {
                if !data_type.is_empty() {
                    return_type = Some(data_type);
                }
            } else if !arg_name.is_empty() {
                params.push(RoutineParam {
                    mode: mode.replace('/', " "),
                    name: arg_name,
                    data_type,
                });
            }
        }
    }

    Ok(RoutineDetail {
        name: name.to_string(),
        routine_type: r_type.to_string(),
        ddl,
        params,
        return_type,
        comment: None,
    })
}

pub async fn drop_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
) -> Result<(), PyroError> {
    let db = target_database(database);
    let reference = ORACLE_DIALECT.qualify_table(db, name)?;
    let r_type = normalized_type(routine_type);
    let sql = format!("DROP {r_type} {reference}");
    match backend.execute_query(&sql, db).await {
        Ok(_) => Ok(()),
        // ORA-04043: object does not exist (equivalent to DROP ... IF EXISTS).
        Err(err) if err.to_string().contains("ORA-04043") => Ok(()),
        Err(err) => Err(err),
    }
}

/// Saves a procedure, function or package. Uses `split_script` so a package
/// spec + body separated by `/` both compile cleanly.
pub async fn save_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    old_name: Option<&str>,
    routine_type: &str,
    ddl: &str,
) -> Result<(), PyroError> {
    let db = target_database(database);
    let statements = split_script(ddl);
    if statements.is_empty() {
        return Err(PyroError::InvalidOperation(
            "La definición de la rutina está vacía.".into(),
        ));
    }

    for stmt in &statements {
        backend.execute_query(stmt, db).await?;
    }

    // If the routine was renamed, drop the old object only after the new one
    // compiled successfully.
    if let Some(old) = old_name.map(str::trim).filter(|n| !n.is_empty()) {
        let mentions_old = ddl.to_ascii_uppercase().contains(&old.to_ascii_uppercase());
        if !mentions_old {
            let _ = drop_routine(backend, database, old, routine_type).await;
        }
    }

    Ok(())
}

pub async fn execute_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
    params: &[Value],
) -> Result<QueryExecutionResult, PyroError> {
    let r_type = normalized_type(routine_type);
    if r_type == "PACKAGE" {
        return Err(PyroError::InvalidOperation(
            "Los paquetes no se ejecutan directamente; invoca uno de sus procedimientos o funciones desde el editor SQL."
                .into(),
        ));
    }
    let db = target_database(database);
    let routine_ref = ORACLE_DIALECT.qualify_table(db, name)?;
    let args = params
        .iter()
        .map(|v| ORACLE_DIALECT.value_literal(v))
        .collect::<Vec<_>>()
        .join(", ");

    let sql = if r_type == "FUNCTION" {
        format!("SELECT {routine_ref}({args}) AS \"Resultado\" FROM dual")
    } else if args.is_empty() {
        format!("BEGIN {routine_ref}; END;")
    } else {
        format!("BEGIN {routine_ref}({args}); END;")
    };
    backend.execute_query(&sql, db).await
}
