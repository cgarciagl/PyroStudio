use super::backend::DatabaseBackend;
use super::error::PyroError;
use super::models::{QueryExecutionResult, RoutineDetail, RoutineMetadata, RoutineParam};
use super::query::json_value_to_sql_literal;
use super::sql_utils::{qualify_table, sql_string_literal};

/// Lists all stored procedures and functions in the specified database.
pub async fn list_routines(
    backend: &dyn DatabaseBackend,
    database: &str,
    routine_type: Option<&str>,
) -> Result<Vec<RoutineMetadata>, PyroError> {
    if backend.engine() == super::engine::DbEngine::Postgres {
        return super::postgres::routines::list_routines(backend, database, routine_type).await;
    }
    if backend.engine() == super::engine::DbEngine::Oracle {
        return super::oracle::routines::list_routines(backend, database, routine_type).await;
    }
    if backend.engine() == super::engine::DbEngine::Firebird {
        return super::firebird::routines::list_routines(backend, database, routine_type).await;
    }
    if backend.engine() == super::engine::DbEngine::SqlServer {
        return super::sqlserver::routines::list_routines(backend, database, routine_type).await;
    }
    let clean_db = sql_string_literal(backend.engine().dialect(), database);

    let type_filter = if let Some(t) = routine_type {
        if !t.is_empty() {
            format!(
                "AND ROUTINE_TYPE = {}",
                sql_string_literal(backend.engine().dialect(), t)
            )
        } else {
            "".to_string()
        }
    } else {
        "".to_string()
    };

    let sql = format!(
        r#"
        SELECT 
            ROUTINE_NAME,
            ROUTINE_TYPE,
            DTD_IDENTIFIER,
            DEFINER,
            DATE_FORMAT(CREATED, '%Y-%m-%d %H:%i:%s') AS CREATED,
            DATE_FORMAT(LAST_ALTERED, '%Y-%m-%d %H:%i:%s') AS LAST_ALTERED,
            SECURITY_TYPE,
            ROUTINE_COMMENT
        FROM information_schema.ROUTINES
        WHERE ROUTINE_SCHEMA = {clean_db} {type_filter}
        ORDER BY ROUTINE_TYPE ASC, ROUTINE_NAME ASC
        "#
    );

    let res = backend.execute_query(&sql, Some(database)).await?;
    let mut routines = Vec::new();

    for row in res.rows {
        let name = row
            .first()
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let r_type = row
            .get(1)
            .and_then(|v| v.as_str())
            .unwrap_or("PROCEDURE")
            .to_string();
        let data_type = row.get(2).and_then(|v| v.as_str()).map(|s| s.to_string());
        let definer = row.get(3).and_then(|v| v.as_str()).map(|s| s.to_string());
        let created = row.get(4).and_then(|v| v.as_str()).map(|s| s.to_string());
        let last_altered = row.get(5).and_then(|v| v.as_str()).map(|s| s.to_string());
        let security_type = row.get(6).and_then(|v| v.as_str()).map(|s| s.to_string());
        let comment = row.get(7).and_then(|v| v.as_str()).map(|s| s.to_string());

        if !name.is_empty() {
            routines.push(RoutineMetadata {
                name,
                routine_type: r_type,
                data_type,
                definer,
                created,
                last_altered,
                security_type,
                comment,
            });
        }
    }

    Ok(routines)
}

