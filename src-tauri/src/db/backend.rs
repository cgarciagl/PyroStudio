use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use futures_util::{FutureExt, StreamExt};
use std::fmt;

use super::engine::DbEngine;
use super::error::PyroError;
use super::models::{
    CellUpdateRequest, DeleteRowRequest, QueryExecutionResult, ScriptExecutionResult,
    ScriptStatementResult,
};
use super::param_query::ParamQuery;
use super::row_filter::{
    delete_row_conditions, literal_row_filter, target_database, update_row_conditions,
};
use super::tunnel::TunnelClient;

pub use super::mysql::DirectBackend;

/// Rows for `DatabaseBackend::append_rows`, as the text the engine reads.
pub struct AppendRows {
    /// Qualified and quoted.
    pub table: String,
    /// Quoted names.
    pub columns: Vec<String>,
    /// Columns whose text is the hexadecimal form of bytes.
    pub binary: Vec<bool>,
    pub rows: Vec<Vec<Option<String>>>,
}

fn unsupported_append() -> PyroError {
    PyroError::Database("This engine does not append rows".into())
}

/// Unified abstraction for executing database operations.
/// Shields higher-level services from the engine (MariaDB/MySQL, SQLite) and
/// from the transport (Direct TCP pool vs HTTP tunnel).
pub trait DatabaseBackend: Send + Sync {
    /// Engine that runs the statements, which selects the dialect and the
    /// schema introspector.
    fn engine(&self) -> DbEngine;

    /// Returns the native estimated execution plan without running the user query.
    /// Engines without a native, non-executing plan API keep the default error.
    fn explain_plan<'a>(
        &'a self,
        _sql: &'a str,
    ) -> BoxFuture<'a, Result<(Option<String>, Option<String>), PyroError>> {
        async move {
            Err(PyroError::InvalidOperation(
                crate::tr!("db.backend.__1").into(),
            ))
        }
        .boxed()
    }

    fn execute_query<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>>;

    fn execute_query_cancellable<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
        _query_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        self.execute_query(sql, database)
    }

    fn execute_batch<'a>(
        &'a self,
        queries: &'a [&'a str],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<QueryExecutionResult>, PyroError>> {
        async move {
            let mut results = Vec::with_capacity(queries.len());
            for sql in queries {
                results.push(self.execute_query(sql, database).await?);
            }
            Ok(results)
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
            let start = std::time::Instant::now();
            let mut results = Vec::with_capacity(statements.len());
            let mut failed_idx = None;
            let mut overall_error = None;

            for (idx, sql) in statements.iter().enumerate() {
                let stmt_start = std::time::Instant::now();
                match self
                    .execute_query_cancellable(sql, database, query_id)
                    .await
                {
                    Ok(res) => {
                        results.push(ScriptStatementResult::from_query_result(
                            idx,
                            sql.clone(),
                            res,
                        ));
                    }
                    Err(err) => {
                        let err_msg = err.to_string();
                        let is_result = crate::db::safe_mode::returns_result_set(sql);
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
        .boxed()
    }

    fn cancel_query<'a>(&'a self, _query_id: &'a str) -> BoxFuture<'a, Result<bool, PyroError>> {
        async move { Ok(false) }.boxed()
    }

    fn update_cell<'a>(
        &'a self,
        req: &'a CellUpdateRequest,
    ) -> BoxFuture<'a, Result<(), PyroError>>;

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>>;

    fn execute_transaction<'a>(
        &'a self,
        statements: &'a [String],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<usize, PyroError>>;

    /// Streams every row of `sql` without the interactive row limit (bulk export).
    /// The default materializes the result first; engines with a native cursor
    /// should override it.
    fn stream_rows<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<RowStream, EngineError>> {
        async move {
            let result = self.execute_query(sql, database).await?;
            Ok(rows_from_result(result))
        }
        .boxed()
    }

    /// Streams unmodified JSON rows for data migration. Unlike `stream_rows`,
    /// this contract never converts values to spreadsheet-oriented cells.
    /// The default implementation materializes rows; cursor-capable engines
    /// should override it to provide bounded-memory reads.
    fn stream_transfer_rows<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<TransferRowStream, EngineError>> {
        async move {
            let result = self.execute_query(sql, database).await?;
            Ok(transfer_rows_from_result(result))
        }
        .boxed()
    }

    /// Whether rows can be loaded with `append_rows`, faster than with `INSERT` text.
    fn appends_rows(&self) -> bool {
        false
    }

    /// Adds many rows to a table at once, all or none.
    fn append_rows<'a>(
        &'a self,
        _database: Option<&'a str>,
        _rows: AppendRows,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        async { Err(unsupported_append()) }.boxed()
    }

    /// Whether the backend supports bound parameters and real transactions
    /// with rollback (`execute_params` and `begin_transaction`).
    fn supports_transactions(&self) -> bool {
        false
    }

    fn begin_transaction(&self) -> BoxFuture<'_, Result<Box<dyn BackendTransaction>, EngineError>> {
        async move { Err(transactions_unsupported()) }.boxed()
    }

    fn execute_params<'a>(
        &'a self,
        _query: &'a ParamQuery,
    ) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move { Err(transactions_unsupported()) }.boxed()
    }

    /// Reports whether writes to `table` can be rolled back.
    fn table_transactionality<'a>(
        &'a self,
        _database: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<TableTransactionality, EngineError>> {
        async move { Err(transactions_unsupported()) }.boxed()
    }

    /// Reserves a connection for manual-commit mode. Only engines whose pool
    /// can spare a connection support it.
    fn open_pinned_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            Err(PyroError::InvalidOperation(
                crate::tr!("db.backend.__2").into(),
            ))
        }
        .boxed()
    }

    /// Reserves a dedicated connection running inside a consistent snapshot transaction
    /// (`SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ; START TRANSACTION WITH CONSISTENT SNAPSHOT`).
    /// Used by SQL dump / backup to ensure consistent read views across all dumped tables.
    fn open_snapshot_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            Err(PyroError::InvalidOperation(
                crate::tr!("db.backend.__3").into(),
            ))
        }
        .boxed()
    }

    /// Reserves a dedicated connection running in normal autocommit mode so
    /// session-level settings (such as `FOREIGN_KEY_CHECKS = 0` or `PRAGMA foreign_keys = OFF`)
    /// persist across all statements of a restore or transfer without leaking
    /// back into the shared pool.
    fn open_dedicated_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            Err(PyroError::InvalidOperation(
                crate::tr!("db.backend.__4").into(),
            ))
        }
        .boxed()
    }

    /// Acquires a slot for a long-running background task (export, dump, backup, data comparison).
    /// Ensures that heavy background operations never saturate the interactive connection pool.
    fn acquire_background_slot(&self) -> BoxFuture<'_, Result<BackgroundSlotGuard, PyroError>> {
        async move { Ok(BackgroundSlotGuard::empty()) }.boxed()
    }

    /// Returns connection pool statistics if supported by the underlying transport.
    fn pool_stats(&self) -> Option<super::models::PoolStats> {
        None
    }

    fn close<'a>(&'a self) -> BoxFuture<'a, ()>;
}

