use super::backend::{DatabaseBackend, PinnedSession};
use super::dialect::MYSQL_DIALECT;
use super::engine::DbEngine;
use super::error::PyroError;
use super::models::{SqlDumpRequest, SqlDumpSummary};
use super::routine::list_routines;
use super::sql_utils::{qualify_table, quote_ident_mysql, sql_string_literal};
use super::table::{get_table_columns, get_table_primary_key, list_tables};
use super::trigger::list_triggers;
use futures_util::future::BoxFuture;
use futures_util::FutureExt;
use std::time::Instant;
use tokio::io::AsyncWriteExt;

pub use super::sql_utils::escape_sql_string;

/// Detects binary/blob/bit column data types.
pub fn is_binary_column_type(column_type: &str) -> bool {
    let t = column_type.trim().to_ascii_uppercase();
    let base = t.split('(').next().unwrap_or(&t).trim();
    // Firebird exposes BLOB subtype in the declared type. Subtype 1
    // (TEXT) must remain text; subtype 0 and application-defined subtypes
    // are binary and must be converted to hexadecimal by the engine adapter before crossing the JSON boundary.
    if t.starts_with("BLOB SUB_TYPE") {
        return !matches!(t.split_whitespace().nth(2), Some("TEXT" | "1"));
    }
    matches!(
        base,
        "BINARY"
            | "VARBINARY"
            | "TINYBLOB"
            | "BLOB"
            | "MEDIUMBLOB"
            | "LONGBLOB"
            | "BIT"
            | "BYTEA"
            | "RAW"
    )
}

/// Converts a JSON value from SQL execution into a compact, optimized SQL literal.
/// Always quotes string values without treating "0x..." as a binary literal.
pub fn format_sql_value(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::Null => "NULL".to_string(),
        serde_json::Value::Bool(b) => {
            if *b {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => {
            format!("'{}'", escape_sql_string(s))
        }
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            let json_str = serde_json::to_string(val).unwrap_or_default();
            format!("'{}'", escape_sql_string(&json_str))
        }
    }
}

/// Formats a value using column type knowledge (MySQL syntax):
/// - If the column is binary/blob/bit and contains valid hex, formats as `0x...` (or `''` if empty).
/// - Otherwise, formats using `format_sql_value` (strings are quoted).
pub fn format_sql_value_typed(val: &serde_json::Value, column_type: &str) -> String {
    format_sql_value_typed_with_dialect(val, column_type, &crate::db::dialect::MYSQL_DIALECT)
}

/// Formats a value using column type knowledge and the target `dialect`'s quoting rules.
///
/// Validates hex characters strictly before emitting `0x...` (MySQL) or `X'...'` (SQLite),
/// falling back to an escaped string literal if the input is not valid hexadecimal.
pub fn format_sql_value_typed_with_dialect(
    val: &serde_json::Value,
    column_type: &str,
    dialect: &dyn crate::db::dialect::Dialect,
) -> String {
    if val.is_null() {
        return "NULL".to_string();
    }
    if is_binary_column_type(column_type) {
        match val {
            serde_json::Value::String(s) => {
                if s.is_empty() {
                    "''".to_string()
                } else {
                    let raw = s
                        .strip_prefix("0x")
                        .or_else(|| s.strip_prefix("0X"))
                        .unwrap_or(s);
                    if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_hexdigit()) {
                        dialect.hex_literal(raw)
                    } else {
                        dialect.string_literal(s)
                    }
                }
            }
            serde_json::Value::Array(arr) => {
                let hex: String = arr
                    .iter()
                    .filter_map(|b| b.as_u64())
                    .map(|b| format!("{b:02X}"))
                    .collect();
                dialect.hex_literal(&hex)
            }
            serde_json::Value::Number(n) => format!("{n}"),
            _ => dialect.string_literal(&val.to_string()),
        }
    } else {
        match val {
            serde_json::Value::String(s) => dialect.string_literal(s),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => if *b { "1" } else { "0" }.to_string(),
            _ => dialect.string_literal(&val.to_string()),
        }
    }
}

/// Helper writer that writes either to an async file or an in-memory buffer.
pub(crate) enum DumpWriter {
    File(tokio::io::BufWriter<tokio::fs::File>),
    Memory(String),
}

impl DumpWriter {
    /// Writer for `path`, or an in-memory buffer when there is none.
    pub(crate) async fn open(path: Option<&str>) -> Result<Self, PyroError> {
        Ok(match path {
            Some(path) => {
                let file = tokio::fs::File::create(path).await.map_err(|e| {
                    PyroError::Io(crate::tr!("common.db_sql_dump___1", path = path, e = e))
                })?;
                DumpWriter::File(tokio::io::BufWriter::with_capacity(128 * 1024, file))
            }
            None => DumpWriter::Memory(String::with_capacity(32 * 1024)),
        })
    }

    /// Size written and, for in-memory dumps, the SQL itself.
    pub(crate) async fn finish(self, path: Option<&str>) -> (u64, Option<String>) {
        match self {
            DumpWriter::File(_) => {
                let size = match path {
                    Some(path) => tokio::fs::metadata(path)
                        .await
                        .map(|m| m.len())
                        .unwrap_or(0),
                    None => 0,
                };
                (size, None)
            }
            DumpWriter::Memory(buf) => (buf.len() as u64, Some(buf)),
        }
    }

    pub(crate) async fn write_str(&mut self, s: &str) -> Result<(), PyroError> {
        match self {
            DumpWriter::File(writer) => {
                writer
                    .write_all(s.as_bytes())
                    .await
                    .map_err(|e| PyroError::Io(crate::tr!("db.sql_dump.__2", e = e)))?;
            }
            DumpWriter::Memory(buf) => {
                buf.push_str(s);
            }
        }
        Ok(())
    }

    pub(crate) async fn flush(&mut self) -> Result<(), PyroError> {
        match self {
            DumpWriter::File(writer) => {
                writer
                    .flush()
                    .await
                    .map_err(|e| PyroError::Io(crate::tr!("db.sql_dump.__3", e = e)))?;
            }
            DumpWriter::Memory(_) => {}
        }
        Ok(())
    }
}

/// Exports a single table or an entire database to SQL DDL + optimized multi-row INSERTs.
///
/// File output is written to `<path>.partial` and renamed only when the dump
/// completes, so a failed or interrupted backup never looks like a valid one.
pub async fn export_sql_dump(
    backend: &dyn DatabaseBackend,
    mut req: SqlDumpRequest,
) -> Result<SqlDumpSummary, PyroError> {
    // Firebird has a dedicated dump format (SET TERM, BLOB streaming,
    // generators/identity synchronization). Never fall through to the
    // MySQL-oriented generic writer while that implementation is unavailable.
    if backend.engine() == DbEngine::Firebird {
        return Err(PyroError::Database(crate::tr!("db.sql_dump.__4").into()));
    }
    let Some(final_path) = req.output_file_path.clone() else {
        return write_sql_dump(backend, req).await;
    };
    let partial_path = format!("{final_path}.partial");
    req.output_file_path = Some(partial_path.clone());
    match write_sql_dump(backend, req).await {
        Ok(mut summary) => {
            tokio::fs::rename(&partial_path, &final_path)
                .await
                .map_err(|e| {
                    PyroError::Io(crate::tr!(
                        "db.sql_dump.__5",
                        final_path = final_path,
                        e = e
                    ))
                })?;
            summary.file_path = Some(final_path);
            Ok(summary)
        }
        Err(error) => {
            let _ = tokio::fs::remove_file(&partial_path).await;
            Err(error)
        }
    }
}

/// Builds the SELECT for the next data chunk of a table with default `*` selection.
pub fn build_chunk_query(
    qualified: &str,
    pk_columns: &[String],
    pk_types: &[&str],
    column_count: usize,
    last_key: Option<&[serde_json::Value]>,
    limit: usize,
    offset: usize,
) -> Result<String, PyroError> {
    build_chunk_query_with_select(
        "*",
        qualified,
        pk_columns,
        pk_types,
        column_count,
        last_key,
        limit,
        offset,
    )
}

/// Builds the SELECT for the next data chunk of a table with a custom select list
/// (e.g., converting binary columns to HEX(col) AS col).
#[allow(clippy::too_many_arguments)]
pub fn build_chunk_query_with_select(
    select_list: &str,
    qualified: &str,
    pk_columns: &[String],
    pk_types: &[&str],
    column_count: usize,
    last_key: Option<&[serde_json::Value]>,
    limit: usize,
    offset: usize,
) -> Result<String, PyroError> {
    build_chunk_query_with_select_dialect(
        &crate::db::dialect::MYSQL_DIALECT,
        select_list,
        qualified,
        pk_columns,
        pk_types,
        column_count,
        last_key,
        limit,
        offset,
    )
}

