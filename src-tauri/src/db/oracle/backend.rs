//! Oracle backend over the synchronous `oracledb` driver. Connections live
//! in a small pool of our own (the driver's pool cannot discard a connection
//! whose session state must not be reused) and every call runs on Tokio's
//! blocking threads.
//!
//! Oracle has no autocommit: each editor statement is committed after it
//! runs, unless the script controls its own transaction (`COMMIT`,
//! `ROLLBACK`, `SAVEPOINT`). Read-only connections open every unit of work
//! with `SET TRANSACTION READ ONLY`, so the server rejects writes too.

use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt};
use futures_util::FutureExt;
use oracledb::{Connection, ToDbValue};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

use super::row::{export_row, metadata_kinds, row_to_json};
use super::sql;
use crate::db::backend::{
    BackendTransaction, BackgroundSlotGuard, DatabaseBackend, EngineError, PinnedSession,
    RowStream, RowStreamItem, TableTransactionality,
};
use crate::db::dialect::{non_blank, Dialect, ORACLE_DIALECT};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::{
    CellUpdateRequest, DeleteRowRequest, PoolStats, QueryExecutionResult, ScriptExecutionResult,
    ScriptStatementResult, ServerInfo,
};
use crate::db::param_query::{ParamQuery, SqlParam};
use crate::db::query::DEFAULT_MAX_INTERACTIVE_ROWS;
use crate::db::row_filter::{cell_update_query_with, row_delete_query_with, target_database};
use crate::db::sqlx_support::{result_set_message, statement_result};

pub const DEFAULT_MAX_POOL_CONNECTIONS: usize = 8;
const BACKGROUND_SLOTS: usize = 2;
/// Rows per round trip.
const FETCH_ARRAY_SIZE: u32 = 500;
/// `DBMS_OUTPUT` lines kept per statement.
const MAX_OUTPUT_LINES: usize = 2000;
const ROW_STREAM_BUFFER: usize = 256;

/// Formats the grid writes back: implicit conversions of edited text use them.
const SESSION_SETUP: &str = "ALTER SESSION SET \
     NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS' \
     NLS_TIMESTAMP_FORMAT = 'YYYY-MM-DD HH24:MI:SS.FF' \
     NLS_TIMESTAMP_TZ_FORMAT = 'YYYY-MM-DD HH24:MI:SS.FF TZH:TZM' \
     NLS_NUMERIC_CHARACTERS = '.,'";

struct Idle {
    conn: Connection,
    schema: String,
}

struct Shared {
    config: oracledb::Config,
    idle: Mutex<Vec<Idle>>,
    slots: Arc<Semaphore>,
    background: Arc<Semaphore>,
    max_connections: usize,
    /// Query id -> (SID, SERIAL#) of the session running it.
    running: Mutex<HashMap<String, (usize, usize)>>,
    read_only: bool,
    session_user: Mutex<String>,
}

#[derive(Clone)]
pub struct OracleBackend {
    shared: Arc<Shared>,
}

/// A connection taken from the pool. Dropping it rolls back whatever is
/// still open and returns the connection, or closes it when its session
/// must not be reused.
struct Lease {
    conn: Option<Connection>,
    schema: String,
    /// May hold uncommitted work.
    dirty: bool,
    /// Inside `SET TRANSACTION READ ONLY`.
    read_only_tx: bool,
    reuse: bool,
    shared: Arc<Shared>,
    permit: Option<OwnedSemaphorePermit>,
}

impl Lease {
    fn conn(&self) -> &Connection {
        self.conn.as_ref().expect("Oracle lease without connection")
    }

    fn commit(&mut self) -> Result<(), PyroError> {
        let result = if self.shared.read_only {
            self.conn().rollback()
        } else {
            self.conn().commit()
        };
        result.map_err(|error| self.fail(error))?;
        self.dirty = false;
        self.read_only_tx = false;
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), PyroError> {
        self.conn().rollback().map_err(|error| self.fail(error))?;
        self.dirty = false;
        self.read_only_tx = false;
        Ok(())
    }