/// Connection reserved for one editor tab in manual-commit mode
/// (`autocommit = 0`). Statements run on it in order; `release` rolls back
/// anything uncommitted and restores autocommit before the connection goes
/// back to the pool.
pub trait PinnedSession: Send {
    fn query<'a>(
        &'a mut self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>>;

    /// SSH tunnel the connection goes through, to know if it died with it.
    fn tunnel_mark(&self) -> Option<&super::ssh_link::TunnelMark> {
        None
    }

    fn release(self: Box<Self>) -> BoxFuture<'static, ()>;
}

/// Adapts a [`PinnedSession`] as a [`DatabaseBackend`] so multi-statement
/// workflows (SQL restore, directory restore, data transfer) can keep
/// session-scoped settings like `FOREIGN_KEY_CHECKS = 0` on one connection.
pub struct DedicatedSessionBackend<'a> {
    inner: &'a dyn DatabaseBackend,
    session: tokio::sync::Mutex<Option<Box<dyn PinnedSession>>>,
}

impl<'a> DedicatedSessionBackend<'a> {
    pub fn new(inner: &'a dyn DatabaseBackend, session: Box<dyn PinnedSession>) -> Self {
        Self {
            inner,
            session: tokio::sync::Mutex::new(Some(session)),
        }
    }

    pub async fn release(self) {
        if let Some(session) = self.session.into_inner() {
            session.release().await;
        }
    }
}

impl<'a> DatabaseBackend for DedicatedSessionBackend<'a> {
    fn engine(&self) -> DbEngine {
        self.inner.engine()
    }

