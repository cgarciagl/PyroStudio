use super::backend::DatabaseBackend;
use super::error::PyroError;
use super::models::TableOperationResult;
use super::sql_utils::qualify_table;
use std::time::Instant;

/// Executes administrative table maintenance operations (ANALYZE, OPTIMIZE, CHECK, REPAIR)
pub async fn execute_table_operation(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
    operation: &str,
) -> Result<TableOperationResult, PyroError> {
    if backend.engine() == super::engine::DbEngine::Postgres {
        return super::postgres::server::table_operation(backend, database, table, operation).await;
    }
    if backend.engine() == super::engine::DbEngine::Oracle {
        return super::oracle::server::table_operation(backend, database, table, operation).await;
    }
    if backend.engine() == super::engine::DbEngine::Firebird {
        return super::firebird::monitor::table_operation(backend, database, table, operation)
            .await;
    }
    if backend.engine() == super::engine::DbEngine::SqlServer {
        let dialect = &super::dialect::SQLSERVER_DIALECT;
        use super::dialect::Dialect;
        let qualified = dialect.qualify_table(Some(database), table)?;
        let start = Instant::now();
        let op_upper = operation.to_uppercase();
        let sql = match op_upper.as_str() {
            "ANALYZE" => format!("UPDATE STATISTICS {qualified};"),
            "OPTIMIZE" => format!("ALTER INDEX ALL ON {qualified} REBUILD;"),
            "CHECK" => format!(
                "DBCC CHECKTABLE ({}) WITH NO_INFOMSGS;",
                dialect.string_literal(&qualified)
            ),
            _ => {
                return Err(PyroError::InvalidOperation(format!(
                    "Operación '{operation}' no soportada en SQL Server (disponibles: ANALYZE, OPTIMIZE, CHECK)."
                )));
            }
        };
        let res = backend.execute_query(&sql, None).await?;
        let duration_ms = start.elapsed().as_millis() as u64;
        return Ok(TableOperationResult {
            database: database.to_string(),
            table: table.to_string(),
            operation: op_upper,
            msg_type: "status".to_string(),
            msg_text: if res.message.is_empty() {
                "OK".to_string()
            } else {
                res.message
            },
            duration_ms,
        });
    }
    let qualified = qualify_table(Some(database), table)?;
    let start = Instant::now();

    let sql = match operation.to_uppercase().as_str() {
        "ANALYZE" => format!("ANALYZE TABLE {qualified};"),
        "OPTIMIZE" => format!("OPTIMIZE TABLE {qualified};"),
        "CHECK" => format!("CHECK TABLE {qualified};"),
        "REPAIR" => format!("REPAIR TABLE {qualified};"),
        "CHECKSUM" => format!("CHECKSUM TABLE {qualified};"),
        _ => {
            return Err(PyroError::InvalidOperation(format!(
                "Operación administrativa '{operation}' no reconocida o no permitida."
            )))
        }
    };

    let res = backend.execute_query(&sql, Some(database)).await?;
    let duration_ms = start.elapsed().as_millis() as u64;

    let mut msg_type = "status".to_string();
    let mut msg_text = "OK".to_string();

    if let Some(row) = res.rows.first() {
        if row.len() >= 4 {
            msg_type = row[2].as_str().unwrap_or("status").to_string();
            msg_text = row[3].as_str().unwrap_or("OK").to_string();
        } else if let Some(last_val) = row.last() {
            msg_text = last_val.as_str().unwrap_or("OK").to_string();
        }
    }

    Ok(TableOperationResult {
        database: database.to_string(),
        table: table.to_string(),
        operation: operation.to_uppercase(),
        msg_type,
        msg_text,
        duration_ms,
    })
}

/// Executes safe flush or maintenance operations
pub async fn execute_maintenance_flush(
    backend: &dyn DatabaseBackend,
    flush_type: &str,
) -> Result<String, PyroError> {
    if backend.engine() == super::engine::DbEngine::Postgres {
        return Err(PyroError::InvalidOperation(
            "PostgreSQL no tiene FLUSH; usa VACUUM o ANALYZE.".into(),
        ));
    }
    if backend.engine() == super::engine::DbEngine::Oracle {
        return Err(PyroError::InvalidOperation(
            "Oracle no tiene FLUSH; usa DBMS_STATS, REBUILD o SHRINK SPACE.".into(),
        ));
    }
    let sql = match flush_type.to_uppercase().as_str() {
        "TABLES" => "FLUSH TABLES;",
        "PRIVILEGES" => "FLUSH PRIVILEGES;",
        "STATUS" => "FLUSH STATUS;",
        _ => {
            return Err(PyroError::InvalidOperation(format!(
                "Tipo de flush '{flush_type}' no permitido."
            )))
        }
    };

    backend.execute_query(sql, None).await?;
    Ok(format!("Operación '{sql}' completada con éxito."))
}

/// Terminates an active query or kills an entire server session/process.
/// `kill_type` can be "QUERY" (KILL QUERY <id>) or "CONNECTION" (KILL <id> / KILL CONNECTION <id>).
pub async fn execute_kill_process(
    backend: &dyn DatabaseBackend,
    process_id: u64,
    kill_type: &str,
) -> Result<String, PyroError> {
    if process_id == 0 {
        return Err(PyroError::InvalidOperation(
            "El identificador de proceso (ID) no puede ser 0.".to_string(),
        ));
    }
    if backend.engine() == super::engine::DbEngine::Postgres {
        return super::postgres::server::kill_process(backend, process_id, kill_type).await;
    }
    if backend.engine() == super::engine::DbEngine::Oracle {
        return super::oracle::server::kill_process(backend, process_id, kill_type).await;
    }
    if backend.engine() == super::engine::DbEngine::Firebird {
        let mode = match kill_type.to_uppercase().as_str() {
            "QUERY" => super::locks::KillThreadMode::Query,
            _ => super::locks::KillThreadMode::Connection,
        };
        let sql = super::firebird::monitor::kill_sql(process_id, mode);
        backend.execute_query(&sql, None).await?;
        return Ok(format!(
            "Acción administrativa '{sql}' ejecutada con éxito sobre la conexión {process_id}."
        ));
    }

    let sql = match kill_type.to_uppercase().as_str() {
        "QUERY" => format!("KILL QUERY {process_id};"),
        "CONNECTION" | "PROCESS" => format!("KILL {process_id};"),
        _ => {
            return Err(PyroError::InvalidOperation(format!(
                "Tipo de terminación '{kill_type}' no válido (debe ser 'QUERY' o 'CONNECTION')."
            )))
        }
    };

    backend.execute_query(&sql, None).await?;
    Ok(format!(
        "Acción administrativa '{sql}' ejecutada con éxito sobre el proceso {process_id}."
    ))
}
