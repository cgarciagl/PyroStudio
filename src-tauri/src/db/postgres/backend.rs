//! PostgreSQL backend over a SQLx pool. Statements run through the simple
//! query protocol so every value arrives as text (see `row.rs`), and
//! parameters are inlined as quoted literals, which PostgreSQL types from
//! their context; sessions force `standard_conforming_strings = on` so the
//! escaping in `PostgresDialect::string_literal` is complete.

use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt};
use futures_util::{FutureExt, TryStreamExt};
use sqlx::pool::PoolConnection;
use sqlx::postgres::{PgConnection, PgPool};
use sqlx::{Executor, Postgres};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{mpsc, Mutex};

use super::row::{export_row, row_to_json};
use crate::db::backend::{
    BackendTransaction, DatabaseBackend, EngineError, PinnedSession, RowStream, RowStreamItem,
    TableTransactionality,
};
use crate::db::dialect::{non_blank, Dialect, POSTGRES_DIALECT};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::{
    CellUpdateRequest, DeleteRowRequest, QueryExecutionResult, ScriptExecutionResult,
    ScriptStatementResult,
};
use crate::db::param_query::{ParamQuery, SqlParam};
use crate::db::row_filter::{cell_update_query_with, row_delete_query_with, target_database};
use crate::db::sqlx_support::{
    can_stop_early, collect_all_result_sets, collect_first_result_set, left_rows_unread,
    run_in_transaction, script_left_rows_unread, statement_result,
};

pub const DEFAULT_MAX_POOL_CONNECTIONS: u32 = 8;
pub const DEFAULT_MIN_POOL_CONNECTIONS: u32 = 1;

#[derive(Clone)]
pub struct PostgresBackend {
    pool: PgPool,
    /// Query id -> server process running it, for `pg_cancel_backend`.
    running: Arc<Mutex<HashMap<String, i32>>>,
}

impl PostgresBackend {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            running: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn acquire(&self) -> Result<PoolConnection<Postgres>, PyroError> {
        self.pool.acquire().await.map_err(|error| {
            PyroError::Connection(crate::tr!("db.postgres.backend.__1", error = error))
        })
    }

    /// Connection whose `search_path` starts at `schema` (PyroStudio's
    /// "database"); without one the server default is restored.
    async fn acquire_scoped(
        &self,
        schema: Option<&str>,
    ) -> Result<PoolConnection<Postgres>, PyroError> {
        let mut conn = self.acquire().await?;
        set_search_path(&mut conn, schema).await?;
        Ok(conn)
    }

    /// Runs a grid edit in its own transaction and keeps it only when it
    /// touched exactly one row. Tables already narrow the key to one `ctid`;
    /// on views a key that matches several rows is rolled back instead of
    /// changing all of them.
    async fn edit_single_row(&self, query: &ParamQuery) -> Result<(), PyroError> {
        let sql = inline_params(query).map_err(|error| PyroError::Database(error.to_string()))?;
        let mut conn = self.acquire().await?;
        conn.execute("BEGIN").await.map_err(database_error)?;
        let outcome = conn.execute(sql.as_str()).await;
        let affected = match outcome {
            Ok(result) => result.rows_affected(),
            Err(error) => {
                if conn.execute("ROLLBACK").await.is_err() {
                    let _ = conn.close().await;
                }
                return Err(database_error(error));
            }
        };
        if affected == 1 {
            conn.execute("COMMIT").await.map_err(database_error)?;
            Ok(())
        } else {
            if conn.execute("ROLLBACK").await.is_err() {
                let _ = conn.close().await;
            }
            ensure_single_row(affected)
        }
    }

    /// How a grid edit addresses one row of `table`: columns whose type has
    /// no `=` operator (`json`, `xml`, geometric types and arrays of them) are
    /// compared as text, which matches since the grid read that text form;
    /// tables (not views) also narrow the key to one `ctid`, like `LIMIT 1`.
    async fn edit_target(&self, schema: &str, table: &str) -> Result<EditTarget, PyroError> {
        let schema = target_database(schema).unwrap_or("public");
        let row: Option<(String, Vec<String>)> = sqlx::query_as(
            "SELECT c.relkind::text, COALESCE(array_agg(a.attname::text) FILTER (WHERE \
                 COALESCE(e.typname, t.typname) IN \
                 ('json', 'xml', 'point', 'line', 'lseg', 'box', 'path', 'polygon', 'circle')), '{}') \
             FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
             LEFT JOIN pg_type t ON t.oid = a.atttypid \
             LEFT JOIN pg_type e ON e.oid = t.typelem AND t.typcategory = 'A' \
             WHERE n.nspname = $1 AND c.relname = $2 \
             GROUP BY c.relkind",
        )
        .bind(schema)
        .bind(table)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(match row {
            Some((relkind, text_columns)) => EditTarget {
                text_columns,
                by_ctid: matches!(relkind.as_str(), "r" | "p"),
            },
            None => EditTarget::default(),
        })
    }

