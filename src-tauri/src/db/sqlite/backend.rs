use futures_util::future::BoxFuture;
use futures_util::FutureExt;
use sqlx::pool::PoolConnection;
use sqlx::sqlite::SqliteConnection;
use sqlx::{Executor, Sqlite, SqlitePool};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Mutex;

use super::row::{bind_sql_params, export_row, row_to_json};
use crate::db::backend::{
    BackendTransaction, DatabaseBackend, EngineError, RowStream, TableTransactionality,
};
use crate::db::dialect::{Dialect, SQLITE_DIALECT};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::{
    CellUpdateRequest, DeleteRowRequest, QueryExecutionResult, ScriptExecutionResult,
    ScriptStatementResult,
};
use crate::db::param_query::ParamQuery;
use crate::db::row_filter::{cell_update_query, row_delete_query};
use crate::db::sqlx_support::{
    collect_all_result_sets, collect_first_result_set, run_in_transaction, spawn_row_stream,
    statement_result,
};

/// Virtual machine steps between checks of the cancellation flag.
const INTERRUPT_CHECK_STEPS: i32 = 1_000;

/// Local SQLite database file opened through SQLx (bundled SQLite).
#[derive(Clone)]
pub struct SqliteBackend {
    pool: SqlitePool,
    file_path: String,
    /// Query id -> flag that interrupts it when set.
    interrupt_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

impl SqliteBackend {
    pub fn new(pool: SqlitePool, file_path: String) -> Self {
        Self {
            pool,
            file_path,
            interrupt_flags: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn file_path(&self) -> &str {
        &self.file_path
    }

    async fn acquire(&self) -> Result<PoolConnection<Sqlite>, PyroError> {
        self.pool.acquire().await.map_err(|error| {
            PyroError::Connection(crate::tr!("db.sqlite.backend.__1", error = error))
        })
    }

    /// Installs a progress handler that aborts the running statement (the
    /// equivalent of `sqlite3_interrupt`) once `cancel_query(query_id)` runs.
    async fn arm_interrupt(
        &self,
        conn: &mut SqliteConnection,
        query_id: &str,
    ) -> Result<(), PyroError> {
        let flag = Arc::new(AtomicBool::new(false));
        let keep_running = Arc::clone(&flag);
        conn.lock_handle()
            .await
            .map_err(|error| PyroError::Database(error.to_string()))?
            .set_progress_handler(INTERRUPT_CHECK_STEPS, move || {
                !keep_running.load(Ordering::Relaxed)
            });
        self.interrupt_flags
            .lock()
            .await
            .insert(query_id.to_string(), flag);
        Ok(())
    }

    async fn disarm_interrupt(&self, conn: &mut SqliteConnection, query_id: &str) {
        self.interrupt_flags.lock().await.remove(query_id);
        if let Ok(mut handle) = conn.lock_handle().await {
            handle.remove_progress_handler();
        }
    }
}

impl DatabaseBackend for SqliteBackend {
    fn engine(&self) -> DbEngine {
        DbEngine::Sqlite
    }

    fn execute_query<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        self.execute_query_cancellable(sql, database, None)
    }

    /// Schemas (`main`, attached files) are addressed by qualified names, so
    /// `database` needs no `USE`.
    fn execute_query_cancellable<'a>(
        &'a self,
        sql: &'a str,
        _database: Option<&'a str>,
        query_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let start = Instant::now();
            let mut conn = self.acquire().await?;
            if let Some(query_id) = query_id {
                self.arm_interrupt(&mut conn, query_id).await?;
            }
            let result = run_query(&mut conn, sql, start).await;
            if let Some(query_id) = query_id {
                self.disarm_interrupt(&mut conn, query_id).await;
            }
            result
        }
        .boxed()
    }

