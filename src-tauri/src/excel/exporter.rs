use futures_util::stream;
use futures_util::StreamExt;
use rust_xlsxwriter::{Color, ExcelDateTime, Format, FormatBorder, Workbook, Worksheet};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Instant;
use tokio::sync::mpsc;

use super::models::{ExportProgressEvent, ExportRequest, ExportSummary};
use crate::db::backend::{DatabaseBackend, EngineError, ExportCell, RowStream, RowStreamItem};
use crate::db::dialect::Dialect;
use crate::db::engine::DbEngine;
use crate::db::service::get_session;
use crate::db::sql_dump::{
    build_chunk_query_with_select_dialect, extract_key, is_binary_column_type,
};
use crate::db::sqlite::introspector::ROW_ID_ALIASES;
use crate::db::state::{ActiveSession, SessionBackend};
use crate::db::DbState;
use tauri::Emitter;

const MAX_EXCEL_COLUMNS: usize = 16_384;
/// Excel sheets hold 1,048,576 rows; one is used by the header.
const MAX_EXCEL_DATA_ROWS: usize = 1_048_575;
const PROGRESS_INTERVAL_ROWS: usize = 1000;
/// Column widths come from the first rows of each sheet only: measuring every
/// cell of a multi-million-row export costs time and changes nothing visible.
const AUTOSIZE_SAMPLE_ROWS: usize = 1000;

/// Must remain strictly below `DEFAULT_MAX_INTERACTIVE_ROWS` (5,000) because
/// `forward_keyset_rows` fetches each chunk via `backend.execute_query`.
pub const KEYSET_CHUNK_SIZE: usize = 4_000;
pub const KEYSET_STREAM_BUFFER: usize = 512;
pub const MAX_CHUNK_RETRIES: usize = 4;

/// Streams table rows chunk by chunk using primary key keyset pagination,
/// with automatic retry upon connection drops or timeouts to ensure resilient exports.
pub fn spawn_keyset_row_stream(
    backend: SessionBackend,
    database: Option<String>,
    table: String,
    pk_columns: Vec<String>,
) -> RowStream {
    let (sender, receiver) = mpsc::channel(KEYSET_STREAM_BUFFER);
    tokio::spawn(async move {
        let _slot = backend.acquire_background_slot().await;
        if let Err(error) =
            forward_keyset_rows(backend, database, table, pk_columns, sender.clone()).await
        {
            let _ = sender.send(Err(error)).await;
        }
    });
    stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|item| (item, receiver))
    })
    .boxed()
}

async fn forward_keyset_rows(
    backend: SessionBackend,
    database: Option<String>,
    table: String,
    pk_columns: Vec<String>,
    sender: mpsc::Sender<Result<RowStreamItem, EngineError>>,
) -> Result<(), EngineError> {
    let db_arg = database.as_deref();
    let dialect = backend.engine().dialect();
    let qualified = dialect
        .qualify_table(db_arg, &table)
        .map_err(|e| EngineError::new(e.to_string()))?;

    let columns_meta = crate::db::table::get_table_columns(&backend, db_arg.unwrap_or(""), &table)
        .await
        .unwrap_or_default();
    let pk_types: Vec<String> = pk_columns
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
                        c.data_type.clone()
                    } else {
                        c.column_type.clone()
                    }
                })
                .unwrap_or_default()
        })
        .collect();
    let pk_type_refs: Vec<&str> = pk_types.iter().map(String::as_str).collect();
    let (select_list, hidden_count) =
        keyset_select_list_with_dialect(dialect, &pk_columns, &pk_type_refs);

    let mut last_key: Option<Vec<serde_json::Value>> = None;
    let mut columns_sent = false;

    loop {
        if super::CANCEL_EXCEL_OPERATION.load(Ordering::Relaxed) {
            return Err(EngineError::new(&crate::tr!("common.excel_csv_export___2")));
        }

        let query = build_chunk_query_with_select_dialect(
            dialect,
            &select_list,
            &qualified,
            &pk_columns,
            &pk_type_refs,
            0,
            last_key.as_deref(),
            KEYSET_CHUNK_SIZE,
            0,
        )
        .map_err(|e| EngineError::new(e.to_string()))?;

        let mut retries = 0;
        let chunk_res = loop {
            if super::CANCEL_EXCEL_OPERATION.load(Ordering::Relaxed) {
                return Err(EngineError::new(&crate::tr!("common.excel_csv_export___2")));
            }

            match backend.execute_query(&query, db_arg).await {
                Ok(res) => break res,
                Err(err) => {
                    retries += 1;
                    if retries > MAX_CHUNK_RETRIES {
                        return Err(EngineError::new(crate::tr!(
                            "excel.exporter.__2",
                            max_chunk_retries = MAX_CHUNK_RETRIES,
                            err = err
                        )));
                    }
                    tracing::warn!(
                        "Error en lote keyset de '{table}' (reintento {retries}/{MAX_CHUNK_RETRIES}): {err}. Reintentando..."
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(500 * retries as u64))
                        .await;
                }
            }
        };

        let visible = chunk_res.columns.len().saturating_sub(hidden_count);

        if !columns_sent {
            columns_sent = true;
            let cols = RowStreamItem::Columns(chunk_res.columns[..visible].to_vec());
            if sender.send(Ok(cols)).await.is_err() {
                return Ok(());
            }
        }

        let rows_count = chunk_res.rows.len();
        if rows_count == 0 {
            break;
        }

        let next_key = keyset_cursor_from_row(
            &chunk_res.columns,
            chunk_res.rows.last().unwrap(),
            &pk_columns,
            &pk_type_refs,
        )
        .map_err(|e| EngineError::new(e.to_string()))?;

        for row in chunk_res.rows {
            let cells = row
                .iter()
                .take(visible)
                .map(crate::db::backend::json_export_cell)
                .collect();
            if sender.send(Ok(RowStreamItem::Row(cells))).await.is_err() {
                return Ok(());
            }
        }

        last_key = Some(next_key);

        if rows_count < KEYSET_CHUNK_SIZE {
            break;
        }
    }

    Ok(())
}

