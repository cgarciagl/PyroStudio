//! PostgreSQL functions and procedures.
//!
//! PostgreSQL allows several functions with one name and different arguments;
//! PyroStudio names routines by name alone, so each call works on the oldest
//! overload of that name (the one `pg_proc` lists first).

use serde_json::Value;

use super::introspector::{fetch_rows, literal, optional_text, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, POSTGRES_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{QueryExecutionResult, RoutineDetail, RoutineMetadata, RoutineParam};
use crate::db::row_filter::target_database;

fn schema_literal(database: &str) -> String {
    match target_database(database) {
        Some(schema) => literal(schema),
        None => "current_schema()".into(),
    }
}

/// `prokind` for a Pyro routine type.
fn kind_of(routine_type: &str) -> &'static str {
    if routine_type.eq_ignore_ascii_case("PROCEDURE") {
        "p"
    } else {
        "f"
    }
}

/// `name(argument types)` names one overload of `name`; a bare name is the
/// routine when it has no overloads.
fn split_signature(name: &str) -> (&str, Option<&str>) {
    let name = name.trim();
    match name.find('(') {
        Some(open) if name.ends_with(')') => (
            name[..open].trim_end(),
            Some(name[open + 1..name.len() - 1].trim()),
        ),
        _ => (name, None),
    }
}

/// Plain functions and procedures; aggregates and window functions are left out.
///
/// An overloaded routine is listed once per overload, named with its
/// argument types (`area(integer, integer)`), so each one can be opened,
/// saved, run, dumped or dropped on its own.
pub async fn list_routines(
    backend: &dyn DatabaseBackend,
    database: &str,
    routine_type: Option<&str>,
) -> Result<Vec<RoutineMetadata>, PyroError> {
    let kind_filter = match routine_type.filter(|t| !t.is_empty()) {
        Some(t) => format!("p.prokind = '{}'", kind_of(t)),
        None => "p.prokind IN ('f', 'p')".into(),
    };
    let sql = format!(
        "SELECT CASE WHEN count(*) OVER (PARTITION BY p.proname, p.prokind) > 1 \
              THEN p.proname || '(' || pg_get_function_identity_arguments(p.oid) || ')' \
              ELSE p.proname::text END, \
            CASE p.prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END, \
            pg_get_function_result(p.oid), pg_get_userbyid(p.proowner)::text, \
            CASE WHEN p.prosecdef THEN 'DEFINER' ELSE 'INVOKER' END, \
            obj_description(p.oid, 'pg_proc') \
         FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
         WHERE n.nspname = {} AND {kind_filter} \
         ORDER BY p.prokind DESC, p.proname, p.oid",
        schema_literal(database)
    );
    let rows = fetch_rows(backend, &sql).await?;
    Ok(rows
        .iter()
        .map(|row| RoutineMetadata {
            name: text(row, 0),
            routine_type: text(row, 1),
            data_type: optional_text(row, 2),
            definer: optional_text(row, 3),
            created: None,
            last_altered: None,
            security_type: optional_text(row, 4),
            comment: optional_text(row, 5),
        })
        .collect())
}

/// Oid and `schema.name(argument types)` of the routine called `name`,
/// which may carry the argument types of one overload.
async fn find_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
) -> Result<Option<(String, String)>, PyroError> {
    let (base, args) = split_signature(name);
    let args_filter = args
        .map(|a| {
            format!(
                " AND pg_get_function_identity_arguments(p.oid) = {}",
                literal(a)
            )
        })
        .unwrap_or_default();
    let sql = format!(
        "SELECT p.oid::text, \
            quote_ident(n.nspname) || '.' || quote_ident(p.proname) || \
            '(' || pg_get_function_identity_arguments(p.oid) || ')' \
         FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
         WHERE n.nspname = {} AND p.proname = {} AND p.prokind = '{}'{args_filter} \
         ORDER BY p.oid LIMIT 1",
        schema_literal(database),
        literal(base),
        kind_of(routine_type)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .first()
        .map(|row| (text(row, 0), text(row, 1))))
}

fn not_found(name: &str) -> PyroError {
    PyroError::InvalidOperation(crate::tr!("common.db_postgres_routines__b1", name = name))
}

pub async fn routine_definition(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
) -> Result<RoutineDetail, PyroError> {
    let (oid, _) = find_routine(backend, database, name, routine_type)
        .await?
        .ok_or_else(|| not_found(name))?;
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT pg_get_functiondef({oid}), \
                CASE WHEN prokind = 'f' THEN pg_get_function_result({oid}) END, \
                obj_description({oid}, 'pg_proc') \
             FROM pg_proc WHERE oid = {oid}"
        ),
    )
    .await?;
    let row = rows.first().ok_or_else(|| not_found(name))?;

    // information_schema names each overload `name_oid`.
    let params = fetch_rows(
        backend,
        &format!(
            "SELECT parameter_mode::text, coalesce(parameter_name::text, ''), \
                CASE WHEN data_type = 'USER-DEFINED' THEN udt_name::text ELSE data_type::text END \
             FROM information_schema.parameters \
             WHERE specific_schema = {} AND specific_name = {} \
             ORDER BY ordinal_position",
            schema_literal(database),
            literal(&format!("{}_{oid}", split_signature(name).0))
        ),
    )
    .await
    .unwrap_or_default()
    .iter()
    .map(|p| RoutineParam {
        mode: text(p, 0),
        name: text(p, 1),
        data_type: text(p, 2),
    })
    .collect();

    Ok(RoutineDetail {
        name: name.to_string(),
        routine_type: routine_type.to_uppercase(),
        ddl: text(row, 0).trim_end().to_string(),
        params,
        return_type: optional_text(row, 1),
        comment: optional_text(row, 2),
    })
}