    /// One connection runs the whole batch, so `PRAGMA`s and transactions
    /// span its statements; the first failure stops it.
    fn execute_batch<'a>(
        &'a self,
        queries: &'a [&'a str],
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<QueryExecutionResult>, PyroError>> {
        async move {
            let mut conn = self.acquire().await?;
            let mut results = Vec::with_capacity(queries.len());
            for sql in queries {
                results.push(run_query(&mut conn, sql, Instant::now()).await?);
            }
            Ok(results)
        }
        .boxed()
    }

    fn execute_script<'a>(
        &'a self,
        statements: &'a [String],
        _database: Option<&'a str>,
        query_id: Option<&'a str>,
        stop_on_error: bool,
    ) -> BoxFuture<'a, Result<ScriptExecutionResult, PyroError>> {
        async move {
            let start = Instant::now();
            let mut conn = self.acquire().await?;
            if let Some(query_id) = query_id {
                self.arm_interrupt(&mut conn, query_id).await?;
            }
            let result =
                run_script_sqlite(&mut conn, statements, query_id, stop_on_error, start).await;
            if let Some(query_id) = query_id {
                self.disarm_interrupt(&mut conn, query_id).await;
            }

            // Decisión de arquitectura (prevención de fuga de estado de sesión):
            // En SQLite, sentencias como PRAGMA con asignación, ATTACH DATABASE,
            // DETACH DATABASE o creación de tablas/vistas temporales (TEMP TABLE)
            // alteran la conexión activa en memoria. Desprender la conexión con
            // `detach()` y cerrarla evita que consultas subsiguientes del pool
            // interactúen accidentalmente con esquemas adjuntos o estado residual.
            let alters_session = statements
                .iter()
                .any(|s| crate::db::sql_utils::statement_alters_session_state(s));
            if alters_session {
                let raw_conn = sqlx::pool::PoolConnection::detach(conn);
                let _ = sqlx::Connection::close(raw_conn).await;
            }

            result
        }
        .boxed()
    }

    fn cancel_query<'a>(&'a self, query_id: &'a str) -> BoxFuture<'a, Result<bool, PyroError>> {
        async move {
            let flag = self.interrupt_flags.lock().await.get(query_id).cloned();
            Ok(flag
                .map(|flag| flag.store(true, Ordering::Relaxed))
                .is_some())
        }
        .boxed()
    }

    fn update_cell<'a>(
        &'a self,
        req: &'a CellUpdateRequest,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let query = cell_update_query(&SQLITE_DIALECT, req)?;
            self.execute_params(&query).await.map_err(|error| {
                PyroError::Database(crate::tr!(
                    "db.backend.cellUpdateErrorDetail",
                    error = error
                ))
            })?;
            Ok(())
        }
        .boxed()
    }

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let query = row_delete_query(&SQLITE_DIALECT, req)?;
            self.execute_params(&query).await.map_err(|error| {
                PyroError::Database(crate::tr!("common.db_mysql_backend__b1", error = error))
            })?;
            Ok(())
        }
        .boxed()
    }

    fn execute_transaction<'a>(
        &'a self,
        statements: &'a [String],
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<usize, PyroError>> {
        async move {
            if statements.is_empty() {
                return Ok(0);
            }
            let mut conn = self.acquire().await?;
            run_in_transaction::<Sqlite>(&mut conn, "BEGIN", statements).await
        }
        .boxed()
    }

    fn stream_rows<'a>(
        &'a self,
        sql: &'a str,
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<RowStream, EngineError>> {
        async move {
            let conn = self.pool.acquire().await.map_err(|error| {
                EngineError::from(error).with_context(&crate::tr!("common.db_mysql_backend___8"))
            })?;
            Ok(spawn_row_stream(conn, sql.to_string(), export_row))
        }
        .boxed()
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    fn begin_transaction(&self) -> BoxFuture<'_, Result<Box<dyn BackendTransaction>, EngineError>> {
        async move {
            let transaction = self.pool.begin().await?;
            Ok(Box::new(SqliteTransaction(transaction)) as Box<dyn BackendTransaction>)
        }
        .boxed()
    }

    fn execute_params<'a>(
        &'a self,
        query: &'a ParamQuery,
    ) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let result = bind_sql_params(sqlx::query(query.sql()), query.params())
                .execute(&self.pool)
                .await?;
            Ok(result.rows_affected())
        }
        .boxed()
    }

    /// Every SQLite table supports rollback; only its existence is checked.
    fn table_transactionality<'a>(
        &'a self,
        database: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<TableTransactionality, EngineError>> {
        async move {
            let schema = if database.trim().is_empty() {
                "main"
            } else {
                database
            };
            let catalog = SQLITE_DIALECT.qualify_table(Some(schema), "sqlite_master")?;
            let sql = format!("SELECT count(*) FROM {catalog} WHERE type = 'table' AND name = ?");
            let count: i64 = sqlx::query_scalar(&sql)
                .bind(table)
                .fetch_one(&self.pool)
                .await?;
            Ok(if count > 0 {
                TableTransactionality::Transactional
            } else {
                TableTransactionality::NotFound
            })
        }
        .boxed()
    }

    fn open_dedicated_session(
        &self,
    ) -> BoxFuture<'_, Result<Box<dyn crate::db::backend::PinnedSession>, PyroError>> {
        async move {
            let conn = self.acquire().await?;
            Ok(Box::new(SqliteDedicatedSession { conn: Some(conn) })
                as Box<dyn crate::db::backend::PinnedSession>)
        }
        .boxed()
    }

    fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        async move {
            self.pool.close().await;
        }
        .boxed()
    }
}

struct SqliteDedicatedSession {
    conn: Option<sqlx::pool::PoolConnection<Sqlite>>,
}

impl Drop for SqliteDedicatedSession {
    fn drop(&mut self) {
        if let Some(mut conn) = self.conn.take() {
            // If dropped without `release()` (e.g. task cancellation), close so
            // `PRAGMA foreign_keys = OFF` never leaks back into the pool.
            conn.close_on_drop();
        }
    }
}

