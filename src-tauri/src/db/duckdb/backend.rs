//! DuckDB backend. The driver is synchronous, so every call runs on Tokio's
//! blocking threads. All the connections share one instance of DuckDB, which lets
//! the explorer read while a long query of the editor is running.

use ::duckdb::types::Value as Cell;
use ::duckdb::{Connection, InterruptHandle};
use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt};
use futures_util::FutureExt;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

use super::append::append_rows;
use super::connect::Database;
use super::read::{export_cells, for_each_row, typed_query};
use super::value::{error_text, first_word, quote_ident, quote_text, read_rows, skip_comments};
use crate::db::backend::{
    AppendRows, BackendTransaction, BackgroundSlotGuard, DatabaseBackend, EngineError,
    PinnedSession, RowStream, RowStreamItem, TableTransactionality, TransferRowStream,
};
use crate::db::dialect::{Dialect, DUCKDB_DIALECT};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::{
    CellUpdateRequest, DeleteRowRequest, PoolStats, QueryExecutionResult, ScriptExecutionResult,
    ScriptStatementResult,
};
use crate::db::param_query::{ParamQuery, SqlParam};
use crate::db::query::{max_rows, DEFAULT_MAX_INTERACTIVE_ROWS};
use crate::db::restore::split_sql_statements_for_engine;
use crate::db::row_filter::{cell_update_query, row_delete_query};
use crate::db::sql_utils::statement_alters_session_state;
use crate::db::sqlx_support::{result_set_message, statement_result};

const MAX_CONNECTIONS: usize = 8;
const BACKGROUND_SLOTS: usize = 2;
const ROW_STREAM_BUFFER: usize = 256;

/// Schema of a blank database name.
pub const MAIN_SCHEMA: &str = "main";

/// Statements that only change data or structure: what they return is a count.
const WRITING: [&str; 10] = [
    "CREATE", "DROP", "ALTER", "INSERT", "UPDATE", "DELETE", "MERGE", "TRUNCATE", "COPY", "COMMENT",
];
/// Statements that return nothing.
const SILENT: [&str; 20] = [
    "BEGIN",
    "START",
    "COMMIT",
    "END",
    "ROLLBACK",
    "ABORT",
    "SET",
    "RESET",
    "USE",
    "ATTACH",
    "DETACH",
    "INSTALL",
    "LOAD",
    "FORCE",
    "CHECKPOINT",
    "VACUUM",
    "ANALYZE",
    "EXPORT",
    "IMPORT",
    "PREPARE",
];

struct Shared {
    file_path: String,
    /// `None` once the session is closed, so the file is released.
    database: Mutex<Option<Arc<Database>>>,
    idle: Mutex<Vec<Idle>>,
    slots: Arc<Semaphore>,
    background: Arc<Semaphore>,
    /// Query id -> the connection that runs it.
    running: Mutex<HashMap<String, Arc<InterruptHandle>>>,
}

struct Idle {
    conn: Connection,
    schema: String,
}

#[derive(Clone)]
pub struct DuckDbBackend {
    shared: Arc<Shared>,
}

