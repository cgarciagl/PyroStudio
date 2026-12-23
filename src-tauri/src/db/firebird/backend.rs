//! Firebird backend over the synchronous `rsfbclient` (`pure_rust`) driver.
//!
//! Architecture mirrors `oracle/backend.rs`:
//! - Connections live in a small pool of our own (so we can discard any
//!   connection whose session state changed or suffered an I/O / decode error).
//! - Every driver call runs on Tokio's blocking thread pool (`spawn_blocking`).
//! - Emulated autocommit (D6): each editor statement commits after running,
//!   unless a script manages its own transaction (`COMMIT`/`ROLLBACK`/
//!   `SET TRANSACTION`/`SAVEPOINT`).
//! - Read-only connections open every transaction with `TrDataAccessMode::ReadOnly`
//!   (`SET TRANSACTION READ ONLY`), so the server rejects writes too.
//! - Query cancellation uses `StatementCancelHandle::request()` (`op_cancel`).

use encoding_rs::Encoding;
use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt};
use futures_util::FutureExt;
use rsfbclient::prelude::*;
use rsfbclient::{FbError, Row, SimpleConnection, SqlType, StatementCancelHandle, StmtType};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

use super::connect::{display_database_name, validate_server_compatibility};
use super::row::{display_column_name, export_row, resolve_legacy_encoding, row_to_json};
use super::sql;
use crate::db::backend::{
    BackendTransaction, BackgroundSlotGuard, DatabaseBackend, EngineError, PinnedSession,
    RowStream, RowStreamItem, TableTransactionality, TransferRowStream,
};
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::{
    CellUpdateRequest, DeleteRowRequest, PoolStats, QueryExecutionResult, ScriptExecutionResult,
    ScriptStatementResult, ServerInfo,
};
use crate::db::param_query::{ParamQuery, SqlParam};
use crate::db::query::DEFAULT_MAX_INTERACTIVE_ROWS;
use crate::db::row_filter::{cell_update_query_with, row_delete_query_with};
use crate::db::sqlx_support::{result_set_message, statement_result};

pub const DEFAULT_MAX_POOL_CONNECTIONS: usize = 8;
const BACKGROUND_SLOTS: usize = 2;
const ROW_STREAM_BUFFER: usize = 256;
const TRANSFER_ROW_STREAM_BUFFER: usize = 1;

#[derive(Debug, Clone)]
pub struct FirebirdConfig {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub role: Option<String>,
    pub legacy_charset: String,
}

struct Idle {
    conn: SimpleConnection,
}

struct Shared {
    config: FirebirdConfig,
    legacy_encoding: &'static Encoding,
    idle: Mutex<Vec<Idle>>,
    slots: Arc<Semaphore>,
    background: Arc<Semaphore>,
    max_connections: usize,
    running: Mutex<HashMap<String, StatementCancelHandle>>,
    read_only: bool,
    session_user: Mutex<String>,
    database_display: Mutex<String>,
}

#[derive(Clone)]
pub struct FirebirdBackend {
    shared: Arc<Shared>,
}

/// A connection checked out from the pool. Dropping it rolls back any open
/// transaction and returns the connection to the idle list, or drops it if
/// `reuse` was cleared.
struct Lease {
    conn: Option<SimpleConnection>,
    /// True when we explicitly called `begin_transaction*` on `conn`.
    tx_open: bool,
    reuse: bool,
    shared: Arc<Shared>,
    permit: Option<OwnedSemaphorePermit>,
}

impl Lease {
    fn conn(&mut self) -> &mut SimpleConnection {
        self.conn
            .as_mut()
            .expect("Firebird lease without connection")
    }

    fn begin_tx(&mut self, read_only: bool, snapshot: bool) -> Result<(), PyroError> {
        if self.tx_open {
            return Ok(());
        }
        let cfg = TransactionConfiguration {
            data_access: if read_only || self.shared.read_only {
                TrDataAccessMode::ReadOnly
            } else {
                TrDataAccessMode::ReadWrite
            },
            isolation: if snapshot {
                TrIsolationLevel::Concurrency
            } else {
                TrIsolationLevel::ReadCommited(TrRecordVersion::RecordVersion)
            },
            lock_resolution: TrLockResolution::Wait(Some(10)),
        };
        self.conn()
            .begin_transaction_config(cfg)
            .map_err(|e| self.fail(e))?;
        self.tx_open = true;
        Ok(())
    }

    fn commit(&mut self) -> Result<(), PyroError> {
        if !self.tx_open {
            return Ok(());
        }
        let result = if self.shared.read_only {
            self.conn().rollback()
        } else {
            self.conn().commit()
        };
        match result {
            Ok(()) => {
                self.tx_open = false;
                Ok(())
            }
            // Keep the transaction marked open so Drop attempts a rollback
            // before returning a connection whose commit failed to the pool.
            Err(error) => Err(self.fail(error)),
        }
    }

