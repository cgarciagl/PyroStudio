//! Async Microsoft SQL Server backend over Microsoft's pure-Rust `mssql-tds`
//! driver (docs/SQLSERVER_PLAN.md, D1).
//!
//! Unlike Oracle and Firebird, `mssql-tds` is natively async on Tokio:
//! - Pool of `TdsClient` connections guarded by a `Semaphore`.
//! - Connections that encounter transport/protocol errors are dropped instead of
//!   returned to the idle pool.
//! - Query cancellation uses `mssql_tds::core::CancelHandle` registered per
//!   `query_id`, leaving the connection alive.
//! - `PRINT` and informational `RAISERROR` messages are captured via
//!   `take_info_messages()` and attached to `QueryExecutionResult`.

use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt};
use futures_util::FutureExt;
use mssql_tds::connection::client_context::{ClientContext, TdsAuthenticationMethod};
use mssql_tds::connection::tds_client::{ExecuteOptions, ResultSet, StatementResult, TdsClient};
use mssql_tds::connection_provider::tds_connection_provider::TdsConnectionProvider;
use mssql_tds::core::{CancelHandle, EncryptionSetting};
use mssql_tds::error::Error as TdsError;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

use super::row::{row_to_export_cells, row_to_json, unique_column_names};
use super::sql;
use crate::db::backend::{
    BackendTransaction, BackgroundSlotGuard, DatabaseBackend, EngineError, PinnedSession,
    RowStream, RowStreamItem, TableTransactionality, TransferRowStream,
};
use crate::db::dialect::{Dialect, SQLSERVER_DIALECT};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::{
    CellUpdateRequest, DeleteRowRequest, PoolStats, QueryExecutionResult, ScriptExecutionResult,
    ScriptStatementResult, ServerInfo,
};
use crate::db::param_query::ParamQuery;
use crate::db::query::{max_rows, DEFAULT_MAX_INTERACTIVE_ROWS};
use crate::db::sqlx_support::{result_set_message, statement_result};

pub const DEFAULT_MAX_POOL_CONNECTIONS: usize = 8;
const BACKGROUND_SLOTS: usize = 2;
const ROW_STREAM_BUFFER: usize = 256;
const TRANSFER_ROW_STREAM_BUFFER: usize = 1;

#[derive(Debug, Clone)]
pub struct SqlServerConfig {
    pub datasource: String,
    pub database: String,
    pub user: String,
    pub password: String,
    pub integrated_auth: bool,
    pub encryption_mode: EncryptionSetting,
    pub trust_server_certificate: bool,
}

struct Shared {
    config: SqlServerConfig,
    idle: tokio::sync::Mutex<Vec<TdsClient>>,
    slots: Arc<Semaphore>,
    background: Arc<Semaphore>,
    max_connections: usize,
    running: Mutex<HashMap<String, Arc<CancelHandle>>>,
    read_only: bool,
}

#[derive(Clone)]
pub struct SqlServerBackend {
    shared: Arc<Shared>,
}

struct Lease {
    client: Option<TdsClient>,
    reuse: bool,
    shared: Arc<Shared>,
    _permit: OwnedSemaphorePermit,
}

impl Lease {
    fn client(&mut self) -> &mut TdsClient {
        self.client
            .as_mut()
            .expect("SQL Server lease without client")
    }

    fn fail(&mut self, error: TdsError) -> PyroError {
        if !matches!(
            error,
            TdsError::SqlServerError { .. } | TdsError::OperationCancelledError(_)
        ) {
            self.reuse = false;
        }
        tds_error(error)
    }

    async fn release(mut self) {
        if let Some(client) = self.client.take() {
            if self.reuse {
                self.shared.idle.lock().await.push(client);
            }
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // If `release()` was not called explicitly, drop the client rather than
        // blocking in Drop; the semaphore permit is automatically released.
        let _ = self.client.take();
    }
}

impl SqlServerBackend {
    pub fn new(config: SqlServerConfig, max_connections: usize, read_only: bool) -> Self {
        let max_connections = max_connections.max(1);
        Self {
            shared: Arc::new(Shared {
                config,
                idle: tokio::sync::Mutex::new(Vec::new()),
                slots: Arc::new(Semaphore::new(max_connections)),
                background: Arc::new(Semaphore::new(BACKGROUND_SLOTS)),
                max_connections,
                running: Mutex::new(HashMap::new()),
                read_only,
            }),
        }
    }