/// A connection in use. Dropping it rolls back an open transaction and returns the
/// connection, or closes it when a statement changed its session.
struct Lease {
    // Before `_database`: the connection must go first.
    conn: Option<Connection>,
    schema: String,
    reuse: bool,
    shared: Arc<Shared>,
    _database: Arc<Database>,
    _permit: OwnedSemaphorePermit,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Lease {
    fn conn(&self) -> &Connection {
        self.conn.as_ref().expect("DuckDB lease without connection")
    }

    /// Makes `database` the schema of names without one.
    fn enter(&mut self, database: Option<&str>) -> Result<(), PyroError> {
        let schema = database
            .map(str::trim)
            .filter(|schema| !schema.is_empty())
            .unwrap_or(MAIN_SCHEMA);
        if self.schema == schema {
            return Ok(());
        }
        let path = quote_text(&quote_ident(schema));
        self.conn()
            .execute_batch(&format!("SET schema = {path}"))
            .map_err(db_error)?;
        self.schema = schema.to_string();
        Ok(())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        // Fails when there is no transaction, which is the usual case.
        let _ = conn.execute_batch("ROLLBACK");
        let is_open = lock(&self.shared.database).is_some();
        if self.reuse && is_open {
            lock(&self.shared.idle).push(Idle {
                conn,
                schema: std::mem::take(&mut self.schema),
            });
        }
    }
}

fn db_error(error: ::duckdb::Error) -> PyroError {
    PyroError::Database(error_text(error))
}

/// Keeps the kind DuckDB writes before its message (`Constraint Error: …`).
fn engine_error(error: PyroError) -> EngineError {
    let message = error.to_string();
    let mut engine = EngineError::new(message.clone());
    if let Some((kind, detail)) = message.split_once(" Error: ") {
        engine.code = kind.rsplit(": ").next().map(str::to_string);
        engine.server_message = Some(detail.trim().to_string());
    }
    engine
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, PyroError> + Send + 'static,
) -> Result<T, PyroError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| PyroError::Database(error.to_string()))?
}

fn closed() -> PyroError {
    PyroError::Connection(crate::tr!("db.duckdb.closed"))
}

impl DuckDbBackend {
    pub fn new(database: Arc<Database>, file_path: String) -> Self {
        Self {
            shared: Arc::new(Shared {
                file_path,
                database: Mutex::new(Some(database)),
                idle: Mutex::default(),
                slots: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
                background: Arc::new(Semaphore::new(BACKGROUND_SLOTS)),
                running: Mutex::default(),
            }),
        }
    }

    pub fn file_path(&self) -> &str {
        &self.shared.file_path
    }

    async fn acquire(&self, database: Option<&str>) -> Result<Lease, PyroError> {
        let permit = Arc::clone(&self.shared.slots)
            .acquire_owned()
            .await
            .map_err(|_| closed())?;
        let shared = Arc::clone(&self.shared);
        let schema = database.map(str::to_string);
        blocking(move || {
            let instance = lock(&shared.database).clone().ok_or_else(closed)?;
            let idle = lock(&shared.idle).pop();
            let Idle { conn, schema: at } = match idle {
                Some(idle) => idle,
                None => Idle {
                    conn: instance.connection().map_err(db_error)?,
                    schema: MAIN_SCHEMA.to_string(),
                },
            };
            let mut lease = Lease {
                conn: Some(conn),
                schema: at,
                reuse: true,
                shared,
                _database: instance,
                _permit: permit,
            };
            lease.enter(schema.as_deref())?;
            Ok(lease)
        })
        .await
    }

    /// Runs `work` on a connection that `cancel_query(query_id)` can stop.
    async fn with_lease<T: Send + 'static>(
        &self,
        database: Option<&str>,
        query_id: Option<&str>,
        work: impl FnOnce(&mut Lease) -> Result<T, PyroError> + Send + 'static,
    ) -> Result<T, PyroError> {
        let mut lease = self.acquire(database).await?;
        if let Some(query_id) = query_id {
            lock(&self.shared.running)
                .insert(query_id.to_string(), lease.conn().interrupt_handle());
        }
        let result = blocking(move || work(&mut lease)).await;
        if let Some(query_id) = query_id {
            lock(&self.shared.running).remove(query_id);
        }
        result
    }

    /// `schema` matters to the triggers of the table, which look for the tables they
    /// write to in the current one.
    async fn edit_single_row(&self, schema: &str, query: ParamQuery) -> Result<(), PyroError> {
        self.with_lease(Some(schema), None, move |lease| {
            lease.conn().execute_batch("BEGIN").map_err(db_error)?;
            match execute_bound(lease, &query)? {
                1 => lease.conn().execute_batch("COMMIT").map_err(db_error),
                // Rolled back with the lease.
                0 => Err(PyroError::Database(crate::tr!(
                    "common.db_postgres_backend___6"
                ))),
                n => Err(PyroError::Database(crate::tr!(
                    "common.db_postgres_backend___7",
                    n = n
                ))),
            }
        })
        .await
    }

    /// Copies the whole database, with its views and sequences, to a new file.
    pub async fn copy_to_file(&self, target: &str) -> Result<(), PyroError> {
        let target = std::path::PathBuf::from(target.trim());
        self.with_lease(None, None, move |lease| {
            // The copy may leave the connection in the other database.
            lease.reuse = false;
            super::copy::copy_database(lease.conn(), &target).map_err(db_error)
        })
        .await
    }
}

