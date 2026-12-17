//! Firebird stored procedures, PSQL functions and packages
//! (`RDB$PROCEDURES`, `RDB$FUNCTIONS`, `RDB$PACKAGES`). The catalog keeps
//! only the body after `AS`; the header is rebuilt from the parameters.

use serde_json::Value;

use super::introspector::{
    fetch_rows, format_firebird_type, integer, literal, optional_integer, optional_text, text,
};
use super::sql::split_script;
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{QueryExecutionResult, RoutineDetail, RoutineMetadata, RoutineParam};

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

fn quoted(name: &str) -> Result<String, PyroError> {
    FIREBIRD_DIALECT.quote_identifier(name)
}

/// Procedures, functions and packages that are not part of a package and
/// not system objects. Legacy UDFs (`DECLARE EXTERNAL FUNCTION`) are listed
/// as functions too.
pub async fn list_routines(
    backend: &dyn DatabaseBackend,
    _database: &str,
    routine_type: Option<&str>,
) -> Result<Vec<RoutineMetadata>, PyroError> {
    let wanted = routine_type
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(normalized_type);
    let mut routines = Vec::new();

    if wanted.is_none_or(|t| t == "PROCEDURE") {
        let rows = fetch_rows(
            backend,
            "SELECT TRIM(p.RDB$PROCEDURE_NAME), TRIM(p.RDB$OWNER_NAME), p.RDB$PROCEDURE_TYPE, \
                    CAST(p.RDB$DESCRIPTION AS VARCHAR(8191)) \
             FROM RDB$PROCEDURES p \
             WHERE COALESCE(p.RDB$SYSTEM_FLAG, 0) = 0 AND p.RDB$PACKAGE_NAME IS NULL \
             ORDER BY 1",
        )
        .await?;
        for row in rows {
            let selectable = integer(&row, 2) == 1;
            routines.push(RoutineMetadata {
                name: text(&row, 0),
                routine_type: "PROCEDURE".into(),
                data_type: selectable.then(|| "SELECT".into()),
                definer: optional_text(&row, 1),
                created: None,
                last_altered: None,
                security_type: None,
                comment: optional_text(&row, 3),
            });
        }
    }

    if wanted.is_none_or(|t| t == "FUNCTION") {
        let rows = fetch_rows(
            backend,
            "SELECT TRIM(f.RDB$FUNCTION_NAME), TRIM(f.RDB$OWNER_NAME), \
                    CAST(f.RDB$DESCRIPTION AS VARCHAR(8191)), f.RDB$MODULE_NAME \
             FROM RDB$FUNCTIONS f \
             WHERE COALESCE(f.RDB$SYSTEM_FLAG, 0) = 0 AND f.RDB$PACKAGE_NAME IS NULL \
             ORDER BY 1",
        )
        .await?;
        for row in rows {
            let name = text(&row, 0);
            let return_type = function_arguments(backend, &name, None, None)
                .await
                .ok()
                .and_then(|(_, ret)| ret);
            routines.push(RoutineMetadata {
                name,
                routine_type: "FUNCTION".into(),
                data_type: return_type,
                definer: optional_text(&row, 1),
                created: None,
                last_altered: None,
                security_type: None,
                comment: optional_text(&row, 2).or_else(|| {
                    optional_text(&row, 3).map(|module| format!("UDF externa ({module})"))
                }),
            });
        }
    }

    if wanted.is_none_or(|t| t == "PACKAGE") {
        let rows = fetch_rows(
            backend,
            "SELECT TRIM(k.RDB$PACKAGE_NAME), TRIM(k.RDB$OWNER_NAME), \
                    CAST(k.RDB$DESCRIPTION AS VARCHAR(8191)) \
             FROM RDB$PACKAGES k \
             WHERE COALESCE(k.RDB$SYSTEM_FLAG, 0) = 0 \
             ORDER BY 1",
        )
        .await?;
        for row in rows {
            routines.push(RoutineMetadata {
                name: text(&row, 0),
                routine_type: "PACKAGE".into(),
                data_type: None,
                definer: optional_text(&row, 1),
                created: None,
                last_altered: None,
                security_type: None,
                comment: optional_text(&row, 2),
            });
        }
    }
    Ok(routines)
}