    async fn open_client(
        config: &SqlServerConfig,
        read_only: bool,
    ) -> Result<TdsClient, PyroError> {
        let mut ctx = ClientContext::default();
        if config.integrated_auth {
            ctx.tds_authentication_method = TdsAuthenticationMethod::SSPI;
        } else {
            ctx.user_name = config.user.clone();
            ctx.password = config.password.clone();
        }
        ctx.database = config.database.clone();
        ctx.application_name = "PyroStudio".to_string();
        ctx.encryption_options.mode = config.encryption_mode;
        ctx.encryption_options.trust_server_certificate = config.trust_server_certificate;
        let _ = read_only;

        TdsConnectionProvider {}
            .create_client(ctx, &config.datasource, None)
            .await
            .map_err(tds_error)
    }

    /// Drops the idle connections, which died with the SSH tunnel.
    pub fn forget_idle(&self) {
        let shared = self.shared.clone();
        tokio::spawn(async move { shared.idle.lock().await.clear() });
    }

    async fn checkout(&self) -> Result<Lease, PyroError> {
        let permit = self
            .shared
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| {
                PyroError::InvalidOperation(crate::tr!("db.sqlserver.backend.__1").into())
            })?;

        let existing = self.shared.idle.lock().await.pop();
        let client = match existing {
            Some(client) => client,
            None => Self::open_client(&self.shared.config, self.shared.read_only).await?,
        };

        Ok(Lease {
            client: Some(client),
            reuse: true,
            shared: self.shared.clone(),
            _permit: permit,
        })
    }

    /// Queries SQL Server version, user, and default schema to build `ServerInfo`.
    pub async fn server_info(&self, start: Instant) -> Result<ServerInfo, PyroError> {
        let res = self
            .execute_query(
                "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)) AS ver, \
                 CAST(SERVERPROPERTY('Edition') AS nvarchar(128)) AS edition, \
                 SUSER_SNAME() AS current_user_name, \
                 SCHEMA_NAME() AS current_schema",
                None,
            )
            .await?;

        let row = res.rows.first();
        let ver = row
            .and_then(|r| r.first())
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        let edition = row
            .and_then(|r| r.get(1))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let current_user = row
            .and_then(|r| r.get(2))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let current_database = row
            .and_then(|r| r.get(3))
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| Some("dbo".to_string()));
        let version = if edition.is_empty() {
            format!("Microsoft SQL Server {ver}")
        } else {
            format!("Microsoft SQL Server {ver} ({edition})")
        };

        Ok(ServerInfo {
            version,
            current_user,
            current_database,
            ping_ms: start.elapsed().as_millis() as u64,
            warnings: vec![],
        })
    }

    async fn run_on_lease(
        lease: &mut Lease,
        sql_text: &str,
        query_id: Option<&str>,
        max_rows: Option<usize>,
        can_stop: bool,
    ) -> Result<QueryExecutionResult, PyroError> {
        let start = Instant::now();
        let cancel_handle = Arc::new(CancelHandle::new());
        if let Some(qid) = query_id {
            if let Ok(mut guard) = lease.shared.running.lock() {
                guard.insert(qid.to_string(), cancel_handle.clone());
            }
        }

        let exec_result = run_batch(
            lease,
            sql_text,
            Some(cancel_handle.as_ref()),
            max_rows,
            can_stop,
            start,
        )
        .await;

        if let Some(qid) = query_id {
            if let Ok(mut guard) = lease.shared.running.lock() {
                guard.remove(qid);
            }
        }

        exec_result
    }
}

async fn execute_single_batch(
    lease: &mut Lease,
    sql_text: &str,
    cancel_handle: Option<&CancelHandle>,
    max_rows: Option<usize>,
    start: Instant,
) -> Result<QueryExecutionResult, PyroError> {
    run_batch(lease, sql_text, cancel_handle, max_rows, false, start).await
}