/// Alias of the hidden `HEX(pk)` column appended for the binary key column at `index`.
fn hidden_pk_alias(index: usize) -> String {
    format!("__pyro_pk_hex_{index}")
}

/// Select list for keyset export: every visible column plus one hidden `HEX(pk)`
/// column per binary key column. The visible values come from `display_bytes`, which
/// returns plain text for binary data that happens to be valid UTF-8, so they cannot
/// be turned back into the exact bytes needed for the cursor. Returns the select
/// list and how many hidden columns were appended (always at the end).
pub fn keyset_select_list(pk_columns: &[String], pk_types: &[&str]) -> (String, usize) {
    keyset_select_list_with_dialect(&crate::db::dialect::MYSQL_DIALECT, pk_columns, pk_types)
}

/// [`keyset_select_list`] quoting identifiers with `dialect` (binary keys read through [`Dialect::hex_expression`]).
pub fn keyset_select_list_with_dialect(
    dialect: &dyn Dialect,
    pk_columns: &[String],
    pk_types: &[&str],
) -> (String, usize) {
    let mut select = String::from("*");
    let mut hidden = 0;
    for (i, pk) in pk_columns.iter().enumerate() {
        if is_binary_column_type(pk_types.get(i).copied().unwrap_or("")) {
            let Ok(col) = dialect.quote_identifier(pk.trim_matches(|ch| ch == '`' || ch == '"'))
            else {
                continue;
            };
            let Ok(alias) = dialect.quote_identifier(&hidden_pk_alias(i)) else {
                continue;
            };
            select.push_str(&format!(", {} AS {alias}", dialect.hex_expression(&col)));
            hidden += 1;
        }
    }
    (select, hidden)
}

/// Cursor values for the next chunk: binary key columns are read from their hidden
/// hexadecimal column (so `format_sql_value_typed` emits `0x…`); the rest from the row.
pub fn keyset_cursor_from_row(
    columns: &[String],
    row: &[serde_json::Value],
    pk_columns: &[String],
    pk_types: &[&str],
) -> Result<Vec<serde_json::Value>, crate::db::error::PyroError> {
    let mut key = extract_key(columns, row, pk_columns)?;
    for (i, value) in key.iter_mut().enumerate() {
        if !is_binary_column_type(pk_types.get(i).copied().unwrap_or("")) {
            continue;
        }
        let alias = hidden_pk_alias(i);
        let idx = columns.iter().position(|c| *c == alias).ok_or_else(|| {
            crate::db::error::PyroError::Database(crate::tr!("excel.exporter.__3", alias = alias))
        })?;
        *value = row.get(idx).cloned().unwrap_or(serde_json::Value::Null);
    }
    Ok(key)
}