/// Columns shared by parameter queries: name, mechanism, field source,
/// relation/field (TYPE OF COLUMN), null flag, default, then the type parts
/// expected by [`format_firebird_type`].
const PARAMETER_TYPE_COLUMNS: &str = "TRIM(f.RDB$FIELD_NAME), \
    f.RDB$FIELD_TYPE, COALESCE(f.RDB$FIELD_SUB_TYPE, 0), COALESCE(f.RDB$FIELD_LENGTH, 0), \
    f.RDB$CHARACTER_LENGTH, f.RDB$FIELD_PRECISION, COALESCE(f.RDB$FIELD_SCALE, 0), \
    TRIM(cs.RDB$CHARACTER_SET_NAME), COALESCE(f.RDB$DIMENSIONS, 0)";

/// Type text of a parameter row; `offset` is where [`PARAMETER_TYPE_COLUMNS`]
/// start. Domains and `TYPE OF` keep their names.
fn parameter_type(
    row: &[Value],
    mechanism: i64,
    relation: Option<String>,
    column: Option<String>,
    offset: usize,
    default_charset: Option<&str>,
) -> String {
    if let (Some(relation), Some(column)) = (relation, column) {
        return format!(
            "TYPE OF COLUMN {}.{}",
            FIREBIRD_DIALECT.quote_name(&relation),
            FIREBIRD_DIALECT.quote_name(&column)
        );
    }
    let source = text(row, offset);
    if !source.is_empty() && !source.starts_with("RDB$") {
        let domain = FIREBIRD_DIALECT.quote_name(&source);
        return if mechanism == 1 {
            format!("TYPE OF {domain}")
        } else {
            domain
        };
    }
    let charset = optional_text(row, offset + 7);
    let mut data_type = format_firebird_type(
        integer(row, offset + 1),
        integer(row, offset + 2),
        integer(row, offset + 3),
        optional_integer(row, offset + 4),
        optional_integer(row, offset + 5),
        integer(row, offset + 6),
        charset.as_deref(),
        integer(row, offset + 8),
    );
    // A text parameter in another character set than the database default
    // (WIN1252, NONE…) keeps it; `format_firebird_type` only writes OCTETS.
    let is_text = matches!(integer(row, offset + 1), 14 | 37)
        || (integer(row, offset + 1) == 261 && integer(row, offset + 2) == 1);
    if let (true, Some(charset), Some(default)) = (is_text, charset, default_charset) {
        if !charset.eq_ignore_ascii_case(default)
            && !charset.eq_ignore_ascii_case("OCTETS")
            && !data_type.contains("CHARACTER SET")
        {
            data_type = match data_type.find(" ARRAY") {
                Some(at) => format!(
                    "{} CHARACTER SET {charset}{}",
                    &data_type[..at],
                    &data_type[at..]
                ),
                None => format!("{data_type} CHARACTER SET {charset}"),
            };
        }
    }
    data_type
}

/// The database's default character set, which parameter types leave out.
async fn default_charset(backend: &dyn DatabaseBackend) -> Result<Option<String>, PyroError> {
    let rows = fetch_rows(
        backend,
        "SELECT TRIM(RDB$CHARACTER_SET_NAME) FROM RDB$DATABASE",
    )
    .await?;
    Ok(rows
        .first()
        .and_then(|row| optional_text(row, 0))
        .or_else(|| Some("NONE".into())))
}

/// `SQL SECURITY` clause from `RDB$SQL_SECURITY` (true = DEFINER,
/// false = INVOKER, NULL = the database default, left out).
fn sql_security(row: &[Value], index: usize) -> &'static str {
    match row.get(index) {
        Some(Value::Bool(true)) => "\nSQL SECURITY DEFINER",
        Some(Value::Bool(false)) => "\nSQL SECURITY INVOKER",
        Some(other) => match crate::db::query::value_to_i64(other) {
            Some(1) => "\nSQL SECURITY DEFINER",
            Some(0) => "\nSQL SECURITY INVOKER",
            _ => "",
        },
        None => "",
    }
}