    fn explain_plan<'b>(
        &'b self,
        sql: &'b str,
    ) -> BoxFuture<'b, Result<(Option<String>, Option<String>), PyroError>> {
        self.inner.explain_plan(sql)
    }

    fn execute_query<'b>(
        &'b self,
        sql: &'b str,
        database: Option<&'b str>,
    ) -> BoxFuture<'b, Result<QueryExecutionResult, PyroError>> {
        async move {
            let mut guard = self.session.lock().await;
            let session = guard.as_mut().ok_or_else(|| {
                PyroError::InvalidOperation(crate::tr!("common.db_backend___5").into())
            })?;
            session.query(sql, database).await
        }
        .boxed()
    }

    fn update_cell<'b>(
        &'b self,
        req: &'b CellUpdateRequest,
    ) -> BoxFuture<'b, Result<(), PyroError>> {
        self.inner.update_cell(req)
    }

    fn delete_row<'b>(&'b self, req: &'b DeleteRowRequest) -> BoxFuture<'b, Result<(), PyroError>> {
        self.inner.delete_row(req)
    }

    fn execute_transaction<'b>(
        &'b self,
        statements: &'b [String],
        database: Option<&'b str>,
    ) -> BoxFuture<'b, Result<usize, PyroError>> {
        self.inner.execute_transaction(statements, database)
    }

    fn supports_transactions(&self) -> bool {
        self.inner.supports_transactions()
    }

    fn begin_transaction(&self) -> BoxFuture<'_, Result<Box<dyn BackendTransaction>, EngineError>> {
        self.inner.begin_transaction()
    }

    fn execute_params<'b>(
        &'b self,
        query: &'b ParamQuery,
    ) -> BoxFuture<'b, Result<u64, EngineError>> {
        self.inner.execute_params(query)
    }

    fn table_transactionality<'b>(
        &'b self,
        database: &'b str,
        table: &'b str,
    ) -> BoxFuture<'b, Result<TableTransactionality, EngineError>> {
        self.inner.table_transactionality(database, table)
    }

    fn close<'b>(&'b self) -> BoxFuture<'b, ()> {
        async move {}.boxed()
    }
}

/// Open transaction on a dedicated connection. Dropping it without `commit`
/// rolls it back.
pub trait BackendTransaction: Send {
    fn execute<'a>(&'a mut self, query: &'a ParamQuery) -> BoxFuture<'a, Result<u64, EngineError>>;

    fn commit(self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>>;

    fn rollback(self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableTransactionality {
    Transactional,
    NonTransactional,
    NotFound,
}

/// Error reported by the engine or its driver. `message` is the text shown to
/// users; `code` and `server_message` keep the engine diagnostics so callers
/// can point at the offending column without parsing `message`.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineError {
    pub message: String,
    pub code: Option<String>,
    pub server_message: Option<String>,
}

impl EngineError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            server_message: None,
        }
    }

    /// Prefixes the message as `"{context}: {message}"`, keeping diagnostics.
    pub fn with_context(mut self, context: &str) -> Self {
        self.message = format!("{context}: {}", self.message);
        self
    }
}