/// Same as [`build_chunk_query_with_select`] but quotes identifiers and literals
/// with the rules of `dialect` (MySQL backticks/`0x…` vs. SQLite `"…"`/`X'…'`).
#[allow(clippy::too_many_arguments)]
pub fn build_chunk_query_with_select_dialect(
    dialect: &dyn crate::db::dialect::Dialect,
    select_list: &str,
    qualified: &str,
    pk_columns: &[String],
    pk_types: &[&str],
    column_count: usize,
    last_key: Option<&[serde_json::Value]>,
    limit: usize,
    offset: usize,
) -> Result<String, PyroError> {
    if pk_columns.is_empty() {
        // No key: order by every column so OFFSET paging is deterministic.
        let order = (1..=column_count)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let order_clause = if order.is_empty() {
            String::new()
        } else {
            format!(" ORDER BY {order}")
        };
        return Ok(format!(
            "SELECT {select_list} FROM {qualified}{order_clause}{}",
            dialect.page_clause(limit as u64, offset as u64)
        ));
    }
    let quoted = pk_columns
        .iter()
        .map(|c| dialect.quote_identifier(c))
        .collect::<Result<Vec<_>, _>>()?;
    // Key columns are qualified with the table: binary keys are selected as
    // `HEX(col) AS col`, and an unqualified `ORDER BY col` would sort by that hex
    // text (`'10' < '9'` for BIT keys) while `WHERE col > 0x..` compares the real
    // value, skipping or repeating rows (#45). A qualified name never resolves to a
    // select alias, so ORDER BY also keeps using the primary key index.
    let key_list = quoted
        .iter()
        .map(|column| format!("{qualified}.{column}"))
        .collect::<Vec<_>>()
        .join(", ");
    let where_clause = match last_key {
        Some(values) => {
            let literals = values
                .iter()
                .enumerate()
                .map(|(i, val)| {
                    let pk_type = pk_types.get(i).copied().unwrap_or("");
                    format_sql_value_typed_with_dialect(val, pk_type, dialect)
                })
                .collect::<Vec<_>>()
                .join(", ");
            if quoted.len() == 1 {
                format!(" WHERE {key_list} > {literals}")
            } else if dialect.row_value_comparison() {
                format!(" WHERE ({key_list}) > ({literals})")
            } else {
                format!(
                    " WHERE {}",
                    expanded_key_comparison(qualified, &quoted, values, pk_types, dialect)
                )
            }
        }
        None => String::new(),
    };
    Ok(format!(
        "SELECT {select_list} FROM {qualified}{where_clause} ORDER BY {key_list}{}",
        dialect.page_clause(limit as u64, 0)
    ))
}

/// `(a, b) > (x, y)` spelled out for engines without row values (Oracle,
/// Firebird): `a > x OR (a = x AND b > y)`.
fn expanded_key_comparison(
    qualified: &str,
    quoted: &[String],
    values: &[serde_json::Value],
    pk_types: &[&str],
    dialect: &dyn crate::db::dialect::Dialect,
) -> String {
    let literal = |i: usize| {
        format_sql_value_typed_with_dialect(
            values.get(i).unwrap_or(&serde_json::Value::Null),
            pk_types.get(i).copied().unwrap_or(""),
            dialect,
        )
    };
    let branches = (0..quoted.len())
        .map(|last| {
            let mut terms = (0..last)
                .map(|i| format!("{qualified}.{} = {}", quoted[i], literal(i)))
                .collect::<Vec<_>>();
            terms.push(format!("{qualified}.{} > {}", quoted[last], literal(last)));
            format!("({})", terms.join(" AND "))
        })
        .collect::<Vec<_>>();
    format!("({})", branches.join(" OR "))
}

/// Picks the primary key values of `row` in key order.
pub fn extract_key(
    columns: &[String],
    row: &[serde_json::Value],
    pk_columns: &[String],
) -> Result<Vec<serde_json::Value>, PyroError> {
    pk_columns
        .iter()
        .map(|pk| {
            let pk_clean = pk.trim_matches(|ch| ch == '`' || ch == '"');
            columns
                .iter()
                .position(|c| {
                    let c_clean = c.trim_matches(|ch| ch == '`' || ch == '"');
                    c_clean.eq_ignore_ascii_case(pk_clean)
                })
                .and_then(|i| row.get(i).cloned())
                .ok_or_else(|| PyroError::Database(crate::tr!("db.sql_dump.__6", pk = pk)))
        })
        .collect()
}

struct DedicatedBackend<'a> {
    session: tokio::sync::Mutex<&'a mut dyn PinnedSession>,
    engine: DbEngine,
}

impl<'a> DatabaseBackend for DedicatedBackend<'a> {
    fn engine(&self) -> DbEngine {
        self.engine
    }

    fn execute_query<'b>(
        &'b self,
        sql: &'b str,
        database: Option<&'b str>,
    ) -> BoxFuture<'b, Result<super::models::QueryExecutionResult, PyroError>> {
        async move {
            let mut session = self.session.lock().await;
            session.query(sql, database).await
        }
        .boxed()
    }

    fn update_cell<'b>(
        &'b self,
        _req: &'b super::models::CellUpdateRequest,
    ) -> BoxFuture<'b, Result<(), PyroError>> {
        async move {
            Err(PyroError::ReadOnlyConnection(
                crate::tr!("db.sql_dump.__7").into(),
            ))
        }
        .boxed()
    }

    fn delete_row<'b>(
        &'b self,
        _req: &'b super::models::DeleteRowRequest,
    ) -> BoxFuture<'b, Result<(), PyroError>> {
        async move {
            Err(PyroError::ReadOnlyConnection(
                crate::tr!("db.sql_dump.__7").into(),
            ))
        }
        .boxed()
    }

    fn execute_transaction<'b>(
        &'b self,
        _statements: &'b [String],
        _database: Option<&'b str>,
    ) -> BoxFuture<'b, Result<usize, PyroError>> {
        async move {
            Err(PyroError::ReadOnlyConnection(
                crate::tr!("db.sql_dump.__7").into(),
            ))
        }
        .boxed()
    }

    fn close<'b>(&'b self) -> BoxFuture<'b, ()> {
        async move {}.boxed()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotStrategy {
    MariaDbSnapshotStatus,
    MySqlFtwrl,
}

pub fn detect_snapshot_strategy(server_version: &str) -> SnapshotStrategy {
    if server_version.to_lowercase().contains("mariadb") {
        SnapshotStrategy::MariaDbSnapshotStatus
    } else {
        SnapshotStrategy::MySqlFtwrl
    }
}

pub fn parse_mariadb_snapshot_status(
    status_map: &std::collections::HashMap<String, String>,
    gtid: Option<&str>,
) -> Option<String> {
    let file = status_map
        .get("BINLOG_SNAPSHOT_FILE")
        .filter(|s| !s.trim().is_empty());
    let pos = status_map
        .get("BINLOG_SNAPSHOT_POSITION")
        .filter(|s| !s.trim().is_empty());

    let mut parts = Vec::new();
    if let (Some(f), Some(p)) = (file, pos) {
        parts.push(format!("File: {f}, Position: {p}"));
    }
    if let Some(g) = gtid {
        let trimmed = g.trim();
        if !trimmed.is_empty() {
            parts.push(format!("GTID: {trimmed}"));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("; "))
    }
}

pub fn parse_binary_log_status_row(
    row: &[serde_json::Value],
    fallback_gtid: Option<&str>,
) -> Option<String> {
    let file = row.first().and_then(|v| v.as_str());
    let pos = row.get(1).and_then(|v| {
        if let Some(n) = v.as_i64() {
            Some(n.to_string())
        } else if let Some(n) = v.as_u64() {
            Some(n.to_string())
        } else {
            v.as_str().map(|s| s.to_string())
        }
    });

    let mut parts = Vec::new();
    if let (Some(f), Some(p)) = (file, pos) {
        if !f.trim().is_empty() && !p.trim().is_empty() {
            parts.push(format!("File: {f}, Position: {p}"));
        }
    }

    let gtid_from_row = row.get(4).and_then(|v| v.as_str());
    if let Some(gtid) = gtid_from_row.or(fallback_gtid) {
        let trimmed = gtid.trim();
        if !trimmed.is_empty() {
            parts.push(format!("GTID: {trimmed}"));
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join("; "))
    }
}

/// Atomically captures replication coordinates aligned with the transaction snapshot.
///
/// - MariaDB: reads `binlog_snapshot_file` and `binlog_snapshot_position` from the dedicated
///   snapshot session (zero lock overhead), and queries `SELECT BINLOG_GTID_POS(...)` for GTID.
///   Does not use table locks and is always captured.
/// - MySQL: if `include_replication_coordinates` is true, uses a brief `FLUSH TABLES WITH READ LOCK`
///   -> `START TRANSACTION WITH CONSISTENT SNAPSHOT` -> read coordinates -> `UNLOCK TABLES`.
///   If false, skips FTWRL entirely and leaves coordinates empty.
pub async fn detect_binlog_coordinates_atomic(
    backend: &dyn DatabaseBackend,
    server_version: &str,
    include_replication_coordinates: bool,
) -> (Option<String>, Option<String>) {
    let strategy = detect_snapshot_strategy(server_version);
    match strategy {
        SnapshotStrategy::MariaDbSnapshotStatus => {
            // MariaDB records snapshot-consistent status variables at the exact moment
            // START TRANSACTION WITH CONSISTENT SNAPSHOT was executed without locks.
            let mut status_map = std::collections::HashMap::new();
            if let Ok(res) = backend
                .execute_query("SHOW STATUS LIKE 'binlog_snapshot_%'", None)
                .await
            {
                for row in res.rows {
                    if row.len() >= 2 {
                        if let (Some(k), Some(v)) = (row[0].as_str(), row[1].as_str()) {
                            status_map.insert(k.to_ascii_uppercase(), v.to_string());
                        }
                    }
                }
            }

            let file_opt = status_map
                .get("BINLOG_SNAPSHOT_FILE")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            let pos_opt = status_map
                .get("BINLOG_SNAPSHOT_POSITION")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());

            let gtid = match (file_opt, pos_opt) {
                (Some(file), Some(pos)) => {
                    let clean_file = sql_string_literal(&MYSQL_DIALECT, file);
                    let clean_pos: u64 = pos.parse().unwrap_or(0);
                    let query = format!("SELECT BINLOG_GTID_POS({clean_file}, {clean_pos})");
                    if let Ok(res) = backend.execute_query(&query, None).await {
                        res.rows
                            .first()
                            .and_then(|r| r.first())
                            .and_then(|v| v.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                    } else {
                        None
                    }
                }
                _ => None,
            };

            let coords = parse_mariadb_snapshot_status(&status_map, gtid.as_deref());
            (coords, None)
        }
        SnapshotStrategy::MySqlFtwrl => {
            if !include_replication_coordinates {
                return (None, None);
            }

            // On MySQL, reset any previous transaction state on this connection
            let _ = backend.execute_query("ROLLBACK", None).await;

            // 1. Brief global read lock
            if let Err(e) = backend
                .execute_query("FLUSH TABLES WITH READ LOCK", None)
                .await
            {
                // FTWRL failed (typically lacks RELOAD privilege). Start snapshot anyway
                // but do not fabricate coordinates.
                let _ = backend
                    .execute_query("START TRANSACTION WITH CONSISTENT SNAPSHOT", None)
                    .await;
                let warn = crate::tr!("db.sql_dump.__8", e = e);
                return (None, Some(warn));
            }

            // 2. Start consistent snapshot while lock is held
            let start_res = backend
                .execute_query("START TRANSACTION WITH CONSISTENT SNAPSHOT", None)
                .await;

            // 3. Read binlog coordinates while lock is held
            let coords = if start_res.is_ok() {
                // MySQL 8.4+ replaced SHOW MASTER STATUS with SHOW BINARY LOG STATUS
                let binlog_res = match backend.execute_query("SHOW BINARY LOG STATUS", None).await {
                    Ok(res) if !res.rows.is_empty() => Ok(res),
                    _ => backend.execute_query("SHOW MASTER STATUS", None).await,
                };

                let fallback_gtid =
                    if let Ok(gres) = backend.execute_query("SELECT @@gtid_executed", None).await {
                        gres.rows
                            .first()
                            .and_then(|r| r.first())
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                    } else {
                        None
                    };

                binlog_res.ok().and_then(|res| {
                    res.rows
                        .first()
                        .and_then(|row| parse_binary_log_status_row(row, fallback_gtid.as_deref()))
                })
            } else {
                None
            };

            // 4. Always release table lock immediately
            let _ = backend.execute_query("UNLOCK TABLES", None).await;

            (coords, None)
        }
    }
}