/// Retrieves the DDL and parameter metadata for a stored procedure or function.
pub async fn get_routine_definition(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
) -> Result<RoutineDetail, PyroError> {
    if backend.engine() == super::engine::DbEngine::Postgres {
        return super::postgres::routines::routine_definition(
            backend,
            database,
            name,
            routine_type,
        )
        .await;
    }
    if backend.engine() == super::engine::DbEngine::Oracle {
        return super::oracle::routines::routine_definition(backend, database, name, routine_type)
            .await;
    }
    if backend.engine() == super::engine::DbEngine::Firebird {
        return super::firebird::routines::routine_definition(
            backend,
            database,
            name,
            routine_type,
        )
        .await;
    }
    if backend.engine() == super::engine::DbEngine::SqlServer {
        return super::sqlserver::routines::routine_definition(
            backend,
            database,
            name,
            routine_type,
        )
        .await;
    }
    let db_arg = if database.trim().is_empty() {
        None
    } else {
        Some(database)
    };
    let routine_ref = qualify_table(db_arg, name)?;

    let is_proc = routine_type.eq_ignore_ascii_case("PROCEDURE");
    let show_sql = if is_proc {
        format!("SHOW CREATE PROCEDURE {routine_ref}")
    } else {
        format!("SHOW CREATE FUNCTION {routine_ref}")
    };

    let show_res = backend.execute_query(&show_sql, db_arg).await?;
    let mut ddl = String::new();

    if let Some(first_row) = show_res.rows.first() {
        if let Some(val) = first_row.get(2).and_then(|v| v.as_str()) {
            ddl = val.to_string();
        } else if let Some(val) = first_row.get(1).and_then(|v| v.as_str()) {
            ddl = val.to_string();
        }
    }

    let esc_db = sql_string_literal(backend.engine().dialect(), database);
    let esc_name = sql_string_literal(backend.engine().dialect(), name);
    let esc_type = sql_string_literal(backend.engine().dialect(), routine_type);

    let params_sql = format!(
        r#"
        SELECT 
            PARAMETER_MODE,
            PARAMETER_NAME,
            DTD_IDENTIFIER
        FROM information_schema.PARAMETERS
        WHERE SPECIFIC_SCHEMA = {esc_db} AND SPECIFIC_NAME = {esc_name} AND ROUTINE_TYPE = {esc_type}
        ORDER BY ORDINAL_POSITION ASC
        "#
    );

    let params_res = backend
        .execute_query(&params_sql, db_arg)
        .await
        .unwrap_or_else(|_| QueryExecutionResult {
            columns: vec![],
            rows: vec![],
            affected_rows: 0,
            execution_time_ms: 0,
            message: "".into(),
            warning: None,
        });

    let mut params = Vec::new();
    let mut return_type = None;

    for p_row in params_res.rows {
        let mode = p_row
            .first()
            .and_then(|v| v.as_str())
            .unwrap_or("IN")
            .to_string();
        let p_name = p_row
            .get(1)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let p_type = p_row
            .get(2)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        if p_name.is_empty() {
            return_type = Some(p_type);
        } else {
            params.push(RoutineParam {
                mode,
                name: p_name,
                data_type: p_type,
            });
        }
    }

    Ok(RoutineDetail {
        name: name.to_string(),
        routine_type: routine_type.to_string(),
        ddl,
        params,
        return_type,
        comment: None,
    })
}

/// Drops a stored procedure or function.
pub async fn drop_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
) -> Result<(), PyroError> {
    if backend.engine() == super::engine::DbEngine::Postgres {
        return super::postgres::routines::drop_routine(backend, database, name, routine_type)
            .await;
    }
    if backend.engine() == super::engine::DbEngine::Oracle {
        return super::oracle::routines::drop_routine(backend, database, name, routine_type).await;
    }
    if backend.engine() == super::engine::DbEngine::Firebird {
        return super::firebird::routines::drop_routine(backend, database, name, routine_type)
            .await;
    }
    if backend.engine() == super::engine::DbEngine::SqlServer {
        return super::sqlserver::routines::drop_routine(backend, database, name, routine_type)
            .await;
    }
    let db_arg = if database.trim().is_empty() {
        None
    } else {
        Some(database)
    };
    let routine_ref = qualify_table(db_arg, name)?;
    let r_type = if routine_type.eq_ignore_ascii_case("FUNCTION") {
        "FUNCTION"
    } else {
        "PROCEDURE"
    };

    let sql = format!("DROP {r_type} IF EXISTS {routine_ref}");
    backend.execute_query(&sql, db_arg).await?;
    Ok(())
}