/// With `can_stop`, a query with more rows than the limit is left there and its
/// connection is closed: reading millions of rows to throw them away takes minutes.
async fn run_batch(
    lease: &mut Lease,
    sql_text: &str,
    cancel_handle: Option<&CancelHandle>,
    max_rows: Option<usize>,
    can_stop: bool,
    start: Instant,
) -> Result<QueryExecutionResult, PyroError> {
    let opts = ExecuteOptions {
        cancel: cancel_handle,
        ..Default::default()
    };
    let mut state = match lease.client().execute(sql_text.to_string(), opts).await {
        Ok(s) => s,
        Err(e) => return Err(lease.fail(e)),
    };

    let mut last_columns: Vec<String> = Vec::new();
    let mut last_rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut saw_result_set = false;
    let mut truncated = false;
    let mut total_affected: u64 = 0;

    'batch: loop {
        match state {
            StatementResult::Rows => {
                saw_result_set = true;
                truncated = false;
                let raw_cols: Vec<String> = lease
                    .client()
                    .get_metadata()
                    .iter()
                    .map(|m| m.column_name.clone())
                    .collect();
                let columns = unique_column_names(&raw_cols);
                let mut rows = Vec::new();

                loop {
                    match lease.client().next_row().await {
                        Ok(Some(values)) => {
                            if let Some(limit) = max_rows {
                                if rows.len() >= limit {
                                    truncated = true;
                                    if can_stop {
                                        lease.reuse = false;
                                        last_columns = columns;
                                        last_rows = rows;
                                        break 'batch;
                                    }
                                    // Drain remaining rows of this result set so the TDS stream stays synchronized.
                                    continue;
                                }
                            }
                            rows.push(row_to_json(&values));
                        }
                        Ok(None) => break,
                        Err(e) => return Err(lease.fail(e)),
                    }
                }

                last_columns = columns;
                last_rows = rows;
            }
            StatementResult::NoRows { rows_affected } => {
                if let Some(n) = rows_affected {
                    total_affected = total_affected.saturating_add(n);
                }
            }
            StatementResult::End => break,
        }

        state = match lease.client().advance().await {
            Ok(s) => s,
            Err(e) => return Err(lease.fail(e)),
        };
    }

    let info_messages: Vec<String> = lease
        .client()
        .take_info_messages()
        .into_iter()
        .map(|m| m.message)
        .filter(|m| !m.trim().is_empty())
        .collect();

    let elapsed = start.elapsed().as_millis() as u64;

    if saw_result_set {
        let mut res = QueryExecutionResult {
            columns: last_columns,
            rows: last_rows,
            affected_rows: total_affected,
            execution_time_ms: elapsed,
            message: String::new(),
            warning: None,
        };
        res.message = result_set_message(res.rows.len() as u64, elapsed, truncated);
        if !info_messages.is_empty() {
            res.warning = Some(info_messages.join("\n"));
        }
        Ok(res)
    } else {
        let mut res = statement_result(total_affected, start);
        if !info_messages.is_empty() {
            let joined = info_messages.join("\n");
            res.message = if total_affected > 0 {
                format!("{} — {joined}", res.message)
            } else {
                joined
            };
        }
        Ok(res)
    }
}

impl DatabaseBackend for SqlServerBackend {
    fn engine(&self) -> DbEngine {
        DbEngine::SqlServer
    }