/// `EXTERNAL NAME '…' ENGINE …` of a UDR routine, which has no PSQL body.
fn external_clause(engine: &str, entrypoint: &str) -> String {
    format!(
        "\nEXTERNAL NAME {} ENGINE {}",
        literal(entrypoint),
        FIREBIRD_DIALECT.quote_name(engine)
    )
}

fn parameter_suffix(not_null: bool, default: Option<String>) -> String {
    let mut suffix = String::new();
    if not_null {
        suffix.push_str(" NOT NULL");
    }
    if let Some(default) = default {
        suffix.push(' ');
        suffix.push_str(default.trim());
    }
    suffix
}

/// (input and output parameters as `(param, declaration)`) of a procedure.
async fn procedure_parameters(
    backend: &dyn DatabaseBackend,
    name: &str,
    default_charset: Option<&str>,
) -> Result<(Vec<(RoutineParam, String)>, Vec<(RoutineParam, String)>), PyroError> {
    let sql = format!(
        "SELECT TRIM(p.RDB$PARAMETER_NAME), p.RDB$PARAMETER_TYPE, \
                COALESCE(p.RDB$PARAMETER_MECHANISM, 0), TRIM(p.RDB$RELATION_NAME), \
                TRIM(p.RDB$FIELD_NAME), COALESCE(p.RDB$NULL_FLAG, 0), \
                CAST(p.RDB$DEFAULT_SOURCE AS VARCHAR(8191)), {PARAMETER_TYPE_COLUMNS} \
         FROM RDB$PROCEDURE_PARAMETERS p \
         JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = p.RDB$FIELD_SOURCE \
         LEFT JOIN RDB$CHARACTER_SETS cs ON cs.RDB$CHARACTER_SET_ID = f.RDB$CHARACTER_SET_ID \
         WHERE TRIM(p.RDB$PROCEDURE_NAME) = {} AND p.RDB$PACKAGE_NAME IS NULL \
         ORDER BY p.RDB$PARAMETER_TYPE, p.RDB$PARAMETER_NUMBER",
        literal(name)
    );
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    for row in fetch_rows(backend, &sql).await? {
        let param_name = text(&row, 0);
        let data_type = parameter_type(
            &row,
            integer(&row, 2),
            optional_text(&row, 3),
            optional_text(&row, 4),
            7,
            default_charset,
        );
        let declaration = format!(
            "{} {data_type}{}",
            FIREBIRD_DIALECT.quote_name(&param_name),
            parameter_suffix(integer(&row, 5) != 0, optional_text(&row, 6))
        );
        let output = integer(&row, 1) == 1;
        let param = RoutineParam {
            mode: if output { "OUT" } else { "IN" }.into(),
            name: param_name,
            data_type,
        };
        if output {
            outputs.push((param, declaration));
        } else {
            inputs.push((param, declaration));
        }
    }
    Ok((inputs, outputs))
}