    /// Starts a unit of work. On read-only connections, statements that may
    /// write (`guard`) run inside `SET TRANSACTION READ ONLY`, so the server
    /// itself rejects them. Plain queries skip it: a read-only transaction
    /// fails with ORA-01466 on tables whose definition just changed.
    fn begin(&mut self, guard: bool) -> Result<(), PyroError> {
        if self.shared.read_only && guard && !self.read_only_tx {
            if self.dirty {
                self.rollback()?;
            }
            self.conn()
                .execute("SET TRANSACTION READ ONLY", &[])
                .map_err(|error| self.fail(error))?;
            self.read_only_tx = true;
        }
        self.dirty = true;
        Ok(())
    }

    /// Converts a driver error; errors outside the database (network,
    /// protocol) leave the connection unusable.
    fn fail(&mut self, error: oracledb::Error) -> PyroError {
        if error.db_error_code().is_none() {
            self.reuse = false;
        }
        db_error(error)
    }

    fn set_schema(&mut self, schema: &str) -> Result<(), PyroError> {
        if self.schema == schema {
            return Ok(());
        }
        let sql = format!(
            "ALTER SESSION SET CURRENT_SCHEMA = {}",
            ORACLE_DIALECT.quote_name(schema)
        );
        self.conn().execute(&sql, &[]).map_err(|error| {
            PyroError::Database(crate::tr!("db.oracle.backend.__1", v0 = error_text(&error)))
        })?;
        self.schema = schema.to_string();
        Ok(())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        let shared = self.shared.clone();
        let reuse = self.reuse;
        let dirty = self.dirty;
        let schema = std::mem::take(&mut self.schema);
        let permit = self.permit.take();
        let finish = move || {
            if reuse && (!dirty || conn.rollback().is_ok()) {
                if let Ok(mut idle) = shared.idle.lock() {
                    idle.push(Idle { conn, schema });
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

/// Runs a driver call on a blocking thread.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, PyroError> + Send + 'static,
) -> Result<T, PyroError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| PyroError::Database(crate::tr!("db.oracle.backend.__2", error = error)))?
}

pub fn error_text(error: &oracledb::Error) -> String {
    error.to_string().trim().to_string()
}

fn db_error(error: oracledb::Error) -> PyroError {
    PyroError::Database(error_text(&error))
}

fn connection_error(error: oracledb::Error) -> PyroError {
    PyroError::Connection(crate::tr!(
        "db.oracle.connectError",
        v0 = error_text(&error)
    ))
}

impl OracleBackend {
    pub fn new(config: oracledb::Config, max_connections: usize, read_only: bool) -> Self {
        let max_connections = max_connections.max(1);
        Self {
            shared: Arc::new(Shared {
                config,
                idle: Mutex::new(Vec::new()),
                slots: Arc::new(Semaphore::new(max_connections)),
                background: Arc::new(Semaphore::new(BACKGROUND_SLOTS)),
                max_connections,
                running: Mutex::new(HashMap::new()),
                read_only,
                session_user: Mutex::new(String::new()),
            }),
        }
    }

    /// Opens a new session with the formats the grid relies on.
    fn open_connection(shared: &Shared) -> Result<(Connection, String), PyroError> {
        let conn = oracledb::connect(shared.config.clone()).map_err(connection_error)?;
        conn.execute(SESSION_SETUP, &[]).map_err(db_error)?;
        conn.execute("BEGIN DBMS_OUTPUT.ENABLE(NULL); END;", &[])
            .map_err(db_error)?;
        let row = conn
            .query_row(
                "SELECT SYS_CONTEXT('USERENV', 'SESSION_USER'), \
                 SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM dual",
                &[],
            )
            .map_err(db_error)?;
        let user: String = row.get(0).map_err(db_error)?;
        let schema: String = row.get(1).map_err(db_error)?;
        if let Ok(mut session_user) = shared.session_user.lock() {
            *session_user = user;
        }
        Ok((conn, schema))
    }

    fn session_user(&self) -> String {
        self.shared
            .session_user
            .lock()
            .map(|user| user.clone())
            .unwrap_or_default()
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

    /// Connection whose current schema is `schema` (PyroStudio's "database"),
    /// or the session user's own schema without one.
    async fn acquire(&self, schema: Option<&str>) -> Result<Lease, PyroError> {
        let permit = self
            .shared
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| PyroError::Connection(crate::tr!("db.oracle.backend.__3").into()))?;
        let idle = self.shared.idle.lock().ok().and_then(|mut idle| idle.pop());
        let shared = self.shared.clone();
        let target = non_blank(schema).map(str::to_string);
        blocking(move || {
            let (conn, current) = match idle {
                Some(idle) => (idle.conn, idle.schema),
                None => Self::open_connection(&shared)?,
            };
            let mut lease = Lease {
                conn: Some(conn),
                schema: current,
                dirty: false,
                read_only_tx: false,
                reuse: true,
                shared: shared.clone(),
                permit: Some(permit),
            };
            let target = target.unwrap_or_else(|| {
                shared
                    .session_user
                    .lock()
                    .map(|u| u.clone())
                    .unwrap_or_default()
            });
            if !target.is_empty() {
                lease.set_schema(&target)?;
            }
            Ok(lease)
        })
        .await
    }

    pub async fn server_info(&self, start: Instant) -> Result<ServerInfo, PyroError> {
        let lease = self.acquire(None).await?;
        let ping_ms = start.elapsed().as_millis() as u64;
        let (version, schema) = blocking(move || {
            let version = lease
                .conn()
                .version()
                .map(|v| v.to_string())
                .map_err(db_error)?;
            Ok((version, lease.schema.clone()))
        })
        .await?;
        Ok(super::connect::server_info(
            version,
            self.session_user(),
            Some(schema),
            ping_ms,
        ))
    }

    fn register(&self, lease: &Lease, query_id: Option<&str>) {
        let Some(query_id) = query_id else {
            return;
        };
        let conn = lease.conn();
        if let (Ok(sid), Ok(serial)) = (conn.session_id(), conn.serial_num()) {
            if let Ok(mut running) = self.shared.running.lock() {
                running.insert(query_id.to_string(), (sid, serial));
            }
        }
    }

    fn unregister(&self, query_id: Option<&str>) {
        if let (Some(query_id), Ok(mut running)) = (query_id, self.shared.running.lock()) {
            running.remove(query_id);
        }
    }

    /// How a grid edit addresses one row of `table`: LOBs are compared with
    /// `DBMS_LOB.COMPARE`, columns without any comparison (`BLOB`, `LONG`,
    /// `XMLType`, object types) are left out of the key, and tables narrow
    /// the key to one `ROWID`, like `LIMIT 1`.
    async fn edit_target(&self, schema: &str, table: &str) -> Result<EditTarget, PyroError> {
        let owner = super::introspector::owner_sql(target_database(schema).unwrap_or(""));
        let table_lit = ORACLE_DIALECT.string_literal(table);
        let sql = format!(
            "SELECT c.column_name, c.data_type, \
                (SELECT COUNT(*) FROM all_tables t WHERE t.owner = c.owner \
                 AND t.table_name = c.table_name) \
             FROM all_tab_cols c WHERE c.owner = {owner} AND c.table_name = {table_lit} \
             AND c.hidden_column = 'NO'"
        );
        let rows = self.execute_query(&sql, None).await?.rows;
        let mut target = EditTarget::default();
        for row in &rows {
            let name = row.first().and_then(|v| v.as_str()).unwrap_or_default();
            let data_type = row.get(1).and_then(|v| v.as_str()).unwrap_or_default();
            match key_comparison(data_type) {
                KeyComparison::Equal => {}
                KeyComparison::Text => target.text_columns.push(name.to_string()),
                KeyComparison::Skip => target.skipped_columns.push(name.to_string()),
            }
            target.by_rowid = row.get(2).and_then(crate::db::query::value_to_i64) == Some(1);
        }
        Ok(target)
    }

    /// Runs a grid edit and keeps it only when it touched exactly one row.
    async fn edit_single_row(&self, query: ParamQuery) -> Result<(), PyroError> {
        let mut lease = self.acquire(None).await?;
        blocking(move || {
            lease.begin(true)?;
            let affected = execute_bound(&mut lease, &query)?;
            if affected == 1 {
                lease.commit()
            } else {
                lease.rollback()?;
                ensure_single_row(affected)
            }
        })
        .await
    }
}

#[derive(Default)]
struct EditTarget {
    text_columns: Vec<String>,
    skipped_columns: Vec<String>,
    by_rowid: bool,
}

impl EditTarget {
    /// Key conditions the server can compare. With none left the row
    /// cannot be told apart.
    fn comparable(
        &self,
        conditions: Vec<crate::db::models::PrimaryKeyCondition>,
    ) -> Result<Vec<crate::db::models::PrimaryKeyCondition>, PyroError> {
        let kept: Vec<_> = conditions
            .into_iter()
            .filter(|c| !self.skipped_columns.contains(&c.column))
            .collect();
        if kept.is_empty() {
            Err(PyroError::NoPrimaryKey)
        } else {
            Ok(kept)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum KeyComparison {
    Equal,
    /// `CLOB`/`NCLOB`: `DBMS_LOB.COMPARE`.
    Text,
    Skip,
}

/// How a column of `data_type` can take part in a row filter.
fn key_comparison(data_type: &str) -> KeyComparison {
    let upper = data_type.to_ascii_uppercase();
    let comparable = [
        "NUMBER",
        "FLOAT",
        "BINARY_",
        "INTEGER",
        "VARCHAR",
        "NVARCHAR",
        "CHAR",
        "NCHAR",
        "RAW",
        "DATE",
        "TIMESTAMP",
        "INTERVAL",
        "BOOLEAN",
        "ROWID",
        "UROWID",
    ];
    if matches!(upper.as_str(), "CLOB" | "NCLOB") {
        KeyComparison::Text
    } else if comparable.iter().any(|prefix| upper.starts_with(prefix)) {
        KeyComparison::Equal
    } else {
        KeyComparison::Skip
    }
}

fn prefix_error(prefix: &str, error: PyroError) -> PyroError {
    match error {
        PyroError::Database(message) => PyroError::Database(format!("{prefix}: {message}")),
        other => other,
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

/// Bound value for the driver. Booleans go as 1/0, which every release
/// accepts (BOOLEAN columns exist only since 23ai).
fn bind_value(param: &SqlParam) -> Result<Box<dyn ToDbValue + Send>, PyroError> {
    match param {
        SqlParam::Null => Ok(Box::new(None::<String>)),
        SqlParam::Bool(flag) => Ok(Box::new(i64::from(*flag))),
        SqlParam::Int(value) => Ok(Box::new(*value)),
        SqlParam::UInt(value) => Ok(match i64::try_from(*value) {
            Ok(value) => Box::new(value),
            Err(_) => Box::new(value.to_string()),
        }),
        SqlParam::Float(value) => Ok(Box::new(*value)),
        SqlParam::Text(text) => Ok(Box::new(text.clone())),
        // rust-oracledb accepts Vec<u8> as a binary bind and can insert it
        // into both RAW and BLOB columns without text/hex conversion.
        SqlParam::Binary(bytes) => Ok(Box::new(bytes.clone())),
    }
}

/// Rewrites each `?` placeholder (outside quotes) as `:1`, `:2`...
#[cfg(test)]
mod binary_bind_tests {
    use super::*;

    #[test]
    fn binary_parameters_are_bound_as_raw_bytes() {
        let bytes = vec![0x00, 0x7F, 0x80, 0xFF];
        assert!(bind_value(&SqlParam::Binary(bytes)).is_ok());
        assert!(bind_value(&SqlParam::Binary(Vec::new())).is_ok());
    }
}

pub fn numbered_placeholders(sql: &str, expected: usize) -> Result<String, EngineError> {
    let mut out = String::with_capacity(sql.len() + expected * 2);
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
                    next += 1;
                    out.push_str(&format!(":{next}"));
                }
                _ => out.push(ch),
            },
        }
    }
    if next != expected {
        return Err(EngineError::new(crate::tr!("db.params.markerPerParam")));
    }
    Ok(out)
}

fn execute_bound(lease: &mut Lease, query: &ParamQuery) -> Result<u64, PyroError> {
    let sql = numbered_placeholders(query.sql(), query.params().len())
        .map_err(|error| PyroError::Database(error.to_string()))?;
    let values: Vec<Box<dyn ToDbValue + Send>> = query
        .params()
        .iter()
        .map(bind_value)
        .collect::<Result<_, _>>()?;
    let params: Vec<&dyn ToDbValue> = values
        .iter()
        .map(|value| value.as_ref() as &dyn ToDbValue)
        .collect();
    lease.begin(true)?;
    let result = lease.conn().execute(&sql, &params);
    result
        .map(|result| result.rows_affected())
        .map_err(|error| lease.fail(error))
}

/// Lines written with `DBMS_OUTPUT` by the last PL/SQL call.
fn read_output(conn: &Connection) -> Vec<String> {
    let mut lines = Vec::new();
    while lines.len() < MAX_OUTPUT_LINES {
        let Ok(mut result) = conn.execute_named(
            "BEGIN DBMS_OUTPUT.GET_LINE(:l, :s); END;",
            &[
                ("l", &oracledb::DB_TYPE_VARCHAR),
                ("s", &oracledb::DB_TYPE_NUMBER),
            ],
        ) else {
            break;
        };
        let out = result.out_bind_data();
        let status: i64 = out.get("s").unwrap_or(1);
        if status != 0 {
            break;
        }
        let line: Option<String> = out.get("l").unwrap_or(None);
        lines.push(line.unwrap_or_default());
    }
    lines
}

/// Compilation errors of the PL/SQL unit just created.
fn compile_errors(conn: &Connection, sql: &str) -> Option<String> {
    let warning = conn.last_warning().ok().flatten()?;
    let words: Vec<String> = sql::strip_leading_comments(sql)
        .split(|c: char| c.is_whitespace() || c == '(')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let mut detail = Vec::new();
    // Name after the object kind: CREATE ... PROCEDURE [schema.]name
    let name = words
        .iter()
        .position(|w| {
            matches!(
                w.to_ascii_uppercase().as_str(),
                "PROCEDURE" | "FUNCTION" | "PACKAGE" | "TRIGGER" | "TYPE" | "BODY"
            )
        })
        .and_then(|i| {
            let next = words.get(i + 1)?;
            if next.eq_ignore_ascii_case("BODY") {
                words.get(i + 2)
            } else {
                Some(next)
            }
        })
        .map(|name| name.rsplit('.').next().unwrap_or(name).to_string());
    if let Some(name) = name {
        let name = if name.starts_with('"') {
            name.trim_matches('"').to_string()
        } else {
            name.to_ascii_uppercase()
        };
        if let Ok(cursor) = conn.query(
            "SELECT line, position, text FROM user_errors WHERE name = :1 \
             ORDER BY type, sequence",
            &[&name],
        ) {
            for row in cursor.flatten().take(50) {
                let line: i64 = row.get(0).unwrap_or(0);
                let position: i64 = row.get(1).unwrap_or(0);
                let text: String = row.get(2).unwrap_or_default();
                detail.push(format!("{line}/{position}: {}", text.trim()));
            }
        }
    }
    if detail.is_empty() {
        Some(warning)
    } else {
        Some(format!("{warning}\n{}", detail.join("\n")))
    }
}

/// Runs one editor statement on the lease. `autocommit` ends the unit of
/// work afterwards.
fn run_statement(
    lease: &mut Lease,
    raw_sql: &str,
    limit: Option<usize>,
    autocommit: bool,
) -> Result<QueryExecutionResult, PyroError> {
    let start = Instant::now();
    let sql = sql::prepare(raw_sql);
    if sql.is_empty() {
        return Ok(statement_result(0, start));
    }
    if sql::alters_session(&sql) {
        lease.reuse = false;
    }
    lease.begin(!sql::is_read_only_safe(&sql))?;
    let plsql_unit = sql::is_plsql_unit(&sql);
    let outcome = run_prepared(lease, &sql, limit, start);
    let mut result = match outcome {
        Ok(result) => result,
        Err(error) => {
            if autocommit {
                let _ = lease.rollback();
            }
            return Err(error);
        }
    };
    if plsql_unit {
        if let Some(errors) = compile_errors(lease.conn(), &sql) {
            result.warning = Some(errors);
        }
        let output = read_output(lease.conn());
        if !output.is_empty() {
            result.message = format!("{}\n{}", result.message, output.join("\n"));
        }
    }
    if autocommit {
        lease.commit()?;
    }
    Ok(result)
}

fn run_prepared(
    lease: &mut Lease,
    sql: &str,
    limit: Option<usize>,
    start: Instant,
) -> Result<QueryExecutionResult, PyroError> {
    let statement = lease
        .conn()
        .statement(sql)
        .and_then(|builder| builder.fetch_array_size(FETCH_ARRAY_SIZE).build());
    let mut statement = statement.map_err(|error| lease.fail(error))?;
    if !statement.is_query() {
        let result = statement.execute(&[]).map_err(|error| lease.fail(error))?;
        return Ok(statement_result(result.rows_affected(), start));
    }
    let cursor = statement.query(&[]).map_err(|error| lease.fail(error))?;
    let columns: Vec<String> = cursor
        .columns()
        .iter()
        .map(|column| column.name().to_string())
        .collect();
    let kinds = metadata_kinds(cursor.columns());
    let mut rows = Vec::new();
    let mut truncated = false;
    for row in cursor {
        let row = row.map_err(|error| lease.fail(error))?;
        if limit.is_some_and(|limit| rows.len() >= limit) {
            truncated = true;
            break;
        }
        rows.push(row_to_json(&row, &kinds));
    }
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
                if stop_on_error || lease.conn.is_none() {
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

impl DatabaseBackend for OracleBackend {
    fn engine(&self) -> DbEngine {
        DbEngine::Oracle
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
            let mut lease = self.acquire(database).await?;
            self.register(&lease, query_id);
            let sql = sql.to_string();
            let result = blocking(move || {
                run_statement(&mut lease, &sql, Some(DEFAULT_MAX_INTERACTIVE_ROWS), true)
            })
            .await;
            self.unregister(query_id);
            result
        }
        .boxed()
    }

    fn execute_batch<'a>(
        &'a self,
        queries: &'a [&'a str],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<QueryExecutionResult>, PyroError>> {
        async move {
            let mut lease = self.acquire(database).await?;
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
        database: Option<&'a str>,
        query_id: Option<&'a str>,
        stop_on_error: bool,
    ) -> BoxFuture<'a, Result<ScriptExecutionResult, PyroError>> {
        async move {
            let mut lease = self.acquire(database).await?;
            self.register(&lease, query_id);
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
            self.unregister(query_id);
            result
        }
        .boxed()
    }

    /// `ALTER SYSTEM CANCEL SQL` from another session; it needs the
    /// `ALTER SYSTEM` privilege.
    fn cancel_query<'a>(&'a self, query_id: &'a str) -> BoxFuture<'a, Result<bool, PyroError>> {
        async move {
            let Some((sid, serial)) = self
                .shared
                .running
                .lock()
                .ok()
                .and_then(|running| running.get(query_id).copied())
            else {
                return Ok(false);
            };
            let config = self.shared.config.clone();
            blocking(move || {
                let conn = oracledb::connect(config).map_err(connection_error)?;
                conn.execute(&format!("ALTER SYSTEM CANCEL SQL '{sid}, {serial}'"), &[])
                    .map_err(|error| {
                        if error.db_error_code() == Some(1031) {
                            PyroError::Database(crate::tr!("db.oracle.cancelNeedsPrivilege").into())
                        } else {
                            PyroError::Database(crate::tr!(
                                "db.oracle.cancelFailed",
                                error = error_text(&error)
                            ))
                        }
                    })?;
                Ok(true)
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
            let target = self.edit_target(&req.database, &req.table).await?;
            let mut req = req.clone();
            req.primary_keys = target.comparable(req.primary_keys)?;
            let query = cell_update_query_with(
                &ORACLE_DIALECT,
                &req,
                &target.text_columns,
                target.by_rowid,
            )?;
            self.edit_single_row(query)
                .await
                .map_err(|error| prefix_error(&crate::tr!("db.backend.cellUpdateError"), error))
        }
        .boxed()
    }

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>> {
        async move {
            let target = self.edit_target(&req.database, &req.table).await?;
            let mut req = req.clone();
            req.primary_keys = target.comparable(req.primary_keys)?;
            let query = row_delete_query_with(
                &ORACLE_DIALECT,
                &req,
                &target.text_columns,
                target.by_rowid,
            )?;
            self.edit_single_row(query)
                .await
                .map_err(|error| prefix_error(&crate::tr!("db.backend.rowDeleteError"), error))
        }
        .boxed()
    }

    /// DDL commits on its own in Oracle, so only DML is really atomic here.
    fn execute_transaction<'a>(
        &'a self,
        statements: &'a [String],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<usize, PyroError>> {
        async move {
            if statements.is_empty() {
                return Ok(0);
            }
            let mut lease = self.acquire(database).await?;
            let statements = statements.to_vec();
            blocking(move || {
                for (idx, statement) in statements.iter().enumerate() {
                    if let Err(error) = run_statement(&mut lease, statement, Some(0), false) {
                        let _ = lease.rollback();
                        return Err(PyroError::Database(crate::tr!(
                            "db.oracle.statementError",
                            index = idx + 1,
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
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<RowStream, EngineError>> {
        async move {
            let lease = self
                .acquire(database)
                .await
                .map_err(|error| EngineError::new(error.to_string()))?;
            Ok(spawn_row_stream(lease, sql::prepare(sql)))
        }
        .boxed()
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    fn begin_transaction(&self) -> BoxFuture<'_, Result<Box<dyn BackendTransaction>, EngineError>> {
        async move {
            let lease = self
                .acquire(None)
                .await
                .map_err(|error| EngineError::new(error.to_string()))?;
            Ok(Box::new(OracleTransaction { lease: Some(lease) }) as Box<dyn BackendTransaction>)
        }
        .boxed()
    }

    fn execute_params<'a>(
        &'a self,
        query: &'a ParamQuery,
    ) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let mut lease = self
                .acquire(None)
                .await
                .map_err(|error| EngineError::new(error.to_string()))?;
            let query = query.clone();
            blocking(move || {
                let affected = execute_bound(&mut lease, &query)?;
                lease.commit()?;
                Ok(affected)
            })
            .await
            .map_err(|error| EngineError::new(error.to_string()))
        }
        .boxed()
    }

    fn table_transactionality<'a>(
        &'a self,
        database: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<TableTransactionality, EngineError>> {
        async move {
            let sql = format!(
                "SELECT COUNT(*) FROM all_tables WHERE owner = {} AND table_name = {}",
                super::introspector::owner_sql(database),
                ORACLE_DIALECT.string_literal(table)
            );
            let result = self
                .execute_query(&sql, None)
                .await
                .map_err(|error| EngineError::new(error.to_string()))?;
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
            let mut lease = self.acquire(None).await?;
            lease.reuse = false;
            Ok(Box::new(OracleSession::new(lease, false)) as Box<dyn PinnedSession>)
        }
        .boxed()
    }

    /// A read-only transaction sees one consistent snapshot of every table.
    fn open_snapshot_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let mut lease = self.acquire(None).await?;
            lease.reuse = false;
            let lease = blocking(move || {
                lease.rollback()?;
                lease
                    .conn()
                    .execute("SET TRANSACTION READ ONLY", &[])
                    .map_err(db_error)?;
                lease.dirty = true;
                lease.read_only_tx = true;
                Ok(lease)
            })
            .await?;
            Ok(Box::new(OracleSession::new(lease, false)) as Box<dyn PinnedSession>)
        }
        .boxed()
    }

    fn open_dedicated_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        async move {
            let mut lease = self.acquire(None).await?;
            lease.reuse = false;
            Ok(Box::new(OracleSession::new(lease, true)) as Box<dyn PinnedSession>)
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
                .map_err(|_| PyroError::Connection(crate::tr!("db.oracle.connectionClosed")))?;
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

/// Connection reserved for manual-commit mode, a snapshot or a restore.
struct OracleSession {
    lease: Option<Lease>,
    autocommit: bool,
}

impl OracleSession {
    fn new(lease: Lease, autocommit: bool) -> Self {
        Self {
            lease: Some(lease),
            autocommit,
        }
    }
}

impl PinnedSession for OracleSession {
    fn query<'a>(
        &'a mut self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        async move {
            let mut lease = self.lease.take().ok_or_else(|| {
                PyroError::InvalidOperation(crate::tr!("db.oracle.sessionReleased"))
            })?;
            let sql = sql.to_string();
            let schema = non_blank(database).map(str::to_string);
            let autocommit = self.autocommit;
            let (lease, result) = blocking(move || {
                let result = schema
                    .map_or(Ok(()), |schema| lease.set_schema(&schema))
                    .and_then(|_| {
                        run_statement(
                            &mut lease,
                            &sql,
                            Some(DEFAULT_MAX_INTERACTIVE_ROWS),
                            autocommit,
                        )
                    });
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
            // Dropping rolls back what is open and closes the session.
            drop(lease);
        }
        .boxed()
    }
}

struct OracleTransaction {
    lease: Option<Lease>,
}

impl OracleTransaction {
    async fn with_lease<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Lease) -> Result<T, PyroError> + Send + 'static,
    ) -> Result<T, EngineError> {
        let mut lease = self
            .lease
            .take()
            .ok_or_else(|| EngineError::new(crate::tr!("db.oracle.transactionEnded")))?;
        let (lease, result) = blocking(move || {
            let result = work(&mut lease);
            Ok((lease, result))
        })
        .await
        .map_err(|error| EngineError::new(error.to_string()))?;
        self.lease = Some(lease);
        result.map_err(|error| EngineError::new(error.to_string()))
    }
}

impl BackendTransaction for OracleTransaction {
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

/// Streams every row of `sql` from a blocking thread that owns the
/// connection. Dropping the stream stops the reader at its next row.
fn spawn_row_stream(mut lease: Lease, sql: String) -> RowStream {
    let (sender, receiver) = mpsc::channel::<Result<RowStreamItem, EngineError>>(ROW_STREAM_BUFFER);
    tokio::task::spawn_blocking(move || {
        let send_error = |error: oracledb::Error, lease: &mut Lease| {
            let error = lease.fail(error);
            let _ = sender.blocking_send(Err(EngineError::new(error.to_string())
                .with_context(&crate::tr!("db.oracle.rowReadError"))));
        };
        if let Err(error) = lease.begin(!sql::is_read_only_safe(&sql)) {
            let _ = sender.blocking_send(Err(EngineError::new(error.to_string())));
            return;
        }
        let cursor = lease
            .conn()
            .statement(&sql)
            .and_then(|builder| builder.fetch_array_size(FETCH_ARRAY_SIZE).build())
            .and_then(|statement| statement.query(&[]));
        let cursor = match cursor {
            Ok(cursor) => cursor,
            Err(error) => return send_error(error, &mut lease),
        };
        let names = cursor
            .columns()
            .iter()
            .map(|column| column.name().to_string())
            .collect();
        let kinds = metadata_kinds(cursor.columns());
        if sender
            .blocking_send(Ok(RowStreamItem::Columns(names)))
            .is_err()
        {
            return;
        }
        for row in cursor {
            let item = match row {
                Ok(row) => export_row(&row, &kinds).map(RowStreamItem::Row),
                Err(error) => return send_error(error, &mut lease),
            };
            if sender.blocking_send(item).is_err() {
                return;
            }
        }
        let _ = lease.commit();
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
    fn classifies_key_columns() {
        assert_eq!(key_comparison("NUMBER"), KeyComparison::Equal);
        assert_eq!(
            key_comparison("TIMESTAMP(6) WITH TIME ZONE"),
            KeyComparison::Equal
        );
        assert_eq!(key_comparison("RAW"), KeyComparison::Equal);
        assert_eq!(key_comparison("CLOB"), KeyComparison::Text);
        for skipped in [
            "BLOB",
            "LONG",
            "LONG RAW",
            "XMLTYPE",
            "SDO_GEOMETRY",
            "JSON",
            "BFILE",
        ] {
            assert_eq!(key_comparison(skipped), KeyComparison::Skip, "{skipped}");
        }
    }

    #[test]
    fn numbers_placeholders_outside_quotes() {
        assert_eq!(
            numbered_placeholders("UPDATE \"t?\" SET a = ? WHERE b = '?''?' AND c = ?", 2).unwrap(),
            "UPDATE \"t?\" SET a = :1 WHERE b = '?''?' AND c = :2"
        );
        assert!(numbered_placeholders("SELECT ?", 2).is_err());
    }
}