    fn rollback(&mut self) -> Result<(), PyroError> {
        if !self.tx_open {
            return Ok(());
        }
        match self.conn().rollback() {
            Ok(()) => {
                self.tx_open = false;
                Ok(())
            }
            // Drop gets one final cleanup attempt; a failed rollback must not
            // silently make this connection look transaction-clean.
            Err(error) => Err(self.fail(error)),
        }
    }

    fn fail(&mut self, error: FbError) -> PyroError {
        // SQL errors with a real SQLCODE leave the connection healthy (D1 patch);
        // I/O, protocol, or unexpected errors discard the connection.
        match &error {
            FbError::Sql { .. } => {}
            _ => {
                self.reuse = false;
            }
        }
        db_error(error)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let Some(mut conn) = self.conn.take() else {
            return;
        };
        let shared = self.shared.clone();
        let reuse = self.reuse;
        let tx_open = self.tx_open;
        let permit = self.permit.take();
        let finish = move || {
            let _ = conn.clear_statement_cache();
            let clean = !tx_open || conn.rollback().is_ok();
            if reuse && clean {
                if let Ok(mut idle) = shared.idle.lock() {
                    idle.push(Idle { conn });
                }
            } else {
                drop(conn);
            }
            drop(permit);
        };
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn_blocking(finish);
            }
            Err(_) => finish(),
        }
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, PyroError> + Send + 'static,
) -> Result<T, PyroError> {
    tokio::task::spawn_blocking(work).await.map_err(|error| {
        PyroError::Database(crate::tr!("db.firebird.backend.__1", error = error))
    })?
}

/// Keeps the SQLSTATE and the server text of a Firebird error (see
/// `error_text`) so callers such as the Excel importer can report them.
fn engine_error(error: PyroError) -> EngineError {
    let message = error.to_string();
    let mut engine = EngineError::new(message.clone());
    if let Some(start) = message.find("[SQLSTATE ") {
        let rest = &message[start + "[SQLSTATE ".len()..];
        if let Some(end) = rest.find(']') {
            engine.code = rest[..end].split(" / ").next().map(str::to_string);
            engine.server_message = Some(rest[end + 1..].trim().to_string());
        }
    } else if let Some(start) = message.find("[SQLCODE ") {
        let rest = &message[start + "[SQLCODE ".len()..];
        if let Some(end) = rest.find(']') {
            engine.code = Some(rest[..end].to_string());
            engine.server_message = Some(rest[end + 1..].trim().to_string());
        }
    }
    engine
}

pub fn error_text(error: &FbError) -> String {
    match error {
        FbError::Sql {
            msg,
            code,
            diagnostics,
        } => {
            if let Some(state) = &diagnostics.sql_state {
                format!("[SQLSTATE {state} / {code}] {}", msg.trim())
            } else {
                format!("[SQLCODE {code}] {}", msg.trim())
            }
        }
        other => other.to_string().trim().to_string(),
    }
}

fn db_error(error: FbError) -> PyroError {
    PyroError::Database(error_text(&error))
}

fn connection_error(error: FbError) -> PyroError {
    PyroError::Connection(crate::tr!(
        "db.firebird.connectError",
        v0 = error_text(&error)
    ))
}

impl FirebirdBackend {
    pub fn new(config: FirebirdConfig, max_connections: usize, read_only: bool) -> Self {
        let max_connections = max_connections.max(1);
        let legacy_encoding = resolve_legacy_encoding(Some(&config.legacy_charset));
        let display = display_database_name(&config.database);
        Self {
            shared: Arc::new(Shared {
                config,
                legacy_encoding,
                idle: Mutex::new(Vec::new()),
                slots: Arc::new(Semaphore::new(max_connections)),
                background: Arc::new(Semaphore::new(BACKGROUND_SLOTS)),
                max_connections,
                running: Mutex::new(HashMap::new()),
                read_only,
                session_user: Mutex::new(String::new()),
                database_display: Mutex::new(display),
            }),
        }
    }

    pub fn config(&self) -> &FirebirdConfig {
        &self.shared.config
    }

    fn open_connection(shared: &Shared) -> Result<SimpleConnection, PyroError> {
        let mut builder = rsfbclient::builder_pure_rust();
        builder
            .host(shared.config.host.as_str())
            .port(shared.config.port)
            .db_name(shared.config.database.as_str())
            .user(shared.config.user.as_str())
            .pass(shared.config.password.as_str())
            .charset(rsfbclient::charset::UTF_8);
        if let Some(role) = &shared.config.role {
            builder.role(role.as_str());
        }
        let conn: SimpleConnection = builder.connect().map_err(connection_error)?.into();
        Ok(conn)
    }