/// (arguments, return type) of a function. `package` limits to a packaged one.
async fn function_arguments(
    backend: &dyn DatabaseBackend,
    name: &str,
    package: Option<&str>,
    default_charset: Option<&str>,
) -> Result<(Vec<(RoutineParam, String)>, Option<String>), PyroError> {
    let package_filter = match package {
        Some(package) => format!("TRIM(a.RDB$PACKAGE_NAME) = {}", literal(package)),
        None => "a.RDB$PACKAGE_NAME IS NULL".into(),
    };
    let sql = format!(
        "SELECT TRIM(a.RDB$ARGUMENT_NAME), a.RDB$ARGUMENT_POSITION, \
                COALESCE(a.RDB$ARGUMENT_MECHANISM, 0), TRIM(a.RDB$RELATION_NAME), \
                TRIM(a.RDB$FIELD_NAME), COALESCE(a.RDB$NULL_FLAG, 0), \
                CAST(a.RDB$DEFAULT_SOURCE AS VARCHAR(8191)), {PARAMETER_TYPE_COLUMNS}, \
                fn.RDB$RETURN_ARGUMENT \
         FROM RDB$FUNCTION_ARGUMENTS a \
         JOIN RDB$FUNCTIONS fn ON fn.RDB$FUNCTION_NAME = a.RDB$FUNCTION_NAME \
              AND fn.RDB$PACKAGE_NAME IS NOT DISTINCT FROM a.RDB$PACKAGE_NAME \
         LEFT JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = a.RDB$FIELD_SOURCE \
         LEFT JOIN RDB$CHARACTER_SETS cs ON cs.RDB$CHARACTER_SET_ID = f.RDB$CHARACTER_SET_ID \
         WHERE TRIM(a.RDB$FUNCTION_NAME) = {} AND {package_filter} \
         ORDER BY a.RDB$ARGUMENT_POSITION",
        literal(name)
    );
    let mut arguments = Vec::new();
    let mut return_type = None;
    for row in fetch_rows(backend, &sql).await? {
        let data_type = parameter_type(
            &row,
            integer(&row, 2),
            optional_text(&row, 3),
            optional_text(&row, 4),
            7,
            default_charset,
        );
        if optional_integer(&row, 1) == optional_integer(&row, 16) {
            // RETURNS … NOT NULL is kept on the return argument.
            return_type = Some(if integer(&row, 5) != 0 {
                format!("{data_type} NOT NULL")
            } else {
                data_type
            });
            continue;
        }
        let arg_name = text(&row, 0);
        let declaration = format!(
            "{} {data_type}{}",
            FIREBIRD_DIALECT.quote_name(&arg_name),
            parameter_suffix(integer(&row, 5) != 0, optional_text(&row, 6))
        );
        arguments.push((
            RoutineParam {
                mode: "IN".into(),
                name: arg_name,
                data_type,
            },
            declaration,
        ));
    }
    Ok((arguments, return_type))
}

fn parameter_list(params: &[(RoutineParam, String)]) -> String {
    if params.is_empty() {
        String::new()
    } else {
        format!(
            " (\n  {}\n)",
            params
                .iter()
                .map(|(_, declaration)| declaration.as_str())
                .collect::<Vec<_>>()
                .join(",\n  ")
        )
    }
}

/// Wraps PSQL units in `SET TERM` so the script runs as is in the editor and
/// in [`save_routine`].
fn with_set_term(units: &[String]) -> String {
    let mut script = String::from("SET TERM ^ ;\n\n");
    for unit in units {
        script.push_str(unit.trim_end());
        script.push_str("^\n\n");
    }
    script.push_str("SET TERM ; ^");
    script
}