/// Saves a stored procedure or function, replacing the old routine if renamed.
pub async fn save_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    old_name: Option<&str>,
    routine_type: &str,
    ddl: &str,
) -> Result<(), PyroError> {
    if backend.engine() == super::engine::DbEngine::Postgres {
        return super::postgres::routines::save_routine(
            backend,
            database,
            old_name,
            routine_type,
            ddl,
        )
        .await;
    }
    if backend.engine() == super::engine::DbEngine::Oracle {
        return super::oracle::routines::save_routine(
            backend,
            database,
            old_name,
            routine_type,
            ddl,
        )
        .await;
    }
    if backend.engine() == super::engine::DbEngine::Firebird {
        return super::firebird::routines::save_routine(
            backend,
            database,
            old_name,
            routine_type,
            ddl,
        )
        .await;
    }
    if backend.engine() == super::engine::DbEngine::SqlServer {
        return super::sqlserver::routines::save_routine(
            backend,
            database,
            old_name,
            routine_type,
            ddl,
        )
        .await;
    }
    let db_arg = if database.trim().is_empty() {
        None
    } else {
        Some(database)
    };

    let r_type = if routine_type.eq_ignore_ascii_case("FUNCTION") {
        "FUNCTION"
    } else {
        "PROCEDURE"
    };
    let mut backup: Option<String> = None;
    if let Some(name) = old_name.map(str::trim).filter(|n| !n.is_empty()) {
        // DDL is auto-committed: keep the original definition so a failing new
        // version (syntax error, missing table...) does not destroy the routine.
        backup = get_routine_definition(backend, database, name, r_type)
            .await
            .ok()
            .map(|detail| detail.ddl)
            .filter(|ddl| !ddl.trim().is_empty());
        let old_ref = qualify_table(db_arg, name)?;
        let drop_sql = format!("DROP {r_type} IF EXISTS {old_ref}");
        backend.execute_query(&drop_sql, db_arg).await?;
    }

    replace_with_rollback(backend, db_arg, ddl, backup.as_deref()).await
}

/// Runs `ddl`; if it fails, re-creates the previous object from `backup` and reports
/// both outcomes. Shared by routines and triggers (#33).
pub(crate) async fn replace_with_rollback(
    backend: &dyn DatabaseBackend,
    db_arg: Option<&str>,
    ddl: &str,
    backup: Option<&str>,
) -> Result<(), PyroError> {
    let Err(error) = backend.execute_query(ddl, db_arg).await else {
        return Ok(());
    };
    let Some(original) = backup else {
        return Err(error);
    };
    match backend.execute_query(original, db_arg).await {
        Ok(_) => Err(PyroError::Database(crate::tr!(
            "db.routine.__1",
            error = error
        ))),
        Err(restore_error) => Err(PyroError::Database(crate::tr!(
            "db.routine.__2",
            error = error,
            restore_error = restore_error,
            original = original
        ))),
    }
}

/// Executes a stored procedure (CALL) or function (SELECT).
pub async fn execute_routine(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    routine_type: &str,
    params: &[serde_json::Value],
) -> Result<QueryExecutionResult, PyroError> {
    if backend.engine() == super::engine::DbEngine::Postgres {
        return super::postgres::routines::execute_routine(
            backend,
            database,
            name,
            routine_type,
            params,
        )
        .await;
    }
    if backend.engine() == super::engine::DbEngine::Oracle {
        return super::oracle::routines::execute_routine(
            backend,
            database,
            name,
            routine_type,
            params,
        )
        .await;
    }
    if backend.engine() == super::engine::DbEngine::Firebird {
        return super::firebird::routines::execute_routine(
            backend,
            database,
            name,
            routine_type,
            params,
        )
        .await;
    }
    if backend.engine() == super::engine::DbEngine::SqlServer {
        return super::sqlserver::routines::execute_routine(
            backend,
            database,
            name,
            routine_type,
            params,
        )
        .await;
    }
    let db_arg = if database.trim().is_empty() {
        None
    } else {
        Some(database)
    };
    let routine_ref = qualify_table(db_arg, name)?;

    let formatted_args: Vec<String> = params.iter().map(json_value_to_sql_literal).collect();
    let args_str = formatted_args.join(", ");

    let sql = if routine_type.eq_ignore_ascii_case("FUNCTION") {
        format!("SELECT {routine_ref}({args_str}) AS `Resultado`")
    } else {
        format!("CALL {routine_ref}({args_str})")
    };

    backend.execute_query(&sql, db_arg).await
}