    async fn register(&self, conn: &mut PgConnection, query_id: Option<&str>) {
        let Some(query_id) = query_id else {
            return;
        };
        if let Ok(pid) = sqlx::query_scalar::<_, i32>("SELECT pg_backend_pid()")
            .fetch_one(&mut *conn)
            .await
        {
            self.running.lock().await.insert(query_id.to_string(), pid);
        }
    }

    async fn unregister(&self, query_id: Option<&str>) {
        if let Some(query_id) = query_id {
            self.running.lock().await.remove(query_id);
        }
    }
}

async fn set_search_path(conn: &mut PgConnection, schema: Option<&str>) -> Result<(), PyroError> {
    let sql = match non_blank(schema) {
        Some("public") => "SET search_path TO public".to_string(),
        Some(schema) => format!(
            "SET search_path TO {}, public",
            POSTGRES_DIALECT.quote_identifier(schema)?
        ),
        None => "RESET search_path".to_string(),
    };
    conn.execute(sql.as_str()).await.map_err(|error| {
        PyroError::Database(crate::tr!("db.postgres.backend.__2", error = error))
    })?;
    Ok(())
}

impl DatabaseBackend for PostgresBackend {
    fn engine(&self) -> DbEngine {
        DbEngine::Postgres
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
            let start = Instant::now();
            let mut conn = self.acquire_scoped(database).await?;
            self.register(&mut conn, query_id).await;
            let result = run_query(&mut conn, sql, start).await;
            self.unregister(query_id).await;
            if left_rows_unread(&result, sql) {
                conn.close_on_drop();
            }
            result
        }
        .boxed()
    }

    /// One connection runs the whole batch, so `SET`s and transactions span it.
    fn execute_batch<'a>(
        &'a self,
        queries: &'a [&'a str],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<QueryExecutionResult>, PyroError>> {
        async move {
            let mut conn = self.acquire_scoped(database).await?;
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
        database: Option<&'a str>,
        query_id: Option<&'a str>,
        stop_on_error: bool,
    ) -> BoxFuture<'a, Result<ScriptExecutionResult, PyroError>> {
        async move {
            let start = Instant::now();
            let mut conn = self.acquire_scoped(database).await?;
            self.register(&mut conn, query_id).await;
            let result = run_script(&mut conn, statements, query_id, stop_on_error, start).await;
            self.unregister(query_id).await;
            // A script may leave an open transaction or session settings
            // behind: never hand that connection to another caller.
            if script_left_rows_unread(&result, statements)
                || statements
                    .iter()
                    .any(|s| crate::db::sql_utils::statement_alters_session_state(s))
                || !is_idle(&mut conn).await
            {
                conn.close_on_drop();
            }
            result
        }
        .boxed()
    }

    fn cancel_query<'a>(&'a self, query_id: &'a str) -> BoxFuture<'a, Result<bool, PyroError>> {
        async move {
            let Some(pid) = self.running.lock().await.get(query_id).copied() else {
                return Ok(false);
            };
            let cancelled: bool = sqlx::query_scalar("SELECT pg_cancel_backend($1)")
                .bind(pid)
                .fetch_one(&self.pool)
                .await
                .map_err(|error| {
                    PyroError::Database(crate::tr!("db.postgres.backend.__3", error = error))
                })?;
            Ok(cancelled)
        }
        .boxed()
    }

    fn update_cell<'a>(
        &'a self,
        req: &'a CellUpdateRequest,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let target = self.edit_target(&req.database, &req.table).await?;
            let query = cell_update_query_with(
                &POSTGRES_DIALECT,
                req,
                &target.text_columns,
                target.by_ctid,
            )?;
            self.edit_single_row(&query)
                .await
                .map_err(|error| prefix_error(&crate::tr!("db.backend.cellUpdateError"), error))
        }
        .boxed()
    }

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let target = self.edit_target(&req.database, &req.table).await?;
            let query = row_delete_query_with(
                &POSTGRES_DIALECT,
                req,
                &target.text_columns,
                target.by_ctid,
            )?;
            self.edit_single_row(&query)
                .await
                .map_err(|error| prefix_error(&crate::tr!("common.db_postgres_backend__b1"), error))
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
            let mut conn = self.acquire_scoped(database).await?;
            run_in_transaction::<Postgres>(&mut conn, "BEGIN", statements).await
        }
        .boxed()
    }

    fn stream_rows<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<RowStream, EngineError>> {
        async move {
            let conn = self
                .acquire_scoped(database)
                .await
                .map_err(|error| EngineError::new(error.to_string()))?;
            Ok(spawn_text_row_stream(conn, sql.to_string()))
        }
        .boxed()
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    fn begin_transaction(&self) -> BoxFuture<'_, Result<Box<dyn BackendTransaction>, EngineError>> {
        async move {
            let transaction = self.pool.begin().await?;
            Ok(Box::new(PostgresTransaction(transaction)) as Box<dyn BackendTransaction>)
        }
        .boxed()
    }

    fn execute_params<'a>(
        &'a self,
        query: &'a ParamQuery,
    ) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let sql = inline_params(query)?;
            let result = self.pool.execute(sql.as_str()).await?;
            Ok(result.rows_affected())
        }
        .boxed()
    }

    /// Every PostgreSQL table supports rollback; only its existence is checked.
    fn table_transactionality<'a>(
        &'a self,
        database: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<TableTransactionality, EngineError>> {
        async move {
            let schema = non_blank(Some(database)).unwrap_or("public");
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p'))",
            )
            .bind(schema)
            .bind(table)
            .fetch_one(&self.pool)
            .await?;
            Ok(if exists {
                TableTransactionality::Transactional
            } else {
                TableTransactionality::NotFound
            })
        }
        .boxed()
    }

    fn open_pinned_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let mut conn = self.acquire().await?;
            if let Err(error) = conn.execute("BEGIN").await {
                conn.close_on_drop();
                return Err(PyroError::Database(crate::tr!(
                    "common.db_mysql_backend___11",
                    error = error
                )));
            }
            Ok(Box::new(PostgresSession::new(conn, SessionEnd::Rollback))
                as Box<dyn PinnedSession>)
        }
        .boxed()
    }

    fn open_snapshot_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let mut conn = self.acquire().await?;
            if let Err(error) = conn
                .execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                .await
            {
                conn.close_on_drop();
                return Err(PyroError::Database(crate::tr!(
                    "common.db_mysql_backend___14",
                    error = error
                )));
            }
            Ok(Box::new(PostgresSession::new(conn, SessionEnd::Rollback))
                as Box<dyn PinnedSession>)
        }
        .boxed()
    }

    fn open_dedicated_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let conn = self.acquire().await?;
            Ok(Box::new(PostgresSession::new(conn, SessionEnd::Close)) as Box<dyn PinnedSession>)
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