async fn detect_non_transactional_tables(
    backend: &dyn DatabaseBackend,
    database: &str,
    target_tables: &[String],
) -> Vec<(String, String)> {
    let clean_db = sql_string_literal(backend.engine().dialect(), database);
    let sql = format!(
        "SELECT TABLE_NAME, ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA = {clean_db} AND ENGINE IN ('MyISAM', 'Aria', 'MEMORY', 'CSV')"
    );
    let mut non_tx = Vec::new();
    if let Ok(res) = backend.execute_query(&sql, Some(database)).await {
        for row in res.rows {
            if let (Some(tbl), Some(engine)) = (
                row.first().and_then(|v| v.as_str()),
                row.get(1).and_then(|v| v.as_str()),
            ) {
                if target_tables.is_empty()
                    || target_tables.iter().any(|t| t.eq_ignore_ascii_case(tbl))
                {
                    non_tx.push((tbl.to_string(), engine.to_string()));
                }
            }
        }
    }
    non_tx
}

async fn write_sql_dump(
    backend: &dyn DatabaseBackend,
    req: SqlDumpRequest,
) -> Result<SqlDumpSummary, PyroError> {
    let mut snapshot_session = backend.open_snapshot_session().await.ok();
    let consistent_snapshot = snapshot_session.is_some();
    let _fallback_slot = if !consistent_snapshot {
        backend.acquire_background_slot().await.ok()
    } else {
        None
    };

    let dedicated;
    let dump_backend: &dyn DatabaseBackend = if let Some(ref mut session) = snapshot_session {
        dedicated = DedicatedBackend {
            session: tokio::sync::Mutex::new(session.as_mut()),
            engine: backend.engine(),
        };
        &dedicated
    } else {
        backend
    };

    let result = if backend.engine() == DbEngine::Postgres {
        super::postgres::dump::write_dump(dump_backend, req, consistent_snapshot).await
    } else if backend.engine() == DbEngine::DuckDb {
        // Its temporary tables belong to one connection.
        if consistent_snapshot {
            super::duckdb::dump::write_dump(dump_backend, backend, req, true).await
        } else {
            let session = backend.open_dedicated_session().await?;
            let dedicated = crate::db::backend::DedicatedSessionBackend::new(backend, session);
            let result = super::duckdb::dump::write_dump(&dedicated, backend, req, false).await;
            dedicated.release().await;
            result
        }
    } else if backend.engine() == DbEngine::Oracle {
        // DBMS_METADATA transforms are session settings: every query of the
        // dump must run on one connection.
        if consistent_snapshot {
            super::oracle::dump::write_dump(dump_backend, req, true).await
        } else {
            let session = backend.open_dedicated_session().await?;
            let dedicated = crate::db::backend::DedicatedSessionBackend::new(backend, session);
            let result = super::oracle::dump::write_dump(&dedicated, req, false).await;
            dedicated.release().await;
            result
        }
    } else if backend.engine() == DbEngine::SqlServer {
        super::sqlserver::dump::write_dump(dump_backend, req, consistent_snapshot).await
    } else {
        write_sql_dump_inner(dump_backend, req, consistent_snapshot).await
    };

    if let Some(session) = snapshot_session {
        session.release().await;
    }

    result
}