impl crate::db::backend::PinnedSession for SqliteDedicatedSession {
    fn query<'a>(
        &'a mut self,
        sql: &'a str,
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let conn = self.conn.as_mut().ok_or_else(|| {
                PyroError::InvalidOperation(crate::tr!("common.db_backend___5").into())
            })?;
            run_query(conn, sql, Instant::now()).await
        }
        .boxed()
    }

    fn release(mut self: Box<Self>) -> BoxFuture<'static, ()> {
        async move {
            if let Some(mut conn) = self.conn.take() {
                let _ = sqlx::query("PRAGMA foreign_keys = ON")
                    .execute(&mut *conn)
                    .await;
            }
        }
        .boxed()
    }
}

struct SqliteTransaction(sqlx::Transaction<'static, Sqlite>);

impl BackendTransaction for SqliteTransaction {
    fn execute<'a>(&'a mut self, query: &'a ParamQuery) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let result = bind_sql_params(sqlx::query(query.sql()), query.params())
                .execute(&mut *self.0)
                .await?;
            Ok(result.rows_affected())
        }
        .boxed()
    }

    fn commit(self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        async move { Ok(self.0.commit().await?) }.boxed()
    }

    fn rollback(self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        async move { Ok(self.0.rollback().await?) }.boxed()
    }
}

async fn run_query(
    conn: &mut SqliteConnection,
    sql: &str,
    start: Instant,
) -> Result<QueryExecutionResult, PyroError> {
    if crate::db::safe_mode::contains_result_set(sql) {
        let stream = conn.fetch_many(sql);
        return collect_first_result_set::<Sqlite>(stream, row_to_json, start).await;
    }
    // Scripts run statement by statement and stop at the first error, like
    // the `sqlite3` shell with `.bail on`.
    let result = conn.execute(sql).await.map_err(|error| {
        PyroError::Database(crate::tr!("common.db_mysql_backend___22", error = error))
    })?;
    Ok(statement_result(result.rows_affected(), start))
}

async fn run_script_sqlite(
    conn: &mut SqliteConnection,
    statements: &[String],
    query_id: Option<&str>,
    stop_on_error: bool,
    start: Instant,
) -> Result<ScriptExecutionResult, PyroError> {
    let mut results = Vec::with_capacity(statements.len());
    let mut failed_idx = None;
    let mut overall_error = None;

    let progress = |done: usize| {
        crate::db::script_progress::report(
            query_id,
            done,
            statements.len(),
            start.elapsed().as_millis() as u64,
        )
    };
    progress(0);
    for (idx, sql) in statements.iter().enumerate() {
        let stmt_start = Instant::now();
        let res = if crate::db::safe_mode::contains_result_set(sql) {
            let stream = conn.fetch_many(sql.as_str());
            // Leaving a SQLite statement half-way only resets it.
            let can_stop = crate::db::sql_utils::only_reads(sql);
            collect_all_result_sets::<Sqlite>(stream, row_to_json, stmt_start, can_stop).await
        } else {
            conn.execute(sql.as_str())
                .await
                .map(|r| vec![statement_result(r.rows_affected(), stmt_start)])
                .map_err(|error| {
                    PyroError::Database(crate::tr!("common.db_mysql_backend___22", error = error))
                })
        };

        match res {
            Ok(query_results) => {
                if query_results.is_empty() {
                    results.push(ScriptStatementResult {
                        statement_index: idx,
                        sql: sql.clone(),
                        columns: vec![],
                        rows: vec![],
                        affected_rows: 0,
                        execution_time_ms: stmt_start.elapsed().as_millis() as u64,
                        message: crate::tr!("common.db_mysql_backend___20").into(),
                        warning: None,
                        is_result_set: false,
                        error: None,
                    });
                } else {
                    for qr in query_results {
                        results.push(ScriptStatementResult::from_query_result(
                            idx,
                            sql.clone(),
                            qr,
                        ));
                    }
                }
            }
            Err(err) => {
                let err_msg = err.to_string();
                let is_result = crate::db::safe_mode::contains_result_set(sql);
                results.push(ScriptStatementResult {
                    statement_index: idx,
                    sql: sql.clone(),
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 0,
                    execution_time_ms: stmt_start.elapsed().as_millis() as u64,
                    message: format!("Error: {err_msg}"),
                    warning: None,
                    is_result_set: is_result,
                    error: Some(err_msg.clone()),
                });
                failed_idx = Some(idx);
                overall_error = Some(err_msg);
                if stop_on_error {
                    break;
                }
            }
        }
        progress(idx + 1);
    }

    let total_time_ms = start.elapsed().as_millis() as u64;
    let success = overall_error.is_none();
    Ok(ScriptExecutionResult {
        statements: results,
        total_time_ms,
        success,
        error: overall_error,
        failed_statement_index: failed_idx,
    })
}