pub async fn routine_definition(
    backend: &dyn DatabaseBackend,
    _database: &str,
    name: &str,
    routine_type: &str,
) -> Result<RoutineDetail, PyroError> {
    let r_type = normalized_type(routine_type);
    let target = quoted(name)?;
    let missing = || PyroError::InvalidOperation(format!("No existe la rutina '{name}'."));
    let charset = default_charset(backend).await?;
    let charset = charset.as_deref();
    let (ddl, params, return_type, comment) = match r_type {
        "PROCEDURE" => {
            let rows = fetch_rows(
                backend,
                &format!(
                    "SELECT CAST(RDB$PROCEDURE_SOURCE AS BLOB SUB_TYPE TEXT), \
                            CAST(RDB$DESCRIPTION AS VARCHAR(8191)), RDB$SQL_SECURITY, \
                            TRIM(RDB$ENGINE_NAME), TRIM(RDB$ENTRYPOINT) \
                     FROM RDB$PROCEDURES \
                     WHERE TRIM(RDB$PROCEDURE_NAME) = {} AND RDB$PACKAGE_NAME IS NULL",
                    literal(name)
                ),
            )
            .await?;
            let row = rows.first().ok_or_else(missing)?;
            let (inputs, outputs) = procedure_parameters(backend, name, charset).await?;
            let returns = if outputs.is_empty() {
                String::new()
            } else {
                format!("\nRETURNS{}", parameter_list(&outputs))
            };
            let security = sql_security(row, 2);
            let unit = match optional_text(row, 3) {
                // UDR: no PSQL body, only the external entry point.
                Some(engine) => format!(
                    "CREATE OR ALTER PROCEDURE {target}{}{returns}{security}{}",
                    parameter_list(&inputs),
                    external_clause(&engine, &text(row, 4))
                ),
                None => format!(
                    "CREATE OR ALTER PROCEDURE {target}{}{returns}{security}\nAS\n{}",
                    parameter_list(&inputs),
                    text(row, 0)
                ),
            };
            let params = inputs
                .into_iter()
                .chain(outputs)
                .map(|(param, _)| param)
                .collect();
            (with_set_term(&[unit]), params, None, optional_text(row, 1))
        }
        "FUNCTION" => {
            let rows = fetch_rows(
                backend,
                &format!(
                    "SELECT CAST(RDB$FUNCTION_SOURCE AS BLOB SUB_TYPE TEXT), \
                            CAST(RDB$DESCRIPTION AS VARCHAR(8191)), RDB$MODULE_NAME, \
                            RDB$ENTRYPOINT, COALESCE(RDB$DETERMINISTIC_FLAG, 0), \
                            RDB$SQL_SECURITY, TRIM(RDB$ENGINE_NAME) \
                     FROM RDB$FUNCTIONS \
                     WHERE TRIM(RDB$FUNCTION_NAME) = {} AND RDB$PACKAGE_NAME IS NULL",
                    literal(name)
                ),
            )
            .await?;
            let row = rows.first().ok_or_else(missing)?;
            let (arguments, return_type) = function_arguments(backend, name, None, charset).await?;
            let body = text(row, 0);
            let deterministic = if integer(row, 4) != 0 {
                " DETERMINISTIC"
            } else {
                ""
            };
            let returns = return_type.clone().unwrap_or_else(|| "VARCHAR(255)".into());
            let ddl = if let Some(engine) = optional_text(row, 6) {
                // UDR: no PSQL body, only the external entry point.
                with_set_term(&[format!(
                    "CREATE OR ALTER FUNCTION {target}{}\nRETURNS {returns}{deterministic}{}",
                    parameter_list(&arguments),
                    external_clause(&engine, &text(row, 3))
                )])
            } else if body.is_empty() {
                // Legacy UDF: no PSQL source.
                format!(
                    "-- UDF externa: módulo {}, punto de entrada {}.\n-- Se declara con DECLARE EXTERNAL FUNCTION; no se edita aquí.",
                    text(row, 2),
                    text(row, 3)
                )
            } else {
                with_set_term(&[format!(
                    "CREATE OR ALTER FUNCTION {target}{}\nRETURNS {returns}{deterministic}{}\nAS\n{body}",
                    parameter_list(&arguments),
                    sql_security(row, 5)
                )])
            };
            let params = arguments.into_iter().map(|(param, _)| param).collect();
            (ddl, params, return_type, optional_text(row, 1))
        }
        _ => {
            let rows = fetch_rows(
                backend,
                &format!(
                    "SELECT CAST(RDB$PACKAGE_HEADER_SOURCE AS BLOB SUB_TYPE TEXT), \
                            CAST(RDB$PACKAGE_BODY_SOURCE AS BLOB SUB_TYPE TEXT), \
                            CAST(RDB$DESCRIPTION AS VARCHAR(8191)), RDB$SQL_SECURITY \
                     FROM RDB$PACKAGES WHERE TRIM(RDB$PACKAGE_NAME) = {}",
                    literal(name)
                ),
            )
            .await?;
            let row = rows.first().ok_or_else(missing)?;
            let mut units = vec![format!(
                "CREATE OR ALTER PACKAGE {target}{}\nAS\n{}",
                sql_security(row, 3),
                text(row, 0)
            )];
            if let Some(body) = optional_text(row, 1) {
                units.push(format!("RECREATE PACKAGE BODY {target}\nAS\n{body}"));
            }
            (
                with_set_term(&units),
                Vec::new(),
                None,
                optional_text(row, 2),
            )
        }
    };
    Ok(RoutineDetail {
        name: name.to_string(),
        routine_type: r_type.to_string(),
        ddl,
        params,
        return_type,
        comment,
    })
}