fn keyword(routine_type: &str) -> &'static str {
    if routine_type.eq_ignore_ascii_case("PROCEDURE") {
        "PROCEDURE"
    } else {
        "FUNCTION"
    }
}

pub async fn drop_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
) -> Result<(), PyroError> {
    let Some((_, signature)) = find_routine(backend, database, name, routine_type).await? else {
        return Ok(());
    };
    backend
        .execute_query(
            &format!("DROP {} {signature}", keyword(routine_type)),
            target_database(database),
        )
        .await?;
    Ok(())
}

/// Runs `statements` in one transaction: all of them or none.
async fn run_in_transaction(
    backend: &dyn DatabaseBackend,
    database: &str,
    body: Vec<String>,
) -> Result<(), PyroError> {
    let mut statements = vec!["BEGIN".to_string()];
    statements.extend(body);
    statements.push("COMMIT".into());
    // A failed statement aborts the transaction; the script runner closes
    // that connection, which rolls it back.
    let result = backend
        .execute_script(&statements, target_database(database), None, true)
        .await?;
    if result.success {
        Ok(())
    } else {
        Err(PyroError::Database(crate::tr!(
            "db.postgres.routines.__1",
            v0 = result.error.unwrap_or_default()
        )))
    }
}

/// Saves a routine in one transaction, so it is never left half done.
///
/// `CREATE OR REPLACE` keeps the routine's oid, and with it the triggers,
/// views and other routines that use it, its privileges and its comment.
/// The old routine is dropped only when the new DDL did not replace it:
/// renamed, or with other arguments (a new overload). When PostgreSQL
/// refuses the replacement (another return type, renamed parameters, a
/// plain `CREATE`), it falls back to dropping it first, which fails, and
/// changes nothing, if other objects depend on it.
pub async fn save_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    old_name: Option<&str>,
    routine_type: &str,
    ddl: &str,
) -> Result<(), PyroError> {
    let ddl = ddl.trim().trim_end_matches(';').to_string();
    let old = match old_name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => find_routine(backend, database, name, routine_type).await?,
        None => None,
    };
    let Some((oid, signature)) = old else {
        return run_in_transaction(backend, database, vec![ddl]).await;
    };
    let drop_sql = format!("DROP {} {signature}", keyword(routine_type));

    // A row updated in this transaction carries its id in xmin.
    let drop_unless_replaced = format!(
        "DO $pyro_save$ BEGIN \
           IF NOT EXISTS (SELECT 1 FROM pg_catalog.pg_proc WHERE oid = {oid} \
             AND xmin::text = (txid_current() % 4294967296)::text) THEN \
             EXECUTE {}; \
           END IF; \
         END $pyro_save$",
        literal(&format!(
            "DROP {} IF EXISTS {signature}",
            keyword(routine_type)
        ))
    );
    if run_in_transaction(backend, database, vec![ddl.clone(), drop_unless_replaced])
        .await
        .is_ok()
    {
        return Ok(());
    }
    run_in_transaction(backend, database, vec![drop_sql, ddl]).await
}

/// Functions run as `SELECT * FROM f(...)`, which also returns the rows of
/// set-returning functions; procedures run with `CALL`. For one overload
/// of an overloaded routine each argument is cast to its declared type, so
/// PostgreSQL picks that overload.
pub async fn execute_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
    params: &[Value],
) -> Result<QueryExecutionResult, PyroError> {
    let (base, signature) = split_signature(name);
    let routine_ref = POSTGRES_DIALECT.qualify_table(target_database(database), base)?;
    let arg_types: Vec<String> = match signature {
        Some(_) => {
            let (oid, _) = find_routine(backend, database, name, routine_type)
                .await?
                .ok_or_else(|| not_found(name))?;
            fetch_rows(
                backend,
                &format!(
                    "SELECT format_type(t.oid, NULL) \
                     FROM pg_proc p, unnest(p.proargtypes) WITH ORDINALITY AS a(oid, n) \
                     JOIN pg_type t ON t.oid = a.oid \
                     WHERE p.oid = {oid} ORDER BY a.n"
                ),
            )
            .await?
            .iter()
            .map(|row| text(row, 0))
            .collect()
        }
        None => Vec::new(),
    };
    let args = params
        .iter()
        .enumerate()
        .map(|(i, value)| {
            let literal = POSTGRES_DIALECT.value_literal(value);
            match arg_types.get(i) {
                Some(ty) => format!("CAST({literal} AS {ty})"),
                None => literal,
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let sql = if routine_type.eq_ignore_ascii_case("FUNCTION") {
        format!("SELECT * FROM {routine_ref}({args})")
    } else {
        format!("CALL {routine_ref}({args})")
    };
    backend.execute_query(&sql, target_database(database)).await
}