fn bind(param: &SqlParam) -> Cell {
    match param {
        SqlParam::Null => Cell::Null,
        SqlParam::Bool(flag) => Cell::Boolean(*flag),
        SqlParam::Int(number) => Cell::BigInt(*number),
        SqlParam::UInt(number) => Cell::UBigInt(*number),
        SqlParam::Float(number) => Cell::Double(*number),
        SqlParam::Text(text) => Cell::Text(text.clone()),
        SqlParam::Binary(bytes) => Cell::Blob(bytes.clone()),
    }
}

fn execute_bound(lease: &Lease, query: &ParamQuery) -> Result<u64, PyroError> {
    lease
        .conn()
        .execute(
            query.sql(),
            ::duckdb::params_from_iter(query.params().iter().map(bind)),
        )
        .map(|affected| affected as u64)
        .map_err(db_error)
}

fn is_update(sql: &str) -> bool {
    skip_comments(sql)
        .get(..6)
        .is_some_and(|word| word.eq_ignore_ascii_case("UPDATE"))
}

/// Why DuckDB refused to update a row that others reference: some columns are changed
/// by deleting the row and writing it again.
fn refused_update(detail: &str) -> Option<String> {
    detail
        .contains("is still referenced by a foreign key")
        .then(|| crate::tr!("db.duckdb.updateReferenced", error = detail))
}

/// Statements of a text, without the ones that are only comments.
fn split(sql: &str) -> Vec<String> {
    split_sql_statements_for_engine(sql, DbEngine::DuckDb)
        .into_iter()
        .map(|sql| sql.trim().trim_end_matches(';').to_string())
        .filter(|sql| !skip_comments(sql).is_empty())
        .collect()
}

/// Runs a text that may hold several statements: it stops at the first error and
/// shows the first result set, as the other engines do.
fn run_text(lease: &mut Lease, sql: &str, limit: usize) -> Result<QueryExecutionResult, PyroError> {
    let start = Instant::now();
    let mut shown: Option<QueryExecutionResult> = None;
    for statement in split(sql) {
        let result = run_statement(lease, &statement, limit)?;
        if shown.as_ref().is_none_or(|shown| shown.columns.is_empty()) {
            shown = Some(result);
        }
    }
    Ok(shown.unwrap_or_else(|| statement_result(0, start)))
}

fn run_statement(
    lease: &mut Lease,
    sql: &str,
    limit: usize,
) -> Result<QueryExecutionResult, PyroError> {
    let start = Instant::now();
    if statement_alters_session_state(sql) {
        lease.reuse = false;
        // It may be `SET schema` or `USE`: the next `enter` cannot trust the name.
        lease.schema.clear();
    }
    let conn = lease.conn();
    let word = first_word(sql).0;
    if SILENT.contains(&word.as_str()) {
        conn.execute_batch(sql).map_err(db_error)?;
        return Ok(statement_result(0, start));
    }
    let returns_rows = crate::db::safe_mode::contains_result_set(sql);
    if WRITING.contains(&word.as_str()) && !returns_rows || word == "WITH" && !returns_rows {
        let affected = conn.execute(sql, []).map_err(db_error)?;
        return Ok(statement_result(affected as u64, start));
    }
    // One row more than the limit tells whether there were more.
    let (columns, mut rows) =
        match typed_query(conn, sql, Some(limit.saturating_add(1))).map_err(PyroError::Database)? {
            Some(query) => {
                let mut rows = Vec::new();
                for_each_row(conn, &query, |row| {
                    rows.push(row);
                    true
                })
                .map_err(PyroError::Database)?;
                (query.columns, rows)
            }
            None => read_rows(conn, sql).map_err(db_error)?,
        };
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    let elapsed = start.elapsed().as_millis() as u64;
    let count = rows.len() as u64;
    Ok(QueryExecutionResult {
        message: result_set_message(count, elapsed, truncated),
        columns,
        rows,
        affected_rows: count,
        execution_time_ms: elapsed,
        warning: None,
    })
}

