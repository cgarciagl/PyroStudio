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

/// Where `CREATE [OR ALTER] | ALTER  PROC[EDURE] | FUNCTION <name>` starts a
/// T-SQL module: the byte range of its leading keywords (`CREATE`,
/// `CREATE OR ALTER` or `ALTER`) and the module's name without schema or
/// brackets. Comments before the header are skipped.
pub(crate) fn module_header(batch: &str) -> Option<(std::ops::Range<usize>, String)> {
    let bytes = batch.as_bytes();
    let mut i = 0;
    let skip_trivia = |mut i: usize| -> usize {
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if batch[i..].starts_with("--") {
                i = batch[i..].find('\n').map_or(bytes.len(), |n| i + n + 1);
            } else if batch[i..].starts_with("/*") {
                i = batch[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |n| i + 2 + n + 2);
            } else {
                return i;
            }
        }
    };
    let word = |i: usize| -> (usize, String) {
        let end = batch[i..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(batch.len(), |n| i + n);
        (end, batch[i..end].to_ascii_uppercase())
    };
    i = skip_trivia(i);
    let start = i;
    let (end, first) = word(i);
    let mut keywords_end = end;
    match first.as_str() {
        "CREATE" => {
            let next = skip_trivia(end);
            let (or_end, or) = word(next);
            if or == "OR" {
                let (alter_end, alter) = word(skip_trivia(or_end));
                if alter != "ALTER" {
                    return None;
                }
                keywords_end = alter_end;
            }
        }
        "ALTER" => {}
        _ => return None,
    }
    i = skip_trivia(keywords_end);
    let (kind_end, kind) = word(i);
    if !matches!(kind.as_str(), "PROC" | "PROCEDURE" | "FUNCTION") {
        return None;
    }
    // [schema].[name], "schema"."name" or schema.name: keep the last part.
    i = skip_trivia(kind_end);
    let mut name = String::new();
    loop {
        name.clear();
        match bytes.get(i) {
            Some(b'[') => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b']' {
                        if bytes.get(i + 1) == Some(&b']') {
                            name.push(']');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    let c = batch[i..].chars().next()?;
                    name.push(c);
                    i += c.len_utf8();
                }
            }
            Some(b'"') => {
                let close = batch[i + 1..].find('"')? + i + 1;
                name.push_str(&batch[i + 1..close]);
                i = close + 1;
            }
            _ => {
                let end = batch[i..]
                    .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '@' | '#' | '$')))
                    .map_or(batch.len(), |n| i + n);
                name.push_str(&batch[i..end]);
                i = end;
            }
        }
        if bytes.get(i) == Some(&b'.') {
            i += 1;
        } else {
            break;
        }
    }
    (!name.is_empty()).then(|| (start..keywords_end, name))
}

async fn object_exists(backend: &dyn DatabaseBackend, qualified: &str) -> bool {
    backend
        .execute_query(&format!("SELECT OBJECT_ID({})", literal(qualified)), None)
        .await
        .ok()
        .and_then(|res| res.rows.first().and_then(|row| row.first()).cloned())
        .is_some_and(|id| !id.is_null())
}

async fn run_batches(backend: &dyn DatabaseBackend, batches: &[String]) -> Result<(), PyroError> {
    for batch in batches {
        backend.execute_query(batch, None).await?;
    }
    Ok(())
}

/// Saves a routine without ever leaving the schema without it:
///
/// - Same name: the module is changed with `ALTER`, which keeps its
///   permissions and extended properties and, when it fails to compile,
///   leaves the old version in place.
/// - New name: the new routine is created first and the old one dropped
///   only once that worked.
/// - `ALTER` cannot turn a scalar function into a table-valued one (or back):
///   then the old routine is dropped and restored if the new one fails.
pub async fn save_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    old_name: Option<&str>,
    routine_type: &str,
    ddl: &str,
) -> Result<(), PyroError> {
    let mut batches = split_script(ddl);
    if batches.is_empty() {
        return Err(PyroError::InvalidOperation(
            crate::tr!("db.sqlserver.routines.__1").into(),
        ));
    }
    let header = batches
        .iter()
        .enumerate()
        .find_map(|(index, batch)| module_header(batch).map(|h| (index, h)));
    let Some(old) = old_name.map(str::trim).filter(|n| !n.is_empty()) else {
        return run_batches(backend, &batches).await;
    };
    let old_ref = SQLSERVER_DIALECT.qualify_table(Some(database), old)?;
    let same_name = header
        .as_ref()
        .is_some_and(|(_, (_, name))| name.eq_ignore_ascii_case(old));

    if !same_name {
        run_batches(backend, &batches).await?;
        return drop_routine(backend, database, old, routine_type).await;
    }
    if !object_exists(backend, &old_ref).await {
        return run_batches(backend, &batches).await;
    }

    let (index, (keywords, _)) = header.expect("same_name implies a header");
    let mut altered = batches.clone();
    altered[index].replace_range(keywords, "ALTER");
    match run_batches(backend, &altered).await {
        Err(err) if err.to_string().contains("incompatible object type") => {
            let backup = routine_definition(backend, database, old, routine_type)
                .await
                .ok()
                .map(|detail| detail.ddl)
                .filter(|ddl| !ddl.trim().is_empty());
            drop_routine(backend, database, old, routine_type).await?;
            // The routine's own batch is the one that can fail to compile.
            let routine_batch = batches.remove(index);
            run_batches(backend, &batches[..index]).await?;
            crate::db::routine::replace_with_rollback(
                backend,
                None,
                &routine_batch,
                backup.as_deref(),
            )
            .await?;
            run_batches(backend, &batches[index..]).await
        }
        other => other,
    }
}