impl From<sqlx::Error> for EngineError {
    fn from(error: sqlx::Error) -> Self {
        let database_error = error.as_database_error();
        Self {
            code: database_error
                .and_then(|database_error| database_error.code())
                .map(|code| code.into_owned()),
            server_message: database_error
                .map(|database_error| database_error.message().to_string()),
            message: error.to_string(),
        }
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<PyroError> for EngineError {
    fn from(error: PyroError) -> Self {
        Self::new(error.to_string())
    }
}

fn transactions_unsupported() -> EngineError {
    EngineError::new(&crate::tr!("db.backend.__6"))
}

/// Cell already converted to the representation a spreadsheet needs.
#[derive(Debug, Clone, PartialEq)]
pub enum ExportCell {
    Blank,
    Bool(bool),
    Number(f64),
    /// `autosize` marks text that should widen its column.
    Text {
        value: String,
        autosize: bool,
    },
}

impl ExportCell {
    /// Largest integer magnitude a spreadsheet stores without losing precision
    /// (15 significant digits); bigger values are exported as text.
    pub const EXACT_INTEGER_LIMIT: u64 = 999_999_999_999_999;

    pub fn integer(value: i64) -> Self {
        if value.unsigned_abs() <= Self::EXACT_INTEGER_LIMIT {
            Self::Number(value as f64)
        } else {
            Self::unsized_text(value.to_string())
        }
    }

    pub fn unsigned(value: u64) -> Self {
        if value <= Self::EXACT_INTEGER_LIMIT {
            Self::Number(value as f64)
        } else {
            Self::unsized_text(value.to_string())
        }
    }

    pub fn unsized_text(value: String) -> Self {
        Self::Text {
            value,
            autosize: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RowStreamItem {
    /// Column names, sent once before the first row.
    Columns(Vec<String>),
    Row(Vec<ExportCell>),
}

pub type RowStream = BoxStream<'static, Result<RowStreamItem, EngineError>>;

/// A row stream for data migration that preserves the backend's JSON values.
pub type TransferRowStream = BoxStream<'static, Result<Vec<serde_json::Value>, EngineError>>;

pub fn transfer_rows_from_result(result: QueryExecutionResult) -> TransferRowStream {
    stream::iter(result.rows.into_iter().map(Ok)).boxed()
}

/// Adapts an already materialized result to a row stream. Columns are always
/// announced, even when there are no rows.
pub fn rows_from_result(result: QueryExecutionResult) -> RowStream {
    let columns = RowStreamItem::Columns(result.columns);
    let rows = result
        .rows
        .into_iter()
        .map(|row| RowStreamItem::Row(row.iter().map(json_export_cell).collect()));
    stream::iter(std::iter::once(columns).chain(rows).map(Ok)).boxed()
}

/// Guard for a background execution permit (export, dump, backup, data comparison).
/// Ensures that long-running or bulk streaming operations do not exhaust
/// interactive connection slots in the pool.
pub struct BackgroundSlotGuard {
    _permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl BackgroundSlotGuard {
    pub fn empty() -> Self {
        Self { _permit: None }
    }

    pub fn from_permit(permit: tokio::sync::OwnedSemaphorePermit) -> Self {
        Self {
            _permit: Some(permit),
        }
    }
}

/// Wraps any stream and retains a BackgroundSlotGuard until the stream
/// is either completely consumed or dropped.
pub struct GuardedStream<S> {
    stream: S,
    _guard: BackgroundSlotGuard,
}

impl<S: futures_util::Stream + Unpin> futures_util::Stream for GuardedStream<S> {
    type Item = S::Item;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.stream).poll_next(cx)
    }
}

pub fn attach_slot_to_stream(stream: RowStream, guard: BackgroundSlotGuard) -> RowStream {
    GuardedStream {
        stream,
        _guard: guard,
    }
    .boxed()
}

pub fn json_export_cell(value: &serde_json::Value) -> ExportCell {
    match value {
        serde_json::Value::Null => ExportCell::Blank,
        serde_json::Value::Bool(flag) => ExportCell::Bool(*flag),
        serde_json::Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                ExportCell::integer(integer)
            } else if let Some(unsigned) = number.as_u64() {
                ExportCell::unsigned(unsigned)
            } else {
                number
                    .as_f64()
                    .map(ExportCell::Number)
                    .unwrap_or_else(|| ExportCell::Text {
                        value: number.to_string(),
                        autosize: false,
                    })
            }
        }
        serde_json::Value::String(text) => ExportCell::Text {
            value: text.clone(),
            autosize: true,
        },
        other => ExportCell::Text {
            value: other.to_string(),
            autosize: false,
        },
    }
}

/// HTTP Tunnel backend communicating through PHP `pyro_tunnel.php` (PyroTunnel v1).
#[derive(Clone)]
pub struct TunnelBackend {
    client: TunnelClient,
}

impl TunnelBackend {
    pub fn new(client: TunnelClient) -> Self {
        Self { client }
    }

    pub fn client(&self) -> &TunnelClient {
        &self.client
    }
}

impl DatabaseBackend for TunnelBackend {
    fn engine(&self) -> DbEngine {
        self.client.config.engine
    }

    fn execute_query<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move { self.client.execute_query(sql, database).await }.boxed()
    }

    fn execute_query_cancellable<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
        query_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            self.client
                .execute_query_cancellable(sql, database, query_id)
                .await
        }
        .boxed()
    }

    fn execute_batch<'a>(
        &'a self,
        queries: &'a [&'a str],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<QueryExecutionResult>, PyroError>> {
        async move { self.client.execute_queries(queries, database).await }.boxed()
    }

    fn execute_script<'a>(
        &'a self,
        statements: &'a [String],
        database: Option<&'a str>,
        query_id: Option<&'a str>,
        stop_on_error: bool,
    ) -> BoxFuture<'a, Result<ScriptExecutionResult, PyroError>> {
        async move {
            self.client
                .execute_script_batch(statements, database, query_id, stop_on_error)
                .await
        }
        .boxed()
    }

    fn cancel_query<'a>(&'a self, query_id: &'a str) -> BoxFuture<'a, Result<bool, PyroError>> {
        async move { self.client.cancel_query(query_id).await }.boxed()
    }

    fn update_cell<'a>(
        &'a self,
        req: &'a CellUpdateRequest,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let dialect = self.engine().dialect();
            let conditions = update_row_conditions(req)?;
            let database = target_database(&req.database);
            let table_ref = dialect.qualify_table(database, &req.table)?;
            let column = dialect.quote_identifier(&req.column_name)?;
            let value = dialect.value_literal(&req.new_value);
            let filter = literal_row_filter(dialect, &conditions)?;
            let limit = dialect.single_row_limit();
            let sql = format!("UPDATE {table_ref} SET {column} = {value} WHERE {filter}{limit}");

            self.client.execute_query(&sql, database).await?;
            Ok(())
        }
        .boxed()
    }

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let dialect = self.engine().dialect();
            let conditions = delete_row_conditions(req)?;
            let database = target_database(&req.database);
            let table_ref = dialect.qualify_table(database, &req.table)?;
            let filter = literal_row_filter(dialect, &conditions)?;
            let limit = dialect.single_row_limit();
            let sql = format!("DELETE FROM {table_ref} WHERE {filter}{limit}");

            self.client.execute_query(&sql, database).await?;
            Ok(())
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

            let cleaned: Vec<&str> = statements
                .iter()
                .map(|stmt| stmt.trim().trim_end_matches(';'))
                .filter(|trimmed| !trimmed.is_empty())
                .collect();
            if cleaned.is_empty() {
                return Ok(0);
            }

            let chunks = chunk_tunnel_transaction_statements(&cleaned);
            let total_chunks = chunks.len();
            let begin_tx = self.engine().dialect().begin_transaction();
            let mut applied: usize = 0;

            for (idx, chunk) in chunks.into_iter().enumerate() {
                let mut queries: Vec<&str> = Vec::with_capacity(chunk.len() + 2);
                queries.push(begin_tx);
                queries.extend_from_slice(&chunk);
                queries.push("COMMIT");

                match self.client.execute_queries(&queries, database).await {
                    Ok(_) => {
                        applied += chunk.len();
                    }
                    Err(e) => {
                        let _ = self.client.execute_query("ROLLBACK", database).await;
                        let msg = if total_chunks == 1 {
                            crate::tr!("db.backend.__7", e = e)
                        } else {
                            crate::tr!(
                                "db.backend.__8",
                                v0 = idx + 1,
                                total_chunks = total_chunks,
                                applied = applied,
                                e = e
                            )
                        };
                        return Err(PyroError::Database(msg));
                    }
                }
            }

            Ok(applied)
        }
        .boxed()
    }

    fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        async move {}.boxed()
    }
}