    fn explain_plan<'a>(
        &'a self,
        sql_text: &'a str,
    ) -> BoxFuture<'a, Result<(Option<String>, Option<String>), PyroError>> {
        async move {
            let mut lease = self.checkout().await?;
            let _ = execute_single_batch(
                &mut lease,
                "SET SHOWPLAN_XML ON",
                None,
                None,
                Instant::now(),
            )
            .await?;
            let plan_res =
                execute_single_batch(&mut lease, sql_text, None, Some(10), Instant::now()).await;
            let _ = execute_single_batch(
                &mut lease,
                "SET SHOWPLAN_XML OFF",
                None,
                None,
                Instant::now(),
            )
            .await;
            lease.release().await;

            let res = plan_res?;
            let xml = res
                .rows
                .first()
                .and_then(|r| r.first())
                .and_then(|v| v.as_str())
                .map(str::to_string);
            Ok((xml, None))
        }
        .boxed()
    }

    fn execute_query<'a>(
        &'a self,
        sql_text: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        self.execute_query_cancellable(sql_text, database, None)
    }

    fn execute_query_cancellable<'a>(
        &'a self,
        sql_text: &'a str,
        _database: Option<&'a str>,
        query_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let mut lease = self.checkout().await?;
            let result = Self::run_on_lease(
                &mut lease,
                sql_text,
                query_id,
                Some(max_rows()),
                crate::db::sql_utils::only_reads(sql_text),
            )
            .await;
            lease.release().await;
            result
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
            // Run all batches on a single checked-out connection so temp tables (#t)
            // and session state (SET options, explicit transactions) persist across GO batches.
            let mut lease = self.checkout().await?;
            let mut results = Vec::with_capacity(statements.len());
            let mut failed_idx = None;
            let mut overall_error = None;
            let mut touched_tx = false;

            for (idx, stmt) in statements.iter().enumerate() {
                if sql::manages_own_transaction(stmt) {
                    touched_tx = true;
                }
                let stmt_start = Instant::now();
                match Self::run_on_lease(
                    &mut lease,
                    stmt,
                    query_id,
                    Some(DEFAULT_MAX_INTERACTIVE_ROWS),
                    crate::db::sqlx_support::can_stop_early(statements),
                )
                .await
                {
                    Ok(res) => {
                        results.push(ScriptStatementResult::from_query_result(
                            idx,
                            stmt.clone(),
                            res,
                        ));
                    }
                    Err(err) => {
                        let err_msg = err.to_string();
                        let is_result = crate::db::safe_mode::returns_result_set(stmt);
                        results.push(ScriptStatementResult {
                            statement_index: idx,
                            sql: stmt.clone(),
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

            // Ensure no dangling transaction leaks back into the shared pool.
            if touched_tx && lease.reuse {
                let _ = execute_single_batch(
                    &mut lease,
                    "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION",
                    None,
                    None,
                    Instant::now(),
                )
                .await;
            }
            lease.release().await;

            Ok(ScriptExecutionResult {
                statements: results,
                total_time_ms: start.elapsed().as_millis() as u64,
                success: overall_error.is_none(),
                error: overall_error,
                failed_statement_index: failed_idx,
            })
        }
        .boxed()
    }

    fn cancel_query<'a>(&'a self, query_id: &'a str) -> BoxFuture<'a, Result<bool, PyroError>> {
        async move {
            let handle = self
                .shared
                .running
                .lock()
                .ok()
                .and_then(|guard| guard.get(query_id).cloned());
            if let Some(handle) = handle {
                handle.cancel();
                Ok(true)
            } else {
                Ok(false)
            }
        }
        .boxed()
    }

    fn update_cell<'a>(
        &'a self,
        req: &'a CellUpdateRequest,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let conditions = crate::db::row_filter::update_row_conditions(req)?;
            let table_ref = SQLSERVER_DIALECT.qualify_table(
                crate::db::row_filter::target_database(&req.database),
                &req.table,
            )?;
            let column = SQLSERVER_DIALECT.quote_identifier(&req.column_name)?;
            let value_sql = SQLSERVER_DIALECT.value_literal(&req.new_value);
            let where_sql =
                crate::db::row_filter::literal_row_filter(&SQLSERVER_DIALECT, &conditions)?;
            let sql_stmt =
                format!("UPDATE TOP (1) {table_ref} SET {column} = {value_sql} WHERE {where_sql}");
            let mut lease = self.checkout().await?;
            let res = execute_single_batch(&mut lease, &sql_stmt, None, None, Instant::now()).await;
            lease.release().await;
            res?;
            Ok(())
        }
        .boxed()
    }

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let conditions = crate::db::row_filter::delete_row_conditions(req)?;
            let table_ref = SQLSERVER_DIALECT.qualify_table(
                crate::db::row_filter::target_database(&req.database),
                &req.table,
            )?;
            let where_sql =
                crate::db::row_filter::literal_row_filter(&SQLSERVER_DIALECT, &conditions)?;
            let sql_stmt = format!("DELETE TOP (1) FROM {table_ref} WHERE {where_sql}");
            let mut lease = self.checkout().await?;
            let res = execute_single_batch(&mut lease, &sql_stmt, None, None, Instant::now()).await;
            lease.release().await;
            res?;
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
            let mut lease = self.checkout().await?;
            execute_single_batch(&mut lease, "BEGIN TRANSACTION", None, None, Instant::now())
                .await?;

            let mut executed = 0usize;
            for stmt in statements {
                match execute_single_batch(&mut lease, stmt, None, None, Instant::now()).await {
                    Ok(_) => executed += 1,
                    Err(err) => {
                        let _ = execute_single_batch(
                            &mut lease,
                            "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION",
                            None,
                            None,
                            Instant::now(),
                        )
                        .await;
                        lease.release().await;
                        return Err(err);
                    }
                }
            }

            if let Err(err) =
                execute_single_batch(&mut lease, "COMMIT TRANSACTION", None, None, Instant::now())
                    .await
            {
                let _ = execute_single_batch(
                    &mut lease,
                    "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION",
                    None,
                    None,
                    Instant::now(),
                )
                .await;
                lease.release().await;
                return Err(err);
            }

            lease.release().await;
            Ok(executed)
        }
        .boxed()
    }

    fn stream_rows<'a>(
        &'a self,
        sql_text: &'a str,
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<RowStream, EngineError>> {
        let sql_owned = sql_text.to_string();
        async move {
            let mut lease = self.checkout().await.map_err(EngineError::from)?;
            let state = lease
                .client()
                .execute(sql_owned, ())
                .await
                .map_err(|e| EngineError::from(lease.fail(e)))?;

            let (tx, rx) = mpsc::channel::<Result<RowStreamItem, EngineError>>(ROW_STREAM_BUFFER);

            tokio::spawn(async move {
                let mut state = state;
                let mut sent_columns = false;
                loop {
                    match state {
                        StatementResult::Rows => {
                            let raw_cols: Vec<String> = lease
                                .client()
                                .get_metadata()
                                .iter()
                                .map(|m| m.column_name.clone())
                                .collect();
                            let columns = unique_column_names(&raw_cols);
                            if !sent_columns {
                                sent_columns = true;
                                if tx.send(Ok(RowStreamItem::Columns(columns))).await.is_err() {
                                    lease.reuse = false;
                                    break;
                                }
                            }
                            loop {
                                match lease.client().next_row().await {
                                    Ok(Some(values)) => {
                                        let cells = row_to_export_cells(&values);
                                        if tx.send(Ok(RowStreamItem::Row(cells))).await.is_err() {
                                            return;
                                        }
                                    }
                                    Ok(None) => break,
                                    Err(e) => {
                                        let err = EngineError::from(lease.fail(e));
                                        let _ = tx.send(Err(err)).await;
                                        return;
                                    }
                                }
                            }
                        }
                        StatementResult::NoRows { .. } => {}
                        StatementResult::End => break,
                    }
                    match lease.client().advance().await {
                        Ok(next) => state = next,
                        Err(e) => {
                            let err = EngineError::from(lease.fail(e));
                            let _ = tx.send(Err(err)).await;
                            return;
                        }
                    }
                }
                if !sent_columns {
                    let _ = tx.send(Ok(RowStreamItem::Columns(vec![]))).await;
                }
                lease.release().await;
            });

            let stream = stream::unfold(rx, |mut rx| async move {
                rx.recv().await.map(|item| (item, rx))
            });
            Ok(stream.boxed())
        }
        .boxed()
    }

    fn stream_transfer_rows<'a>(
        &'a self,
        sql_text: &'a str,
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<TransferRowStream, EngineError>> {
        let sql_owned = sql_text.to_string();
        async move {
            let mut lease = self.checkout().await.map_err(EngineError::from)?;
            let state = lease
                .client()
                .execute(sql_owned, ())
                .await
                .map_err(|e| EngineError::from(lease.fail(e)))?;

            let (tx, rx) = mpsc::channel::<Result<Vec<serde_json::Value>, EngineError>>(
                TRANSFER_ROW_STREAM_BUFFER,
            );

            tokio::spawn(async move {
                let mut state = state;
                loop {
                    match state {
                        StatementResult::Rows => loop {
                            match lease.client().next_row().await {
                                Ok(Some(values)) => {
                                    let row = row_to_json(&values);
                                    if tx.send(Ok(row)).await.is_err() {
                                        return;
                                    }
                                }
                                Ok(None) => break,
                                Err(e) => {
                                    let err = EngineError::from(lease.fail(e));
                                    let _ = tx.send(Err(err)).await;
                                    return;
                                }
                            }
                        },
                        StatementResult::NoRows { .. } => {}
                        StatementResult::End => break,
                    }
                    match lease.client().advance().await {
                        Ok(next) => state = next,
                        Err(e) => {
                            let err = EngineError::from(lease.fail(e));
                            let _ = tx.send(Err(err)).await;
                            return;
                        }
                    }
                }
                lease.release().await;
            });

            let stream = stream::unfold(rx, |mut rx| async move {
                rx.recv().await.map(|item| (item, rx))
            });
            Ok(stream.boxed())
        }
        .boxed()
    }

    fn table_transactionality<'a>(
        &'a self,
        _database: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<TableTransactionality, EngineError>> {
        async move { Ok(TableTransactionality::Transactional) }.boxed()
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    fn begin_transaction(&self) -> BoxFuture<'_, Result<Box<dyn BackendTransaction>, EngineError>> {
        async move {
            let mut lease = self.checkout().await.map_err(engine_error)?;
            execute_single_batch(&mut lease, "BEGIN TRANSACTION", None, None, Instant::now())
                .await
                .map_err(engine_error)?;
            Ok(Box::new(SqlServerTransaction { lease: Some(lease) })
                as Box<dyn BackendTransaction>)
        }
        .boxed()
    }

    /// Runs one statement with its values inlined as T-SQL literals, in
    /// autocommit mode.
    fn execute_params<'a>(
        &'a self,
        query: &'a ParamQuery,
    ) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let sql_text = sql::inline_params(query)?;
            let mut lease = self.checkout().await.map_err(engine_error)?;
            let result =
                execute_single_batch(&mut lease, &sql_text, None, Some(0), Instant::now()).await;
            lease.release().await;
            result.map(|res| res.affected_rows).map_err(engine_error)
        }
        .boxed()
    }

    fn open_pinned_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let mut lease = self.checkout().await?;
            execute_single_batch(
                &mut lease,
                "SET IMPLICIT_TRANSACTIONS ON",
                None,
                None,
                Instant::now(),
            )
            .await?;
            Ok(Box::new(SqlServerPinnedSession {
                lease: Some(lease),
                restore_implicit_off: true,
            }) as Box<dyn PinnedSession>)
        }
        .boxed()
    }

    fn open_dedicated_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let lease = self.checkout().await?;
            Ok(Box::new(SqlServerPinnedSession {
                lease: Some(lease),
                restore_implicit_off: false,
            }) as Box<dyn PinnedSession>)
        }
        .boxed()
    }

    fn open_snapshot_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let mut lease = self.checkout().await?;
            execute_single_batch(
                &mut lease,
                "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ; BEGIN TRANSACTION",
                None,
                None,
                Instant::now(),
            )
            .await?;
            Ok(Box::new(SqlServerPinnedSession {
                lease: Some(lease),
                restore_implicit_off: false,
            }) as Box<dyn PinnedSession>)
        }
        .boxed()
    }

    fn acquire_background_slot(&self) -> BoxFuture<'_, Result<BackgroundSlotGuard, PyroError>> {
        async move {
            let permit = self
                .shared
                .background
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| {
                    PyroError::InvalidOperation(crate::tr!("db.sqlserver.backend.__2").into())
                })?;
            Ok(BackgroundSlotGuard::from_permit(permit))
        }
        .boxed()
    }

    fn pool_stats(&self) -> Option<PoolStats> {
        let available = self.shared.slots.available_permits();
        let in_use = self.shared.max_connections.saturating_sub(available) as u32;
        let idle = self.shared.idle.try_lock().map(|g| g.len()).unwrap_or(0);
        Some(PoolStats {
            size: in_use + idle as u32,
            idle,
            max_connections: self.shared.max_connections as u32,
            max_background_slots: BACKGROUND_SLOTS,
            available_background_slots: self.shared.background.available_permits(),
        })
    }

    fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        async move {
            let mut idle = self.shared.idle.lock().await;
            idle.clear();
        }
        .boxed()
    }
}