/// Starts reading the table or query of an export: whole tables by their key, in
/// blocks with retries, and masked when the request says so. Also returns the
/// notes of the masking.
pub async fn open_rows(
    req: &ExportRequest,
    session: &ActiveSession,
) -> Result<(RowStream, Vec<String>), String> {
    let db_arg = if req.database.trim().is_empty() {
        None
    } else {
        Some(req.database.as_str())
    };

    let is_table_export = req
        .query
        .as_deref()
        .map(|q| q.trim().is_empty())
        .unwrap_or(true);

    let query_str = match req
        .query
        .as_deref()
        .filter(|query| !query.trim().is_empty())
    {
        Some(query) => {
            if !crate::db::safe_mode::returns_result_set(query) {
                return Err(crate::tr!("excel.exporter.__4").into());
            }
            query.to_string()
        }
        None => {
            let table_ref = session
                .backend
                .engine()
                .dialect()
                .qualify_table(db_arg, &req.table)
                .map_err(|error| error.to_string())?;
            format!("SELECT * FROM {table_ref}")
        }
    };

    let pk_columns = if is_table_export {
        crate::db::table::get_table_primary_key(&session.backend, db_arg.unwrap_or(""), &req.table)
            .await
            .map(|pk| pk.columns)
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    // SQLite and DuckDB answer with their hidden row id for tables without a key,
    // and `SELECT *` does not return it.
    let hidden_key = matches!(
        session.backend.engine(),
        DbEngine::Sqlite | DbEngine::DuckDb
    ) && matches!(pk_columns.as_slice(), [key] if ROW_ID_ALIASES.contains(&key.as_str()));

    let rows: RowStream = if !pk_columns.is_empty() && !hidden_key {
        spawn_keyset_row_stream(
            session.backend.clone(),
            db_arg.map(str::to_string),
            req.table.clone(),
            pk_columns,
        )
    } else {
        session
            .backend
            .stream_rows(&query_str, db_arg)
            .await
            .map_err(|error| error.to_string())?
    };

    let (rows, masking_notes) = match req.masking.as_ref().filter(|m| !m.rules.is_empty()) {
        None => (rows, Vec::new()),
        Some(masking) if !is_table_export => {
            // The columns of a query are only known from its first item.
            let seed = crate::db::masking::resolve_seed(masking).map_err(|e| e.to_string())?;
            let masker =
                crate::db::masking::Masker::new(masking, seed).map_err(|e| e.to_string())?;
            crate::db::masking::mask_query_stream(rows, masker, req.table.clone())
                .await
                .map_err(|e| e.to_string())?
        }
        Some(masking) => {
            let seed = crate::db::masking::resolve_seed(masking).map_err(|e| e.to_string())?;
            let mut masker =
                crate::db::masking::Masker::new(masking, seed).map_err(|e| e.to_string())?;
            let database = db_arg.unwrap_or("");
            let backend_ref: &dyn DatabaseBackend = &session.backend;
            if let Ok(fks) = crate::db::introspect::introspector(backend_ref)
                .foreign_keys(backend_ref, database)
                .await
            {
                masker.propagate_foreign_keys(&fks);
                masker.align_fk_metadata(backend_ref, database, &fks).await;
            }
            let columns_meta =
                crate::db::table::get_table_columns(&session.backend, database, &req.table)
                    .await
                    .map_err(|e| e.to_string())?;
            let cols: Vec<(String, String)> = columns_meta
                .iter()
                .map(|c| {
                    let ty = if is_binary_column_type(&c.data_type) {
                        "binary".to_string()
                    } else if !c.column_type.is_empty() {
                        c.column_type.clone()
                    } else {
                        c.data_type.clone()
                    };
                    (c.name.clone(), ty)
                })
                .collect();
            let pk =
                crate::db::table::get_table_primary_key(&session.backend, database, &req.table)
                    .await
                    .map(|pk| pk.columns)
                    .unwrap_or_default();
            let plan = masker.column_plan(&req.table, &cols, &pk);
            let masking_notes = masker.notes.clone();
            let names = cols.into_iter().map(|(n, _)| n).collect();
            (
                crate::db::masking::mask_row_stream(rows, masker, req.table.clone(), names, plan),
                masking_notes,
            )
        }
    };
    Ok((rows, masking_notes))
}

pub async fn export_to_excel(
    req: ExportRequest,
    state: &DbState,
    app_handle: Option<&tauri::AppHandle>,
    channel: Option<&tauri::ipc::Channel<ExportProgressEvent>>,
) -> Result<ExportSummary, String> {
    let session = get_session(state).await.map_err(|e| e.to_string())?;
    let start = Instant::now();
    let reporter = ExportProgressReporter::new(app_handle, channel);
    reporter.emit(0, crate::tr!("excel.exporter._b1").into());
    tokio::task::yield_now().await;

    let (rows, masking_notes) = open_rows(&req, &session).await?;

    let filename = if let Some(path) = req.file_path.clone() {
        path
    } else {
        let default_name = format!(
            "{}_{}.xlsx",
            req.table,
            chrono::Local::now().format("%Y%m%d_%H%M%S")
        );
        if let Some(download_dir) = dirs::download_dir() {
            download_dir
                .join(default_name)
                .to_string_lossy()
                .to_string()
        } else {
            default_name
        }
    };

    let mut target_path = PathBuf::from(&filename);
    if target_path.extension().is_none() {
        target_path.set_extension("xlsx");
    }

    if crate::local_analysis::parquet::is_parquet(&target_path) {
        let total_rows = export_parquet(&req, &session, rows, &target_path, &reporter).await?;
        return Ok(ExportSummary {
            file_path: target_path.to_string_lossy().to_string(),
            total_rows,
            execution_time_ms: start.elapsed().as_millis() as u64,
            file_size_bytes: std::fs::metadata(&target_path)
                .map(|m| m.len())
                .unwrap_or(0),
            masking_notes,
        });
    }
    if let Some(gzip) = csv_target(&target_path) {
        let mut summary = super::csv_export::export_csv(
            rows,
            &target_path,
            gzip,
            req.csv_part_rows.filter(|n| *n > 0),
            Some(&reporter),
            start,
        )
        .await?;
        summary.masking_notes = masking_notes;
        return Ok(summary);
    }
    let mut workbook = Workbook::new();
    let mut worksheet = workbook.add_worksheet_with_constant_memory();

    // Professional header format: Bold, dark slate background, white text, thin borders
    let header_format = Format::new()
        .set_bold()
        .set_background_color(Color::RGB(0x1E2433))
        .set_font_color(Color::RGB(0xFFFFFF))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(0x3B4252));

    // Dates and datetimes are written as real Excel dates so they sort and filter.
    let formats = CellFormats {
        date: Format::new().set_num_format("yyyy-mm-dd"),
        datetime: Format::new().set_num_format("yyyy-mm-dd hh:mm:ss"),
    };

    let mut rows = rows;
    let mut total_rows: usize = 0;
    let mut sheet_rows: usize = 0;
    let mut sheet_count: usize = 1;
    let mut columns: Vec<String> = Vec::new();
    let mut column_widths: Vec<f64> = Vec::new();

    while let Some(item) = rows.next().await {
        match item.map_err(|error| error.to_string())? {
            RowStreamItem::Columns(names) => {
                column_widths = start_sheet(worksheet, 1, &names, &header_format)?;
                columns = names;
                reporter.reset_phase_timer();
                reporter.emit(0, crate::tr!("common.excel_csv_export___1").into());
                tokio::task::yield_now().await;
            }
            RowStreamItem::Row(cells) => {
                // A full sheet continues on a new one instead of failing.
                if sheet_rows >= MAX_EXCEL_DATA_ROWS {
                    apply_column_widths(worksheet, &column_widths)?;
                    sheet_count += 1;
                    worksheet = workbook.add_worksheet_with_constant_memory();
                    column_widths = start_sheet(worksheet, sheet_count, &columns, &header_format)?;
                    sheet_rows = 0;
                }
                total_rows += 1;
                sheet_rows += 1;
                let widths = (sheet_rows <= AUTOSIZE_SAMPLE_ROWS).then_some(&mut column_widths[..]);
                write_data_row(worksheet, sheet_rows as u32, &cells, &formats, widths)?;
                if total_rows.is_multiple_of(PROGRESS_INTERVAL_ROWS) {
                    if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(crate::tr!("common.excel_csv_export___2").into());
                    }
                    reporter.emit(total_rows, crate::tr!("common.excel_csv_export___1").into());
                    tokio::task::yield_now().await;
                }
            }
        }
    }

    apply_column_widths(worksheet, &column_widths)?;
    reporter.emit(total_rows, crate::tr!("excel.exporter._b2").into());
    tokio::task::yield_now().await;
    let save_path = target_path.clone();
    tokio::task::spawn_blocking(move || workbook.save(&save_path))
        .await
        .map_err(|e| crate::tr!("excel.exporter._b3", e = e))?
        .map_err(|e| crate::tr!("excel.exporter._b3", e = e))?;

    let file_size = std::fs::metadata(&target_path)
        .map_err(|error| crate::tr!("excel.exporter.__7", error = error))?
        .len();

    let elapsed = start.elapsed().as_millis() as u64;

    Ok(ExportSummary {
        file_path: target_path.to_string_lossy().to_string(),
        total_rows,
        execution_time_ms: elapsed,
        file_size_bytes: file_size,
        masking_notes,
    })
}