fn run_script(
    lease: &mut Lease,
    statements: &[String],
    query_id: Option<&str>,
    stop_on_error: bool,
) -> ScriptExecutionResult {
    let start = Instant::now();
    let mut results = Vec::with_capacity(statements.len());
    let mut failed_statement_index = None;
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
    for (index, sql) in statements.iter().enumerate() {
        let statement_start = Instant::now();
        match run_text(lease, sql, DEFAULT_MAX_INTERACTIVE_ROWS) {
            Ok(result) => results.push(ScriptStatementResult::from_query_result(
                index,
                sql.clone(),
                result,
            )),
            Err(error) => {
                let message = error.to_string();
                results.push(ScriptStatementResult {
                    statement_index: index,
                    sql: sql.clone(),
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 0,
                    execution_time_ms: statement_start.elapsed().as_millis() as u64,
                    message: format!("Error: {message}"),
                    warning: None,
                    is_result_set: crate::db::safe_mode::contains_result_set(sql),
                    error: Some(message.clone()),
                });
                failed_statement_index = Some(index);
                overall_error = Some(message);
                if stop_on_error {
                    break;
                }
            }
        }
        progress(index + 1);
    }
    ScriptExecutionResult {
        statements: results,
        total_time_ms: start.elapsed().as_millis() as u64,
        success: overall_error.is_none(),
        error: overall_error,
        failed_statement_index,
    }
}

impl DatabaseBackend for DuckDbBackend {
    fn engine(&self) -> DbEngine {
        DbEngine::DuckDb
    }