/// Reserve 2 slots per HTTP tunnel request for `BEGIN`/`START TRANSACTION` and `COMMIT`.
const MAX_TUNNEL_TX_STATEMENTS: usize = super::tunnel::MAX_SCRIPT_STATEMENTS - 2;
/// Conservative raw SQL budget per HTTP request so base64 + URL encoding stays well under 8 MiB.
const MAX_TUNNEL_TX_RAW_BYTES: usize = 1_500_000;

fn chunk_tunnel_transaction_statements<'a>(statements: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut chunks: Vec<Vec<&'a str>> = Vec::new();
    let mut current: Vec<&'a str> = Vec::new();
    let mut current_bytes: usize = 0;

    for &stmt in statements {
        let exceeds_count = current.len() >= MAX_TUNNEL_TX_STATEMENTS;
        let exceeds_bytes = current_bytes.saturating_add(stmt.len()) > MAX_TUNNEL_TX_RAW_BYTES;
        if !current.is_empty() && (exceeds_count || exceeds_bytes) {
            chunks.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current_bytes = current_bytes.saturating_add(stmt.len());
        current.push(stmt);
    }

    if !current.is_empty() {
        chunks.push(current);
    }

    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    use serde_json::json;

    fn result(columns: &[&str], rows: Vec<Vec<serde_json::Value>>) -> QueryExecutionResult {
        QueryExecutionResult {
            columns: columns.iter().map(|c| c.to_string()).collect(),
            rows,
            affected_rows: 0,
            execution_time_ms: 0,
            message: String::new(),
            warning: None,
        }
    }

    #[tokio::test]
    async fn materialized_rows_announce_columns_even_without_rows() {
        let items: Vec<_> = rows_from_result(result(&["id"], Vec::new()))
            .collect()
            .await;
        assert_eq!(items, vec![Ok(RowStreamItem::Columns(vec!["id".into()]))]);
    }

    #[tokio::test]
    async fn materialized_rows_convert_json_to_export_cells() {
        let rows = vec![vec![
            serde_json::Value::Null,
            json!(true),
            json!(42),
            json!(2.5),
            json!("texto"),
            json!([1]),
        ]];
        let items: Vec<_> = rows_from_result(result(&["a", "b", "c", "d", "e", "f"], rows))
            .collect()
            .await;
        assert_eq!(
            items[1],
            Ok(RowStreamItem::Row(vec![
                ExportCell::Blank,
                ExportCell::Bool(true),
                ExportCell::Number(42.0),
                ExportCell::Number(2.5),
                ExportCell::Text {
                    value: "texto".into(),
                    autosize: true
                },
                ExportCell::Text {
                    value: "[1]".into(),
                    autosize: false
                },
            ]))
        );
    }

    #[tokio::test]
    async fn background_slot_guard_manages_permit_lifecycle() {
        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(2));
        assert_eq!(sem.available_permits(), 2);

        let permit1 = sem.clone().acquire_owned().await.unwrap();
        let guard1 = BackgroundSlotGuard::from_permit(permit1);
        assert_eq!(sem.available_permits(), 1);

        let permit2 = sem.clone().acquire_owned().await.unwrap();
        let guard2 = BackgroundSlotGuard::from_permit(permit2);
        assert_eq!(sem.available_permits(), 0);

        drop(guard1);
        assert_eq!(sem.available_permits(), 1);

        drop(guard2);
        assert_eq!(sem.available_permits(), 2);
    }

    #[tokio::test]
    async fn guarded_stream_holds_slot_until_exhausted_or_dropped() {
        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
        assert_eq!(sem.available_permits(), 1);

        let permit = sem.clone().acquire_owned().await.unwrap();
        let guard = BackgroundSlotGuard::from_permit(permit);
        assert_eq!(sem.available_permits(), 0);

        let inner_stream = rows_from_result(result(&["col1"], vec![vec![json!("val1")]]));
        let mut guarded = attach_slot_to_stream(inner_stream, guard);
        assert_eq!(sem.available_permits(), 0);

        let first = guarded.next().await;
        assert!(first.is_some());
        assert_eq!(sem.available_permits(), 0);

        drop(guarded);
        assert_eq!(sem.available_permits(), 1);
    }

    #[test]
    fn tunnel_transaction_chunks_large_batches_within_query_limit() {
        let owned: Vec<String> = (1..=2298)
            .map(|i| format!("DELETE FROM `app`.`t` WHERE `id` = {i} LIMIT 1"))
            .collect();
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        let chunks = chunk_tunnel_transaction_statements(&refs);

        assert_eq!(chunks.len(), 24);
        assert!(chunks.iter().all(|c| c.len() <= MAX_TUNNEL_TX_STATEMENTS));
        assert_eq!(chunks.iter().map(Vec::len).sum::<usize>(), 2298);
        assert_eq!(chunks[0].len(), 98);
        assert_eq!(chunks[23].len(), 44);
    }

    #[test]
    fn tunnel_transaction_chunks_by_payload_byte_budget() {
        let big_stmt = "X".repeat(900_000);
        let refs = vec![big_stmt.as_str(), big_stmt.as_str(), big_stmt.as_str()];
        let chunks = chunk_tunnel_transaction_statements(&refs);

        assert_eq!(chunks.len(), 3);
        assert!(chunks.iter().all(|c| c.len() == 1));
    }
}