/// Runs a routine with the input values in `params`, in parameter order:
///
/// - Scalar functions as `SELECT f(...)`, table-valued ones as
///   `SELECT * FROM f(...)`.
/// - Procedures with `EXEC`, passing every argument by name. `OUTPUT`
///   parameters get a variable each and their values come back as the
///   result, after the procedure's own result sets.
pub async fn execute_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
    params: &[serde_json::Value],
) -> Result<QueryExecutionResult, PyroError> {
    let rtype = normalized_type(routine_type);
    let q_obj = SQLSERVER_DIALECT.qualify_table(Some(database), name)?;
    let object_id = format!("OBJECT_ID({})", literal(&q_obj));
    let kind = fetch_rows(
        backend,
        &format!("SELECT RTRIM(type) FROM sys.objects WHERE object_id = {object_id}"),
    )
    .await?
    .first()
    .map(|row| text(row, 0))
    .ok_or_else(|| PyroError::InvalidOperation(format!("Rutina '{name}' no encontrada.")))?;

    if rtype == "FUNCTION" {
        let arg_list = params
            .iter()
            .map(|v| SQLSERVER_DIALECT.value_literal(v))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = if matches!(kind.as_str(), "IF" | "TF") {
            format!("SELECT * FROM {q_obj}({arg_list});")
        } else {
            format!("SELECT {q_obj}({arg_list}) AS result;")
        };
        return backend.execute_query(&sql, None).await;
    }

    let declared = fetch_rows(
        backend,
        &format!(
            "SELECT p.name, p.is_output, \
                CASE WHEN t.name IN ('varchar','char','varbinary','binary') \
                       THEN t.name + '(' + IIF(p.max_length = -1, 'MAX', CAST(p.max_length AS varchar(10))) + ')' \
                     WHEN t.name IN ('nvarchar','nchar') \
                       THEN t.name + '(' + IIF(p.max_length = -1, 'MAX', CAST(p.max_length / 2 AS varchar(10))) + ')' \
                     WHEN t.name IN ('decimal','numeric') \
                       THEN t.name + '(' + CAST(p.precision AS varchar(10)) + ',' + CAST(p.scale AS varchar(10)) + ')' \
                     WHEN t.name IN ('datetime2','time','datetimeoffset') \
                       THEN t.name + '(' + CAST(p.scale AS varchar(10)) + ')' \
                     ELSE QUOTENAME(SCHEMA_NAME(t.schema_id)) + '.' + QUOTENAME(t.name) END \
             FROM sys.parameters p JOIN sys.types t ON t.user_type_id = p.user_type_id \
             WHERE p.object_id = {object_id} AND p.parameter_id > 0 \
             ORDER BY p.parameter_id"
        ),
    )
    .await?;

    let mut values = params.iter();
    let (mut declarations, mut args, mut outputs) = (Vec::new(), Vec::new(), Vec::new());
    for (index, row) in declared.iter().enumerate() {
        let param = text(row, 0);
        if flag(row, 1) {
            let variable = format!("@pyro_out{}", index + 1);
            declarations.push(format!("DECLARE {variable} {};", text(row, 2)));
            args.push(format!("{param} = {variable} OUTPUT"));
            outputs.push(format!(
                "{variable} AS {}",
                SQLSERVER_DIALECT.quote_name(param.trim_start_matches('@'))
            ));
        } else if let Some(value) = values.next() {
            args.push(format!(
                "{param} = {}",
                SQLSERVER_DIALECT.value_literal(value)
            ));
        }
    }
    let mut sql = declarations.join(" ");
    sql.push_str(&format!(" EXEC {q_obj} {};", args.join(", ")));
    if !outputs.is_empty() {
        sql.push_str(&format!(" SELECT {};", outputs.join(", ")));
    }
    backend.execute_query(sql.trim(), None).await
}

#[cfg(test)]
mod tests {
    use super::module_header;

    fn header(batch: &str) -> Option<(String, String)> {
        module_header(batch).map(|(range, name)| (batch[range].to_string(), name))
    }

    #[test]
    fn finds_the_module_header_and_its_name() {
        assert_eq!(
            header("CREATE PROCEDURE dbo.p AS SELECT 1"),
            Some(("CREATE".into(), "p".into()))
        );
        assert_eq!(
            header("-- note\n/* block */\n  create   or  alter proc [my]]schema].[my proc] AS SELECT 1"),
            Some(("create   or  alter".into(), "my proc".into()))
        );
        assert_eq!(
            header("ALTER FUNCTION \"s\".\"f\"() RETURNS int AS BEGIN RETURN 1 END"),
            Some(("ALTER".into(), "f".into()))
        );
        assert_eq!(
            header("CREATE FUNCTION f_one(@a int) RETURNS int AS BEGIN RETURN @a END"),
            Some(("CREATE".into(), "f_one".into()))
        );
        assert_eq!(header("CREATE TABLE t (a int)"), None);
        assert_eq!(header("CREATE OR REPLACE PROCEDURE p AS SELECT 1"), None);
        assert_eq!(header("SELECT 1"), None);
    }
}