/// Whether the connection is outside any transaction: inside one, `now()`
/// keeps the transaction start while `statement_timestamp()` moves on, and an
/// aborted transaction rejects the query.
async fn is_idle(conn: &mut PgConnection) -> bool {
    matches!(
        sqlx::query_scalar::<_, bool>("SELECT now() = statement_timestamp()")
            .fetch_one(&mut *conn)
            .await,
        Ok(true)
    )
}

#[derive(Default)]
struct EditTarget {
    text_columns: Vec<String>,
    by_ctid: bool,
}

fn database_error(error: sqlx::Error) -> PyroError {
    PyroError::Database(error.to_string())
}

fn prefix_error(prefix: &str, error: PyroError) -> PyroError {
    match error {
        PyroError::Database(message) => PyroError::Database(format!("{prefix}: {message}")),
        other => other,
    }
}

/// Grid edits target one row by its key; anything else means the key did
/// not identify the row and the change is reported instead of hidden.
fn ensure_single_row(affected: u64) -> Result<(), PyroError> {
    match affected {
        1 => Ok(()),
        0 => Err(PyroError::Database(
            crate::tr!("common.db_postgres_backend___6").into(),
        )),
        n => Err(PyroError::Database(crate::tr!(
            "common.db_postgres_backend___7",
            n = n
        ))),
    }
}

/// Literal for a bound value: quoted so PostgreSQL types it from context.
fn param_literal(param: &SqlParam) -> String {
    let dialect: &dyn Dialect = &POSTGRES_DIALECT;
    match param {
        SqlParam::Null => "NULL".into(),
        SqlParam::Bool(flag) => if *flag { "'true'" } else { "'false'" }.into(),
        SqlParam::Int(value) => dialect.string_literal(&value.to_string()),
        SqlParam::UInt(value) => dialect.string_literal(&value.to_string()),
        SqlParam::Float(value) => dialect.string_literal(&value.to_string()),
        SqlParam::Text(text) => dialect.string_literal(text),
        SqlParam::Binary(bytes) => {
            let hex = bytes
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<String>();
            format!("decode('{hex}', 'hex')")
        }
    }
}