    /// Drops the idle connections, which died with the SSH tunnel.
    pub fn forget_idle(&self) {
        let idle = self
            .shared
            .idle
            .lock()
            .map(|mut idle| std::mem::take(&mut *idle))
            .unwrap_or_default();
        tokio::task::spawn_blocking(move || drop(idle));
    }

    async fn acquire(&self) -> Result<Lease, PyroError> {
        let permit = self
            .shared
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| PyroError::Connection(crate::tr!("db.firebird.backend.__2").into()))?;
        let idle = self.shared.idle.lock().ok().and_then(|mut idle| idle.pop());
        let shared = self.shared.clone();
        blocking(move || {
            let conn = match idle {
                Some(idle) => idle.conn,
                None => Self::open_connection(&shared)?,
            };
            Ok(Lease {
                conn: Some(conn),
                tx_open: false,
                reuse: true,
                shared,
                permit: Some(permit),
            })
        })
        .await
    }

    pub async fn server_info(&self, start: Instant) -> Result<ServerInfo, PyroError> {
        let mut lease = self.acquire().await?;
        let ping_ms = start.elapsed().as_millis() as u64;
        let shared = self.shared.clone();
        let (version, user, db_name, dialect) = blocking(move || {
            let row: Option<(String, String, String, i64)> = lease
                .conn()
                .query_first(
                    "SELECT rdb$get_context('SYSTEM','ENGINE_VERSION'), \
                     CURRENT_USER, \
                     (SELECT TRIM(MON$DATABASE_NAME) FROM MON$DATABASE), \
                     (SELECT MON$SQL_DIALECT FROM MON$DATABASE) \
                     FROM RDB$DATABASE",
                    (),
                )
                .map_err(|e| lease.fail(e))?;
            let (version, user, db_name, dialect) = row.ok_or_else(|| {
                PyroError::Connection(crate::tr!("db.firebird.backend.__3").into())
            })?;
            Ok((
                version.trim().to_string(),
                user.trim().to_string(),
                db_name.trim().to_string(),
                dialect,
            ))
        })
        .await?;

        validate_server_compatibility(&version, dialect)?;

        if let Ok(mut su) = shared.session_user.lock() {
            *su = user.clone();
        }
        let display_db = if db_name.is_empty() {
            shared.config.database.clone()
        } else {
            db_name
        };
        if let Ok(mut dd) = shared.database_display.lock() {
            *dd = display_database_name(&display_db);
        }

        Ok(super::connect::server_info(
            version, user, display_db, ping_ms,
        ))
    }

    /// Returns the execution plan of `sql` without executing it (D1 patch).
    pub async fn statement_plan(&self, sql_text: &str) -> Result<rsfbclient::StmtPlan, PyroError> {
        let mut lease = self.acquire().await?;
        let sql_text = sql::prepare(sql_text);
        blocking(move || {
            lease.begin_tx(true, false)?;
            let plan = lease
                .conn()
                .statement_plan(&sql_text, false)
                .map_err(|e| lease.fail(e))?;
            let _ = lease.rollback();
            Ok(plan)
        })
        .await
    }

    fn register_cancel(&self, lease: &mut Lease, query_id: Option<&str>) {
        let Some(query_id) = query_id else {
            return;
        };
        if let Ok(handle) = lease.conn().statement_cancel_handle() {
            if let Ok(mut running) = self.shared.running.lock() {
                running.insert(query_id.to_string(), handle);
            }
        }
    }

    fn unregister_cancel(&self, query_id: Option<&str>) {
        if let (Some(query_id), Ok(mut running)) = (query_id, self.shared.running.lock()) {
            if let Some(handle) = running.remove(query_id) {
                handle.revoke();
            }
        }
    }

    async fn filter_comparable_keys(
        &self,
        table: &str,
        conditions: Vec<crate::db::models::PrimaryKeyCondition>,
    ) -> Result<Vec<crate::db::models::PrimaryKeyCondition>, PyroError> {
        let sql = format!(
            "SELECT TRIM(rf.RDB$FIELD_NAME), f.RDB$FIELD_TYPE, COALESCE(f.RDB$DIMENSIONS, 0), \
                    CASE WHEN f.RDB$COMPUTED_SOURCE IS NOT NULL THEN 1 ELSE 0 END \
             FROM RDB$RELATION_FIELDS rf \
             JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = rf.RDB$FIELD_SOURCE \
             WHERE TRIM(rf.RDB$RELATION_NAME) = {}",
            FIREBIRD_DIALECT.string_literal(table)
        );
        let rows = self.execute_query(&sql, None).await?.rows;
        let mut skip = std::collections::HashSet::new();
        for r in rows {
            let name = r
                .first()
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let ftype = r
                .get(1)
                .and_then(crate::db::query::value_to_i64)
                .unwrap_or(0);
            let dims = r
                .get(2)
                .and_then(crate::db::query::value_to_i64)
                .unwrap_or(0);
            let is_comp = r
                .get(3)
                .and_then(crate::db::query::value_to_i64)
                .unwrap_or(0);
            // Skip BLOB (261), ARRAY (dims > 0), and COMPUTED BY columns in full-row filters.
            if ftype == 261 || dims > 0 || is_comp != 0 {
                skip.insert(name);
            }
        }
        let kept: Vec<_> = conditions
            .into_iter()
            .filter(|c| !skip.contains(&c.column))
            .collect();
        if kept.is_empty() {
            Err(PyroError::NoPrimaryKey)
        } else {
            Ok(kept)
        }
    }

    async fn edit_single_row(&self, query: ParamQuery) -> Result<(), PyroError> {
        let mut lease = self.acquire().await?;
        blocking(move || {
            lease.begin_tx(false, false)?;
            let affected = execute_bound(&mut lease, &query)?;
            if affected == 1 {
                lease.commit()
            } else {
                let _ = lease.rollback();
                ensure_single_row(affected)
            }
        })
        .await
    }
}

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

