//! Data profile of a table or a query result, and the rows its charts use.
//!
//! By default a table is read through a sample of [`sample::SAMPLE_ROWS`] rows, so
//! the time does not depend on its size; reading it whole is always an explicit
//! choice, with progress and cancellation. The answer says which rows were read.

pub mod pivot;
pub mod sample;
pub mod stats;
pub mod timeline;

use super::backend::{
    json_export_cell, DatabaseBackend, EngineError, ExportCell, RowStream, RowStreamItem,
};
use super::engine::DbEngine;
use super::error::PyroError;
use super::models::ColumnMetadata;
use super::query::{value_to_i64, DEFAULT_MAX_INTERACTIVE_ROWS};
use super::state::SessionBackend;
use futures_util::StreamExt;
use sample::{BLOCK_ROWS, SAMPLE_ROWS};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use stats::{ColumnProfile, ColumnStats, DeclaredKind};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;
use tokio::sync::oneshot;

/// Blocks asked for together: one HTTP request through the tunnel.
const BLOCKS_PER_BATCH: usize = 5;
/// Over the HTTP tunnel every row crosses PHP, so fewer are read.
const TUNNEL_BLOCKS: u64 = 20;
const PROGRESS_ROWS: u64 = 20_000;
/// Rows between two chances for other tasks (and for the cancellation) to run.
const YIELD_ROWS: u64 = 2_000;

/// Which rows the figures come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileScope {
    /// Every row.
    Full,
    /// Rows taken from the whole table.
    Sample,
    /// The first rows: the table has no numeric key and the engine no sampling.
    FirstRows,
    /// The rows already shown for a query.
    Loaded,
}