    fn explain_plan<'a>(
        &'a self,
        sql: &'a str,
    ) -> BoxFuture<'a, Result<(Option<String>, Option<String>), PyroError>> {
        async move {
            let sql = sql.trim().trim_end_matches(';').to_string();
            self.with_lease(None, None, move |lease| {
                let (_, rows) =
                    read_rows(lease.conn(), &format!("EXPLAIN {sql}")).map_err(db_error)?;
                let plan = rows
                    .iter()
                    .filter_map(|row| row.get(1)?.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok((Some(plan), None))
            })
            .await
        }
        .boxed()
    }

    fn execute_query<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        self.execute_query_cancellable(sql, database, None)
    }

    fn execute_query_cancellable<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
        query_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let limit = max_rows();
            let sql = sql.to_string();
            self.with_lease(database, query_id, move |lease| {
                run_text(lease, &sql, limit)
            })
            .await
        }
        .boxed()
    }

    /// One connection runs the whole batch, so transactions span its statements.
    fn execute_batch<'a>(
        &'a self,
        queries: &'a [&'a str],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<QueryExecutionResult>, PyroError>> {
        async move {
            let queries: Vec<String> = queries.iter().map(|sql| (*sql).to_string()).collect();
            self.with_lease(database, None, move |lease| {
                queries
                    .iter()
                    .map(|sql| run_text(lease, sql, DEFAULT_MAX_INTERACTIVE_ROWS))
                    .collect()
            })
            .await
        }
        .boxed()
    }

    fn execute_script<'a>(
        &'a self,
        statements: &'a [String],
        database: Option<&'a str>,
        query_id: Option<&'a str>,
        stop_on_error: bool,
    ) -> BoxFuture<'a, Result<ScriptExecutionResult, PyroError>> {
        async move {
            let statements = statements.to_vec();
            let id = query_id.map(str::to_string);
            self.with_lease(database, query_id, move |lease| {
                Ok(run_script(lease, &statements, id.as_deref(), stop_on_error))
            })
            .await
        }
        .boxed()
    }

    fn cancel_query<'a>(&'a self, query_id: &'a str) -> BoxFuture<'a, Result<bool, PyroError>> {
        async move {
            let handle = lock(&self.shared.running).get(query_id).cloned();
            Ok(handle.map(|handle| handle.interrupt()).is_some())
        }
        .boxed()
    }

    fn update_cell<'a>(
        &'a self,
        req: &'a CellUpdateRequest,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let query = cell_update_query(&DUCKDB_DIALECT, req)?;
            self.edit_single_row(&req.database, query)
                .await
                .map_err(|error| {
                    let detail = error.to_string();
                    PyroError::Database(refused_update(&detail).unwrap_or_else(|| {
                        crate::tr!("db.backend.cellUpdateErrorDetail", error = detail)
                    }))
                })
        }
        .boxed()
    }

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let query = row_delete_query(&DUCKDB_DIALECT, req)?;
            self.edit_single_row(&req.database, query)
                .await
                .map_err(|error| {
                    PyroError::Database(crate::tr!("common.db_mysql_backend__b1", error = error))
                })
        }
        .boxed()
    }

    fn execute_transaction<'a>(
        &'a self,
        statements: &'a [String],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<usize, PyroError>> {
        async move {
            if statements.is_empty() {
                return Ok(0);
            }
            let statements = statements.to_vec();
            self.with_lease(database, None, move |lease| {
                lease.conn().execute_batch("BEGIN").map_err(db_error)?;
                for (index, sql) in statements.iter().enumerate() {
                    // On failure the lease rolls everything back.
                    run_text(lease, sql, 0).map_err(|error| {
                        let detail = error.to_string();
                        let explained = is_update(sql).then(|| refused_update(&detail)).flatten();
                        PyroError::Database(crate::tr!(
                            "db.firebird.backend.__7",
                            v0 = index + 1,
                            error = explained.unwrap_or(detail)
                        ))
                    })?;
                }
                lease.conn().execute_batch("COMMIT").map_err(db_error)?;
                Ok(statements.len())
            })
            .await
        }
        .boxed()
    }

    fn stream_rows<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<RowStream, EngineError>> {
        async move {
            let lease = self.acquire(database).await.map_err(engine_error)?;
            let (sender, receiver) = mpsc::channel(ROW_STREAM_BUFFER);
            let sql = sql.to_string();
            tokio::task::spawn_blocking(move || {
                read_all(
                    &lease,
                    &sql,
                    |columns| {
                        sender
                            .blocking_send(Ok(RowStreamItem::Columns(columns)))
                            .is_ok()
                    },
                    |row| {
                        sender
                            .blocking_send(Ok(RowStreamItem::Row(export_cells(&row))))
                            .is_ok()
                    },
                )
                .unwrap_or_else(|error| {
                    let _ = sender
                        .blocking_send(Err(engine_error(error)
                            .with_context(&crate::tr!("common.db_sqlx_support___5"))));
                });
            });
            Ok(receiver_stream(receiver).boxed())
        }
        .boxed()
    }

    fn appends_rows(&self) -> bool {
        true
    }

    fn append_rows<'a>(
        &'a self,
        database: Option<&'a str>,
        rows: AppendRows,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        self.with_lease(database, None, move |lease| append_rows(lease.conn(), rows))
            .boxed()
    }

    fn stream_transfer_rows<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<TransferRowStream, EngineError>> {
        async move {
            let lease = self.acquire(database).await.map_err(engine_error)?;
            let (sender, receiver) = mpsc::channel(ROW_STREAM_BUFFER);
            let sql = sql.to_string();
            tokio::task::spawn_blocking(move || {
                read_all(
                    &lease,
                    &sql,
                    |_| true,
                    |row| sender.blocking_send(Ok(row)).is_ok(),
                )
                .unwrap_or_else(|error| {
                    let _ = sender.blocking_send(Err(engine_error(error)));
                });
            });
            Ok(receiver_stream(receiver).boxed())
        }
        .boxed()
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    fn begin_transaction(&self) -> BoxFuture<'_, Result<Box<dyn BackendTransaction>, EngineError>> {
        async move {
            let lease = self.acquire(None).await.map_err(engine_error)?;
            lease
                .conn()
                .execute_batch("BEGIN")
                .map_err(|error| engine_error(db_error(error)))?;
            Ok(Box::new(DuckDbTransaction { lease: Some(lease) }) as Box<dyn BackendTransaction>)
        }
        .boxed()
    }

    fn execute_params<'a>(
        &'a self,
        query: &'a ParamQuery,
    ) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let query = query.clone();
            self.with_lease(None, None, move |lease| execute_bound(lease, &query))
                .await
                .map_err(engine_error)
        }
        .boxed()
    }

    /// Every table supports rollback; only its existence is checked.
    fn table_transactionality<'a>(
        &'a self,
        database: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<TableTransactionality, EngineError>> {
        async move {
            let sql = format!(
                "SELECT count(*) FROM duckdb_tables() WHERE database_name = current_database() \
                 AND schema_name = {} AND table_name = {}",
                DUCKDB_DIALECT.string_literal(schema_or_main(database)),
                DUCKDB_DIALECT.string_literal(table)
            );
            let result = self.execute_query(&sql, None).await.map_err(engine_error)?;
            let count = result
                .rows
                .first()
                .and_then(|row| row.first())
                .and_then(Value::as_i64);
            Ok(if count.unwrap_or(0) > 0 {
                TableTransactionality::Transactional
            } else {
                TableTransactionality::NotFound
            })
        }
        .boxed()
    }

    /// Manual commit: the tab works inside a transaction that is opened again after
    /// each `COMMIT` or `ROLLBACK`.
    fn open_pinned_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move { self.session(SessionMode::Manual).await }.boxed()
    }

    /// Its transaction sees the database as it was when it started.
    fn open_snapshot_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move { self.session(SessionMode::Snapshot).await }.boxed()
    }

    fn open_dedicated_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move { self.session(SessionMode::Autocommit).await }.boxed()
    }

    fn acquire_background_slot(&self) -> BoxFuture<'_, Result<BackgroundSlotGuard, PyroError>> {
        async move {
            let permit = Arc::clone(&self.shared.background)
                .acquire_owned()
                .await
                .map_err(|_| closed())?;
            Ok(BackgroundSlotGuard::from_permit(permit))
        }
        .boxed()
    }

    fn pool_stats(&self) -> Option<PoolStats> {
        let idle = lock(&self.shared.idle).len();
        let busy = MAX_CONNECTIONS - self.shared.slots.available_permits();
        Some(PoolStats {
            size: (idle + busy) as u32,
            idle,
            max_connections: MAX_CONNECTIONS as u32,
            max_background_slots: BACKGROUND_SLOTS,
            available_background_slots: self.shared.background.available_permits(),
        })
    }

    /// Stops what is running and releases the file.
    fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        async move {
            self.shared.slots.close();
            self.shared.background.close();
            let database = lock(&self.shared.database).take();
            for handle in lock(&self.shared.running).values() {
                handle.interrupt();
            }
            let idle = std::mem::take(&mut *lock(&self.shared.idle));
            // Closing writes the pending changes to the file.
            let _ = tokio::task::spawn_blocking(move || {
                drop(idle);
                drop(database);
            })
            .await;
        }
        .boxed()
    }
}

