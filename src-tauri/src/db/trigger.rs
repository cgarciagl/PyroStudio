use super::backend::DatabaseBackend;
use super::engine::DbEngine;
use super::error::PyroError;
use super::introspect::introspector;
use super::models::{TriggerDetail, TriggerMetadata};
use super::row_filter::target_database;

/// Lists all triggers for a database or table.
pub async fn list_triggers(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: Option<&str>,
) -> Result<Vec<TriggerMetadata>, PyroError> {
    introspector(backend)
        .list_triggers(backend, database, table)
        .await
}

/// Retrieves the DDL and configuration details of a trigger. `table` tells
/// apart PostgreSQL triggers that share a name on different tables.
pub async fn get_trigger_definition(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    table: Option<&str>,
) -> Result<TriggerDetail, PyroError> {
    introspector(backend)
        .trigger_definition(backend, database, name, table)
        .await
}

/// `DROP TRIGGER` for the engine. PostgreSQL and DuckDB name the trigger's table
/// (`DROP TRIGGER t ON tbl`); when `table` is missing it is looked up, and
/// a name used on several tables is refused instead of guessed.
async fn drop_trigger_sql(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    table: Option<&str>,
) -> Result<String, PyroError> {
    let db_arg = target_database(database);
    let dialect = backend.engine().dialect();
    if backend.engine() == DbEngine::Oracle {
        let trigger_ref = dialect.qualify_table(db_arg, name)?;
        return Ok(format!("DROP TRIGGER {trigger_ref}"));
    }
    if backend.engine() == DbEngine::Firebird {
        // No IF EXISTS: `drop_trigger` checks the catalog first.
        return Ok(format!("DROP TRIGGER {}", dialect.quote_identifier(name)?));
    }
    if !matches!(backend.engine(), DbEngine::Postgres | DbEngine::DuckDb) {
        let trigger_ref = dialect.qualify_table(db_arg, name)?;
        return Ok(format!("DROP TRIGGER IF EXISTS {trigger_ref}"));
    }
    let table = match table.map(str::trim).filter(|t| !t.is_empty()) {
        Some(table) => table.to_string(),
        None => {
            let tables: Vec<String> = list_triggers(backend, database, None)
                .await?
                .into_iter()
                .filter(|t| t.name == name)
                .map(|t| t.table_name)
                .collect();
            match tables.as_slice() {
                [only] => only.clone(),
                [] => {
                    return Err(PyroError::InvalidOperation(crate::tr!(
                        "common.db_trigger___1",
                        name = name
                    )))
                }
                _ => {
                    return Err(PyroError::InvalidOperation(crate::tr!(
                        "db.trigger.__2",
                        name = name,
                        v0 = tables.join(", ")
                    )))
                }
            }
        }
    };
    Ok(format!(
        "DROP TRIGGER IF EXISTS {} ON {}",
        dialect.quote_identifier(name)?,
        dialect.qualify_table(db_arg, &table)?
    ))
}

/// Drops a trigger.
pub async fn drop_trigger(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    table: Option<&str>,
) -> Result<(), PyroError> {
    let db_arg = target_database(database);
    if backend.engine() == DbEngine::Firebird
        && !list_triggers(backend, database, None)
            .await?
            .iter()
            .any(|trigger| trigger.name == name)
    {
        return Ok(());
    }
    let sql = drop_trigger_sql(backend, database, name, table).await?;
    match backend.execute_query(&sql, db_arg).await {
        Ok(_) => Ok(()),
        // ORA-04080: trigger does not exist (Oracle < 23ai has no DROP TRIGGER IF EXISTS).
        Err(err)
            if backend.engine() == DbEngine::Oracle && err.to_string().contains("ORA-04080") =>
        {
            Ok(())
        }
        Err(err) => Err(err),
    }
}

/// Saves a trigger, replacing any previous version if renamed. `old_table`
/// is the table of the trigger being replaced.
pub async fn save_trigger(
    backend: &dyn DatabaseBackend,
    database: &str,
    old_name: Option<&str>,
    old_table: Option<&str>,
    ddl: &str,
) -> Result<(), PyroError> {
    let db_arg = target_database(database);

    if matches!(backend.engine(), DbEngine::Oracle | DbEngine::Firebird) {
        // CREATE OR REPLACE / CREATE OR ALTER: no DROP before compiling.
        let statements = if backend.engine() == DbEngine::Oracle {
            super::oracle::sql::split_script(ddl)
        } else {
            super::firebird::sql::split_script(ddl)
        };
        if statements.is_empty() {
            return Err(PyroError::InvalidOperation(
                crate::tr!("db.trigger.__3").into(),
            ));
        }
        for stmt in &statements {
            backend.execute_query(stmt, db_arg).await?;
        }
        if let Some(old) = old_name.map(str::trim).filter(|n| !n.is_empty()) {
            if !super::sql_utils::mentions_identifier(ddl, old) {
                let _ = drop_trigger(backend, database, old, old_table).await;
            }
        }
        return Ok(());
    }

    let mut backup: Option<String> = None;
    if let Some(name) = old_name.map(str::trim).filter(|n| !n.is_empty()) {
        // Keep the original definition: the DROP is auto-committed (#33).
        backup = get_trigger_definition(backend, database, name, old_table)
            .await
            .ok()
            .map(|detail| detail.ddl)
            .filter(|ddl| !ddl.trim().is_empty());
        let drop_sql = drop_trigger_sql(backend, database, name, old_table).await?;
        backend.execute_query(&drop_sql, db_arg).await?;
    }

    super::routine::replace_with_rollback(backend, db_arg, ddl, backup.as_deref()).await
}