#[derive(Debug, Clone, Serialize)]
pub struct DataProfile {
    pub scope: ProfileScope,
    pub rows: u64,
    /// Engine statistics, when there are any.
    pub estimated_rows: Option<i64>,
    pub execution_time_ms: u64,
    pub columns: Vec<ColumnProfile>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableProfileRequest {
    /// Names the operation, to cancel it.
    pub operation_id: String,
    pub database: String,
    pub table: String,
    /// Read every row instead of a sample.
    #[serde(default)]
    pub full: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileProgress {
    pub rows: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartRowsRequest {
    pub operation_id: String,
    pub database: String,
    pub table: String,
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChartRows {
    pub scope: ProfileScope,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

static RUNNING: Mutex<Option<HashMap<String, oneshot::Sender<()>>>> = Mutex::new(None);

/// Runs `work` until it ends or [`cancel`] is called with the same id. Dropping
/// the work closes its cursor.
pub async fn cancellable<T>(
    operation_id: &str,
    work: impl std::future::Future<Output = Result<T, PyroError>>,
) -> Result<T, PyroError> {
    let (sender, receiver) = oneshot::channel();
    if let Ok(mut running) = RUNNING.lock() {
        running
            .get_or_insert_with(HashMap::new)
            .insert(operation_id.to_string(), sender);
    }
    let result = tokio::select! {
        // `Err` means a newer operation took the id: let this one finish.
        Ok(()) = receiver => Err(PyroError::InvalidOperation(crate::tr!("db.profile.cancelled"))),
        result = work => result,
    };
    if let Ok(mut running) = RUNNING.lock() {
        // Only finished senders: a newer operation may be using the same id.
        if let Some(map) = running.as_mut() {
            map.retain(|_, sender| !sender.is_closed());
        }
    }
    result
}

pub fn cancel(operation_id: &str) -> bool {
    RUNNING
        .lock()
        .ok()
        .and_then(|mut running| running.as_mut()?.remove(operation_id))
        .is_some_and(|sender| sender.send(()).is_ok())
}

pub async fn profile_table(
    backend: &SessionBackend,
    request: &TableProfileRequest,
    on_progress: impl Fn(ProfileProgress),
) -> Result<DataProfile, PyroError> {
    let start = Instant::now();
    let source = TableSource::open(backend, &request.database, &request.table).await?;
    let mut stats: Vec<ColumnStats> = source
        .columns
        .iter()
        .map(|c| {
            let shown = if c.column_type.is_empty() {
                &c.data_type
            } else {
                &c.column_type
            };
            ColumnStats::new(c.name.clone(), shown.clone(), sample::declared_kind(c))
        })
        .collect();
    let mut rows = 0u64;
    let scope = if request.full {
        let mut stream = source.whole_table().await?;
        while let Some(item) = stream.next().await {
            if let RowStreamItem::Row(mut cells) = item.map_err(engine_error)? {
                if source.pages_whole_table() {
                    source.keep_presence_only(&mut cells);
                }
                add_row(&mut stats, &cells);
                rows += 1;
                if rows.is_multiple_of(PROGRESS_ROWS) {
                    on_progress(ProfileProgress { rows });
                }
                if rows.is_multiple_of(YIELD_ROWS) {
                    tokio::task::yield_now().await;
                }
            }
        }
        ProfileScope::Full
    } else {
        let (scope, sampled) = source.sample().await?;
        for cells in &sampled {
            add_row(&mut stats, cells);
            rows += 1;
            if rows.is_multiple_of(YIELD_ROWS) {
                tokio::task::yield_now().await;
            }
        }
        scope
    };
    Ok(DataProfile {
        scope,
        rows,
        estimated_rows: source.estimated_rows.filter(|n| *n > 0),
        execution_time_ms: start.elapsed().as_millis() as u64,
        columns: stats.into_iter().map(ColumnStats::finish).collect(),
    })
}

/// Profile of rows that are already in memory (a query result).
pub fn profile_rows(columns: Vec<String>, rows: &[Vec<Value>]) -> DataProfile {
    let start = Instant::now();
    let mut stats: Vec<ColumnStats> = columns
        .into_iter()
        .map(|name| ColumnStats::new(name, String::new(), DeclaredKind::Unknown))
        .collect();
    for row in rows {
        for (column, value) in stats.iter_mut().zip(row) {
            column.add(&json_export_cell(value));
        }
    }
    DataProfile {
        scope: ProfileScope::Loaded,
        rows: rows.len() as u64,
        estimated_rows: None,
        execution_time_ms: start.elapsed().as_millis() as u64,
        columns: stats.into_iter().map(ColumnStats::finish).collect(),
    }
}

/// Sampled values of a few columns, for the charts of a table.
pub async fn chart_rows(
    backend: &SessionBackend,
    request: &ChartRowsRequest,
) -> Result<ChartRows, PyroError> {
    let mut source = TableSource::open(backend, &request.database, &request.table).await?;
    let known = std::mem::take(&mut source.columns);
    for name in &request.columns {
        let column = known.iter().find(|c| c.name == *name).ok_or_else(|| {
            PyroError::InvalidOperation(crate::tr!("db.profile.unknownColumn", column = name))
        })?;
        source.columns.push(column.clone());
    }
    let (scope, rows) = source.sample().await?;
    Ok(ChartRows {
        scope,
        columns: request.columns.clone(),
        rows: rows
            .into_iter()
            .map(|row| row.into_iter().map(cell_value).collect())
            .collect(),
    })
}

fn cell_value(cell: ExportCell) -> Value {
    match cell {
        ExportCell::Blank => Value::Null,
        ExportCell::Bool(flag) => Value::Bool(flag),
        ExportCell::Number(number) => Value::from(number),
        ExportCell::Text { value, .. } => Value::String(value),
    }
}

fn add_row(stats: &mut [ColumnStats], cells: &[ExportCell]) {
    for (column, cell) in stats.iter_mut().zip(cells) {
        column.add(cell);
    }
}

fn engine_error(error: EngineError) -> PyroError {
    PyroError::Database(error.to_string())
}

type Rows = Vec<Vec<ExportCell>>;

struct TableSource<'a> {
    backend: &'a SessionBackend,
    over_http: bool,
    engine: DbEngine,
    database: Option<&'a str>,
    table: &'a str,
    table_ref: String,
    /// Columns to read, in order.
    columns: Vec<ColumnMetadata>,
    key: Vec<ColumnMetadata>,
    estimated_rows: Option<i64>,
}

impl<'a> TableSource<'a> {
    async fn open(
        backend: &'a SessionBackend,
        database: &'a str,
        table: &'a str,
    ) -> Result<Self, PyroError> {
        let engine = backend.engine();
        let target = super::dialect::non_blank(Some(database));
        let table_ref = engine.dialect().qualify_table(target, table)?;
        let (columns, key, estimated_rows) = futures_util::join!(
            super::table::get_table_columns(backend, database, table),
            super::table::get_table_primary_key(backend, database, table),
            super::table::estimate_table_rows(backend, database, table),
        );
        let columns = columns?;
        let key = key
            .map(|key| key.columns)
            .unwrap_or_default()
            .iter()
            .filter_map(|name| columns.iter().find(|c| c.name == *name).cloned())
            .collect();
        Ok(Self {
            backend,
            over_http: backend.is_http_tunnel(),
            engine,
            database: target,
            table,
            table_ref,
            columns,
            key,
            estimated_rows,
        })
    }

    fn select_list(&self) -> Result<String, PyroError> {
        sample::select_list(self.engine.dialect(), &self.columns)
    }

    /// The tunnel has no cursor and limits each answer: it is paged by key.
    fn pages_whole_table(&self) -> bool {
        self.over_http && !self.key.is_empty()
    }

    /// Paging reads `SELECT *`: leaves the heavy columns as `select_list` does.
    fn keep_presence_only(&self, cells: &mut [ExportCell]) {
        for (cell, column) in cells.iter_mut().zip(&self.columns) {
            if sample::declared_kind(column) == DeclaredKind::PresenceOnly
                && *cell != ExportCell::Blank
            {
                *cell = ExportCell::Number(1.0);
            }
        }
    }

    /// Every row, with a bounded amount of them in memory.
    async fn whole_table(&self) -> Result<RowStream, PyroError> {
        if self.pages_whole_table() {
            crate::excel::CANCEL_EXCEL_OPERATION.store(false, std::sync::atomic::Ordering::Relaxed);
            return Ok(crate::excel::exporter::spawn_keyset_row_stream(
                self.backend.clone(),
                self.database.map(str::to_string),
                self.table.to_string(),
                self.key.iter().map(|c| c.name.clone()).collect(),
            ));
        }
        let limit = DEFAULT_MAX_INTERACTIVE_ROWS as i64;
        if self.over_http && self.estimated_rows.is_some_and(|rows| rows > limit) {
            return Err(PyroError::InvalidOperation(crate::tr!(
                "db.profile.tunnelNeedsKey",
                limit = limit
            )));
        }
        let sql = format!("SELECT {} FROM {}", self.select_list()?, self.table_ref);
        self.open_stream(&sql).await
    }

    async fn sample(&self) -> Result<(ProfileScope, Rows), PyroError> {
        let wanted = self.sample_rows();
        let mut sampled = Vec::new();
        let small = self
            .estimated_rows
            .is_some_and(|rows| rows > 0 && (rows as u64) < wanted / 2);
        if !small {
            if let Some((complete, rows)) = self.key_blocks().await? {
                if complete {
                    return Ok((ProfileScope::Full, rows));
                }
                if rows.len() as u64 >= wanted / 2 {
                    return Ok((ProfileScope::Sample, rows));
                }
                sampled = rows;
            }
            if let Some(rows) = self.native_sample().await {
                if rows.len() as u64 >= wanted / 2 {
                    return Ok((ProfileScope::Sample, rows));
                }
            }
        }
        // Small tables are read whole; one more row tells whether that happened.
        let sql = sample::first_rows_sql(
            self.engine,
            &self.select_list()?,
            &self.table_ref,
            wanted + 1,
        );
        let mut rows = self.read(&sql, wanted + 1).await?;
        if rows.len() as u64 <= wanted {
            return Ok((ProfileScope::Full, rows));
        }
        // A key with large gaps gives few rows, but from the whole table.
        if sampled.len() as u64 >= BLOCK_ROWS {
            return Ok((ProfileScope::Sample, sampled));
        }
        rows.truncate(wanted as usize);
        Ok((ProfileScope::FirstRows, rows))
    }

    fn sample_rows(&self) -> u64 {
        if self.over_http {
            // One answer of the tunnel holds at most the interactive limit.
            DEFAULT_MAX_INTERACTIVE_ROWS as u64 - 1
        } else {
            SAMPLE_ROWS
        }
    }

    async fn open_stream(&self, sql: &str) -> Result<RowStream, PyroError> {
        self.backend
            .stream_rows(sql, self.database)
            .await
            .map_err(engine_error)
    }

    async fn read(&self, sql: &str, limit: u64) -> Result<Rows, PyroError> {
        let mut stream = self.open_stream(sql).await?;
        let mut rows = Vec::new();
        while let Some(item) = stream.next().await {
            if let RowStreamItem::Row(cells) = item.map_err(engine_error)? {
                rows.push(cells);
                if rows.len() as u64 >= limit {
                    break;
                }
            }
        }
        Ok(rows)
    }

    /// Pages chosen by the engine. `None` when it cannot (views, old versions…).
    async fn native_sample(&self) -> Option<Rows> {
        if self.over_http {
            return None;
        }
        let sql = sample::native_sample_sql(
            self.engine,
            &self.select_list().ok()?,
            &self.table_ref,
            self.estimated_rows,
        )?;
        self.read(&sql, SAMPLE_ROWS * 2).await.ok()
    }

    /// Blocks of rows spread over the table, each found through the key index.
    /// `None` when the (first) key column is not a number; `true` when the
    /// blocks together are the whole table.
    async fn key_blocks(&self) -> Result<Option<(bool, Rows)>, PyroError> {
        let Some(key) = self.key.first().filter(|c| sample::is_range_key(c)) else {
            return Ok(None);
        };
        let dialect = self.engine.dialect();
        let key = dialect.quote_identifier(&key.name)?;
        let Some((min, max)) = self.key_range(&key).await? else {
            return Ok(None);
        };
        let blocks = if self.over_http {
            TUNNEL_BLOCKS
        } else {
            SAMPLE_ROWS / BLOCK_ROWS
        };
        let complete = self.key.len() == 1
            && (max as i128 - min as i128) < (blocks * BLOCK_ROWS) as i128
            && sample::is_integer_key(&self.key[0]);
        let select = self.select_list()?;
        let queries: Vec<String> = sample::key_blocks(min, max, blocks)
            .into_iter()
            .map(|range| sample::block_sql(dialect, &select, &self.table_ref, &key, range))
            .collect();
        let mut rows = Vec::new();
        for batch in queries.chunks(BLOCKS_PER_BATCH) {
            let batch: Vec<&str> = batch.iter().map(String::as_str).collect();
            for result in self.backend.execute_batch(&batch, self.database).await? {
                rows.extend(
                    result
                        .rows
                        .iter()
                        .map(|row| row.iter().map(json_export_cell).collect::<Vec<_>>()),
                );
            }
        }
        Ok(Some((complete, rows)))
    }

    /// Lowest and highest key. Two queries: together, some engines read the
    /// whole index instead of its two ends.
    async fn key_range(&self, key: &str) -> Result<Option<(i64, i64)>, PyroError> {
        let min = format!("SELECT MIN({key}) FROM {}", self.table_ref);
        let Some(min) = self.integer(&min).await? else {
            return Ok(None);
        };
        let max = if self.engine == DbEngine::Firebird {
            Some(self.highest_key(key, min).await?)
        } else {
            self.integer(&format!("SELECT MAX({key}) FROM {}", self.table_ref))
                .await?
        };
        Ok(max.map(|max| (min, max)))
    }

    /// Firebird indexes have one direction, so `MAX` of a primary key reads the
    /// whole table. Asking "is there a key from here on?" uses the index.
    async fn highest_key(&self, key: &str, min: i64) -> Result<i64, PyroError> {
        let dialect = self.engine.dialect();
        let mut found = min;
        let mut step = 1i64;
        let mut missing = None;
        loop {
            let probe = match missing {
                None => found.saturating_add(step),
                Some(end) if end - found <= 1 => return Ok(found),
                Some(end) => found + (end - found) / 2,
            };
            if probe == found {
                return Ok(found);
            }
            let sql = format!(
                "SELECT {key} FROM {} WHERE {key} >= {probe} ORDER BY {key}{}",
                self.table_ref,
                dialect.page_clause(1, 0)
            );
            match self.integer(&sql).await? {
                Some(value) => {
                    found = value.max(probe);
                    step = step.saturating_mul(2);
                }
                None => missing = Some(probe),
            }
        }
    }

    async fn integer(&self, sql: &str) -> Result<Option<i64>, PyroError> {
        let result = self.backend.execute_query(sql, self.database).await?;
        Ok(result
            .rows
            .first()
            .and_then(|row| row.first())
            .and_then(value_to_i64))
    }
}

#[cfg(test)]
mod tests;