pub fn schema_or_main(database: &str) -> &str {
    match database.trim() {
        "" => MAIN_SCHEMA,
        schema => schema,
    }
}

fn read_all(
    lease: &Lease,
    sql: &str,
    on_columns: impl FnOnce(Vec<String>) -> bool,
    mut on_row: impl FnMut(Vec<Value>) -> bool,
) -> Result<(), PyroError> {
    let sql = sql.trim().trim_end_matches(';');
    match typed_query(lease.conn(), sql, None).map_err(PyroError::Database)? {
        Some(query) => {
            if on_columns(query.columns.clone()) {
                for_each_row(lease.conn(), &query, on_row).map_err(PyroError::Database)?;
            }
        }
        None => {
            let (columns, rows) = read_rows(lease.conn(), sql).map_err(db_error)?;
            let _ = on_columns(columns) && rows.into_iter().all(&mut on_row);
        }
    }
    Ok(())
}

fn receiver_stream<T: Send + 'static>(
    receiver: mpsc::Receiver<T>,
) -> impl futures_util::Stream<Item = T> + Send {
    stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|item| (item, receiver))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionMode {
    Autocommit,
    Manual,
    Snapshot,
}

struct DuckDbSession {
    lease: Option<Lease>,
    mode: SessionMode,
}