/// Writes a Parquet file, with the types of the table when it is a whole table.
async fn export_parquet(
    req: &ExportRequest,
    session: &ActiveSession,
    rows: RowStream,
    target: &std::path::Path,
    reporter: &ExportProgressReporter<'_>,
) -> Result<usize, String> {
    use crate::local_analysis::{commands::declared_types, parquet, Cancellation, Incoming};

    let is_table = req.query.as_deref().is_none_or(|q| q.trim().is_empty());
    let declared = if is_table {
        declared_types(session, &req.database, &req.table).await?
    } else {
        Vec::new()
    };
    let incoming = Incoming {
        rows,
        engine: session.backend.engine(),
        declared,
    };
    let cancellation = std::sync::Arc::new(Cancellation::default());
    let runtime = tokio::runtime::Handle::current();
    let (sender, mut progress) = mpsc::unbounded_channel();
    let mut work = {
        let target = target.to_path_buf();
        let cancellation = std::sync::Arc::clone(&cancellation);
        tokio::task::spawn_blocking(move || {
            parquet::export_rows(incoming, &target, &runtime, &cancellation, &|rows| {
                let _ = sender.send(rows as usize);
            })
        })
    };
    reporter.reset_phase_timer();
    let mut poll = tokio::time::interval(std::time::Duration::from_millis(150));
    let outcome = loop {
        tokio::select! {
            outcome = &mut work => break outcome,
            Some(rows) = progress.recv() => {
                reporter.emit(rows, crate::tr!("common.excel_csv_export___1").into());
            }
            _ = poll.tick() => {
                if super::CANCEL_EXCEL_OPERATION.load(Ordering::Relaxed) {
                    cancellation.request();
                }
            }
        }
    };
    outcome
        .map_err(|error| error.to_string())?
        .map(|rows| rows as usize)
}