fn prefix_error(prefix: &str, error: PyroError) -> PyroError {
    match error {
        PyroError::Database(message) => PyroError::Database(format!("{prefix}: {message}")),
        other => other,
    }
}

fn bind_param(param: &SqlParam) -> SqlType {
    match param {
        SqlParam::Null => SqlType::Null,
        SqlParam::Bool(b) => SqlType::Boolean(*b),
        SqlParam::Int(i) => SqlType::Integer(*i),
        SqlParam::UInt(u) => match i64::try_from(*u) {
            Ok(i) => SqlType::Integer(i),
            Err(_) => SqlType::Text(u.to_string()),
        },
        SqlParam::Float(f) => SqlType::Floating(*f),
        SqlParam::Text(s) => SqlType::Text(s.clone()),
        SqlParam::Binary(bytes) => SqlType::Binary(bytes.clone()),
    }
}

fn execute_bound(lease: &mut Lease, query: &ParamQuery) -> Result<u64, PyroError> {
    let params: Vec<SqlType> = query.params().iter().map(bind_param).collect();
    lease.begin_tx(false, false)?;
    lease
        .conn()
        .execute(query.sql(), params)
        .map(|n| n as u64)
        .map_err(|e| lease.fail(e))
}

fn run_statement(
    lease: &mut Lease,
    raw_sql: &str,
    limit: Option<usize>,
    autocommit: bool,
) -> Result<QueryExecutionResult, PyroError> {
    let start = Instant::now();
    let sql_text = sql::prepare(raw_sql);
    if sql_text.is_empty() {
        return Ok(statement_result(0, start));
    }

    // Handle explicit transaction control commands directly on the lease.
    let upper_trim = sql::strip_leading_comments(&sql_text).to_ascii_uppercase();
    if upper_trim == "COMMIT" || upper_trim.starts_with("COMMIT ") {
        lease.commit()?;
        return Ok(statement_result(0, start));
    }
    if upper_trim == "ROLLBACK"
        || upper_trim == "ROLLBACK WORK"
        || upper_trim == "ROLLBACK TRANSACTION"
    {
        lease.rollback()?;
        return Ok(statement_result(0, start));
    }
    if upper_trim.starts_with("SET TRANSACTION") {
        let is_ro = upper_trim.contains("READ ONLY");
        let is_snap = upper_trim.contains("SNAPSHOT");
        if lease.tx_open {
            lease.commit()?;
        }
        lease.begin_tx(is_ro, is_snap)?;
        return Ok(statement_result(0, start));
    }

    if sql::alters_session(&sql_text) {
        lease.reuse = false;
    }

    let read_only_tx = lease.shared.read_only && !sql::is_read_only_safe(&sql_text);
    lease.begin_tx(read_only_tx || lease.shared.read_only, false)?;

    let stmt_type = lease
        .conn()
        .prepare_statement_type(&sql_text)
        .map_err(|e| lease.fail(e))?;
    if stmt_type == StmtType::Ddl {
        let _ = lease.conn().clear_statement_cache();
    }

    let returns_rows = matches!(stmt_type, StmtType::Select | StmtType::SelectForUpd) || {
        // INSERT/UPDATE/DELETE ... RETURNING, EXECUTE PROCEDURE with output
        // parameters or EXECUTE BLOCK RETURNS (...). An EXECUTE BLOCK without
        // RETURNS is also `ExecProcedure` but has no cursor to fetch.
        let has_returning = stmt_type == StmtType::ExecProcedure
            || upper_trim.contains("RETURNING")
            || (upper_trim.starts_with("EXECUTE") && upper_trim.contains("RETURNS"));
        if has_returning {
            lease
                .conn()
                .describe_statement(&sql_text, false)
                .map(|d| !d.columns.is_empty())
                .unwrap_or(false)
        } else {
            false
        }
    };

    // EXECUTE PROCEDURE, EXECUTE BLOCK without SUSPEND and singleton DML
    // RETURNING hand back one row from execute2: there is no cursor to fetch.
    let singleton = returns_rows && stmt_type == StmtType::ExecProcedure;
    let outcome = if singleton {
        let legacy_encoding = lease.shared.legacy_encoding;
        lease
            .conn()
            .execute_returnable::<_, Row>(&sql_text, ())
            .map(|row| {
                let elapsed = start.elapsed().as_millis() as u64;
                QueryExecutionResult {
                    message: result_set_message(1, elapsed, false),
                    columns: row
                        .cols
                        .iter()
                        .map(|column| display_column_name(&column.name))
                        .collect(),
                    rows: vec![row_to_json(&row, legacy_encoding)],
                    affected_rows: 0,
                    execution_time_ms: elapsed,
                    warning: None,
                }
            })
            .map_err(|e| lease.fail(e))
    } else if returns_rows {
        let legacy_encoding = lease.shared.legacy_encoding;
        let mut raw_columns = Vec::new();
        let mut rows = Vec::new();
        let mut truncated = false;
        let iter_res = {
            let iter =
                lease
                    .conn()
                    .query_iter_with_columns::<_, Row>(&sql_text, (), &mut raw_columns);
            match iter {
                Ok(iter) => {
                    let mut err = None;
                    for row in iter {
                        match row {
                            Ok(row) => {
                                if limit.is_some_and(|lim| rows.len() >= lim) {
                                    truncated = true;
                                    break;
                                }
                                rows.push(row_to_json(&row, legacy_encoding));
                            }
                            Err(e) => {
                                err = Some(e);
                                break;
                            }
                        }
                    }
                    match err {
                        Some(e) => Err(e),
                        None => Ok(()),
                    }
                }
                Err(e) => Err(e),
            }
        };
        match iter_res {
            Ok(()) => {
                let columns: Vec<String> =
                    raw_columns.iter().map(|c| display_column_name(c)).collect();
                let elapsed = start.elapsed().as_millis() as u64;
                Ok(QueryExecutionResult {
                    message: result_set_message(rows.len() as u64, elapsed, truncated),
                    columns,
                    rows,
                    affected_rows: 0,
                    execution_time_ms: elapsed,
                    warning: None,
                })
            }
            Err(e) => Err(lease.fail(e)),
        }
    } else {
        lease
            .conn()
            .execute(&sql_text, ())
            .map(|affected| statement_result(affected as u64, start))
            .map_err(|e| lease.fail(e))
    };

    match outcome {
        Ok(result) => {
            if autocommit {
                lease.commit()?;
            }
            Ok(result)
        }
        Err(error) => {
            if autocommit {
                let _ = lease.rollback();
            }
            Err(error)
        }
    }
}