/// Explicit transaction on one pooled connection. Dropping it without commit
/// discards the connection, so the server rolls the transaction back.
struct SqlServerTransaction {
    lease: Option<Lease>,
}

impl SqlServerTransaction {
    async fn finish(mut self: Box<Self>, sql_text: &'static str) -> Result<(), EngineError> {
        let Some(mut lease) = self.lease.take() else {
            return Err(EngineError::new(&crate::tr!("db.sqlserver.backend.__3")));
        };
        let result = execute_single_batch(&mut lease, sql_text, None, None, Instant::now()).await;
        if result.is_err() {
            let _ = execute_single_batch(
                &mut lease,
                "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION",
                None,
                None,
                Instant::now(),
            )
            .await;
        }
        lease.release().await;
        result.map(|_| ()).map_err(engine_error)
    }
}

impl BackendTransaction for SqlServerTransaction {
    fn execute<'a>(&'a mut self, query: &'a ParamQuery) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let sql_text = sql::inline_params(query)?;
            let lease = self
                .lease
                .as_mut()
                .ok_or_else(|| EngineError::new(&crate::tr!("db.sqlserver.backend.__3")))?;
            execute_single_batch(lease, &sql_text, None, Some(0), Instant::now())
                .await
                .map(|res| res.affected_rows)
                .map_err(engine_error)
        }
        .boxed()
    }

    fn commit(self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        self.finish("COMMIT TRANSACTION").boxed()
    }

    fn rollback(self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        self.finish("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION")
            .boxed()
    }
}

