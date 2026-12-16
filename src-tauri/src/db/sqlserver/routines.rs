//! SQL Server stored procedures and functions (`sys.objects`, `sys.sql_modules`,
//! `sys.parameters`, Phase 6).

use super::introspector::{fetch_rows, flag, literal, optional_text, schema_expr, text};
use super::sql::split_script;
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, SQLSERVER_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{QueryExecutionResult, RoutineDetail, RoutineMetadata, RoutineParam};

fn normalized_type(routine_type: &str) -> &'static str {
    if routine_type.eq_ignore_ascii_case("FUNCTION") {
        "FUNCTION"
    } else {
        "PROCEDURE"
    }
}

pub async fn list_routines(
    backend: &dyn DatabaseBackend,
    database: &str,
    routine_type: Option<&str>,
) -> Result<Vec<RoutineMetadata>, PyroError> {
    let type_filter = match routine_type
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(normalized_type)
    {
        Some("PROCEDURE") => " AND o.type = 'P'",
        Some("FUNCTION") => " AND o.type IN ('FN', 'IF', 'TF')",
        _ => " AND o.type IN ('P', 'FN', 'IF', 'TF')",
    };

    let sql = format!(
        "SELECT o.name, \
                CASE WHEN o.type = 'P' THEN 'PROCEDURE' ELSE 'FUNCTION' END, \
                CONVERT(varchar(30), o.create_date, 120), \
                CONVERT(varchar(30), o.modify_date, 120), \
                CAST(ep.value AS nvarchar(4000)) \
         FROM sys.objects o \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN sys.extended_properties ep \
           ON ep.major_id = o.object_id AND ep.minor_id = 0 AND ep.class = 1 AND ep.name = N'MS_Description' \
         WHERE s.name = {} AND o.is_ms_shipped = 0{type_filter} \
         ORDER BY o.type, o.name",
        schema_expr(database)
    );

    Ok(fetch_rows(backend, &sql)
        .await?
        .into_iter()
        .map(|row| RoutineMetadata {
            name: text(&row, 0),
            routine_type: text(&row, 1),
            data_type: None,
            definer: None,
            created: optional_text(&row, 2),
            last_altered: optional_text(&row, 3),
            security_type: None,
            comment: optional_text(&row, 4),
        })
        .collect())
}

pub async fn routine_definition(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
) -> Result<RoutineDetail, PyroError> {
    let rtype = normalized_type(routine_type);
    let type_cond = if rtype == "FUNCTION" {
        "o.type IN ('FN', 'IF', 'TF')"
    } else {
        "o.type = 'P'"
    };
    let def_sql = format!(
        "SELECT ISNULL(m.definition, '') \
         FROM sys.objects o \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN sys.sql_modules m ON m.object_id = o.object_id \
         WHERE s.name = {} AND o.name = {} AND {type_cond}",
        schema_expr(database),
        literal(name)
    );
    let rows = fetch_rows(backend, &def_sql).await?;
    let ddl = rows
        .first()
        .map(|r| text(r, 0))
        .ok_or_else(|| PyroError::InvalidOperation(format!("Rutina '{name}' no encontrada.")))?;

    let params_sql = format!(
        "SELECT p.parameter_id, p.name, t.name, p.is_output \
         FROM sys.parameters p \
         JOIN sys.objects o ON o.object_id = p.object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         JOIN sys.types t ON t.user_type_id = p.user_type_id \
         WHERE s.name = {} AND o.name = {} AND {type_cond} \
         ORDER BY p.parameter_id",
        schema_expr(database),
        literal(name)
    );
    let mut parameters = Vec::new();
    let mut return_type = None;
    for row in fetch_rows(backend, &params_sql).await.unwrap_or_default() {
        let param_name = text(&row, 1);
        let data_type = text(&row, 2);
        if param_name.is_empty() {
            return_type = Some(data_type);
        } else {
            parameters.push(RoutineParam {
                mode: if flag(&row, 3) { "OUT" } else { "IN" }.to_string(),
                name: param_name,
                data_type,
            });
        }
    }

    Ok(RoutineDetail {
        name: name.to_string(),
        routine_type: rtype.to_string(),
        ddl,
        params: parameters,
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
    let rtype = normalized_type(routine_type);
    let q_obj = SQLSERVER_DIALECT.qualify_table(Some(database), name)?;
    backend
        .execute_query(&format!("DROP {rtype} IF EXISTS {q_obj};"), None)
        .await?;
    Ok(())
}

pub async fn save_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    old_name: Option<&str>,
    routine_type: &str,
    ddl: &str,
) -> Result<(), PyroError> {
    if let Some(prev) = old_name.map(str::trim).filter(|n| !n.is_empty()) {
        drop_routine(backend, database, prev, routine_type).await?;
    }
    let batches = split_script(ddl);
    if batches.is_empty() {
        return Err(PyroError::InvalidOperation(
            "El DDL de la rutina está vacío.".into(),
        ));
    }
    for batch in batches {
        backend.execute_query(&batch, None).await?;
    }
    Ok(())
}

pub async fn execute_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
    params: &[serde_json::Value],
) -> Result<QueryExecutionResult, PyroError> {
    let rtype = normalized_type(routine_type);
    let q_obj = SQLSERVER_DIALECT.qualify_table(Some(database), name)?;
    let arg_list: String = params
        .iter()
        .map(|v| SQLSERVER_DIALECT.value_literal(v))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = if rtype == "FUNCTION" {
        format!("SELECT {q_obj}({arg_list}) AS result;")
    } else if arg_list.is_empty() {
        format!("EXEC {q_obj};")
    } else {
        format!("EXEC {q_obj} {arg_list};")
    };
    backend.execute_query(&sql, None).await
}