fn run_script(
    lease: &mut Lease,
    statements: &[String],
    query_id: Option<&str>,
    stop_on_error: bool,
) -> ScriptExecutionResult {
    let start = Instant::now();
    let autocommit = !statements.iter().any(|s| sql::is_transaction_control(s));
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
    for (idx, statement) in statements.iter().enumerate() {
        let stmt_start = Instant::now();
        match run_statement(
            lease,
            statement,
            Some(DEFAULT_MAX_INTERACTIVE_ROWS),
            autocommit,
        ) {
            Ok(result) => results.push(ScriptStatementResult::from_query_result(
                idx,
                statement.clone(),
                result,
            )),
            Err(error) => {
                let message = error.to_string();
                results.push(ScriptStatementResult {
                    statement_index: idx,
                    sql: statement.clone(),
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 0,
                    execution_time_ms: stmt_start.elapsed().as_millis() as u64,
                    message: format!("Error: {message}"),
                    warning: None,
                    is_result_set: crate::db::safe_mode::returns_result_set(statement),
                    error: Some(message.clone()),
                });
                failed_idx = Some(idx);
                overall_error = Some(message);
                if stop_on_error || lease.conn.is_none() || !lease.reuse {
                    break;
                }
            }
        }
        progress(idx + 1);
    }
    ScriptExecutionResult {
        statements: results,
        total_time_ms: start.elapsed().as_millis() as u64,
        success: overall_error.is_none(),
        error: overall_error,
        failed_statement_index: failed_idx,
    }
}