impl Drop for SqlServerTransaction {
    fn drop(&mut self) {
        // Not committed or rolled back: never return a connection with an open
        // transaction to the pool.
        if let Some(lease) = self.lease.as_mut() {
            lease.reuse = false;
        }
    }
}

struct SqlServerPinnedSession {
    lease: Option<Lease>,
    restore_implicit_off: bool,
}

impl PinnedSession for SqlServerPinnedSession {
    fn query<'a>(
        &'a mut self,
        sql_text: &'a str,
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let lease = self.lease.as_mut().ok_or_else(|| {
                PyroError::InvalidOperation(crate::tr!("db.sqlserver.backend.__4").into())
            })?;
            execute_single_batch(
                lease,
                sql_text,
                None,
                Some(DEFAULT_MAX_INTERACTIVE_ROWS),
                Instant::now(),
            )
            .await
        }
        .boxed()
    }

    fn release(mut self: Box<Self>) -> BoxFuture<'static, ()> {
        async move {
            if let Some(mut lease) = self.lease.take() {
                if lease.reuse {
                    let cleanup = if self.restore_implicit_off {
                        "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION; SET IMPLICIT_TRANSACTIONS OFF"
                    } else {
                        "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION"
                    };
                    let _ =
                        execute_single_batch(&mut lease, cleanup, None, None, Instant::now()).await;
                }
                lease.release().await;
            }
        }
        .boxed()
    }
}