/// Replaces each `?` placeholder of `query` (outside quotes and comments)
/// with the literal of its parameter.
pub fn inline_params(query: &ParamQuery) -> Result<String, EngineError> {
    let sql = query.sql();
    let params = query.params();
    let mut out = String::with_capacity(sql.len() + params.len() * 8);
    let mut next = 0;
    let mut chars = sql.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                out.push(ch);
                if ch == q {
                    if chars.peek() == Some(&q) {
                        out.push(chars.next().unwrap_or(q));
                    } else {
                        quote = None;
                    }
                }
            }
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    out.push(ch);
                }
                '?' => {
                    let param = params
                        .get(next)
                        .ok_or_else(|| EngineError::new(&crate::tr!("db.postgres.backend.__8")))?;
                    out.push_str(&param_literal(param));
                    next += 1;
                }
                _ => out.push(ch),
            },
        }
    }
    if next != params.len() {
        return Err(EngineError::new(&crate::tr!("db.postgres.backend.__9")));
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionEnd {
    /// Roll back whatever is open, then return the connection to the pool.
    Rollback,
    /// Close the connection: its session settings must not be reused.
    Close,
}

struct PostgresSession {
    conn: Option<PoolConnection<Postgres>>,
    end: SessionEnd,
}

impl PostgresSession {
    fn new(conn: PoolConnection<Postgres>, end: SessionEnd) -> Self {
        Self {
            conn: Some(conn),
            end,
        }
    }
}

impl Drop for PostgresSession {
    fn drop(&mut self) {
        if let Some(mut conn) = self.conn.take() {
            // Dropped without `release()` (task cancelled): never reuse it.
            conn.close_on_drop();
        }
    }
}

impl PinnedSession for PostgresSession {
    fn query<'a>(
        &'a mut self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let conn = self.conn.as_mut().ok_or_else(|| {
                PyroError::InvalidOperation(crate::tr!("common.db_backend___5").into())
            })?;
            if non_blank(database).is_some() {
                set_search_path(conn, database).await?;
            }
            run_query(conn, sql, Instant::now()).await
        }
        .boxed()
    }

    fn release(mut self: Box<Self>) -> BoxFuture<'static, ()> {
        let conn = self.conn.take();
        let end = self.end;
        async move {
            let Some(mut conn) = conn else {
                return;
            };
            match end {
                SessionEnd::Rollback => {
                    let reset = conn.execute("ROLLBACK").await.is_ok()
                        && conn.execute("RESET ALL").await.is_ok();
                    if !reset {
                        conn.close_on_drop();
                    }
                }
                SessionEnd::Close => conn.close_on_drop(),
            }
        }
        .boxed()
    }
}