impl DatabaseBackend for FirebirdBackend {
    fn engine(&self) -> DbEngine {
        DbEngine::Firebird
    }

    fn explain_plan<'a>(
        &'a self,
        sql_text: &'a str,
    ) -> BoxFuture<'a, Result<(Option<String>, Option<String>), PyroError>> {
        async move {
            // One round trip returns both the legacy PLAN line and the
            // explained tree (rsfbclient#243).
            let plan = self.statement_plan(sql_text).await?;
            Ok((plan.plan, plan.explained))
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
        _database: Option<&'a str>,
        query_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let mut lease = self.acquire().await?;
            self.register_cancel(&mut lease, query_id);
            let sql = sql.to_string();
            let result = blocking(move || {
                run_statement(&mut lease, &sql, Some(DEFAULT_MAX_INTERACTIVE_ROWS), true)
            })
            .await;
            self.unregister_cancel(query_id);
            result
        }
        .boxed()
    }

    fn execute_batch<'a>(
        &'a self,
        queries: &'a [&'a str],
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<QueryExecutionResult>, PyroError>> {
        async move {
            let mut lease = self.acquire().await?;
            let queries: Vec<String> = queries.iter().map(|q| q.to_string()).collect();
            blocking(move || {
                queries
                    .iter()
                    .map(|sql| {
                        run_statement(&mut lease, sql, Some(DEFAULT_MAX_INTERACTIVE_ROWS), true)
                    })
                    .collect()
            })
            .await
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
            let mut lease = self.acquire().await?;
            self.register_cancel(&mut lease, query_id);
            let statements = statements.to_vec();
            let id = query_id.map(str::to_string);
            let result = blocking(move || {
                Ok(run_script(
                    &mut lease,
                    &statements,
                    id.as_deref(),
                    stop_on_error,
                ))
            })
            .await;
            self.unregister_cancel(query_id);
            result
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
                .and_then(|running| running.get(query_id).cloned());
            let Some(handle) = handle else {
                return Ok(false);
            };
            blocking(move || {
                handle.request().map_err(|e| {
                    PyroError::Database(crate::tr!("db.firebird.backend.__6", v0 = error_text(&e)))
                })
            })
            .await
        }
        .boxed()
    }

    fn update_cell<'a>(
        &'a self,
        req: &'a CellUpdateRequest,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let mut req = req.clone();
            req.primary_keys = self
                .filter_comparable_keys(&req.table, req.primary_keys)
                .await?;
            let query = cell_update_query_with(&FIREBIRD_DIALECT, &req, &[], false)?;
            self.edit_single_row(query)
                .await
                .map_err(|error| prefix_error(&crate::tr!("db.backend.cellUpdateError"), error))
        }
        .boxed()
    }

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let mut req = req.clone();
            req.primary_keys = self
                .filter_comparable_keys(&req.table, req.primary_keys)
                .await?;
            let query = row_delete_query_with(&FIREBIRD_DIALECT, &req, &[], false)?;
            self.edit_single_row(query)
                .await
                .map_err(|error| prefix_error(&crate::tr!("common.db_postgres_backend__b1"), error))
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
            let mut lease = self.acquire().await?;
            let statements = statements.to_vec();
            blocking(move || {
                lease.begin_tx(false, false)?;
                for (idx, statement) in statements.iter().enumerate() {
                    if let Err(error) = run_statement(&mut lease, statement, Some(0), false) {
                        let _ = lease.rollback();
                        return Err(PyroError::Database(crate::tr!(
                            "db.firebird.backend.__7",
                            v0 = idx + 1,
                            error = error
                        )));
                    }
                }
                lease.commit()?;
                Ok(statements.len())
            })
            .await
        }
        .boxed()
    }

    fn stream_rows<'a>(
        &'a self,
        sql: &'a str,
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<RowStream, EngineError>> {
        async move {
            let lease = self.acquire().await.map_err(engine_error)?;
            Ok(spawn_row_stream(lease, sql::prepare(sql)))
        }
        .boxed()
    }

    fn stream_transfer_rows<'a>(
        &'a self,
        sql_text: &'a str,
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<TransferRowStream, EngineError>> {
        async move {
            let lease = self.acquire().await.map_err(engine_error)?;
            Ok(spawn_transfer_row_stream(lease, sql::prepare(sql_text)))
        }
        .boxed()
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    fn begin_transaction(&self) -> BoxFuture<'_, Result<Box<dyn BackendTransaction>, EngineError>> {
        async move {
            let mut lease = self.acquire().await.map_err(engine_error)?;
            let lease = blocking(move || {
                lease.begin_tx(false, false)?;
                Ok(lease)
            })
            .await
            .map_err(engine_error)?;
            Ok(Box::new(FirebirdTransaction { lease: Some(lease) }) as Box<dyn BackendTransaction>)
        }
        .boxed()
    }

    fn execute_params<'a>(
        &'a self,
        query: &'a ParamQuery,
    ) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let mut lease = self.acquire().await.map_err(engine_error)?;
            let query = query.clone();
            blocking(move || {
                let affected = execute_bound(&mut lease, &query)?;
                lease.commit()?;
                Ok(affected)
            })
            .await
            .map_err(engine_error)
        }
        .boxed()
    }

    fn table_transactionality<'a>(
        &'a self,
        _database: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<TableTransactionality, EngineError>> {
        async move {
            let sql = format!(
                "SELECT COUNT(*) FROM RDB$RELATIONS \
                 WHERE TRIM(RDB$RELATION_NAME) = {} \
                 AND COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
                 AND RDB$VIEW_BLR IS NULL",
                FIREBIRD_DIALECT.string_literal(table)
            );
            let result = self.execute_query(&sql, None).await.map_err(engine_error)?;
            let exists = result
                .rows
                .first()
                .and_then(|row| row.first())
                .and_then(crate::db::query::value_to_i64)
                .unwrap_or(0)
                > 0;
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
            let mut lease = self.acquire().await?;
            lease.reuse = false;
            Ok(Box::new(FirebirdSession::new(lease, false)) as Box<dyn PinnedSession>)
        }
        .boxed()
    }

    /// `SNAPSHOT READ ONLY` (`Concurrency` + `ReadOnly`) sees one consistent
    /// snapshot of every table.
    fn open_snapshot_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let mut lease = self.acquire().await?;
            lease.reuse = false;
            let lease = blocking(move || {
                lease.begin_tx(true, true)?;
                Ok(lease)
            })
            .await?;
            Ok(Box::new(FirebirdSession::new(lease, false)) as Box<dyn PinnedSession>)
        }
        .boxed()
    }

    fn open_dedicated_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let mut lease = self.acquire().await?;
            lease.reuse = false;
            Ok(Box::new(FirebirdSession::new(lease, true)) as Box<dyn PinnedSession>)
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
                .map_err(|_| PyroError::Connection(crate::tr!("db.firebird.backend.__2").into()))?;
            Ok(BackgroundSlotGuard::from_permit(permit))
        }
        .boxed()
    }

    fn pool_stats(&self) -> Option<PoolStats> {
        let idle = self.shared.idle.lock().map(|idle| idle.len()).unwrap_or(0);
        let busy = self.shared.max_connections - self.shared.slots.available_permits();
        Some(PoolStats {
            size: (idle + busy) as u32,
            idle,
            max_connections: self.shared.max_connections as u32,
            max_background_slots: BACKGROUND_SLOTS,
            available_background_slots: self.shared.background.available_permits(),
        })
    }

    fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        async move {
            self.shared.slots.close();
            self.shared.background.close();
            let idle: Vec<Idle> = self
                .shared
                .idle
                .lock()
                .map(|mut idle| std::mem::take(&mut *idle))
                .unwrap_or_default();
            let _ = tokio::task::spawn_blocking(move || drop(idle)).await;
        }
        .boxed()
    }
}