/// `Some(gzip)` when the chosen file is a CSV (`.csv`) or compressed CSV (`.gz`).
pub(super) fn csv_target(path: &std::path::Path) -> Option<bool> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "csv" => Some(false),
        "gz" => Some(true),
        _ => None,
    }
}

/// Names the sheet, freezes the header row and writes it; returns the
/// initial width of each column.
fn start_sheet(
    worksheet: &mut Worksheet,
    sheet_number: usize,
    columns: &[String],
    header_format: &Format,
) -> Result<Vec<f64>, String> {
    worksheet
        .set_name(sheet_name(sheet_number))
        .map_err(|e| crate::tr!("excel.exporter._b4", e = e))?;
    worksheet
        .set_freeze_panes(1, 0)
        .map_err(|e| crate::tr!("excel.exporter._b5", e = e))?;
    write_headers(worksheet, columns, header_format)
}

fn sheet_name(sheet_number: usize) -> String {
    crate::tr!("excel.exporter._b6", sheet_number = sheet_number)
}

fn apply_column_widths(worksheet: &mut Worksheet, widths: &[f64]) -> Result<(), String> {
    for (column, width) in widths.iter().enumerate() {
        worksheet
            .set_column_width(column as u16, *width)
            .map_err(|error| crate::tr!("excel.exporter._b7", error = error))?;
    }
    Ok(())
}

/// Writes the header row and returns the initial width of each column.
fn write_headers(
    worksheet: &mut Worksheet,
    columns: &[String],
    header_format: &Format,
) -> Result<Vec<f64>, String> {
    if columns.len() > MAX_EXCEL_COLUMNS {
        return Err(crate::tr!("excel.exporter.__8").into());
    }
    let mut widths = Vec::with_capacity(columns.len());
    for (index, name) in columns.iter().enumerate() {
        widths.push(text_column_width(name));
        worksheet
            .write_string_with_format(0, index as u16, name, header_format)
            .map_err(|e| crate::tr!("excel.headerWriteError", e = e))?;
    }
    Ok(widths)
}

struct CellFormats {
    date: Format,
    datetime: Format,
}

/// `YYYY-MM-DD` or `YYYY-MM-DD HH:MM:SS[.fff]` as written by the database; zero
/// dates (`0000-00-00`) and anything else stay text.
fn parse_sql_datetime(text: &str) -> Option<(ExcelDateTime, bool)> {
    let b = text.as_bytes();
    let digits = |range: std::ops::Range<usize>| b[range].iter().all(u8::is_ascii_digit);
    let is_date = b.len() >= 10
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10);
    if !is_date || text.starts_with("0000") {
        return None;
    }
    match b.len() {
        10 => ExcelDateTime::parse_from_str(text).ok().map(|d| (d, false)),
        19.. if (b[10] == b' ' || b[10] == b'T')
            && digits(11..13)
            && b[13] == b':'
            && digits(14..16)
            && b[16] == b':'
            && digits(17..19) =>
        {
            ExcelDateTime::parse_from_str(&text.replacen('T', " ", 1))
                .ok()
                .map(|d| (d, true))
        }
        _ => None,
    }
}