struct PostgresTransaction(sqlx::Transaction<'static, Postgres>);

impl BackendTransaction for PostgresTransaction {
    fn execute<'a>(&'a mut self, query: &'a ParamQuery) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let sql = inline_params(query)?;
            let result = (&mut *self.0).execute(sql.as_str()).await?;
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

/// The simple query protocol sends a result set's column names with its
/// first row, so a query that matched no rows comes back without columns
/// and the editor cannot show its empty grid. The server then describes the
/// statement: it is prepared, not run. A script of several statements
/// cannot be described and keeps no columns.
async fn describe_empty_result(
    conn: &mut PgConnection,
    sql: &str,
    result: &mut QueryExecutionResult,
) {
    if !result.columns.is_empty() || !result.rows.is_empty() {
        return;
    }
    if let Ok(described) = conn.describe(sql).await {
        result.columns = described
            .columns()
            .iter()
            .map(|column| sqlx::Column::name(column).to_string())
            .collect();
    }
}

async fn run_query(
    conn: &mut PgConnection,
    sql: &str,
    start: Instant,
) -> Result<QueryExecutionResult, PyroError> {
    if crate::db::safe_mode::contains_result_set(sql) {
        let stream = conn.fetch_many(sqlx::raw_sql(sql));
        let mut result = collect_first_result_set::<Postgres>(stream, row_to_json, start).await?;
        describe_empty_result(conn, sql, &mut result).await;
        return Ok(result);
    }
    let result = conn.execute(sqlx::raw_sql(sql)).await.map_err(|error| {
        PyroError::Database(crate::tr!("common.db_mysql_backend___22", error = error))
    })?;
    Ok(statement_result(result.rows_affected(), start))
}

async fn run_script(
    conn: &mut PgConnection,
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
            let stream = conn.fetch_many(sqlx::raw_sql(sql));
            match collect_all_result_sets::<Postgres>(
                stream,
                row_to_json,
                stmt_start,
                can_stop_early(statements),
            )
            .await
            {
                Ok(mut sets) => {
                    if let [only] = sets.as_mut_slice() {
                        describe_empty_result(conn, sql, only).await;
                    }
                    Ok(sets)
                }
                Err(err) => Err(err),
            }
        } else {
            conn.execute(sqlx::raw_sql(sql))
                .await
                .map(|r| vec![statement_result(r.rows_affected(), stmt_start)])
                .map_err(|error| {
                    PyroError::Database(crate::tr!("common.db_mysql_backend___22", error = error))
                })
        };
        match res {
            Ok(query_results) if query_results.is_empty() => {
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
            }
            Ok(query_results) => {
                for qr in query_results {
                    results.push(ScriptStatementResult::from_query_result(
                        idx,
                        sql.clone(),
                        qr,
                    ));
                }
            }
            Err(err) => {
                let err_msg = err.to_string();
                results.push(ScriptStatementResult {
                    statement_index: idx,
                    sql: sql.clone(),
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 0,
                    execution_time_ms: stmt_start.elapsed().as_millis() as u64,
                    message: format!("Error: {err_msg}"),
                    warning: None,
                    is_result_set: crate::db::safe_mode::contains_result_set(sql),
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
    let success = overall_error.is_none();
    Ok(ScriptExecutionResult {
        statements: results,
        total_time_ms: start.elapsed().as_millis() as u64,
        success,
        error: overall_error,
        failed_statement_index: failed_idx,
    })
}

/// Rows buffered between the export reader task and its consumer.
const ROW_STREAM_BUFFER: usize = 256;

/// Streams every row of `sql` in text form from a task that owns the
/// connection. Dropping the stream stops the task.
fn spawn_text_row_stream(mut conn: PoolConnection<Postgres>, sql: String) -> RowStream {
    let (sender, receiver) = mpsc::channel::<Result<RowStreamItem, EngineError>>(ROW_STREAM_BUFFER);
    tokio::spawn(async move {
        let mut rows = conn.fetch(sqlx::raw_sql(&sql));
        let mut columns_sent = false;
        loop {
            let row = match rows.try_next().await {
                Ok(Some(row)) => row,
                Ok(None) => break,
                Err(error) => {
                    let _ = sender
                        .send(Err(EngineError::from(error)
                            .with_context(&crate::tr!("common.db_sqlx_support___5"))))
                        .await;
                    break;
                }
            };
            if !columns_sent {
                columns_sent = true;
                let names = super::row::column_info(&row)
                    .into_iter()
                    .map(|column| column.name)
                    .collect();
                if sender
                    .send(Ok(RowStreamItem::Columns(names)))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            let item = export_row(&row).map(RowStreamItem::Row);
            if sender.send(item).await.is_err() {
                break;
            }
        }
    });
    stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|item| (item, receiver))
    })
    .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inlines_parameters_as_quoted_literals() {
        let mut query = ParamQuery::new("UPDATE \"t?\" SET \"a\" = ");
        query
            .push_bind(SqlParam::Text("O'Neil ?".into()))
            .push(" WHERE \"id\" = ")
            .push_bind(SqlParam::Int(7))
            .push(" AND 'x?' <> ")
            .push_bind(SqlParam::Null);
        assert_eq!(
            inline_params(&query).unwrap(),
            "UPDATE \"t?\" SET \"a\" = 'O''Neil ?' WHERE \"id\" = '7' AND 'x?' <> NULL"
        );
    }

    #[test]
    fn placeholder_count_must_match() {
        let mut query = ParamQuery::new("SELECT ?");
        query.push_bind(SqlParam::Int(1));
        assert!(inline_params(&query).is_err());
    }

    #[test]
    fn booleans_and_floats_are_typed_by_context() {
        assert_eq!(param_literal(&SqlParam::Bool(true)), "'true'");
        assert_eq!(param_literal(&SqlParam::Float(1.5)), "'1.5'");
        assert_eq!(
            param_literal(&SqlParam::UInt(u64::MAX)),
            "'18446744073709551615'"
        );
    }
}