struct FirebirdSession {
    lease: Option<Lease>,
    autocommit: bool,
}

impl FirebirdSession {
    fn new(lease: Lease, autocommit: bool) -> Self {
        Self {
            lease: Some(lease),
            autocommit,
        }
    }
}

impl PinnedSession for FirebirdSession {
    fn query<'a>(
        &'a mut self,
        sql: &'a str,
        _database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let mut lease = self.lease.take().ok_or_else(|| {
                PyroError::InvalidOperation(crate::tr!("common.db_backend___5").into())
            })?;
            let sql = sql.to_string();
            let autocommit = self.autocommit;
            let (lease, result) = blocking(move || {
                let result = run_statement(
                    &mut lease,
                    &sql,
                    Some(DEFAULT_MAX_INTERACTIVE_ROWS),
                    autocommit,
                );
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
        async move {
            drop(lease);
        }
        .boxed()
    }
}

struct FirebirdTransaction {
    lease: Option<Lease>,
}

impl FirebirdTransaction {
    async fn with_lease<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Lease) -> Result<T, PyroError> + Send + 'static,
    ) -> Result<T, EngineError> {
        let mut lease = self
            .lease
            .take()
            .ok_or_else(|| EngineError::new(&crate::tr!("db.firebird.backend.__9")))?;
        let (lease, result) = blocking(move || {
            let result = work(&mut lease);
            Ok((lease, result))
        })
        .await
        .map_err(engine_error)?;
        self.lease = Some(lease);
        result.map_err(engine_error)
    }
}