/// `column_widths` is `None` once the sheet is past its autosize sample.
fn write_data_row(
    worksheet: &mut Worksheet,
    excel_row: u32,
    cells: &[ExportCell],
    formats: &CellFormats,
    mut column_widths: Option<&mut [f64]>,
) -> Result<(), String> {
    for (index, cell) in cells.iter().enumerate() {
        let column = index as u16;
        let written = match cell {
            // Empty cells are simply not written: no per-cell format to store.
            ExportCell::Blank => continue,
            ExportCell::Bool(flag) => worksheet.write_boolean(excel_row, column, *flag),
            ExportCell::Number(number) => worksheet.write_number(excel_row, column, *number),
            ExportCell::Text { value, autosize } => {
                if let Some(widths) = column_widths.as_deref_mut() {
                    if *autosize {
                        widths[index] = widths[index].max(text_column_width(value));
                    }
                }
                match parse_sql_datetime(value) {
                    Some((date, has_time)) => {
                        let format = if has_time {
                            &formats.datetime
                        } else {
                            &formats.date
                        };
                        worksheet.write_datetime_with_format(excel_row, column, &date, format)
                    }
                    None => worksheet.write_string(excel_row, column, value),
                }
            }
        };
        written.map_err(|error| crate::tr!("excel.cellWriteError", error = error))?;
    }
    Ok(())
}

fn text_column_width(text: &str) -> f64 {
    (text.chars().count() as f64 + 2.0).clamp(12.0, 40.0)
}

pub(super) struct ExportProgressReporter<'a> {
    app_handle: Option<&'a tauri::AppHandle>,
    channel: Option<&'a tauri::ipc::Channel<ExportProgressEvent>>,
    phase_start_ms: std::sync::atomic::AtomicU64,
}

impl<'a> ExportProgressReporter<'a> {
    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    pub(super) fn new(
        app_handle: Option<&'a tauri::AppHandle>,
        channel: Option<&'a tauri::ipc::Channel<ExportProgressEvent>>,
    ) -> Self {
        Self {
            app_handle,
            channel,
            phase_start_ms: std::sync::atomic::AtomicU64::new(Self::now_ms()),
        }
    }

    pub(super) fn reset_phase_timer(&self) {
        self.phase_start_ms.store(Self::now_ms(), Ordering::Relaxed);
    }

    pub(super) fn emit(&self, rows_written: usize, stage: String) {
        if self.app_handle.is_none() && self.channel.is_none() {
            return;
        }
        let start = self.phase_start_ms.load(Ordering::Relaxed);
        let now = Self::now_ms();
        let elapsed_secs = if now > start {
            (now - start) as f64 / 1000.0
        } else {
            0.0
        };
        let rows_per_sec = if elapsed_secs > 0.05 && rows_written > 0 {
            (rows_written as f64 / elapsed_secs).round()
        } else {
            0.0
        };

        let event = ExportProgressEvent {
            rows_written,
            stage,
            rows_per_sec,
        };
        if let Some(ch) = self.channel {
            let _ = ch.send(event.clone());
        }
        if let Some(app) = self.app_handle {
            let _ = app.emit("excel-export-progress", &event);
            let _ = app.emit("excel-progress", &event);
        }
    }
}