async fn write_sql_dump_inner(
    backend: &dyn DatabaseBackend,
    req: SqlDumpRequest,
    consistent_snapshot: bool,
) -> Result<SqlDumpSummary, PyroError> {
    let start_time = Instant::now();
    let database = &req.database;
    let export_mode = req.export_mode.as_str();
    let include_structure = export_mode == "structure_and_data" || export_mode == "structure_only";
    let include_data = export_mode == "structure_and_data" || export_mode == "data_only";
    let batch_size = req.insert_batch_size.unwrap_or(250).clamp(10, 5000);

    let mut writer = match &req.output_file_path {
        Some(path) => {
            let file = tokio::fs::File::create(path).await.map_err(|e| {
                PyroError::Io(crate::tr!("common.db_sql_dump___1", path = path, e = e))
            })?;
            DumpWriter::File(tokio::io::BufWriter::with_capacity(128 * 1024, file))
        }
        None => DumpWriter::Memory(String::with_capacity(32 * 1024)),
    };

    // 1. Header and environment setup
    let server_ver = backend
        .execute_query("SELECT VERSION()", None)
        .await
        .ok()
        .and_then(|r| r.rows.first().and_then(|row| row.first().cloned()))
        .and_then(|v| v.as_str().map(|s| s.to_string()))
        .unwrap_or_else(|| "Unknown MariaDB/MySQL".to_string());

    let host_label = if backend.engine() == DbEngine::Sqlite {
        "SQLite".to_string()
    } else {
        backend
            .execute_query("SELECT @@hostname", None)
            .await
            .ok()
            .and_then(|r| r.rows.first().and_then(|row| row.first().cloned()))
            .and_then(|v| v.as_str().map(|s| s.replace(['\n', '\r'], " ")))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "localhost".to_string())
    };

    let include_coords = req.include_replication_coordinates.unwrap_or(false);
    let (binlog_coords, ftwrl_warning) = if consistent_snapshot {
        detect_binlog_coordinates_atomic(backend, &server_ver, include_coords).await
    } else {
        (None, None)
    };

    let snapshot_header = if consistent_snapshot {
        let mut s = String::from("-- Consistent Snapshot: ACTIVE (REPEATABLE READ)\n");
        if let Some(ref coords) = binlog_coords {
            s.push_str(&format!("-- Binlog / GTID Coordinates: {coords}\n"));
        } else if let Some(ref warn) = ftwrl_warning {
            s.push_str(&format!("-- WARNING: {warn}\n"));
        }
        s
    } else {
        String::from("-- Consistent Snapshot: NOT AVAILABLE (FALLBACK)\n")
    };

    let quoted_db = quote_ident_mysql(database);
    let create_db_sql = if req.include_create_database.unwrap_or(false) {
        format!(
            "CREATE DATABASE /*!32312 IF NOT EXISTS*/ {quoted_db} /*!40100 DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci */;\nUSE {quoted_db};\n\n"
        )
    } else {
        format!("USE {quoted_db};\n\n")
    };

    let header = format!(
        r#"-- ----------------------------------------------------------------------------
-- PyroStudio Database Backup & Export
-- Host: {}
-- Server Version: {}
-- Database: `{}`
-- Generated: {}
-- Export Mode: {}
{}-- ----------------------------------------------------------------------------

/*!40101 SET @OLD_CHARACTER_SET_CLIENT=@@CHARACTER_SET_CLIENT */;
/*!40101 SET @OLD_CHARACTER_SET_RESULTS=@@CHARACTER_SET_RESULTS */;
/*!40101 SET @OLD_COLLATION_CONNECTION=@@COLLATION_CONNECTION */;
/*!40101 SET NAMES utf8mb4 */;
/*!40014 SET @OLD_UNIQUE_CHECKS=@@UNIQUE_CHECKS, UNIQUE_CHECKS=0 */;
/*!40014 SET @OLD_FOREIGN_KEY_CHECKS=@@FOREIGN_KEY_CHECKS, FOREIGN_KEY_CHECKS=0 */;
/*!40101 SET @OLD_SQL_MODE=@@SQL_MODE, SQL_MODE='NO_AUTO_VALUE_ON_ZERO' */;
/*!40111 SET @OLD_SQL_NOTES=@@SQL_NOTES, SQL_NOTES=0 */;

{}"#,
        host_label,
        server_ver,
        database,
        chrono_lite(),
        export_mode,
        snapshot_header,
        create_db_sql
    );
    writer.write_str(&header).await?;

    // 2. Determine target tables
    let all_tables_meta = list_tables(backend, database).await?;
    let target_tables_meta: Vec<_> = if let Some(ref selected) = req.tables {
        if selected.is_empty() {
            all_tables_meta
        } else {
            all_tables_meta
                .into_iter()
                .filter(|t| selected.iter().any(|s| s.eq_ignore_ascii_case(&t.name)))
                .collect()
        }
    } else {
        all_tables_meta
    };

    let target_names: Vec<String> = target_tables_meta.iter().map(|t| t.name.clone()).collect();

    // Data masking: rules validated and seeded once; foreign keys make both sides
    // of every relation use the same strategy so masked rows still join.
    let mut masker = match req.masking.as_ref().filter(|m| !m.rules.is_empty()) {
        Some(masking) => {
            let seed = super::masking::resolve_seed(masking)?;
            let mut masker = super::masking::Masker::new(masking, seed)?;
            if masker.is_empty() {
                None
            } else {
                match super::introspect::introspector(backend)
                    .foreign_keys(backend, database)
                    .await
                {
                    Ok(fks) => {
                        masker.propagate_foreign_keys(&fks);
                        masker.align_fk_metadata(backend, database, &fks).await;
                    }
                    Err(e) => masker.notes.push(crate::tr!("db.sql_dump.__9", e = e)),
                }
                writer
                    .write_str(&format!(
                        "-- ----------------------------------------------------------------------------\n-- DATA MASKING: ACTIVE{} — {} column rule(s). Personal data in this file is synthetic.\n-- The masking seed is not included in this file.\n-- ----------------------------------------------------------------------------\n\n",
                        masker
                            .profile_name
                            .as_deref()
                            .map(|n| format!(" (profile: {})", n.replace(['\n', '\r'], " ")))
                            .unwrap_or_default(),
                        masker.rule_count()
                    ))
                    .await?;
                Some(masker)
            }
        }
        None => None,
    };
    let mut masked_columns = 0usize;
    let non_tx_tables = detect_non_transactional_tables(backend, database, &target_names).await;
    if !non_tx_tables.is_empty() {
        let mut warning_comment = String::from(
            "-- ----------------------------------------------------------------------------\n-- WARNING: Non-transactional table(s) detected. Their data may not be consistent with the snapshot:\n",
        );
        for (tbl_name, engine) in &non_tx_tables {
            warning_comment.push_str(&format!("--   * `{tbl_name}` ({engine})\n"));
        }
        warning_comment.push_str(
            "-- ----------------------------------------------------------------------------\n\n",
        );
        writer.write_str(&warning_comment).await?;
    }

    let mut tables_exported = Vec::new();
    let mut total_tables = 0;
    let mut total_views = 0;
    let mut total_rows_exported: u64 = 0;

    // Process BASE TABLEs first, then VIEWs
    let base_tables: Vec<_> = target_tables_meta
        .iter()
        .filter(|t| t.table_type != "VIEW")
        .collect();
    let views: Vec<_> = target_tables_meta
        .iter()
        .filter(|t| t.table_type == "VIEW")
        .collect();

    for tbl in base_tables {
        total_tables += 1;
        tables_exported.push(tbl.name.clone());
        let qualified = qualify_table(Some(database), &tbl.name)?;

        // 3a. DDL Creation
        if include_structure {
            writer
                .write_str(&format!(
                    "-- ----------------------------------------------------------------------------\n-- Table structure for `{}`\n-- ----------------------------------------------------------------------------\n",
                    tbl.name
                ))
                .await?;

            if req.include_drop_table {
                writer
                    .write_str(&format!(
                        "DROP TABLE IF EXISTS {};\n",
                        quote_ident_mysql(&tbl.name)
                    ))
                    .await?;
            }

            let ddl_sql = format!("SHOW CREATE TABLE {qualified}");
            let res = backend
                .execute_query(&ddl_sql, Some(database))
                .await
                .map_err(|e| {
                    PyroError::Database(crate::tr!(
                        "common.db_sql_dump___10",
                        name = tbl.name,
                        e = e
                    ))
                })?;
            if let Some(ddl_val) = res
                .rows
                .first()
                .and_then(|row| row.get(1))
                .and_then(|v| v.as_str())
            {
                writer.write_str(ddl_val).await?;
                writer.write_str(";\n\n").await?;
            }
        }

        // 3b. Data Export (Optimized Multi-Row INSERTs)
        if include_data {
            let columns_meta: Vec<_> = get_table_columns(backend, database, &tbl.name)
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|col| !crate::db::schema_design::is_generated_extra(&col.extra))
                .collect();
            let is_sqlite = backend.engine() == DbEngine::Sqlite;

            let select_items: Vec<String> = columns_meta
                .iter()
                .map(|col| {
                    let is_bin = is_binary_column_type(&col.data_type)
                        || is_binary_column_type(&col.column_type);
                    if is_sqlite {
                        let q = format!("\"{}\"", col.name.replace('"', "\"\""));
                        if is_bin {
                            format!("hex({q}) AS {q}")
                        } else {
                            q
                        }
                    } else {
                        let q = format!("`{}`", col.name.replace('`', "``"));
                        if is_bin {
                            format!("HEX({q}) AS {q}")
                        } else {
                            q
                        }
                    }
                })
                .collect();
            let select_clause = if select_items.is_empty() {
                "*".to_string()
            } else {
                select_items.join(", ")
            };

            let col_names: Vec<String> = columns_meta
                .iter()
                .map(|col| {
                    if is_sqlite {
                        format!("\"{}\"", col.name.replace('"', "\"\""))
                    } else {
                        format!("`{}`", col.name.replace('`', "``"))
                    }
                })
                .collect();

            let cols_clause = if !col_names.is_empty() {
                format!(" ({})", col_names.join(", "))
            } else {
                String::new()
            };

            // Query rows in deterministic chunks: keyset pagination over the
            // primary key when there is one, otherwise ORDER BY every column.
            let pk_columns = get_table_primary_key(backend, database, &tbl.name)
                .await?
                .columns;
            let pk_types: Vec<&str> = pk_columns
                .iter()
                .map(|pk| {
                    let pk_clean = pk.trim_matches(|ch| ch == '`' || ch == '"');
                    columns_meta
                        .iter()
                        .find(|c| {
                            let c_clean = c.name.trim_matches(|ch| ch == '`' || ch == '"');
                            c_clean.eq_ignore_ascii_case(pk_clean)
                        })
                        .map(|c| {
                            if !c.data_type.is_empty() {
                                c.data_type.as_str()
                            } else {
                                c.column_type.as_str()
                            }
                        })
                        .unwrap_or("")
                })
                .collect();
            let mask_plan: Option<Vec<Option<super::masking::ResolvedRule>>> = masker
                .as_mut()
                .filter(|m| m.has_rules_for(&tbl.name))
                .map(|m| {
                    let cols: Vec<(String, String)> = columns_meta
                        .iter()
                        .map(|c| {
                            let ty = if is_binary_column_type(&c.data_type)
                                || is_binary_column_type(&c.column_type)
                            {
                                "binary".to_string()
                            } else if !c.column_type.is_empty() {
                                // Full type (`varchar(40)`): carries the length limit.
                                c.column_type.clone()
                            } else {
                                c.data_type.clone()
                            };
                            (c.name.clone(), ty)
                        })
                        .collect();
                    m.column_plan(&tbl.name, &cols, &pk_columns)
                });
            if let Some(plan) = &mask_plan {
                masked_columns += plan.iter().filter(|r| r.is_some()).count();
            }
            let chunk_limit = 2000;
            let mut offset = 0;
            let mut last_key: Option<Vec<serde_json::Value>> = None;
            let mut table_has_data = false;
            let mut rows_in_current_batch = 0;

            loop {
                let fetch_sql = build_chunk_query_with_select(
                    &select_clause,
                    &qualified,
                    &pk_columns,
                    &pk_types,
                    columns_meta.len(),
                    last_key.as_deref(),
                    chunk_limit,
                    offset,
                )?;
                let chunk_res = backend
                    .execute_query(&fetch_sql, Some(database))
                    .await
                    .map_err(|e| {
                        PyroError::Database(crate::tr!(
                            "db.sql_dump._b1",
                            name = tbl.name,
                            offset = offset,
                            e = e
                        ))
                    })?;

                let rows_count = chunk_res.rows.len();
                if rows_count == 0 {
                    break;
                }

                if !pk_columns.is_empty() {
                    let last_row = chunk_res.rows.last().map(Vec::as_slice).unwrap_or(&[]);
                    last_key = Some(extract_key(&chunk_res.columns, last_row, &pk_columns)?);
                }

                let quoted_tbl = quote_ident_mysql(&tbl.name);
                if !table_has_data {
                    table_has_data = true;
                    writer
                        .write_str(&format!(
                            "--\n-- Dumping data for table `{}`\n--\n\nLOCK TABLES {quoted_tbl} WRITE;\n/*!40000 ALTER TABLE {quoted_tbl} DISABLE KEYS */;\n",
                            tbl.name
                        ))
                        .await?;
                }

                for row in chunk_res.rows {
                    total_rows_exported += 1;
                    let values_tuple = format!(
                        "({})",
                        row.iter()
                            .enumerate()
                            .map(|(i, val)| {
                                let col_type = columns_meta
                                    .get(i)
                                    .map(|c| c.data_type.as_str())
                                    .unwrap_or("");
                                let rule =
                                    mask_plan.as_ref().and_then(|p| p.get(i).copied().flatten());
                                match (rule, masker.as_ref(), columns_meta.get(i)) {
                                    (Some(rule), Some(m), Some(col)) => format_sql_value_typed(
                                        &m.mask_json(&tbl.name, &col.name, rule, val),
                                        col_type,
                                    ),
                                    _ => format_sql_value_typed(val, col_type),
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    );

                    if rows_in_current_batch == 0 {
                        // Start a new multi-row INSERT statement
                        writer
                            .write_str(&format!("INSERT INTO {quoted_tbl}{} VALUES\n", cols_clause))
                            .await?;
                        writer.write_str(&values_tuple).await?;
                        rows_in_current_batch = 1;
                    } else if rows_in_current_batch < batch_size {
                        // Append tuple with comma
                        writer.write_str(",\n").await?;
                        writer.write_str(&values_tuple).await?;
                        rows_in_current_batch += 1;
                    } else {
                        // End current INSERT statement and start new one
                        writer.write_str(";\n").await?;
                        writer
                            .write_str(&format!("INSERT INTO {quoted_tbl}{} VALUES\n", cols_clause))
                            .await?;
                        writer.write_str(&values_tuple).await?;
                        rows_in_current_batch = 1;
                    }
                }

                offset += rows_count;
                if rows_count < chunk_limit {
                    break;
                }
            }

            if table_has_data {
                if rows_in_current_batch > 0 {
                    writer.write_str(";\n").await?;
                }
                writer
                    .write_str(&format!(
                        "/*!40000 ALTER TABLE {} ENABLE KEYS */;\nUNLOCK TABLES;\n\n",
                        quote_ident_mysql(&tbl.name)
                    ))
                    .await?;
            }
        }
    }

    // 4. Export VIEWs (if requested)
    if req.include_views && include_structure {
        for v in views {
            total_views += 1;
            tables_exported.push(v.name.clone());
            let qualified = qualify_table(Some(database), &v.name)?;

            writer
                .write_str(&format!(
                    "-- ----------------------------------------------------------------------------\n-- View structure for `{}`\n-- ----------------------------------------------------------------------------\n",
                    v.name
                ))
                .await?;

            if req.include_drop_table {
                writer
                    .write_str(&format!(
                        "DROP VIEW IF EXISTS {};\n",
                        quote_ident_mysql(&v.name)
                    ))
                    .await?;
            }

            let ddl_sql = format!("SHOW CREATE VIEW {qualified}");
            if let Ok(res) = backend.execute_query(&ddl_sql, Some(database)).await {
                if let Some(row) = res.rows.first() {
                    if let Some(ddl_val) = row.get(1).and_then(|val| val.as_str()) {
                        writer.write_str(ddl_val).await?;
                        writer.write_str(";\n\n").await?;
                    }
                }
            }
        }
    }

    // 5. Export Routines (Procedures & Functions) if requested
    let mut total_routines = 0;
    if req.include_routines && include_structure {
        let routines = list_routines(backend, database, None)
            .await
            .unwrap_or_default();
        for r in routines {
            total_routines += 1;
            let kind = &r.routine_type;
            let qualified = qualify_table(Some(database), &r.name)?;

            writer
                .write_str(&format!(
                    "-- ----------------------------------------------------------------------------\n-- Routine `{}` ({})\n-- ----------------------------------------------------------------------------\n",
                    r.name, kind
                ))
                .await?;

            writer
                .write_str(&format!(
                    "DROP {} IF EXISTS {};\n",
                    kind,
                    quote_ident_mysql(&r.name)
                ))
                .await?;

            let show_sql = format!("SHOW CREATE {kind} {qualified}");
            if let Ok(res) = backend.execute_query(&show_sql, Some(database)).await {
                if let Some(row) = res.rows.first() {
                    if let Some(ddl_val) = row.get(2).and_then(|val| val.as_str()) {
                        writer.write_str("DELIMITER ;;\n").await?;
                        writer.write_str(ddl_val).await?;
                        writer.write_str(" ;;\nDELIMITER ;\n\n").await?;
                    }
                }
            }
        }
    }

    // 6. Export Triggers if requested
    let mut total_triggers = 0;
    if req.include_triggers && include_structure {
        let triggers = list_triggers(backend, database, None)
            .await
            .unwrap_or_default();
        for trg in triggers {
            total_triggers += 1;
            writer
                .write_str(&format!(
                    "-- ----------------------------------------------------------------------------\n-- Trigger `{}`\n-- ----------------------------------------------------------------------------\n",
                    trg.name
                ))
                .await?;

            writer
                .write_str(&format!(
                    "DROP TRIGGER IF EXISTS {};\n",
                    quote_ident_mysql(&trg.name)
                ))
                .await?;

            let show_sql = format!(
                "SHOW CREATE TRIGGER {}.{}",
                quote_ident_mysql(database),
                quote_ident_mysql(&trg.name)
            );
            if let Ok(res) = backend.execute_query(&show_sql, Some(database)).await {
                if let Some(row) = res.rows.first() {
                    if let Some(ddl_val) = row.get(2).and_then(|val| val.as_str()) {
                        writer.write_str("DELIMITER ;;\n").await?;
                        writer
                            .write_str(&super::sql_utils::unqualify_trigger_ddl(ddl_val, database))
                            .await?;
                        writer.write_str(" ;;\nDELIMITER ;\n\n").await?;
                    }
                }
            }
        }
    }

    // 7. Footer
    let footer = r#"
/*!40101 SET SQL_MODE=@OLD_SQL_MODE */;
/*!40014 SET FOREIGN_KEY_CHECKS=@OLD_FOREIGN_KEY_CHECKS */;
/*!40014 SET UNIQUE_CHECKS=@OLD_UNIQUE_CHECKS */;
/*!40101 SET CHARACTER_SET_CLIENT=@OLD_CHARACTER_SET_CLIENT */;
/*!40101 SET CHARACTER_SET_RESULTS=@OLD_CHARACTER_SET_RESULTS */;
/*!40101 SET COLLATION_CONNECTION=@OLD_COLLATION_CONNECTION */;
/*!40111 SET SQL_NOTES=@OLD_SQL_NOTES */;

-- Dump completed
"#;
    writer.write_str(footer).await?;
    writer.flush().await?;

    let duration_ms = start_time.elapsed().as_millis() as u64;

    let (file_size_bytes, sql_preview) = match writer {
        DumpWriter::File(_) => {
            let size = if let Some(ref path) = req.output_file_path {
                tokio::fs::metadata(path)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(0)
            } else {
                0
            };
            (size, None)
        }
        DumpWriter::Memory(buf) => {
            let size = buf.len() as u64;
            (size, Some(buf))
        }
    };

    let mut warnings = Vec::new();
    if let Some(w) = ftwrl_warning {
        warnings.push(w);
    }
    if !non_tx_tables.is_empty() {
        let names = non_tx_tables
            .iter()
            .map(|(t, eng)| format!("{t} ({eng})"))
            .collect::<Vec<_>>()
            .join(", ");
        warnings.push(crate::tr!("db.sql_dump.__11", names = names));
    }

    Ok(SqlDumpSummary {
        database: database.to_string(),
        tables_exported,
        total_tables,
        total_views,
        total_routines,
        total_triggers,
        total_rows_exported,
        file_path: req.output_file_path,
        file_size_bytes,
        duration_ms,
        sql_preview,
        consistent_snapshot,
        binlog_coordinates: binlog_coords,
        non_transactional_tables: non_tx_tables.into_iter().map(|(t, _)| t).collect(),
        warnings,
        masked_columns,
        masking_notes: masker.map(|m| m.notes).unwrap_or_default(),
    })
}

fn chrono_lite() -> String {
    // Simple timestamp helper
    format!("{:?}", std::time::SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_query_pages_with_the_engine_syntax() {
        use crate::db::engine::DbEngine;
        let pk = vec!["A".to_string(), "B".to_string()];
        let key = vec![serde_json::json!(1), serde_json::json!("x")];
        let fb = DbEngine::Firebird.dialect();
        let sql = build_chunk_query_with_select_dialect(
            fb,
            "*",
            "\"T\"",
            &pk,
            &["INTEGER", "VARCHAR"],
            0,
            Some(&key),
            10,
            0,
        )
        .unwrap();
        assert!(sql.ends_with(" FETCH FIRST 10 ROWS ONLY"), "{sql}");
        assert!(
            sql.contains("((\"T\".\"A\" > 1) OR (\"T\".\"A\" = 1 AND \"T\".\"B\" > 'x'))"),
            "{sql}"
        );
        let no_key =
            build_chunk_query_with_select_dialect(fb, "*", "\"T\"", &[], &[], 2, None, 5, 20)
                .unwrap();
        assert!(
            no_key.ends_with(" OFFSET 20 ROWS FETCH NEXT 5 ROWS ONLY"),
            "{no_key}"
        );
        let mysql = build_chunk_query_with_select(
            "*",
            "`t`",
            &pk,
            &["INT", "VARCHAR"],
            0,
            Some(&key),
            10,
            0,
        )
        .unwrap();
        assert!(
            mysql.contains("(`t`.`A`, `t`.`B`) > (1, 'x')") && mysql.ends_with(" LIMIT 10"),
            "{mysql}"
        );
    }

    #[test]
    fn firebird_blob_subtypes_distinguish_text_from_binary() {
        assert!(is_binary_column_type("BLOB SUB_TYPE BINARY"));
        assert!(is_binary_column_type("BLOB SUB_TYPE 0"));
        assert!(is_binary_column_type("BLOB SUB_TYPE 7"));
        assert!(is_binary_column_type("BLOB SUB_TYPE BINARY ARRAY"));
        assert!(!is_binary_column_type("BLOB SUB_TYPE TEXT"));
        assert!(!is_binary_column_type("BLOB SUB_TYPE 1"));
        assert!(!is_binary_column_type("BLOB SUB_TYPE TEXT ARRAY"));
    }

    #[test]
    fn test_escape_sql_string() {
        assert_eq!(escape_sql_string("hello 'world'"), "hello \\'world\\'");
        assert_eq!(escape_sql_string("line1\nline2"), "line1\\nline2");
        assert_eq!(escape_sql_string("tab\tdone"), "tab\\tdone");
        assert_eq!(escape_sql_string("slash\\path"), "slash\\\\path");
    }

    #[test]
    fn chunk_query_uses_keyset_on_primary_key() {
        let pk = vec!["id".to_string()];
        let pk_types = ["int"];
        assert_eq!(
            build_chunk_query("`db`.`t`", &pk, &pk_types, 3, None, 100, 0).unwrap(),
            "SELECT * FROM `db`.`t` ORDER BY `db`.`t`.`id` LIMIT 100"
        );
        let key = [serde_json::json!(42)];
        assert_eq!(
            build_chunk_query("`db`.`t`", &pk, &pk_types, 3, Some(&key), 100, 200).unwrap(),
            "SELECT * FROM `db`.`t` WHERE `db`.`t`.`id` > 42 ORDER BY `db`.`t`.`id` LIMIT 100"
        );
    }

    #[test]
    fn chunk_query_compares_composite_keys_as_rows() {
        let pk = vec!["a".to_string(), "b".to_string()];
        let pk_types = ["int", "varchar"];
        let key = [serde_json::json!(1), serde_json::json!("x")];
        assert_eq!(
            build_chunk_query("`t`", &pk, &pk_types, 2, Some(&key), 10, 0).unwrap(),
            "SELECT * FROM `t` WHERE (`t`.`a`, `t`.`b`) > (1, 'x') ORDER BY `t`.`a`, `t`.`b` LIMIT 10"
        );
    }

    #[test]
    fn chunk_query_without_key_orders_by_every_column() {
        assert_eq!(
            build_chunk_query("`t`", &[], &[], 3, None, 10, 20).unwrap(),
            "SELECT * FROM `t` ORDER BY 1, 2, 3 LIMIT 10 OFFSET 20"
        );
    }

    #[test]
    fn bit_key_orders_by_the_column_not_its_hex_alias() {
        // #45: `HEX(id) AS id` + unqualified `ORDER BY id` sorted the hex text.
        let pk = vec!["id".to_string()];
        let q = build_chunk_query_with_select(
            "HEX(`id`) AS `id`",
            "`db`.`flags`",
            &pk,
            &["bit"],
            1,
            Some(&[serde_json::json!("9")]),
            10,
            0,
        )
        .unwrap();
        assert!(q.ends_with("ORDER BY `db`.`flags`.`id` LIMIT 10"), "{q}");
        assert!(q.contains("WHERE `db`.`flags`.`id` > "), "{q}");
    }

    #[test]
    fn chunk_query_binary_pk_formats_hex_literal() {
        let pk = vec!["id".to_string()];
        let pk_types = ["binary(16)"];
        let key = [serde_json::json!("00FF")];
        assert_eq!(
            build_chunk_query("`t`", &pk, &pk_types, 1, Some(&key), 10, 0).unwrap(),
            "SELECT * FROM `t` WHERE `t`.`id` > 0x00FF ORDER BY `t`.`id` LIMIT 10"
        );
    }

    #[test]
    fn chunk_query_varchar_pk_formats_quoted_string() {
        let pk = vec!["id".to_string()];
        let pk_types = ["varchar(50)"];
        let key = [serde_json::json!("0xAB")];
        assert_eq!(
            build_chunk_query("`t`", &pk, &pk_types, 1, Some(&key), 10, 0).unwrap(),
            "SELECT * FROM `t` WHERE `t`.`id` > '0xAB' ORDER BY `t`.`id` LIMIT 10"
        );
    }

    #[test]
    fn chunk_query_composite_int_and_binary_pk() {
        let pk = vec!["a".to_string(), "b".to_string()];
        let pk_types = ["int", "binary(1)"];
        let key = [serde_json::json!(5), serde_json::json!("0A")];
        assert_eq!(
            build_chunk_query("`t`", &pk, &pk_types, 2, Some(&key), 10, 0).unwrap(),
            "SELECT * FROM `t` WHERE (`t`.`a`, `t`.`b`) > (5, 0x0A) ORDER BY `t`.`a`, `t`.`b` LIMIT 10"
        );
    }

    #[test]
    fn extract_key_reads_columns_case_insensitively() {
        let columns = vec!["ID".to_string(), "name".to_string()];
        let row = vec![serde_json::json!(7), serde_json::json!("x")];
        assert_eq!(
            extract_key(&columns, &row, &["id".to_string()]).unwrap(),
            vec![serde_json::json!(7)]
        );
    }

    #[test]
    fn test_format_sql_value() {
        assert_eq!(format_sql_value(&serde_json::Value::Null), "NULL");
        assert_eq!(format_sql_value(&serde_json::json!(123)), "123");
        assert_eq!(format_sql_value(&serde_json::json!(true)), "1");
        assert_eq!(format_sql_value(&serde_json::json!(false)), "0");
        assert_eq!(
            format_sql_value(&serde_json::json!("O'Connor")),
            "'O\\'Connor'"
        );
        // VARCHAR values with 0x prefix must always be quoted
        assert_eq!(
            format_sql_value(&serde_json::json!("0xDEADBEEF")),
            "'0xDEADBEEF'"
        );
    }

    #[test]
    fn test_format_sql_value_typed() {
        // 1. VARCHAR containing "0xDEADBEEF" -> quoted string '0xDEADBEEF'
        assert_eq!(
            format_sql_value_typed(&serde_json::json!("0xDEADBEEF"), "varchar(100)"),
            "'0xDEADBEEF'"
        );
        assert_eq!(
            format_sql_value_typed(&serde_json::json!("0x1234"), "char(10)"),
            "'0x1234'"
        );

        // 2. BINARY with bytes that are valid UTF-8 (e.g. ASCII "Hello" -> 48656C6C6F) -> 0x48656C6C6F
        assert_eq!(
            format_sql_value_typed(&serde_json::json!("48656C6C6F"), "binary(16)"),
            "0x48656C6C6F"
        );
        assert_eq!(
            format_sql_value_typed(&serde_json::json!("0x48656C6C6F"), "varbinary(255)"),
            "0x48656C6C6F"
        );

        // 3. BLOB with bytes that are not valid UTF-8 -> 0x00FF
        assert_eq!(
            format_sql_value_typed(&serde_json::json!("00FF"), "blob"),
            "0x00FF"
        );
        assert_eq!(
            format_sql_value_typed(&serde_json::json!("0x00FF"), "tinyblob"),
            "0x00FF"
        );

        // Empty binary -> ''
        assert_eq!(format_sql_value_typed(&serde_json::json!(""), "blob"), "''");

        // NULL binary -> NULL
        assert_eq!(
            format_sql_value_typed(&serde_json::Value::Null, "blob"),
            "NULL"
        );
    }

    struct MockQueryBackend {
        responses: std::collections::HashMap<String, super::super::models::QueryExecutionResult>,
        failing_queries: std::collections::HashSet<String>,
        executed_queries: std::sync::Mutex<Vec<String>>,
    }

    impl MockQueryBackend {
        fn with_responses(
            responses: std::collections::HashMap<
                String,
                super::super::models::QueryExecutionResult,
            >,
        ) -> Self {
            Self {
                responses,
                failing_queries: std::collections::HashSet::new(),
                executed_queries: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn was_executed(&self, query_prefix: &str) -> bool {
            let list = self.executed_queries.lock().unwrap();
            list.iter().any(|q| q.starts_with(query_prefix))
        }
    }

    impl DatabaseBackend for MockQueryBackend {
        fn engine(&self) -> DbEngine {
            DbEngine::MySql
        }

        fn execute_query<'a>(
            &'a self,
            sql: &'a str,
            _database: Option<&'a str>,
        ) -> BoxFuture<'a, Result<super::super::models::QueryExecutionResult, PyroError>> {
            if let Ok(mut list) = self.executed_queries.lock() {
                list.push(sql.to_string());
            }
            if self.failing_queries.contains(sql) {
                return async move {
                    Err(PyroError::Database(format!(
                        "Access denied; you need (at least one of) the RELOAD privilege(s) for this operation for query `{sql}`"
                    )))
                }
                .boxed();
            }
            let res = self
                .responses
                .get(sql)
                .cloned()
                .or_else(|| {
                    for (k, v) in &self.responses {
                        if sql.contains(k) {
                            return Some(v.clone());
                        }
                    }
                    None
                })
                .unwrap_or_else(|| super::super::models::QueryExecutionResult {
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 0,
                    execution_time_ms: 1,
                    message: String::new(),
                    warning: None,
                });
            async move { Ok(res) }.boxed()
        }

        fn update_cell<'a>(
            &'a self,
            _req: &'a super::super::models::CellUpdateRequest,
        ) -> BoxFuture<'a, Result<(), PyroError>> {
            async move { Ok(()) }.boxed()
        }

        fn delete_row<'a>(
            &'a self,
            _req: &'a super::super::models::DeleteRowRequest,
        ) -> BoxFuture<'a, Result<(), PyroError>> {
            async move { Ok(()) }.boxed()
        }

        fn execute_transaction<'a>(
            &'a self,
            _statements: &'a [String],
            _database: Option<&'a str>,
        ) -> BoxFuture<'a, Result<usize, PyroError>> {
            async move { Ok(0) }.boxed()
        }

        fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
            async move {}.boxed()
        }
    }

    #[test]
    fn strategy_selected_by_engine_and_version() {
        assert_eq!(
            detect_snapshot_strategy("10.11.4-MariaDB-log"),
            SnapshotStrategy::MariaDbSnapshotStatus
        );
        assert_eq!(
            detect_snapshot_strategy("11.4.2-MariaDB"),
            SnapshotStrategy::MariaDbSnapshotStatus
        );
        assert_eq!(
            detect_snapshot_strategy("8.0.35"),
            SnapshotStrategy::MySqlFtwrl
        );
        assert_eq!(
            detect_snapshot_strategy("8.4.0"),
            SnapshotStrategy::MySqlFtwrl
        );
        assert_eq!(
            detect_snapshot_strategy("5.7.42"),
            SnapshotStrategy::MySqlFtwrl
        );
    }

    #[test]
    fn parse_mariadb_snapshot_status_works() {
        let mut map = std::collections::HashMap::new();
        map.insert(
            "BINLOG_SNAPSHOT_FILE".to_string(),
            "mariadb-bin.000042".to_string(),
        );
        map.insert("BINLOG_SNAPSHOT_POSITION".to_string(), "12345".to_string());

        let coords = parse_mariadb_snapshot_status(&map, Some("0-1-500"));
        assert_eq!(
            coords,
            Some("File: mariadb-bin.000042, Position: 12345; GTID: 0-1-500".to_string())
        );

        let coords_no_gtid = parse_mariadb_snapshot_status(&map, None);
        assert_eq!(
            coords_no_gtid,
            Some("File: mariadb-bin.000042, Position: 12345".to_string())
        );

        let empty_map = std::collections::HashMap::new();
        assert_eq!(parse_mariadb_snapshot_status(&empty_map, None), None);
    }

    #[test]
    fn parse_mysql_binary_log_status_row_works() {
        let row_84 = vec![
            serde_json::json!("binlog.000008"),
            serde_json::json!(4321),
            serde_json::json!(""),
            serde_json::json!(""),
            serde_json::json!("3E11FA47-71CA-11E1-9E33-C80AA9E295A4:1-5"),
        ];
        let coords = parse_binary_log_status_row(&row_84, None);
        assert_eq!(
            coords,
            Some("File: binlog.000008, Position: 4321; GTID: 3E11FA47-71CA-11E1-9E33-C80AA9E295A4:1-5".to_string())
        );

        let row_old = vec![
            serde_json::json!("mysql-bin.000001"),
            serde_json::json!(107),
            serde_json::json!(""),
            serde_json::json!(""),
        ];
        let coords_fallback = parse_binary_log_status_row(&row_old, Some("UUID:1-2"));
        assert_eq!(
            coords_fallback,
            Some("File: mysql-bin.000001, Position: 107; GTID: UUID:1-2".to_string())
        );
    }

    #[tokio::test]
    async fn atomic_detection_mariadb_reads_snapshot_status_and_binlog_gtid_pos() {
        let mut responses = std::collections::HashMap::new();
        responses.insert(
            "SHOW STATUS LIKE 'binlog_snapshot_%'".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["Variable_name".into(), "Value".into()],
                rows: vec![
                    vec![
                        serde_json::json!("binlog_snapshot_file"),
                        serde_json::json!("mariadb-bin.000010"),
                    ],
                    vec![
                        serde_json::json!("binlog_snapshot_position"),
                        serde_json::json!("9876"),
                    ],
                ],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "SELECT BINLOG_GTID_POS('mariadb-bin.000010', 9876)".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["BINLOG_GTID_POS('mariadb-bin.000010', 9876)".into()],
                rows: vec![vec![serde_json::json!("0-1-777")]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );

        let backend = MockQueryBackend::with_responses(responses);
        // Even when include_replication_coordinates is false, MariaDB always reads snapshot coordinates
        let (coords, warning) =
            detect_binlog_coordinates_atomic(&backend, "10.11.4-MariaDB-log", false).await;
        assert_eq!(
            coords,
            Some("File: mariadb-bin.000010, Position: 9876; GTID: 0-1-777".to_string())
        );
        assert!(warning.is_none());
        assert!(backend.was_executed("SELECT BINLOG_GTID_POS"));
        assert!(!backend.was_executed("SELECT @@gtid_binlog_pos"));
        assert!(!backend.was_executed("SELECT @@gtid_current_pos"));
    }

    #[tokio::test]
    async fn atomic_detection_mariadb_gtid_failure_leaves_gtid_empty_without_fallback() {
        let mut responses = std::collections::HashMap::new();
        responses.insert(
            "SHOW STATUS LIKE 'binlog_snapshot_%'".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["Variable_name".into(), "Value".into()],
                rows: vec![
                    vec![
                        serde_json::json!("binlog_snapshot_file"),
                        serde_json::json!("mariadb-bin.000010"),
                    ],
                    vec![
                        serde_json::json!("binlog_snapshot_position"),
                        serde_json::json!("9876"),
                    ],
                ],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        // BINLOG_GTID_POS returns NULL
        responses.insert(
            "SELECT BINLOG_GTID_POS('mariadb-bin.000010', 9876)".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["BINLOG_GTID_POS".into()],
                rows: vec![vec![serde_json::Value::Null]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        // Fake dynamic vars to verify they are NEVER queried as fallback
        responses.insert(
            "SELECT @@gtid_binlog_pos".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["@@gtid_binlog_pos".into()],
                rows: vec![vec![serde_json::json!("9-9-999")]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );

        let backend = MockQueryBackend::with_responses(responses);
        let (coords, warning) =
            detect_binlog_coordinates_atomic(&backend, "10.11.4-MariaDB-log", true).await;
        // File and Position are captured, but GTID is empty
        assert_eq!(
            coords,
            Some("File: mariadb-bin.000010, Position: 9876".to_string())
        );
        assert!(warning.is_none());
        assert!(backend.was_executed("SELECT BINLOG_GTID_POS"));
        assert!(!backend.was_executed("SELECT @@gtid_binlog_pos"));
        assert!(!backend.was_executed("SELECT @@gtid_current_pos"));
    }

    #[tokio::test]
    async fn atomic_detection_mysql_without_coordinates_flag_does_not_ftwrl() {
        let backend = MockQueryBackend::with_responses(std::collections::HashMap::new());
        let (coords, warning) = detect_binlog_coordinates_atomic(&backend, "8.0.35", false).await;
        assert_eq!(coords, None);
        assert_eq!(warning, None);
        assert!(!backend.was_executed("FLUSH TABLES WITH READ LOCK"));
        assert!(!backend.was_executed("ROLLBACK"));
        assert!(!backend.was_executed("UNLOCK TABLES"));
    }

    #[tokio::test]
    async fn atomic_detection_mysql_with_coordinates_flag_runs_ftwrl_and_reads_coords() {
        let mut responses = std::collections::HashMap::new();
        responses.insert(
            "SHOW BINARY LOG STATUS".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec![
                    "File".into(),
                    "Position".into(),
                    "Binlog_Do_DB".into(),
                    "Binlog_Ignore_DB".into(),
                    "Executed_Gtid_Set".into(),
                ],
                rows: vec![vec![
                    serde_json::json!("binlog.000008"),
                    serde_json::json!(4321),
                    serde_json::json!(""),
                    serde_json::json!(""),
                    serde_json::json!("3E11FA47-71CA-11E1-9E33-C80AA9E295A4:1-5"),
                ]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );

        let backend = MockQueryBackend::with_responses(responses);
        let (coords, warning) = detect_binlog_coordinates_atomic(&backend, "8.4.0", true).await;
        assert_eq!(
            coords,
            Some("File: binlog.000008, Position: 4321; GTID: 3E11FA47-71CA-11E1-9E33-C80AA9E295A4:1-5".to_string())
        );
        assert!(warning.is_none());
        assert!(backend.was_executed("FLUSH TABLES WITH READ LOCK"));
        assert!(backend.was_executed("UNLOCK TABLES"));
    }

    #[tokio::test]
    async fn atomic_detection_mysql_ftwrl_failure_leaves_none_and_warns() {
        let mut failing_queries = std::collections::HashSet::new();
        failing_queries.insert("FLUSH TABLES WITH READ LOCK".to_string());
        let backend = MockQueryBackend {
            responses: std::collections::HashMap::new(),
            failing_queries,
            executed_queries: std::sync::Mutex::new(Vec::new()),
        };
        let (coords, warning) = detect_binlog_coordinates_atomic(&backend, "8.0.35", true).await;
        assert_eq!(coords, None);
        assert!(warning.is_some());
        assert!(warning.unwrap().contains("FLUSH TABLES WITH READ LOCK"));
    }

    #[tokio::test]
    async fn non_transactional_tables_detected() {
        let mut responses = std::collections::HashMap::new();
        responses.insert(
            "SELECT TABLE_NAME, ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA = 'test_db' AND ENGINE IN ('MyISAM', 'Aria', 'MEMORY', 'CSV')".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["TABLE_NAME".into(), "ENGINE".into()],
                rows: vec![
                    vec![serde_json::json!("tbl_myisam"), serde_json::json!("MyISAM")],
                    vec![serde_json::json!("tbl_aria"), serde_json::json!("Aria")],
                ],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );

        let backend = MockQueryBackend::with_responses(responses);
        let detected = detect_non_transactional_tables(
            &backend,
            "test_db",
            &["tbl_myisam".to_string(), "tbl_innodb".to_string()],
        )
        .await;

        assert_eq!(
            detected,
            vec![("tbl_myisam".to_string(), "MyISAM".to_string())]
        );
    }

    #[tokio::test]
    async fn sql_dump_escapes_backticks_and_semicolons_in_table_and_view_names() {
        let table_name = "x`; DROP DATABASE prod; -- ";
        let view_name = "v`; DROP DATABASE prod; -- ";

        let mut responses = std::collections::HashMap::new();
        responses.insert(
            "SELECT VERSION()".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["VERSION()".into()],
                rows: vec![vec![serde_json::json!("8.0.35")]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "FROM information_schema.TABLES".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec![
                    "TABLE_NAME".into(),
                    "TABLE_TYPE".into(),
                    "ENGINE".into(),
                    "TABLE_ROWS".into(),
                    "DATA_LENGTH".into(),
                    "INDEX_LENGTH".into(),
                    "TABLE_COLLATION".into(),
                    "TABLE_COMMENT".into(),
                ],
                rows: vec![
                    vec![
                        serde_json::json!(table_name),
                        serde_json::json!("BASE TABLE"),
                        serde_json::json!("InnoDB"),
                        serde_json::json!(1),
                        serde_json::json!(16384),
                        serde_json::json!(0),
                        serde_json::json!("utf8mb4_unicode_ci"),
                        serde_json::json!(""),
                    ],
                    vec![
                        serde_json::json!(view_name),
                        serde_json::json!("VIEW"),
                        serde_json::json!(null),
                        serde_json::json!(0),
                        serde_json::json!(0),
                        serde_json::json!(0),
                        serde_json::json!(null),
                        serde_json::json!(""),
                    ],
                ],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "FROM information_schema.COLUMNS".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec![
                    "COLUMN_NAME".into(),
                    "ORDINAL_POSITION".into(),
                    "COLUMN_DEFAULT".into(),
                    "IS_NULLABLE".into(),
                    "DATA_TYPE".into(),
                    "COLUMN_TYPE".into(),
                    "COLUMN_KEY".into(),
                    "EXTRA".into(),
                    "COLUMN_COMMENT".into(),
                ],
                rows: vec![vec![
                    serde_json::json!("id"),
                    serde_json::json!(1),
                    serde_json::json!(null),
                    serde_json::json!("NO"),
                    serde_json::json!("int"),
                    serde_json::json!("int(11)"),
                    serde_json::json!("PRI"),
                    serde_json::json!(""),
                    serde_json::json!(""),
                ]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "FROM information_schema.KEY_COLUMN_USAGE".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["COLUMN_NAME".into()],
                rows: vec![vec![serde_json::json!("id")]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "SHOW CREATE TABLE".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["Table".into(), "Create Table".into()],
                rows: vec![vec![
                    serde_json::json!(table_name),
                    serde_json::json!("CREATE TABLE `x``; DROP DATABASE prod; -- ` (\n  `id` int(11) NOT NULL\n) ENGINE=InnoDB"),
                ]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "SHOW CREATE VIEW".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["View".into(), "Create View".into()],
                rows: vec![vec![
                    serde_json::json!(view_name),
                    serde_json::json!(
                        "CREATE VIEW `v``; DROP DATABASE prod; -- ` AS select 1 AS `1`"
                    ),
                ]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "SELECT `id` FROM".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["id".into()],
                rows: vec![vec![serde_json::json!(42)]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );

        let backend = MockQueryBackend::with_responses(responses);
        let req = SqlDumpRequest {
            database: "test_db".to_string(),
            tables: None,
            export_mode: "structure_and_data".to_string(),
            include_drop_table: true,
            include_routines: false,
            include_triggers: false,
            include_views: true,
            include_create_database: Some(false),
            insert_batch_size: None,
            output_file_path: None,
            include_replication_coordinates: Some(false),
            masking: None,
        };

        let summary = write_sql_dump(&backend, req).await.unwrap();
        let sql = summary
            .sql_preview
            .expect("preview should be generated in memory");

        // Verify properly quoted identifiers with doubled backticks
        assert!(
            sql.contains("DROP TABLE IF EXISTS `x``; DROP DATABASE prod; -- `;"),
            "SQL: {sql}"
        );
        assert!(
            sql.contains("LOCK TABLES `x``; DROP DATABASE prod; -- ` WRITE;"),
            "SQL: {sql}"
        );
        assert!(
            sql.contains("INSERT INTO `x``; DROP DATABASE prod; -- ` (`id`) VALUES"),
            "SQL: {sql}"
        );
        assert!(
            sql.contains("/*!40000 ALTER TABLE `x``; DROP DATABASE prod; -- ` ENABLE KEYS */;"),
            "SQL: {sql}"
        );
        assert!(
            sql.contains("DROP VIEW IF EXISTS `v``; DROP DATABASE prod; -- `;"),
            "SQL: {sql}"
        );

        // Ensure unescaped raw identifiers never appear in DDL/DML statements
        assert!(
            !sql.contains("DROP TABLE IF EXISTS `x`; DROP DATABASE prod; -- `;"),
            "SQL should not contain unescaped backtick"
        );
        assert!(
            !sql.contains("DROP VIEW IF EXISTS `v`; DROP DATABASE prod; -- `;"),
            "SQL should not contain unescaped backtick"
        );
    }

    #[tokio::test]
    async fn sql_dump_paginates_binary_pk_table_without_losing_rows() {
        let table_name = "bin_records";

        let mut responses = std::collections::HashMap::new();
        responses.insert(
            "SELECT VERSION()".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["VERSION()".into()],
                rows: vec![vec![serde_json::json!("8.0.35")]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "FROM information_schema.TABLES".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec![
                    "TABLE_NAME".into(),
                    "TABLE_TYPE".into(),
                    "ENGINE".into(),
                    "TABLE_ROWS".into(),
                    "DATA_LENGTH".into(),
                    "INDEX_LENGTH".into(),
                    "TABLE_COLLATION".into(),
                    "TABLE_COMMENT".into(),
                ],
                rows: vec![vec![
                    serde_json::json!(table_name),
                    serde_json::json!("BASE TABLE"),
                    serde_json::json!("InnoDB"),
                    serde_json::json!(2500),
                    serde_json::json!(16384),
                    serde_json::json!(0),
                    serde_json::json!("utf8mb4_unicode_ci"),
                    serde_json::json!(""),
                ]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "FROM information_schema.COLUMNS".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec![
                    "COLUMN_NAME".into(),
                    "ORDINAL_POSITION".into(),
                    "COLUMN_DEFAULT".into(),
                    "IS_NULLABLE".into(),
                    "DATA_TYPE".into(),
                    "COLUMN_TYPE".into(),
                    "COLUMN_KEY".into(),
                    "EXTRA".into(),
                    "COLUMN_COMMENT".into(),
                ],
                rows: vec![
                    vec![
                        serde_json::json!("id"),
                        serde_json::json!(1),
                        serde_json::json!(null),
                        serde_json::json!("NO"),
                        serde_json::json!("binary"),
                        serde_json::json!("binary(16)"),
                        serde_json::json!("PRI"),
                        serde_json::json!(""),
                        serde_json::json!(""),
                    ],
                    vec![
                        serde_json::json!("name"),
                        serde_json::json!(2),
                        serde_json::json!(null),
                        serde_json::json!("YES"),
                        serde_json::json!("varchar"),
                        serde_json::json!("varchar(50)"),
                        serde_json::json!(""),
                        serde_json::json!(""),
                        serde_json::json!(""),
                    ],
                ],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "FROM information_schema.KEY_COLUMN_USAGE".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["COLUMN_NAME".into()],
                rows: vec![vec![serde_json::json!("id")]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );
        responses.insert(
            "SHOW CREATE TABLE".to_string(),
            super::super::models::QueryExecutionResult {
                columns: vec!["Table".into(), "Create Table".into()],
                rows: vec![vec![
                    serde_json::json!(table_name),
                    serde_json::json!("CREATE TABLE `bin_records` (\n  `id` binary(16) NOT NULL,\n  `name` varchar(50) DEFAULT NULL,\n  PRIMARY KEY (`id`)\n) ENGINE=InnoDB"),
                ]],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );

        // Chunk 1: 2000 rows (from 0x0001 up to 0x07D0)
        let chunk1_rows: Vec<Vec<serde_json::Value>> = (1..=2000)
            .map(|i| {
                vec![
                    serde_json::json!(format!("{i:04X}")),
                    serde_json::json!(format!("name_{i}")),
                ]
            })
            .collect();
        let chunk1_query = "SELECT HEX(`id`) AS `id`, `name` FROM `test_db`.`bin_records` ORDER BY `test_db`.`bin_records`.`id` LIMIT 2000".to_string();
        responses.insert(
            chunk1_query,
            super::super::models::QueryExecutionResult {
                columns: vec!["id".into(), "name".into()],
                rows: chunk1_rows,
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );

        // Chunk 2: 500 rows (from 0x07D1 up to 0x09C4)
        // Cursor MUST be WHERE `id` > 0x07D0 (typed as hex literal, not string '07D0')
        let chunk2_rows: Vec<Vec<serde_json::Value>> = (2001..=2500)
            .map(|i| {
                vec![
                    serde_json::json!(format!("{i:04X}")),
                    serde_json::json!(format!("name_{i}")),
                ]
            })
            .collect();
        let chunk2_query = "SELECT HEX(`id`) AS `id`, `name` FROM `test_db`.`bin_records` WHERE `test_db`.`bin_records`.`id` > 0x07D0 ORDER BY `test_db`.`bin_records`.`id` LIMIT 2000".to_string();
        responses.insert(
            chunk2_query,
            super::super::models::QueryExecutionResult {
                columns: vec!["id".into(), "name".into()],
                rows: chunk2_rows,
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );

        // Chunk 3: 0 rows (cursor WHERE `id` > 0x09C4)
        let chunk3_query = "SELECT HEX(`id`) AS `id`, `name` FROM `test_db`.`bin_records` WHERE `test_db`.`bin_records`.`id` > 0x09C4 ORDER BY `test_db`.`bin_records`.`id` LIMIT 2000".to_string();
        responses.insert(
            chunk3_query,
            super::super::models::QueryExecutionResult {
                columns: vec!["id".into(), "name".into()],
                rows: vec![],
                affected_rows: 0,
                execution_time_ms: 1,
                message: String::new(),
                warning: None,
            },
        );

        let backend = MockQueryBackend::with_responses(responses);
        let req = SqlDumpRequest {
            database: "test_db".to_string(),
            tables: Some(vec![table_name.to_string()]),
            export_mode: "data_only".to_string(),
            include_drop_table: false,
            include_routines: false,
            include_triggers: false,
            include_views: false,
            include_create_database: Some(false),
            insert_batch_size: Some(1000),
            output_file_path: None,
            include_replication_coordinates: Some(false),
            masking: None,
        };

        let summary = write_sql_dump(&backend, req).await.unwrap();
        assert_eq!(
            summary.total_rows_exported, 2500,
            "All 2500 rows across chunks must be exported without loss"
        );

        let sql = summary.sql_preview.expect("SQL preview should be returned");
        // Verify binary formatting in inserts: 0x0001, 0x07D0, 0x09C4
        assert!(sql.contains("0x0001, 'name_1'"));
        assert!(sql.contains("0x07D0, 'name_2000'"));
        assert!(sql.contains("0x09C4, 'name_2500'"));

        // Verify that the query executed for the second chunk contained the binary hex literal
        assert!(backend.was_executed(
            "SELECT HEX(`id`) AS `id`, `name` FROM `test_db`.`bin_records` WHERE `test_db`.`bin_records`.`id` > 0x07D0"
        ));
    }
}