impl BackendTransaction for FirebirdTransaction {
    fn execute<'a>(&'a mut self, query: &'a ParamQuery) -> BoxFuture<'a, Result<u64, EngineError>> {
        let query = query.clone();
        async move {
            self.with_lease(move |lease| execute_bound(lease, &query))
                .await
        }
        .boxed()
    }

    fn commit(mut self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        async move { self.with_lease(|lease| lease.commit()).await }.boxed()
    }

    fn rollback(mut self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        async move { self.with_lease(|lease| lease.rollback()).await }.boxed()
    }
}

fn spawn_transfer_row_stream(mut lease: Lease, sql_text: String) -> TransferRowStream {
    let (sender, receiver) =
        mpsc::channel::<Result<Vec<serde_json::Value>, EngineError>>(TRANSFER_ROW_STREAM_BUFFER);
    tokio::task::spawn_blocking(move || {
        let send_fb_error = |error: FbError, lease: &mut Lease| {
            let error = lease.fail(error);
            let message = engine_error(error).with_context(&crate::tr!("db.firebird.backend.__10"));
            let _ = sender.blocking_send(Err(message));
        };
        if let Err(error) = lease.begin_tx(true, false) {
            let _ = sender.blocking_send(Err(engine_error(error)));
            return;
        }
        let legacy_encoding = lease.shared.legacy_encoding;
        let mut raw_columns = Vec::new();
        let stream_outcome: Result<bool, FbError> = {
            match lease
                .conn()
                .query_iter_with_columns::<_, Row>(&sql_text, (), &mut raw_columns)
            {
                Ok(iter) => {
                    let mut finished = Ok(true);
                    for row in iter {
                        match row {
                            Ok(row) => {
                                if sender
                                    .blocking_send(Ok(row_to_json(&row, legacy_encoding)))
                                    .is_err()
                                {
                                    finished = Ok(false);
                                    break;
                                }
                            }
                            Err(error) => {
                                finished = Err(error);
                                break;
                            }
                        }
                    }
                    finished
                }
                Err(error) => Err(error),
            }
        };
        match stream_outcome {
            Ok(true) => {
                if let Err(error) = lease.commit() {
                    let message =
                        engine_error(error).with_context(&crate::tr!("db.firebird.backend._b2"));
                    let _ = sender.blocking_send(Err(message));
                }
            }
            Ok(false) => {}
            Err(error) => send_fb_error(error, &mut lease),
        }
    });
    stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|item| (item, receiver))
    })
    .boxed()
}

fn spawn_row_stream(mut lease: Lease, sql_text: String) -> RowStream {
    let (sender, receiver) = mpsc::channel::<Result<RowStreamItem, EngineError>>(ROW_STREAM_BUFFER);
    tokio::task::spawn_blocking(move || {
        let send_fb_error = |error: FbError, lease: &mut Lease| {
            let error = lease.fail(error);
            let _ = sender.blocking_send(Err(
                engine_error(error).with_context(&crate::tr!("common.db_sqlx_support___5"))
            ));
        };
        if let Err(error) = lease.begin_tx(true, false) {
            let _ = sender.blocking_send(Err(engine_error(error)));
            return;
        }
        let legacy_encoding = lease.shared.legacy_encoding;
        let mut raw_columns = Vec::new();
        let stream_outcome: Result<bool, FbError> = {
            match lease
                .conn()
                .query_iter_with_columns::<_, Row>(&sql_text, (), &mut raw_columns)
            {
                Ok(iter) => {
                    let names: Vec<String> =
                        raw_columns.iter().map(|c| display_column_name(c)).collect();
                    if sender
                        .blocking_send(Ok(RowStreamItem::Columns(names)))
                        .is_err()
                    {
                        Ok(false)
                    } else {
                        let mut finished = Ok(true);
                        for row in iter {
                            match row {
                                Ok(row) => {
                                    let item =
                                        export_row(&row, legacy_encoding).map(RowStreamItem::Row);
                                    if sender.blocking_send(item).is_err() {
                                        finished = Ok(false);
                                        break;
                                    }
                                }
                                Err(error) => {
                                    finished = Err(error);
                                    break;
                                }
                            }
                        }
                        finished
                    }
                }
                Err(error) => Err(error),
            }
        };
        match stream_outcome {
            Ok(true) => {
                let _ = lease.commit();
            }
            Ok(false) => {}
            Err(error) => send_fb_error(error, &mut lease),
        }
    });
    stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|item| (item, receiver))
    })
    .boxed()
}