pub fn export_dataset_to_excel(
    columns: Vec<String>,
    rows: Vec<Vec<serde_json::Value>>,
    file_path: String,
    start_time: Instant,
) -> Result<ExportSummary, String> {
    let mut target_path = PathBuf::from(&file_path);
    if target_path.extension().is_none() {
        target_path.set_extension("xlsx");
    }
    let total_rows = rows.len();

    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();

    // Professional header format: Bold, slate dark background, white text, thin borders
    let header_format = Format::new()
        .set_bold()
        .set_background_color(Color::RGB(0x1E2433))
        .set_font_color(Color::RGB(0xFFFFFF))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(0x3B4252));

    // Freeze panes on the first row
    worksheet
        .set_freeze_panes(1, 0)
        .map_err(|e| crate::tr!("excel.exporter._b5", e = e))?;

    // Write headers
    for (col_idx, col_name) in columns.iter().enumerate() {
        worksheet
            .write_string_with_format(0, col_idx as u16, col_name, &header_format)
            .map_err(|e| crate::tr!("excel.exporter._b8", e = e))?;
    }

    // Standard border format for data rows
    let cell_format = Format::new()
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(0xCBD5E1));

    // Write data rows
    for (row_idx, row) in rows.iter().enumerate() {
        let excel_row = (row_idx + 1) as u32;

        for (col_idx, val) in row.iter().enumerate() {
            let col_num = col_idx as u16;

            match val {
                serde_json::Value::Null => {
                    let _ = worksheet.write_blank(excel_row, col_num, &cell_format);
                }
                serde_json::Value::Bool(b) => {
                    let _ = worksheet.write_boolean(excel_row, col_num, *b);
                }
                serde_json::Value::Number(n) => {
                    if let Some(i) = n.as_i64() {
                        let _ = worksheet.write_number(excel_row, col_num, i as f64);
                    } else if let Some(f) = n.as_f64() {
                        let _ = worksheet.write_number(excel_row, col_num, f);
                    } else {
                        let _ = worksheet.write_string(excel_row, col_num, n.to_string());
                    }
                }
                serde_json::Value::String(s) => {
                    let _ = worksheet.write_string(excel_row, col_num, s);
                }
                other => {
                    let _ = worksheet.write_string(excel_row, col_num, other.to_string());
                }
            }
        }
    }

    worksheet.autofit();

    workbook
        .save(&target_path)
        .map_err(|e| crate::tr!("excel.exporter._b3", e = e))?;

    let file_size = std::fs::metadata(&target_path)
        .map(|m| m.len())
        .unwrap_or(0);

    let elapsed = start_time.elapsed().as_millis() as u64;

    Ok(ExportSummary {
        file_path: target_path.to_string_lossy().to_string(),
        total_rows,
        execution_time_ms: elapsed,
        file_size_bytes: file_size,
        masking_notes: Vec::new(),
    })
}

#[cfg(test)]
mod light_export_tests {
    use super::parse_sql_datetime;

    #[test]
    fn recognizes_sql_dates_and_datetimes_only() {
        assert_eq!(parse_sql_datetime("2024-02-29").map(|d| d.1), Some(false));
        assert_eq!(
            parse_sql_datetime("2024-02-29 13:45:10").map(|d| d.1),
            Some(true)
        );
        assert_eq!(
            parse_sql_datetime("2024-02-29T13:45:10.250").map(|d| d.1),
            Some(true)
        );
        assert!(parse_sql_datetime("0000-00-00").is_none());
        assert!(parse_sql_datetime("2024-13-01").is_none());
        assert!(parse_sql_datetime("2024-02-29 extra").is_none());
        assert!(parse_sql_datetime("12345").is_none());
        assert!(parse_sql_datetime("ABC-01-01x").is_none());
    }

    #[tokio::test]
    async fn keyset_row_stream_streams_batches_and_handles_last_key() {
        use crate::db::sqlite::tests::TempDatabase;
        use crate::db::state::{SessionBackend, SessionTransport};
        use futures_util::StreamExt;

        let db = TempDatabase::with_schema(
            "CREATE TABLE items (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL
            );
            INSERT INTO items (id, name) VALUES (1, 'uno');
            INSERT INTO items (id, name) VALUES (2, 'dos');
            INSERT INTO items (id, name) VALUES (3, 'tres');",
        )
        .await;

        let backend = SessionBackend {
            transport: SessionTransport::Sqlite(db.backend.clone()),
            read_only: false,
            audit_label: "test".into(),
        };

        let mut stream =
            super::spawn_keyset_row_stream(backend, None, "items".into(), vec!["id".into()]);

        let first = stream.next().await.unwrap().unwrap();
        assert_eq!(
            first,
            crate::db::backend::RowStreamItem::Columns(vec!["id".into(), "name".into()])
        );

        let row1 = stream.next().await.unwrap().unwrap();
        assert_eq!(
            row1,
            crate::db::backend::RowStreamItem::Row(vec![
                crate::db::backend::ExportCell::Number(1.0),
                crate::db::backend::ExportCell::Text {
                    value: "uno".into(),
                    autosize: true
                }
            ])
        );

        let row2 = stream.next().await.unwrap().unwrap();
        assert_eq!(
            row2,
            crate::db::backend::RowStreamItem::Row(vec![
                crate::db::backend::ExportCell::Number(2.0),
                crate::db::backend::ExportCell::Text {
                    value: "dos".into(),
                    autosize: true
                }
            ])
        );

        let row3 = stream.next().await.unwrap().unwrap();
        assert_eq!(
            row3,
            crate::db::backend::RowStreamItem::Row(vec![
                crate::db::backend::ExportCell::Number(3.0),
                crate::db::backend::ExportCell::Text {
                    value: "tres".into(),
                    autosize: true
                }
            ])
        );