pub async fn drop_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
) -> Result<(), PyroError> {
    let r_type = normalized_type(routine_type);
    let exists = list_routines(backend, database, Some(r_type))
        .await?
        .iter()
        .any(|routine| routine.name == name);
    if !exists {
        return Ok(());
    }
    // DROP PACKAGE also drops its body.
    backend
        .execute_query(&format!("DROP {r_type} {}", quoted(name)?), None)
        .await?;
    Ok(())
}

/// Objects (other than the routine itself) that depend on routine `name`.
async fn dependents(
    backend: &dyn DatabaseBackend,
    name: &str,
    r_type: &str,
) -> Result<Vec<String>, PyroError> {
    // RDB$DEPENDED_ON_TYPE: 5 procedure, 15 function, 18/19 package.
    let types = match r_type {
        "FUNCTION" => "15",
        "PACKAGE" => "18, 19",
        _ => "5",
    };
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT DISTINCT TRIM(RDB$DEPENDENT_NAME) FROM RDB$DEPENDENCIES \
             WHERE TRIM(RDB$DEPENDED_ON_NAME) = {name_lit} \
               AND RDB$DEPENDED_ON_TYPE IN ({types}) \
               AND TRIM(RDB$DEPENDENT_NAME) <> {name_lit} \
             ORDER BY 1",
            name_lit = literal(name)
        ),
    )
    .await?;
    Ok(rows.iter().map(|row| text(row, 0)).collect())
}

/// Runs the routine script (with or without `SET TERM`). A renamed routine
/// drops the old one only after the new one compiled.
pub async fn save_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    old_name: Option<&str>,
    routine_type: &str,
    ddl: &str,
) -> Result<(), PyroError> {
    let statements = split_script(ddl);
    if statements.is_empty() {
        return Err(PyroError::InvalidOperation(
            "La definición de la rutina está vacía.".into(),
        ));
    }
    // A rename creates the new routine and drops the old one. Firebird
    // refuses to drop a routine other objects use, which would leave both:
    // check first, before anything is created.
    let renamed_from = old_name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .filter(|old| !crate::db::sql_utils::mentions_identifier(ddl, old));
    if let Some(old) = renamed_from {
        let users = dependents(backend, old, normalized_type(routine_type)).await?;
        if !users.is_empty() {
            return Err(PyroError::InvalidOperation(format!(
                "No se puede renombrar '{old}': lo usan {}. Cambie primero esos objetos o guarde la rutina con su nombre actual.",
                users.join(", ")
            )));
        }
    }
    for statement in &statements {
        backend.execute_query(statement, None).await?;
    }
    if let Some(old) = renamed_from {
        let _ = drop_routine(backend, database, old, routine_type).await;
    }
    Ok(())
}

/// Selectable procedures run with `SELECT * FROM p(…)`, executable ones with
/// `EXECUTE PROCEDURE`, functions with `SELECT f(…) FROM RDB$DATABASE`.
pub async fn execute_routine(
    backend: &dyn DatabaseBackend,
    _database: &str,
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
    let target = quoted(name)?;
    let args = params
        .iter()
        .map(|value| FIREBIRD_DIALECT.value_literal(value))
        .collect::<Vec<_>>()
        .join(", ");
    let call = if args.is_empty() {
        target.clone()
    } else {
        format!("{target}({args})")
    };
    let sql = if r_type == "FUNCTION" {
        format!("SELECT {target}({args}) AS \"Resultado\" FROM RDB$DATABASE")
    } else {
        let selectable = fetch_rows(
            backend,
            &format!(
                "SELECT RDB$PROCEDURE_TYPE FROM RDB$PROCEDURES \
                 WHERE TRIM(RDB$PROCEDURE_NAME) = {} AND RDB$PACKAGE_NAME IS NULL",
                literal(name)
            ),
        )
        .await?
        .first()
        .is_some_and(|row| integer(row, 0) == 1);
        if selectable {
            format!("SELECT * FROM {call}")
        } else {
            format!("EXECUTE PROCEDURE {call}")
        }
    };
    backend.execute_query(&sql, None).await
}
