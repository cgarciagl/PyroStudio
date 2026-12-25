use super::backend::DatabaseBackend;
use super::error::PyroError;
use super::introspect::introspector;
use super::models::{CreateIndexRequest, IndexMetadata};
use super::row_filter::target_database;

/// Lists all indexes for a specific table.
pub async fn list_indexes(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<IndexMetadata>, PyroError> {
    introspector(backend)
        .list_indexes(backend, database, table)
        .await
}

/// Creates a new index on a table.
pub async fn create_index(
    backend: &dyn DatabaseBackend,
    req: CreateIndexRequest,
) -> Result<(), PyroError> {
    let sql = backend.engine().dialect().create_index(&req)?;
    let target = target_database(&req.database);
    backend.execute_query(&sql, target).await?;
    if backend.engine() == super::engine::DbEngine::Firebird {
        if let Some(comment) = req
            .comment
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            let dialect = backend.engine().dialect();
            let comment_sql = format!(
                "COMMENT ON INDEX {} IS {};",
                dialect.quote_identifier(&req.index_name)?,
                super::sql_utils::sql_string_literal(dialect, comment)
            );
            backend.execute_query(&comment_sql, target).await?;
        }
    }
    Ok(())
}

/// Drops an index by name or PRIMARY key.
pub async fn drop_index(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
    index_name: &str,
) -> Result<(), PyroError> {
    if backend.engine() == super::engine::DbEngine::DuckDb {
        return super::duckdb::design::drop_index(backend, database, table, index_name).await;
    }
    let database = target_database(database);
    let sql = backend
        .engine()
        .dialect()
        .drop_index(database, table, index_name)?;
    backend.execute_query(&sql, database).await?;
    Ok(())
}