        assert!(stream.next().await.is_none());
    }
}

#[cfg(test)]
mod keyset_binary_pk_tests {
    use super::*;
    use crate::db::sql_dump::build_chunk_query_with_select;
    use serde_json::json;

    #[test]
    fn select_list_adds_hidden_hex_only_for_binary_keys() {
        let pk = vec!["tenant".to_string(), "id".to_string()];
        let (sel, hidden) = keyset_select_list(&pk, &["int", "varbinary"]);
        assert_eq!(sel, "*, HEX(`id`) AS `__pyro_pk_hex_1`");
        assert_eq!(hidden, 1);
        let (sel, hidden) = keyset_select_list(&["id".to_string()], &["int"]);
        assert_eq!((sel.as_str(), hidden), ("*", 0));
    }

    #[test]
    fn utf8_binary_key_uses_hidden_hex_column() {
        // VARBINARY PK holding "user01": the visible value is plain text.
        let pk = vec!["id".to_string()];
        let types = ["varbinary"];
        let columns = vec!["id".into(), "name".into(), "__pyro_pk_hex_0".into()];
        let row = vec![json!("user01"), json!("Ana"), json!("757365723031")];
        let key = keyset_cursor_from_row(&columns, &row, &pk, &types).unwrap();
        let (sel, _) = keyset_select_list(&pk, &types);
        let q =
            build_chunk_query_with_select(&sel, "`t`", &pk, &types, 0, Some(&key), 10, 0).unwrap();
        assert!(q.contains("WHERE `t`.`id` > 0x757365723031"), "{q}");
    }

    #[test]
    fn hex_looking_text_is_not_reinterpreted() {
        // "cafe" stored as bytes must not become 0xCAFE.
        let pk = vec!["id".to_string()];
        let types = ["binary"];
        let columns = vec!["id".into(), "__pyro_pk_hex_0".into()];
        let row = vec![json!("cafe"), json!("63616665")];
        let key = keyset_cursor_from_row(&columns, &row, &pk, &types).unwrap();
        let q =
            build_chunk_query_with_select("*", "`t`", &pk, &types, 0, Some(&key), 10, 0).unwrap();
        assert!(q.contains("> 0x63616665"), "{q}");
        assert!(!q.to_lowercase().contains("0xcafe"), "{q}");
    }

    #[test]
    fn non_binary_keys_keep_visible_values() {
        let pk = vec!["code".to_string()];
        let types = ["varchar(20)"];
        let columns = vec!["code".into()];
        let row = vec![json!("0xAB")];
        let key = keyset_cursor_from_row(&columns, &row, &pk, &types).unwrap();
        assert_eq!(key, vec![json!("0xAB")]);
    }

    #[test]
    fn keyset_chunk_size_stays_below_interactive_row_limit() {
        assert!(
            KEYSET_CHUNK_SIZE < crate::db::query::DEFAULT_MAX_INTERACTIVE_ROWS,
            "KEYSET_CHUNK_SIZE ({}) must stay strictly below DEFAULT_MAX_INTERACTIVE_ROWS ({})",
            KEYSET_CHUNK_SIZE,
            crate::db::query::DEFAULT_MAX_INTERACTIVE_ROWS
        );
    }

    #[tokio::test]
    async fn keyset_export_streams_past_interactive_5000_row_limit() {
        use crate::db::sqlite::connect::{create_database_file, open_backend};
        use crate::db::state::{SessionBackend, SessionTransport};

        let path =
            std::env::temp_dir().join(format!("pyrostudio-export-5500-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        create_database_file(path.to_str().unwrap()).await.unwrap();
        let (sqlite, _) = open_backend(path.to_str().unwrap(), false).await.unwrap();
        sqlite
            .execute_query(
                "CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT); \
                 WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM cnt WHERE x < 5500) \
                 INSERT INTO items (id, label) SELECT x, 'row-' || x FROM cnt;",
                None,
            )
            .await
            .unwrap();

        let session = SessionBackend::new(SessionTransport::Sqlite(sqlite), false, "test".into());
        let mut stream = spawn_keyset_row_stream(session, None, "items".into(), vec!["id".into()]);
        let mut row_count = 0usize;
        while let Some(item) = stream.next().await {
            match item.unwrap() {
                RowStreamItem::Columns(_) => {}
                RowStreamItem::Row(_) => row_count += 1,
            }
        }
        let _ = std::fs::remove_file(&path);
        assert_eq!(row_count, 5500);
    }
}