impl DuckDbBackend {
    async fn session(&self, mode: SessionMode) -> Result<Box<dyn PinnedSession>, PyroError> {
        let mut lease = self.acquire(None).await?;
        lease.reuse = false;
        if mode != SessionMode::Autocommit {
            let begin = if mode == SessionMode::Snapshot {
                // DuckDB takes the snapshot with the first read, not with BEGIN.
                "BEGIN TRANSACTION READ ONLY; SELECT count(*) FROM duckdb_tables()"
            } else {
                "BEGIN"
            };
            lease.conn().execute_batch(begin).map_err(db_error)?;
        }
        Ok(Box::new(DuckDbSession {
            lease: Some(lease),
            mode,
        }))
    }
}

impl PinnedSession for DuckDbSession {
    fn query<'a>(
        &'a mut self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let mut lease = self
                .lease
                .take()
                .ok_or_else(|| PyroError::InvalidOperation(crate::tr!("common.db_backend___5")))?;
            let sql = sql.to_string();
            let database = database.map(str::to_string);
            let is_manual = self.mode == SessionMode::Manual;
            let (lease, result) = blocking(move || {
                // Without a name the session stays where the user left it.
                let result = match database.as_deref() {
                    Some(database) => lease.enter(Some(database)),
                    None => Ok(()),
                }
                .and_then(|()| run_text(&mut lease, &sql, DEFAULT_MAX_INTERACTIVE_ROWS));
                if is_manual {
                    // Fails while the transaction is still open.
                    let _ = lease.conn().execute_batch("BEGIN");
                }
                Ok((lease, result))
            })
            .await?;
            self.lease = Some(lease);
            result
        }
        .boxed()
    }

    fn release(mut self: Box<Self>) -> BoxFuture<'static, ()> {
        let lease = self.lease.take();
        async move { drop(lease) }.boxed()
    }
}

struct DuckDbTransaction {
    lease: Option<Lease>,
}

impl DuckDbTransaction {
    async fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&Lease) -> Result<T, PyroError> + Send + 'static,
    ) -> Result<T, EngineError> {
        let lease = self.lease.take().ok_or_else(|| engine_error(closed()))?;
        let (lease, result) = blocking(move || {
            let result = work(&lease);
            Ok((lease, result))
        })
        .await
        .map_err(engine_error)?;
        self.lease = Some(lease);
        result.map_err(engine_error)
    }
}

impl BackendTransaction for DuckDbTransaction {
    fn execute<'a>(&'a mut self, query: &'a ParamQuery) -> BoxFuture<'a, Result<u64, EngineError>> {
        let query = query.clone();
        async move { self.run(move |lease| execute_bound(lease, &query)).await }.boxed()
    }

    fn commit(mut self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        async move {
            self.run(|lease| lease.conn().execute_batch("COMMIT").map_err(db_error))
                .await
        }
        .boxed()
    }

    fn rollback(mut self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        async move {
            self.run(|lease| lease.conn().execute_batch("ROLLBACK").map_err(db_error))
                .await
        }
        .boxed()
    }
}