/// Keeps the SQL Server error number and server text of a failed statement
/// (see [`tds_error`]) so callers such as the Excel importer can report them.
fn engine_error(error: PyroError) -> EngineError {
    let message = error.to_string();
    let mut engine = EngineError::new(message.clone());
    if let Some(start) = message.find("Msg ") {
        let rest = &message[start + "Msg ".len()..];
        let number: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !number.is_empty() {
            engine.code = Some(number);
            if let Some(colon) = rest.find("): ") {
                engine.server_message = Some(rest[colon + 3..].to_string());
            }
        }
    }
    engine
}

/// Formats `mssql_tds::error::Error` with SQL Server error number, line, and
/// procedure context when available.
pub fn tds_error(error: TdsError) -> PyroError {
    match error {
        TdsError::SqlServerError { diagnostics } => {
            if let Some(first) = diagnostics.errors.first() {
                let proc_suffix = first
                    .proc_name
                    .as_deref()
                    .filter(|p| !p.is_empty())
                    .map(|p| format!(", proc {p}"))
                    .unwrap_or_default();
                let line_suffix = first
                    .line_number
                    .filter(|&l| l > 0)
                    .map(|l| crate::tr!("db.sqlserver.backend.__5", l = l))
                    .unwrap_or_default();
                PyroError::Database(crate::tr!(
                    "db.sqlserver.backend._b1",
                    number = first.number,
                    class = first.class,
                    state = first.state,
                    proc_suffix = proc_suffix,
                    line_suffix = line_suffix,
                    message = first.message
                ))
            } else {
                PyroError::Database(crate::tr!("db.sqlserver.backend._b2").into())
            }
        }
        TdsError::OperationCancelledError(_) => {
            PyroError::InvalidOperation(crate::tr!("db.sqlserver.backend._b3").into())
        }
        other => PyroError::Database(other.to_string()),
    }
}
