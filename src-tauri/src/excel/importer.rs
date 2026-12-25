use calamine::Data;
use std::collections::HashSet;
use std::time::Instant;
use tauri::Emitter;

use super::models::{
    ColumnMapping, ExcelPreviewData, ImportErrorDetail, ImportErrorStrategy, ImportMode,
    ImportProgressEvent, ImportRequest, ImportSummary,
};
use super::source::{load_sheet, LoadedSheet};
use crate::db::backend::{BackendTransaction, DatabaseBackend, EngineError, TableTransactionality};
use crate::db::dialect::Dialect;
use crate::db::engine::DbEngine;
use crate::db::param_query::{ParamQuery, SqlParam};
use crate::db::service::{execute_query_session, get_session};
use crate::db::ssh_link::was_interrupted;
use crate::db::DbState;

fn escape_sql_str(s: &str) -> String {
    let mut escaped = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\'' => escaped.push_str("''"),
            '\\' => escaped.push_str("\\\\"),
            '\0' => escaped.push_str("\\0"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\x1a' => escaped.push_str("\\Z"),
            _ => escaped.push(c),
        }
    }
    escaped
}

fn calamine_data_to_json(data: &Data) -> serde_json::Value {
    match data {
        Data::Empty => serde_json::Value::Null,
        Data::String(s) => serde_json::Value::String(s.trim().to_string()),
        Data::Float(f) => serde_json::Number::from_f64(*f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Data::Int(i) => serde_json::Value::Number((*i).into()),
        Data::Bool(b) => serde_json::Value::Bool(*b),
        Data::DateTime(dt) => serde_json::Value::String(dt.to_string()),
        Data::DateTimeIso(s) => serde_json::Value::String(s.clone()),
        Data::DurationIso(s) => serde_json::Value::String(s.clone()),
        Data::Error(e) => serde_json::Value::String(format!("Error: {:?}", e)),
    }
}

/// Literal of a cell for the import over an HTTP tunnel (no bound
/// parameters): MySQL escaping on MySQL/MariaDB, the engine's own string
/// literal elsewhere (`N'…'` on SQL Server, backslashes kept as typed).
fn legacy_cell_literal(engine: DbEngine, cell: &Data) -> String {
    if engine == DbEngine::MySql {
        return calamine_cell_to_sql(cell);
    }
    let dialect = engine.dialect();
    match cell {
        Data::String(s) if !s.trim().is_empty() => dialect.string_literal(s.trim()),
        Data::DateTime(dt) => dialect.string_literal(&dt.to_string()),
        Data::DateTimeIso(s) | Data::DurationIso(s) => dialect.string_literal(s),
        Data::Bool(b) if matches!(engine, DbEngine::Postgres | DbEngine::Firebird) => {
            if *b { "TRUE" } else { "FALSE" }.to_string()
        }
        other => calamine_cell_to_sql(other),
    }
}

fn calamine_cell_to_sql(cell: &Data) -> String {
    match cell {
        Data::Empty => "NULL".to_string(),
        Data::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                "NULL".to_string()
            } else {
                format!("'{}'", escape_sql_str(trimmed))
            }
        }
        Data::Int(i) => i.to_string(),
        Data::Float(f) => {
            if f.is_nan() || f.is_infinite() {
                "NULL".to_string()
            } else {
                f.to_string()
            }
        }
        Data::Bool(b) => {
            if *b {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        Data::DateTime(dt) => format!("'{}'", escape_sql_str(&dt.to_string())),
        Data::DateTimeIso(s) => format!("'{}'", escape_sql_str(s)),
        Data::DurationIso(s) => format!("'{}'", escape_sql_str(s)),
        Data::Error(_) => "NULL".to_string(),
    }
}

pub fn preview_excel(
    file_path: String,
    sheet_name: Option<String>,
) -> Result<ExcelPreviewData, String> {
    let LoadedSheet {
        sheets,
        sheet: selected_sheet,
        range,
    } = load_sheet(&file_path, sheet_name.as_deref())?;

    let total_rows = range.height();
    if total_rows == 0 {
        return Ok(ExcelPreviewData {
            file_path,
            sheets,
            selected_sheet,
            headers: vec![],
            preview_rows: vec![],
            total_rows: 0,
        });
    }

    // First row as headers
    let mut headers = Vec::new();
    if let Some(first_row) = range.rows().next() {
        for (i, cell) in first_row.iter().enumerate() {
            let header_name = match cell {
                Data::String(s) => {
                    let t = s.trim();
                    if t.is_empty() {
                        format!("Columna_{}", i + 1)
                    } else {
                        t.to_string()
                    }
                }
                Data::Int(i) => i.to_string(),
                _ => format!("Columna_{}", i + 1),
            };
            headers.push(header_name);
        }
    }

    // Read first 50 rows for preview
    let mut preview_rows = Vec::new();
    for row in range.rows().skip(1).take(50) {
        let row_values: Vec<serde_json::Value> = row.iter().map(calamine_data_to_json).collect();
        preview_rows.push(row_values);
    }

    Ok(ExcelPreviewData {
        file_path,
        sheets,
        selected_sheet,
        headers,
        preview_rows,
        total_rows: total_rows.saturating_sub(1),
    })
}

struct ImportValidation {
    total_rows: usize,
    invalid_rows: HashSet<usize>,
    mapped_columns: Vec<(usize, String)>,
    /// Spreadsheet columns that land in a BOOLEAN column (see `normalize_boolean_cells`).
    boolean_columns: Vec<usize>,
    key_columns: Vec<(usize, String)>,
    errors: Vec<ImportErrorDetail>,
    error_count: usize,
}

struct ImportTargetColumn {
    name: String,
    data_type: String,
    nullable: bool,
    has_default: bool,
    auto_increment: bool,
    primary_key: bool,
}

async fn validate_import(
    req: &ImportRequest,
    session: &crate::db::state::ActiveSession,
    range: &calamine::Range<Data>,
    reporter: &ImportProgressReporter<'_>,
) -> Result<ImportValidation, String> {
    let headers = range
        .rows()
        .next()
        .ok_or_else(|| crate::tr!("excel.importer.__1"))?
        .iter()
        .enumerate()
        .map(|(index, cell)| header_value(cell, index))
        .collect::<Vec<_>>();
    if headers.iter().any(|header| header.trim().is_empty()) {
        return Err(crate::tr!("excel.importer.__2").into());
    }

    let targets = if let Some(table) = &req.new_table_config {
        table
            .columns
            .iter()
            .map(|column| ImportTargetColumn {
                name: column.name.clone(),
                data_type: column.data_type.clone(),
                nullable: column.is_nullable,
                has_default: false,
                auto_increment: column.auto_increment,
                primary_key: column.is_primary_key,
            })
            .collect::<Vec<_>>()
    } else {
        crate::db::table::get_table_columns(&session.backend, &req.database, &req.table)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|column| ImportTargetColumn {
                name: column.name,
                data_type: column.data_type,
                nullable: column.is_nullable,
                has_default: column.column_default.is_some(),
                auto_increment: column.extra.to_ascii_lowercase().contains("auto_increment"),
                primary_key: column.column_key.eq_ignore_ascii_case("PRI"),
            })
            .collect()
    };
    if targets.is_empty() {
        return Err(crate::tr!("excel.importer._b1").into());
    }

    let mut validation = ImportValidation {
        total_rows: range.height().saturating_sub(1),
        invalid_rows: HashSet::new(),
        mapped_columns: Vec::new(),
        boolean_columns: Vec::new(),
        key_columns: Vec::new(),
        errors: Vec::new(),
        error_count: 0,
    };
    for header in duplicate_headers(&headers) {
        record_import_error(
            &mut validation,
            1,
            Some(header),
            None,
            crate::tr!("excel.importer._b2").into(),
        );
    }
    let mut mapped_targets = HashSet::new();
    for mapping in req.mappings.iter().filter(|mapping| !mapping.ignored) {
        let Some(excel_index) = headers
            .iter()
            .position(|header| header.eq_ignore_ascii_case(&mapping.excel_column))
        else {
            record_import_error(
                &mut validation,
                1,
                Some(mapping.excel_column.clone()),
                None,
                crate::tr!("excel.importer.__3").into(),
            );
            continue;
        };
        let Some(target) = targets
            .iter()
            .find(|target| target.name.eq_ignore_ascii_case(&mapping.db_column))
        else {
            record_import_error(
                &mut validation,
                1,
                Some(mapping.db_column.clone()),
                None,
                crate::tr!("excel.importer.__4").into(),
            );
            continue;
        };
        if !mapped_targets.insert(target.name.to_ascii_lowercase()) {
            record_import_error(
                &mut validation,
                1,
                Some(target.name.clone()),
                None,
                crate::tr!("excel.importer.__5").into(),
            );
            continue;
        }
        if is_boolean_target(
            session.backend.engine(),
            &target.data_type,
            req.new_table_config.is_some(),
        ) {
            validation.boolean_columns.push(excel_index);
        }
        validation
            .mapped_columns
            .push((excel_index, target.name.clone()));
    }
    if validation.mapped_columns.is_empty() {
        record_import_error(
            &mut validation,
            1,
            None,
            None,
            crate::tr!("excel.importer.__6").into(),
        );
        return Ok(validation);
    }

    for target in &targets {
        let mapped = mapped_targets.contains(&target.name.to_ascii_lowercase());
        if !mapped && !target.nullable && !target.has_default && !target.auto_increment {
            record_import_error(
                &mut validation,
                1,
                Some(target.name.clone()),
                None,
                crate::tr!("excel.importer.__7").into(),
            );
        }
    }

    let mode_primary_key = match &req.mode {
        ImportMode::Update {
            primary_key_db,
            primary_key_excel,
        }
        | ImportMode::AppendUpdate {
            primary_key_db,
            primary_key_excel,
        }
        | ImportMode::Delete {
            primary_key_db,
            primary_key_excel,
        } => Some((primary_key_db.as_deref(), primary_key_excel.as_deref())),
        _ => None,
    };
    let key_columns = validation
        .mapped_columns
        .iter()
        .filter(|(excel_index, name)| {
            let mapping_is_key = req.mappings.iter().any(|mapping| {
                mapping.is_key
                    && mapping.db_column.eq_ignore_ascii_case(name)
                    && headers
                        .iter()
                        .position(|header| header.eq_ignore_ascii_case(&mapping.excel_column))
                        == Some(*excel_index)
            });
            let target_is_key = targets
                .iter()
                .any(|target| target.primary_key && target.name.eq_ignore_ascii_case(name));
            let configured_key = mode_primary_key.is_some_and(|(db_name, excel_name)| {
                db_name.is_some_and(|db| db.eq_ignore_ascii_case(name))
                    && excel_name
                        .is_none_or(|excel| headers[*excel_index].eq_ignore_ascii_case(excel))
            });
            mapping_is_key || target_is_key || configured_key
        })
        .cloned()
        .collect::<Vec<_>>();
    validation.key_columns = key_columns.clone();
    let mapped_columns = validation.mapped_columns.clone();
    let mut seen_keys = HashSet::new();
    for (index, row) in range.rows().skip(1).enumerate() {
        let row_number = index + 2;
        if index % 1000 == 0 {
            if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(crate::tr!("excel.importer.__8").into());
            }
            reporter.emit(
                index,
                validation.total_rows,
                index.saturating_sub(validation.invalid_rows.len()),
                validation.invalid_rows.len(),
                crate::tr!("excel.validatingWorkbook").into(),
            );
            tokio::task::yield_now().await;
        }
        for (excel_index, target_name) in &mapped_columns {
            let Some(target) = targets
                .iter()
                .find(|target| target.name.eq_ignore_ascii_case(target_name))
            else {
                continue;
            };
            let cell = row.get(*excel_index).unwrap_or(&Data::Empty);
            if import_cell_is_empty(cell) && !target.nullable && !target.auto_increment {
                record_row_error(
                    &mut validation,
                    row_number,
                    target_name,
                    cell,
                    crate::tr!("excel.importer.__9").into(),
                );
            } else if if validation.boolean_columns.contains(excel_index) {
                !import_cell_is_empty(cell) && parse_boolean_cell(cell).is_none()
            } else {
                is_incompatible_cell(cell, &target.data_type)
            } {
                record_row_error(
                    &mut validation,
                    row_number,
                    target_name,
                    cell,
                    crate::tr!("excel.importer._b3", data_type = target.data_type),
                );
            }
        }
        if !key_columns.is_empty() {
            match import_row_key(row, &key_columns) {
                Err((excel_index, column)) => record_row_error(
                    &mut validation,
                    row_number,
                    &column,
                    row.get(excel_index).unwrap_or(&Data::Empty),
                    crate::tr!("excel.importer.__10").into(),
                ),
                Ok(key) => {
                    if !seen_keys.insert(key) {
                        record_row_error(
                            &mut validation,
                            row_number,
                            &key_columns
                                .iter()
                                .map(|(_, column)| column.as_str())
                                .collect::<Vec<_>>()
                                .join(", "),
                            &Data::Empty,
                            crate::tr!("excel.importer.__11").into(),
                        );
                    }
                }
            }
        }
    }
    Ok(validation)
}

fn duplicate_headers(headers: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    headers
        .iter()
        .filter(|header| !seen.insert(header.to_ascii_lowercase()))
        .cloned()
        .collect()
}

fn import_row_key(
    row: &[Data],
    key_columns: &[(usize, String)],
) -> Result<String, (usize, String)> {
    let mut key = String::new();
    for (excel_index, column) in key_columns {
        let cell = row.get(*excel_index).unwrap_or(&Data::Empty);
        if import_cell_is_empty(cell) {
            return Err((*excel_index, column.clone()));
        }
        let value = cell_key(cell);
        key.push_str(&format!("{}:{value}|", value.len()));
    }
    Ok(key)
}

/// Whether the column is BOOLEAN on the target. New tables use the type the
/// wizard type becomes on that engine (`TINYINT(1)` is BOOLEAN in PostgreSQL
/// and Firebird).
fn is_boolean_target(engine: DbEngine, data_type: &str, new_table: bool) -> bool {
    let effective = if new_table {
        match engine {
            DbEngine::Oracle | DbEngine::Firebird | DbEngine::SqlServer | DbEngine::DuckDb => {
                crate::db::type_mapping::map_column_type(DbEngine::MySql, engine, data_type, false)
            }
            DbEngine::Postgres => postgres_import_type(data_type),
            _ => data_type.to_string(),
        }
    } else {
        data_type.to_string()
    };
    effective.trim().to_ascii_lowercase().starts_with("bool")
}

/// `1`/`0`, `true`/`false`, `sí`/`no`… as a boolean. Firebird rejects text
/// such as `'1'` for a BOOLEAN parameter (SQLSTATE 22018).
fn parse_boolean_cell(cell: &Data) -> Option<bool> {
    match cell {
        Data::Bool(value) => Some(*value),
        Data::Int(0) => Some(false),
        Data::Int(1) => Some(true),
        Data::Float(value) if *value == 0.0 => Some(false),
        Data::Float(value) if *value == 1.0 => Some(true),
        Data::String(value) => match value.trim().to_lowercase().as_str() {
            "1" | "true" | "t" | "yes" | "y" | "sí" | "si" | "s" | "verdadero" => Some(true),
            "0" | "false" | "f" | "no" | "n" | "falso" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Turns the cells of BOOLEAN target columns into `Data::Bool` so every
/// engine binds a real boolean. Blank cells stay blank (`NULL`).
fn normalize_boolean_cells(
    mut range: calamine::Range<Data>,
    columns: &[usize],
) -> calamine::Range<Data> {
    let Some((start_row, start_col)) = range.start() else {
        return range;
    };
    let (height, width) = range.get_size();
    for row in 1..height {
        for &column in columns {
            if column >= width {
                continue;
            }
            let Some(cell) = range.get((row, column)) else {
                continue;
            };
            if matches!(cell, Data::Bool(_)) || import_cell_is_empty(cell) {
                continue;
            }
            if let Some(value) = parse_boolean_cell(cell) {
                range.set_value(
                    (start_row + row as u32, start_col + column as u32),
                    Data::Bool(value),
                );
            }
        }
    }
    range
}

fn header_value(cell: &Data, index: usize) -> String {
    match cell {
        Data::String(value) => value.trim().to_string(),
        Data::Int(value) => value.to_string(),
        _ => format!("Columna_{}", index + 1),
    }
}

fn import_cell_is_empty(cell: &Data) -> bool {
    matches!(cell, Data::Empty) || matches!(cell, Data::String(value) if value.trim().is_empty())
}

fn is_incompatible_cell(cell: &Data, target_type: &str) -> bool {
    if matches!(cell, Data::Error(_)) || import_cell_is_empty(cell) {
        return matches!(cell, Data::Error(_));
    }
    let normalized = target_type.to_ascii_lowercase();
    let is_numeric = [
        "int", "decimal", "numeric", "float", "double", "real", "bit", "bool",
    ]
    .iter()
    .any(|kind| normalized.starts_with(kind));
    if !is_numeric {
        return false;
    }
    match cell {
        Data::Int(_) | Data::Float(_) | Data::Bool(_) => false,
        Data::String(value) => {
            let Ok(parsed) = value.trim().parse::<f64>() else {
                return true;
            };
            normalized.starts_with("int") && parsed.fract() != 0.0
        }
        _ => true,
    }
}

fn cell_key(cell: &Data) -> String {
    match cell {
        Data::String(value) => value.trim().to_string(),
        Data::Int(value) => value.to_string(),
        Data::Float(value) => value.to_string(),
        Data::Bool(value) => value.to_string(),
        Data::DateTime(value) => value.to_string(),
        Data::DateTimeIso(value) | Data::DurationIso(value) => value.clone(),
        Data::Empty => String::new(),
        Data::Error(error) => format!("{error:?}"),
    }
}

fn record_import_error(
    validation: &mut ImportValidation,
    row_number: usize,
    column: Option<String>,
    value: Option<String>,
    message: String,
) {
    validation.error_count += 1;
    if row_number > 1 {
        validation.invalid_rows.insert(row_number);
    }
    if validation.errors.len() < 100 {
        validation.errors.push(ImportErrorDetail {
            row_index: row_number,
            error_message: message,
            column,
            value,
        });
    }
}

fn record_row_error(
    validation: &mut ImportValidation,
    row_number: usize,
    column: &str,
    cell: &Data,
    message: String,
) {
    let value = if is_sensitive_column(column) {
        None
    } else {
        Some(cell_key(cell).chars().take(128).collect())
    };
    record_import_error(
        validation,
        row_number,
        Some(column.to_string()),
        value,
        message,
    );
}

fn is_sensitive_column(column: &str) -> bool {
    let name = column.to_ascii_lowercase();
    [
        "password",
        "secret",
        "token",
        "credential",
        "private",
        "key",
    ]
    .iter()
    .any(|part| name.contains(part))
}

fn supports_batched_insert(mode: &ImportMode) -> bool {
    matches!(
        mode,
        ImportMode::Append
            | ImportMode::AppendWithoutUpdate
            | ImportMode::AppendUpdate { .. }
            | ImportMode::Copy
            | ImportMode::Replace
    )
}

fn validation_summary(
    validation: ImportValidation,
    execution_time_ms: u64,
    dry_run: bool,
) -> ImportSummary {
    let skipped_rows = validation.invalid_rows.len();
    let successful_rows = if dry_run {
        validation.total_rows.saturating_sub(skipped_rows)
    } else {
        0
    };
    ImportSummary {
        total_processed: validation.total_rows,
        successful_rows,
        failed_rows: skipped_rows,
        skipped_rows: if dry_run {
            skipped_rows
        } else {
            validation.total_rows
        },
        error_count: validation.error_count,
        execution_time_ms,
        errors: validation.errors,
    }
}

/// PostgreSQL and DuckDB upsert with `ON CONFLICT (keys)`, which needs a primary
/// key or unique index on exactly those columns: without one PostgreSQL only
/// says 42P10 halfway through, so the import stops before it starts.
async fn ensure_conflict_key(
    backend: &dyn DatabaseBackend,
    req: &ImportRequest,
    key_columns: &[(usize, String)],
) -> Result<(), String> {
    if !matches!(backend.engine(), DbEngine::Postgres | DbEngine::DuckDb)
        || !matches!(req.mode, ImportMode::AppendUpdate { .. })
        || key_columns.is_empty()
    {
        return Ok(());
    }
    let dialect = backend.engine().dialect();
    let table = req
        .new_table_config
        .as_ref()
        .map(|table| table.table_name.as_str())
        .unwrap_or(req.table.as_str());
    let missing_key = || {
        let columns = key_columns
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Err(crate::tr!("excel.importer.__12", columns = columns))
    };
    if backend.engine() == DbEngine::DuckDb {
        let wanted: HashSet<String> = key_columns
            .iter()
            .map(|(_, name)| name.to_lowercase())
            .collect();
        let indexes = crate::db::index::list_indexes(backend, &req.database, table)
            .await
            .map_err(|error| error.to_string())?;
        let found = indexes.iter().filter(|index| index.is_unique).any(|index| {
            let columns: HashSet<String> = index
                .columns
                .iter()
                .map(|column| column.column_name.to_lowercase())
                .collect();
            columns == wanted
        });
        return if found { Ok(()) } else { missing_key() };
    }
    let schema = if req.database.trim().is_empty() {
        "public"
    } else {
        req.database.trim()
    };
    let mut keys = key_columns
        .iter()
        .map(|(_, name)| dialect.string_literal(name))
        .collect::<Vec<_>>();
    keys.sort();
    keys.dedup();
    let sql = format!(
        "SELECT 1 FROM pg_index i \
         JOIN pg_class c ON c.oid = i.indrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE i.indisunique AND i.indpred IS NULL AND n.nspname = {} AND c.relname = {} \
         AND (SELECT array_agg(a.attname::text ORDER BY a.attname::text) FROM pg_attribute a \
              WHERE a.attrelid = c.oid AND a.attnum = ANY(i.indkey)) \
           = (SELECT array_agg(k ORDER BY k) FROM unnest(ARRAY[{}]::text[]) AS k) \
         LIMIT 1",
        dialect.string_literal(schema),
        dialect.string_literal(table),
        keys.join(", ")
    );
    let found = backend
        .execute_query(&sql, None)
        .await
        .map(|result| !result.rows.is_empty())
        .unwrap_or(true);
    if found {
        return Ok(());
    }
    missing_key()
}

fn target_table_sql(dialect: &dyn Dialect, req: &ImportRequest) -> Result<String, String> {
    let table_name = req
        .new_table_config
        .as_ref()
        .map(|table| table.table_name.as_str())
        .unwrap_or(req.table.as_str());
    dialect
        .qualify_table(
            if req.database.trim().is_empty() {
                None
            } else {
                Some(&req.database)
            },
            table_name,
        )
        .map_err(|error| error.to_string())
}

async fn create_new_table(
    req: &ImportRequest,
    session: &crate::db::state::ActiveSession,
) -> Result<(), String> {
    let Some(table) = &req.new_table_config else {
        return Ok(());
    };
    if table.columns.is_empty() {
        return Err(crate::tr!("excel.importer.__13").into());
    }

    if session.backend.engine() == DbEngine::Sqlite {
        let mut definitions = Vec::new();
        let mut primary_keys = Vec::new();
        let mut seen_names = HashSet::new();

        for column in &table.columns {
            if !seen_names.insert(column.name.to_ascii_lowercase()) {
                return Err(crate::tr!("excel.importer.__14", name = column.name));
            }
            let name = session
                .backend
                .engine()
                .dialect()
                .quote_identifier(&column.name)
                .map_err(|e| e.to_string())?;
            if column.is_primary_key && column.auto_increment {
                definitions.push(format!("{name} INTEGER PRIMARY KEY AUTOINCREMENT"));
            } else {
                let nullability = if column.is_nullable { "" } else { "NOT NULL" };
                let col_type = column.data_type.to_ascii_uppercase();
                let sqlite_type = match col_type.as_str() {
                    t if t.contains("INT") => "INTEGER",
                    t if t.contains("CHAR") || t.contains("TEXT") || t.contains("JSON") => "TEXT",
                    t if t.contains("BLOB") || t.contains("BINARY") => "BLOB",
                    t if t.contains("FLOAT") || t.contains("DOUBLE") || t.contains("DECIMAL") => {
                        "REAL"
                    }
                    _ => "TEXT",
                };
                definitions.push(
                    format!("{name} {sqlite_type} {nullability}")
                        .trim()
                        .to_string(),
                );
                if column.is_primary_key {
                    primary_keys.push(name);
                }
            }
        }
        if !primary_keys.is_empty() && !definitions.iter().any(|d| d.contains("PRIMARY KEY")) {
            definitions.push(format!("PRIMARY KEY ({})", primary_keys.join(", ")));
        }
        let table_ref = session
            .backend
            .engine()
            .dialect()
            .qualify_table(
                if req.database.trim().is_empty() {
                    None
                } else {
                    Some(&req.database)
                },
                &table.table_name,
            )
            .map_err(|e| e.to_string())?;

        let query = format!("CREATE TABLE {table_ref} ({});", definitions.join(", "));
        crate::db::service::execute_query_session(session, &query, Some(&req.database))
            .await
            .map_err(|error| crate::tr!("excel.importer.__15", error = error))?;
        return Ok(());
    }

    if matches!(
        session.backend.engine(),
        DbEngine::Postgres
            | DbEngine::Oracle
            | DbEngine::Firebird
            | DbEngine::SqlServer
            | DbEngine::DuckDb
    ) {
        return create_postgres_table(session, req, table).await;
    }

    let engine = table.engine.as_deref().unwrap_or("InnoDB");
    let collation = table.collation.as_deref().unwrap_or("utf8mb4_unicode_ci");
    if !["InnoDB", "MyISAM", "Aria"]
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(engine))
        || !is_safe_ddl_token(collation)
    {
        return Err(crate::tr!("excel.importer.__16").into());
    }
    if req.error_strategy == ImportErrorStrategy::Strict && !engine.eq_ignore_ascii_case("InnoDB") {
        return Err(crate::tr!("excel.importer.__17").into());
    }

    let mut definitions = Vec::new();
    let mut primary_keys = Vec::new();
    let mut seen_names = HashSet::new();
    for column in &table.columns {
        if !seen_names.insert(column.name.to_ascii_lowercase())
            || !is_safe_column_type(&column.data_type)
        {
            return Err(crate::tr!("excel.importer.__14", name = column.name));
        }
        let name = session
            .backend
            .engine()
            .dialect()
            .quote_identifier(&column.name)
            .map_err(|error| error.to_string())?;
        let nullability = if column.is_nullable {
            "NULL"
        } else {
            "NOT NULL"
        };
        let auto_increment = if column.auto_increment {
            "AUTO_INCREMENT"
        } else {
            ""
        };
        definitions.push(format!(
            "{name} {} {nullability} {auto_increment}",
            column.data_type
        ));
        if column.is_primary_key {
            primary_keys.push(name);
        }
    }
    if !primary_keys.is_empty() {
        definitions.push(format!("PRIMARY KEY ({})", primary_keys.join(", ")));
    }
    let table_ref = session
        .backend
        .engine()
        .dialect()
        .qualify_table(Some(&req.database), &table.table_name)
        .map_err(|e| e.to_string())?;
    let charset = collation.split('_').next().unwrap_or("utf8mb4");
    let query = format!(
        "CREATE TABLE {table_ref} ({}) ENGINE={engine} DEFAULT CHARSET={charset} COLLATE={collation}",
        definitions.join(", ")
    );
    crate::db::service::execute_query_session(session, &query, Some(&req.database))
        .await
        .map_err(|error| crate::tr!("excel.importer.__15", error = error))?;
    Ok(())
}

/// The wizard offers MySQL type names; PostgreSQL, Oracle, Firebird and SQL Server get
/// engine-native types and identity columns instead of `AUTO_INCREMENT`; DuckDB, a sequence.
/// No storage options are applied on these engines.
async fn create_postgres_table(
    session: &crate::db::state::ActiveSession,
    req: &ImportRequest,
    table: &crate::excel::models::NewTableConfig,
) -> Result<(), String> {
    let dialect = session.backend.engine().dialect();
    let mut definitions = Vec::new();
    let mut primary_keys = Vec::new();
    let mut seen_names = HashSet::new();
    for column in &table.columns {
        if !seen_names.insert(column.name.to_ascii_lowercase())
            || !is_safe_column_type(&column.data_type)
        {
            return Err(crate::tr!("excel.importer.__14", name = column.name));
        }
        let name = dialect
            .quote_identifier(&column.name)
            .map_err(|error| error.to_string())?;
        let data_type = match session.backend.engine() {
            DbEngine::Oracle | DbEngine::Firebird | DbEngine::SqlServer | DbEngine::DuckDb => {
                crate::db::type_mapping::map_column_type(
                    DbEngine::MySql,
                    session.backend.engine(),
                    &column.data_type,
                    column.is_primary_key,
                )
            }
            _ => postgres_import_type(&column.data_type),
        };
        let is_numbered =
            column.auto_increment && column.data_type.to_ascii_uppercase().contains("INT");
        let identity = if !is_numbered {
            String::new()
        } else if session.backend.engine() == DbEngine::DuckDb {
            let (create, default) = crate::db::duckdb::design::new_sequence(
                crate::db::duckdb::backend::schema_or_main(&req.database),
                &table.table_name,
                &column.name,
            );
            crate::db::service::execute_query_session(session, &create, Some(&req.database))
                .await
                .map_err(|error| crate::tr!("excel.importer.__15", error = error))?;
            format!(" DEFAULT {default}")
        } else {
            dialect.ddl().auto_increment.to_string()
        };
        let nullability = if column.is_nullable && !column.is_primary_key {
            ""
        } else {
            " NOT NULL"
        };
        definitions.push(format!("{name} {data_type}{identity}{nullability}"));
        if column.is_primary_key {
            primary_keys.push(name);
        }
    }
    if !primary_keys.is_empty() {
        definitions.push(format!("PRIMARY KEY ({})", primary_keys.join(", ")));
    }
    let table_ref = dialect
        .qualify_table(Some(&req.database), &table.table_name)
        .map_err(|e| e.to_string())?;
    let query = format!("CREATE TABLE {table_ref} ({})", definitions.join(", "));
    crate::db::service::execute_query_session(session, &query, Some(&req.database))
        .await
        .map_err(|error| crate::tr!("excel.importer.__15", error = error))?;
    Ok(())
}

/// PostgreSQL spelling of a type picked in the import wizard.
fn postgres_import_type(data_type: &str) -> String {
    let upper = data_type.trim().to_ascii_uppercase();
    let base = upper.split('(').next().unwrap_or("").trim();
    match base {
        "INT" | "INTEGER" | "MEDIUMINT" => "INTEGER".into(),
        "TINYINT" if upper == "TINYINT(1)" => "BOOLEAN".into(),
        "TINYINT" | "SMALLINT" => "SMALLINT".into(),
        "DOUBLE" | "FLOAT" => "DOUBLE PRECISION".into(),
        "DECIMAL" => upper.replacen("DECIMAL", "NUMERIC", 1),
        "DATETIME" => "TIMESTAMP".into(),
        "LONGTEXT" | "MEDIUMTEXT" | "TINYTEXT" => "TEXT".into(),
        "BLOB" | "LONGBLOB" | "MEDIUMBLOB" => "BYTEA".into(),
        _ => upper,
    }
}

fn is_safe_ddl_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

fn is_safe_column_type(value: &str) -> bool {
    let normalized = value.trim().to_ascii_uppercase();
    let allowed_prefixes = [
        "VARCHAR",
        "CHAR",
        "TEXT",
        "MEDIUMTEXT",
        "LONGTEXT",
        "TINYTEXT",
        "INT",
        "BIGINT",
        "SMALLINT",
        "MEDIUMINT",
        "TINYINT",
        "DOUBLE",
        "FLOAT",
        "DECIMAL",
        "DATE",
        "DATETIME",
        "TIME",
        "TIMESTAMP",
        "JSON",
        "BLOB",
    ];
    let base_end = normalized
        .find(|character: char| !character.is_ascii_alphanumeric())
        .unwrap_or(normalized.len());
    if base_end == 0 || !allowed_prefixes.contains(&&normalized[..base_end]) {
        return false;
    }
    let mut suffix = normalized[base_end..].trim();
    if suffix.starts_with('(') {
        let Some(end) = suffix.find(')') else {
            return false;
        };
        let parameters = &suffix[1..end];
        if parameters.is_empty()
            || !parameters
                .chars()
                .all(|character| character.is_ascii_digit() || character == ',')
            || parameters.split(',').any(str::is_empty)
        {
            return false;
        }
        suffix = suffix[end + 1..].trim();
    }
    matches!(suffix, "" | "UNSIGNED" | "ZEROFILL" | "BINARY") && !normalized.contains(';')
}

fn should_clear_table(req: &ImportRequest) -> bool {
    req.new_table_config.is_none()
        && (req.truncate_before_import
            || matches!(req.mode, ImportMode::Copy | ImportMode::Replace))
}

async fn clear_target_table(
    req: &ImportRequest,
    session: &crate::db::state::ActiveSession,
    table_sql: &str,
    transaction: Option<&mut Box<dyn BackendTransaction>>,
    total_rows: usize,
    reporter: &ImportProgressReporter<'_>,
) -> Result<(), String> {
    reporter.emit(0, total_rows, 0, 0, crate::tr!("excel.importer._b4").into());
    tokio::task::yield_now().await;

    if let Some(tx) = transaction {
        // Strict mode runs inside a transaction: TRUNCATE causes an implicit commit in MySQL/MariaDB,
        // so DELETE FROM is required to preserve rollback guarantees.
        let delete_query = format!("DELETE FROM {table_sql}");
        tx.execute(&ParamQuery::new(delete_query))
            .await
            .map_err(|_| crate::tr!("excel.importer.__18"))?;
        return Ok(());
    }

    if session.backend.engine() == DbEngine::DuckDb {
        return crate::db::duckdb::references::empty_table(
            &session.backend,
            &req.database,
            &req.table,
        )
        .await
        .map_err(|error| crate::tr!("excel.importer.__19", error = error));
    }

    if session.backend.engine() != DbEngine::Sqlite {
        let truncate_query = format!("TRUNCATE TABLE {table_sql}");
        if crate::db::service::execute_query_session(session, &truncate_query, Some(&req.database))
            .await
            .is_ok()
        {
            return Ok(());
        }
    }

    let delete_query = format!("DELETE FROM {table_sql}");
    crate::db::service::execute_query_session(session, &delete_query, Some(&req.database))
        .await
        .map_err(|error| crate::tr!("excel.importer.__19", error = error))?;
    Ok(())
}

/// DuckDB does not see the other rows of a statement when it checks a foreign key,
/// so a table that references itself receives them one by one.
async fn references_itself(backend: &dyn DatabaseBackend, req: &ImportRequest) -> bool {
    use crate::db::duckdb::references::{same, self_references};
    if backend.engine() != DbEngine::DuckDb || req.new_table_config.is_some() {
        return false;
    }
    crate::db::introspect::introspector(backend)
        .foreign_keys(backend, &req.database)
        .await
        .is_ok_and(|keys| {
            keys.iter().any(|(table, keys)| {
                same(table, &req.table) && !self_references(table, keys).is_empty()
            })
        })
}

async fn import_batched(
    req: ImportRequest,
    session: crate::db::state::ActiveSession,
    mut validation: ImportValidation,
    range: &calamine::Range<Data>,
    reporter: &ImportProgressReporter<'_>,
) -> Result<ImportSummary, String> {
    if validation.errors.iter().any(|error| error.row_index <= 1) {
        return Ok(validation_summary(validation, 0, false));
    }
    if req.error_strategy == ImportErrorStrategy::Strict && !validation.invalid_rows.is_empty() {
        return Ok(validation_summary(validation, 0, false));
    }
    let backend = &session.backend;
    if !backend.supports_transactions() {
        return Err(crate::tr!("excel.importer.__20").into());
    }
    if req.error_strategy == ImportErrorStrategy::Strict && req.new_table_config.is_none() {
        require_transactional_table(backend, &req).await?;
    }
    let table_sql = target_table_sql(session.backend.engine().dialect(), &req)?;
    let start = Instant::now();
    let total_rows = validation.total_rows;
    if req.new_table_config.is_some() {
        reporter.emit(0, total_rows, 0, 0, crate::tr!("excel.importer._b5").into());
        tokio::task::yield_now().await;
    }
    create_new_table(&req, &session).await?;
    let created_new_table = req.new_table_config.is_some();
    if let Err(message) = ensure_conflict_key(backend, &req, &validation.key_columns).await {
        return Err(cleanup_created_table(&req, &session, created_new_table, message).await);
    }
    let is_strict = req.error_strategy == ImportErrorStrategy::Strict;
    let mut transaction = if is_strict {
        match backend.begin_transaction().await {
            Ok(transaction) => Some(transaction),
            Err(error) => {
                let message = crate::tr!("excel.importer.__21", error = error);
                return Err(
                    cleanup_created_table(&req, &session, created_new_table, message).await,
                );
            }
        }
    } else {
        None
    };
    if should_clear_table(&req) {
        if let Err(message) = clear_target_table(
            &req,
            &session,
            &table_sql,
            transaction.as_mut(),
            total_rows,
            reporter,
        )
        .await
        {
            drop(transaction.take());
            return Err(cleanup_created_table(&req, &session, created_new_table, message).await);
        }
    }

    let requested_batch_size = req.batch_size.unwrap_or(500).clamp(1, 1000);
    let parameter_limited_batch =
        (max_bound_parameters(backend.engine()) / validation.mapped_columns.len().max(1)).max(1);
    let keyed_merge = matches!(
        req.mode,
        ImportMode::AppendUpdate { .. } | ImportMode::AppendWithoutUpdate
    ) && backend.engine().dialect().keyed_merge_source().is_some();
    let batch_limit = if keyed_merge || references_itself(backend, &req).await {
        1
    } else {
        requested_batch_size.min(parameter_limited_batch)
    };
    let mapped_columns = validation.mapped_columns.clone();
    let key_columns = validation.key_columns.clone();
    let needs_key = match req.mode {
        ImportMode::AppendUpdate { .. } => {
            backend.engine() == crate::db::engine::DbEngine::Sqlite
                || backend.engine().dialect().keyed_merge_source().is_some()
        }
        ImportMode::AppendWithoutUpdate => {
            backend.engine().dialect().keyed_merge_source().is_some()
        }
        _ => false,
    };
    if needs_key && key_columns.is_empty() {
        let message = if backend.engine() == crate::db::engine::DbEngine::Sqlite {
            crate::tr!("excel.importer.__22")
        } else {
            keyed_mode_needs_key()
        };
        drop(transaction.take());
        return Err(cleanup_created_table(&req, &session, created_new_table, message).await);
    }
    let mut row_batch: Vec<(usize, &[Data])> = Vec::with_capacity(batch_limit);
    let mut batch_bytes = 0usize;
    let target = BatchTarget {
        backend,
        req: &req,
        table_sql: &table_sql,
        mapped_columns: &mapped_columns,
        key_columns: &key_columns,
    };
    let mut tally = BatchTally::default();
    let mut processed_rows = 0usize;

    reporter.reset_phase_timer();
    reporter.emit(
        0,
        total_rows,
        0,
        validation.invalid_rows.len(),
        "Importando lotes".into(),
    );
    tokio::task::yield_now().await;

    for (index, row) in range.rows().skip(1).enumerate() {
        let row_number = index + 2;
        if validation.invalid_rows.contains(&row_number) {
            processed_rows += 1;
            continue;
        }
        batch_bytes = batch_bytes.saturating_add(estimated_row_bytes(row, &mapped_columns));
        row_batch.push((row_number, row));
        if row_batch.len() >= batch_limit || batch_bytes >= 4 * 1024 * 1024 {
            let batch_result = execute_import_batch(
                &target,
                &row_batch,
                transaction.as_mut(),
                &mut tally,
                &mut validation,
                reporter,
                processed_rows,
                total_rows,
            )
            .await;
            if let Err(message) = batch_result {
                drop(transaction.take());
                return Err(
                    cleanup_created_table(&req, &session, created_new_table, message).await,
                );
            }
            processed_rows += row_batch.len();
            row_batch.clear();
            batch_bytes = 0;
            if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
                drop(transaction.take());
                return Err(crate::tr!("excel.importer.__8").into());
            }
            reporter.emit(
                processed_rows.min(total_rows),
                total_rows,
                tally.imported_rows,
                validation.invalid_rows.len().max(tally.database_failures),
                "Importando lotes".into(),
            );
            tokio::task::yield_now().await;
        }
    }
    if !row_batch.is_empty() {
        let batch_result = execute_import_batch(
            &target,
            &row_batch,
            transaction.as_mut(),
            &mut tally,
            &mut validation,
            reporter,
            processed_rows,
            total_rows,
        )
        .await;
        if let Err(message) = batch_result {
            drop(transaction.take());
            return Err(cleanup_created_table(&req, &session, created_new_table, message).await);
        }
        processed_rows += row_batch.len();
        reporter.emit(
            processed_rows.min(total_rows),
            total_rows,
            tally.imported_rows,
            validation.invalid_rows.len().max(tally.database_failures),
            "Importando lotes".into(),
        );
        tokio::task::yield_now().await;
    }

    if let Some(transaction) = transaction {
        reporter.emit(
            total_rows,
            total_rows,
            tally.imported_rows,
            validation.invalid_rows.len().max(tally.database_failures),
            crate::tr!("excel.importer.__23").into(),
        );
        tokio::task::yield_now().await;
        if transaction.commit().await.is_err() {
            return Err(cleanup_created_table(
                &req,
                &session,
                created_new_table,
                crate::tr!("excel.importer.__24").into(),
            )
            .await);
        }
    }

    // Explicit values for a PostgreSQL identity/serial column leave its
    // sequence behind (`nextval` would hand out an imported id later). The
    // statement does nothing for columns without a sequence.
    if backend.engine() == DbEngine::Postgres && tally.imported_rows > 0 {
        let dialect = backend.engine().dialect();
        for (_, column) in &mapped_columns {
            if let Some(sql) = dialect.sync_sequence(&table_sql, column) {
                let _ = backend.execute_query(&sql, None).await;
            }
        }
    }
    if backend.engine() == DbEngine::DuckDb && tally.imported_rows > 0 {
        let table = req
            .new_table_config
            .as_ref()
            .map_or(&req.table, |table| &table.table_name);
        let _ =
            crate::db::duckdb::transfer::continue_numbering(backend, &req.database, table).await;
    }

    async fn cleanup_created_table(
        req: &ImportRequest,
        session: &crate::db::state::ActiveSession,
        created_new_table: bool,
        original_error: String,
    ) -> String {
        if !created_new_table {
            return original_error;
        }
        let Some(table) = &req.new_table_config else {
            return original_error;
        };
        // Engine quoting and an optional database (#41): SQLite imports usually come
        // with an empty database and do not accept MySQL backticks semantics.
        let dialect = session.backend.engine().dialect();
        let database = crate::db::dialect::non_blank(Some(req.database.as_str()));
        let table_ref = match dialect.qualify_table(database, &table.table_name) {
            Ok(reference) => reference,
            Err(error) => {
                return crate::tr!(
                    "excel.importer.__25",
                    original_error = original_error,
                    error = error
                )
            }
        };
        let drop_query = format!("DROP TABLE IF EXISTS {table_ref}");
        // Firebird and Oracle 21 have no `IF EXISTS`.
        let drop_query = match session.backend.engine() {
            DbEngine::Firebird => crate::db::firebird::sql::portable_ddl(&drop_query),
            DbEngine::Oracle => crate::db::oracle::sql::portable_ddl(&drop_query),
            _ => drop_query,
        };
        match crate::db::service::execute_query_session(session, &drop_query, database).await {
            Ok(_) => original_error,
            Err(cleanup_error) => crate::tr!(
                "excel.importer.__26",
                original_error = original_error,
                cleanup_error = cleanup_error
            ),
        }
    }

    let failed_rows = validation.invalid_rows.len().max(tally.database_failures);
    let skipped_rows = failed_rows + tally.ignored_rows;
    let error_count = validation.error_count;
    let summary = ImportSummary {
        total_processed: total_rows,
        successful_rows: tally.imported_rows,
        failed_rows,
        skipped_rows,
        error_count,
        execution_time_ms: start.elapsed().as_millis() as u64,
        errors: validation.errors,
    };
    reporter.emit(
        total_rows,
        total_rows,
        summary.successful_rows,
        summary.failed_rows,
        crate::tr!("excel.importer.__27").into(),
    );
    Ok(summary)
}

async fn import_strict_row_operations(
    req: ImportRequest,
    session: crate::db::state::ActiveSession,
    validation: ImportValidation,
    range: &calamine::Range<Data>,
    reporter: &ImportProgressReporter<'_>,
) -> Result<ImportSummary, String> {
    let start = Instant::now();
    let backend = &session.backend;
    if !backend.supports_transactions() {
        return Err(crate::tr!("excel.importer.__28").into());
    }
    require_transactional_table(backend, &req).await?;
    let table_sql = target_table_sql(session.backend.engine().dialect(), &req)?;
    let batch_size = req.batch_size.unwrap_or(500).clamp(1, 1000);
    let mut transaction = backend
        .begin_transaction()
        .await
        .map_err(|error| crate::tr!("common.db_mysql_backend___11", error = error))?;
    let mut rows_processed = 0usize;

    reporter.reset_phase_timer();

    match &req.mode {
        ImportMode::Delete { .. } => {
            reporter.emit(
                0,
                validation.total_rows,
                0,
                0,
                crate::tr!("excel.importer._b6").into(),
            );
            tokio::task::yield_now().await;
            let mut batch: Vec<(usize, &[Data])> = Vec::with_capacity(batch_size);
            for (index, row) in range.rows().skip(1).enumerate() {
                batch.push((index + 2, row));
                if batch.len() == batch_size {
                    if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
                        drop(transaction);
                        return Err(crate::tr!("excel.importer.__8").into());
                    }
                    execute_strict_delete_batch(
                        transaction.as_mut(),
                        backend.engine().dialect(),
                        &table_sql,
                        &validation.key_columns,
                        &batch,
                    )
                    .await?;
                    rows_processed += batch.len();
                    batch.clear();
                    reporter.emit(
                        rows_processed,
                        validation.total_rows,
                        rows_processed,
                        0,
                        crate::tr!("excel.importer._b6").into(),
                    );
                    tokio::task::yield_now().await;
                }
            }
            if !batch.is_empty() {
                execute_strict_delete_batch(
                    transaction.as_mut(),
                    backend.engine().dialect(),
                    &table_sql,
                    &validation.key_columns,
                    &batch,
                )
                .await?;
                rows_processed += batch.len();
            }
        }
        ImportMode::Update { .. } => {
            let update_columns = validation
                .mapped_columns
                .iter()
                .filter(|(_, column)| {
                    !validation
                        .key_columns
                        .iter()
                        .any(|(_, key)| key.eq_ignore_ascii_case(column))
                })
                .cloned()
                .collect::<Vec<_>>();
            if update_columns.is_empty() {
                return Err(crate::tr!("excel.importer._b7").into());
            }
            reporter.emit(
                0,
                validation.total_rows,
                0,
                0,
                crate::tr!("excel.importer.__30").into(),
            );
            tokio::task::yield_now().await;
            for (index, row) in range.rows().skip(1).enumerate() {
                if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
                    drop(transaction);
                    return Err(crate::tr!("excel.importer.__8").into());
                }
                let query = build_update_query(
                    backend.engine().dialect(),
                    &table_sql,
                    &update_columns,
                    &validation.key_columns,
                    row,
                )?;
                transaction.execute(&query).await.map_err(|error| {
                    let column = database_error_column(&error)
                        .map(|column| crate::tr!("excel.importer._b8", column = column))
                        .unwrap_or_default();
                    crate::tr!(
                        "excel.importer.__31",
                        v0 = index + 2,
                        column = column,
                        v2 = database_error_code(&error)
                    )
                })?;
                rows_processed = index + 1;
                if rows_processed.is_multiple_of(batch_size) {
                    reporter.emit(
                        rows_processed,
                        validation.total_rows,
                        rows_processed,
                        0,
                        crate::tr!("excel.importer.__30").into(),
                    );
                    tokio::task::yield_now().await;
                }
            }
        }
        _ => return Err(crate::tr!("excel.importer.__32").into()),
    }

    reporter.emit(
        validation.total_rows,
        validation.total_rows,
        rows_processed,
        0,
        crate::tr!("excel.importer.__23").into(),
    );
    tokio::task::yield_now().await;
    transaction
        .commit()
        .await
        .map_err(|_| crate::tr!("excel.importer.__33"))?;
    let summary = ImportSummary {
        total_processed: validation.total_rows,
        successful_rows: rows_processed,
        failed_rows: 0,
        skipped_rows: validation.total_rows.saturating_sub(rows_processed),
        error_count: 0,
        execution_time_ms: start.elapsed().as_millis() as u64,
        errors: Vec::new(),
    };
    reporter.emit(
        validation.total_rows,
        validation.total_rows,
        summary.successful_rows,
        0,
        crate::tr!("excel.importer.__34").into(),
    );
    Ok(summary)
}

async fn execute_strict_delete_batch(
    transaction: &mut dyn BackendTransaction,
    dialect: &dyn Dialect,
    table_sql: &str,
    key_columns: &[(usize, String)],
    rows: &[(usize, &[Data])],
) -> Result<(), String> {
    let query = build_delete_query(dialect, table_sql, key_columns, rows)?;
    transaction.execute(&query).await.map_err(|error| {
        let column = database_error_column(&error)
            .map(|column| crate::tr!("excel.importer._b8", column = column))
            .unwrap_or_default();
        crate::tr!(
            "excel.importer.__31",
            v0 = rows.first().map(|(row, _)| *row).unwrap_or(0),
            column = column,
            v2 = database_error_code(&error)
        )
    })?;
    Ok(())
}

async fn import_tolerant_row_operations(
    req: ImportRequest,
    session: crate::db::state::ActiveSession,
    mut validation: ImportValidation,
    range: &calamine::Range<Data>,
    reporter: &ImportProgressReporter<'_>,
) -> Result<ImportSummary, String> {
    let start = Instant::now();
    if validation.errors.iter().any(|error| error.row_index <= 1) {
        return Ok(validation_summary(validation, 0, false));
    }
    let backend = &session.backend;
    if !backend.supports_transactions() {
        return Err(crate::tr!("excel.importer.__35").into());
    }
    let table_sql = target_table_sql(session.backend.engine().dialect(), &req)?;
    let batch_limit = req.batch_size.unwrap_or(500).clamp(1, 1000);
    let mapped_columns = validation.mapped_columns.clone();
    let key_columns = validation.key_columns.clone();
    let update_columns = mapped_columns
        .iter()
        .filter(|(_, column)| {
            !key_columns
                .iter()
                .any(|(_, key)| key.eq_ignore_ascii_case(column))
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut imported_rows = 0usize;
    let mut database_failures = 0usize;

    reporter.reset_phase_timer();

    match &req.mode {
        ImportMode::Update { .. } => {
            if update_columns.is_empty() {
                return Err(crate::tr!("excel.importer._b7").into());
            }
            reporter.emit(
                0,
                validation.total_rows,
                0,
                validation.invalid_rows.len(),
                crate::tr!("excel.importer.__36").into(),
            );
            tokio::task::yield_now().await;
            for (index, row) in range.rows().skip(1).enumerate() {
                if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(crate::tr!("excel.importer.__8").into());
                }
                let row_number = index + 2;
                if validation.invalid_rows.contains(&row_number) {
                    continue;
                }
                let query = build_update_query(
                    backend.engine().dialect(),
                    &table_sql,
                    &update_columns,
                    &key_columns,
                    row,
                )?;
                match backend.execute_params(&query).await {
                    Ok(_) => imported_rows += 1,
                    Err(error) if was_interrupted(&error) => return Err(error.message),
                    Err(error) => {
                        database_failures += 1;
                        record_database_row_error(
                            &mut validation,
                            row_number,
                            &error,
                            &mapped_columns,
                            row,
                        );
                    }
                }
                if (index + 1) % batch_limit.min(100) == 0 {
                    reporter.emit(
                        index + 1,
                        validation.total_rows,
                        imported_rows,
                        validation.invalid_rows.len().max(database_failures),
                        crate::tr!("excel.importer.__36").into(),
                    );
                    tokio::task::yield_now().await;
                }
            }
        }
        ImportMode::Delete { .. } => {
            reporter.emit(
                0,
                validation.total_rows,
                0,
                validation.invalid_rows.len(),
                crate::tr!("excel.importer.__37").into(),
            );
            tokio::task::yield_now().await;
            let mut batch: Vec<(usize, &[Data])> = Vec::with_capacity(batch_limit);
            for (index, row) in range.rows().skip(1).enumerate() {
                let row_number = index + 2;
                if validation.invalid_rows.contains(&row_number) {
                    continue;
                }
                batch.push((row_number, row));
                if batch.len() >= batch_limit {
                    if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(crate::tr!("excel.importer.__8").into());
                    }
                    imported_rows += execute_tolerant_delete_batch(
                        backend,
                        &table_sql,
                        &key_columns,
                        &mapped_columns,
                        &batch,
                        &mut validation,
                        &mut database_failures,
                    )
                    .await?;
                    batch.clear();
                    reporter.emit(
                        index + 1,
                        validation.total_rows,
                        imported_rows,
                        validation.invalid_rows.len().max(database_failures),
                        crate::tr!("excel.importer.__37").into(),
                    );
                    tokio::task::yield_now().await;
                }
            }
            if !batch.is_empty() {
                imported_rows += execute_tolerant_delete_batch(
                    backend,
                    &table_sql,
                    &key_columns,
                    &mapped_columns,
                    &batch,
                    &mut validation,
                    &mut database_failures,
                )
                .await?;
            }
        }
        _ => return Err(crate::tr!("excel.importer.__38").into()),
    }

    let failed_rows = validation.invalid_rows.len().max(database_failures);
    let summary = ImportSummary {
        total_processed: validation.total_rows,
        successful_rows: imported_rows,
        failed_rows,
        skipped_rows: validation.total_rows.saturating_sub(imported_rows),
        error_count: validation.error_count,
        execution_time_ms: start.elapsed().as_millis() as u64,
        errors: validation.errors,
    };
    reporter.emit(
        summary.total_processed,
        summary.total_processed,
        summary.successful_rows,
        summary.failed_rows,
        crate::tr!("excel.importer.__27").into(),
    );
    Ok(summary)
}

async fn execute_tolerant_delete_batch(
    backend: &dyn DatabaseBackend,
    table_sql: &str,
    key_columns: &[(usize, String)],
    mapped_columns: &[(usize, String)],
    rows: &[(usize, &[Data])],
    validation: &mut ImportValidation,
    database_failures: &mut usize,
) -> Result<usize, String> {
    let query = build_delete_query(backend.engine().dialect(), table_sql, key_columns, rows)?;
    match backend.execute_params(&query).await {
        Ok(rows_affected) => Ok(rows_affected as usize),
        // The batch may have been applied: it is not sent again row by row.
        Err(error) if was_interrupted(&error) => Err(error.message),
        Err(_) => {
            let mut deleted_rows = 0;
            for (row_number, row) in rows {
                let single_row = [(*row_number, *row)];
                let query = build_delete_query(
                    backend.engine().dialect(),
                    table_sql,
                    key_columns,
                    &single_row,
                )?;
                match backend.execute_params(&query).await {
                    Ok(rows_affected) => deleted_rows += rows_affected as usize,
                    Err(error) if was_interrupted(&error) => return Err(error.message),
                    Err(error) => {
                        *database_failures += 1;
                        record_database_row_error(
                            validation,
                            *row_number,
                            &error,
                            mapped_columns,
                            row,
                        );
                    }
                }
            }
            Ok(deleted_rows)
        }
    }
}

fn build_update_query(
    dialect: &dyn Dialect,
    table_sql: &str,
    update_columns: &[(usize, String)],
    key_columns: &[(usize, String)],
    row: &[Data],
) -> Result<ParamQuery, String> {
    let mut query = ParamQuery::new(format!("UPDATE {table_sql} SET "));
    for (column_index, (excel_index, column)) in update_columns.iter().enumerate() {
        if column_index > 0 {
            query.push(", ");
        }
        query
            .push(
                &dialect
                    .quote_identifier(column)
                    .map_err(|error| error.to_string())?,
            )
            .push(" = ")
            .push_bind(import_cell_param(row_cell(row, *excel_index)));
    }
    query.push(" WHERE ");
    push_key_conditions(dialect, &mut query, key_columns, row)?;
    Ok(query)
}

fn build_delete_query(
    dialect: &dyn Dialect,
    table_sql: &str,
    key_columns: &[(usize, String)],
    rows: &[(usize, &[Data])],
) -> Result<ParamQuery, String> {
    let mut query = ParamQuery::new(format!("DELETE FROM {table_sql} WHERE "));
    for (row_index, (_, row)) in rows.iter().enumerate() {
        if row_index > 0 {
            query.push(" OR ");
        }
        query.push("(");
        push_key_conditions(dialect, &mut query, key_columns, row)?;
        query.push(")");
    }
    Ok(query)
}

fn push_key_conditions(
    dialect: &dyn Dialect,
    query: &mut ParamQuery,
    key_columns: &[(usize, String)],
    row: &[Data],
) -> Result<(), String> {
    for (index, (excel_index, column)) in key_columns.iter().enumerate() {
        if index > 0 {
            query.push(" AND ");
        }
        query
            .push(
                &dialect
                    .quote_identifier(column)
                    .map_err(|error| error.to_string())?,
            )
            .push(" = ")
            .push_bind(import_cell_param(row_cell(row, *excel_index)));
    }
    Ok(())
}

fn row_cell(row: &[Data], excel_index: usize) -> &Data {
    row.get(excel_index).unwrap_or(&Data::Empty)
}

fn record_database_row_error(
    validation: &mut ImportValidation,
    row_number: usize,
    error: &EngineError,
    mapped_columns: &[(usize, String)],
    row: &[Data],
) {
    let column = database_error_column(error);
    let value = column.as_ref().and_then(|column_name| {
        if is_sensitive_column(column_name) {
            return None;
        }
        let excel_index = mapped_columns
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(column_name))
            .map(|(index, _)| *index)?;
        Some(cell_key(row.get(excel_index).unwrap_or(&Data::Empty)))
            .filter(|value| !value.is_empty())
            .map(|value| value.chars().take(128).collect())
    });
    record_import_error(
        validation,
        row_number,
        column,
        value,
        crate::tr!("excel.importer.__39", v0 = database_error_code(error)),
    );
}

async fn require_transactional_table(
    backend: &dyn DatabaseBackend,
    req: &ImportRequest,
) -> Result<(), String> {
    let transactionality = backend
        .table_transactionality(&req.database, &req.table)
        .await
        .map_err(|error| crate::tr!("excel.importer.__40", error = error))?;
    match transactionality {
        TableTransactionality::Transactional => Ok(()),
        TableTransactionality::NonTransactional => Err(crate::tr!("excel.importer.__41").into()),
        TableTransactionality::NotFound => Err(crate::tr!("excel.importer.__42").into()),
    }
}

/// Bound value for a spreadsheet cell; blank text, errors and non-finite
/// numbers become `NULL`.
fn import_cell_param(cell: &Data) -> SqlParam {
    match cell {
        Data::Empty | Data::Error(_) => SqlParam::Null,
        Data::String(value) => {
            let value = value.trim();
            if value.is_empty() {
                SqlParam::Null
            } else {
                SqlParam::Text(value.to_string())
            }
        }
        Data::Float(value) if value.is_finite() => SqlParam::Float(*value),
        Data::Float(_) => SqlParam::Null,
        Data::Int(value) => SqlParam::Int(*value),
        Data::Bool(value) => SqlParam::Bool(*value),
        Data::DateTime(value) => SqlParam::Text(value.to_string()),
        Data::DateTimeIso(value) | Data::DurationIso(value) => SqlParam::Text(value.clone()),
    }
}

/// Destination shared by every batch of a bulk import.
struct BatchTarget<'a> {
    backend: &'a dyn DatabaseBackend,
    req: &'a ImportRequest,
    table_sql: &'a str,
    mapped_columns: &'a [(usize, String)],
    key_columns: &'a [(usize, String)],
}

#[derive(Default)]
struct BatchTally {
    imported_rows: usize,
    database_failures: usize,
    ignored_rows: usize,
}

impl BatchTally {
    /// `INSERT IGNORE` reports skipped duplicates through the affected-row count.
    fn record_inserted(&mut self, req: &ImportRequest, submitted: usize, affected_rows: u64) {
        if matches!(req.mode, ImportMode::AppendWithoutUpdate) {
            let inserted = (affected_rows as usize).min(submitted);
            self.imported_rows += inserted;
            self.ignored_rows += submitted - inserted;
        } else {
            self.imported_rows += submitted;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_import_batch(
    target: &BatchTarget<'_>,
    rows: &[(usize, &[Data])],
    transaction: Option<&mut Box<dyn BackendTransaction>>,
    tally: &mut BatchTally,
    validation: &mut ImportValidation,
    reporter: &ImportProgressReporter<'_>,
    processed_before_batch: usize,
    total_rows: usize,
) -> Result<(), String> {
    let BatchTarget {
        backend,
        req,
        table_sql,
        mapped_columns,
        key_columns,
    } = *target;
    if let Some(transaction) = transaction {
        let dialect = backend.engine().dialect();
        let query = build_insert_query(dialect, req, table_sql, mapped_columns, key_columns, rows)?;
        let rows_affected = transaction.execute(&query).await.map_err(|error| {
            let column = database_error_column(&error)
                .map(|column| crate::tr!("excel.importer._b8", column = column))
                .unwrap_or_default();
            crate::tr!(
                "excel.importer.__43",
                v0 = rows.first().map(|(row, _)| *row).unwrap_or(0),
                column = column,
                v2 = database_error_code(&error)
            )
        })?;
        tally.record_inserted(
            req,
            rows.len(),
            batch_rows_affected(dialect, rows.len(), rows_affected),
        );
        return Ok(());
    }

    let mut batch_transaction = backend
        .begin_transaction()
        .await
        .map_err(|error| crate::tr!("excel.importer.__44", error = error))?;
    let dialect = backend.engine().dialect();
    let query = build_insert_query(dialect, req, table_sql, mapped_columns, key_columns, rows)?;
    let batch_result = batch_transaction.execute(&query).await;
    match batch_result {
        Ok(rows_affected) => {
            batch_transaction
                .commit()
                .await
                .map_err(|_| crate::tr!("excel.importer.__45"))?;
            tally.record_inserted(
                req,
                rows.len(),
                batch_rows_affected(dialect, rows.len(), rows_affected),
            );
        }
        Err(_) => {
            batch_transaction
                .rollback()
                .await
                .map_err(|_| crate::tr!("excel.importer.__46"))?;
            for (offset, (row_number, row)) in rows.iter().enumerate() {
                if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(crate::tr!("excel.importer.__8").into());
                }
                let single_row = [(*row_number, *row)];
                let mut row_transaction = backend
                    .begin_transaction()
                    .await
                    .map_err(|error| crate::tr!("excel.importer.__47", error = error))?;
                let query = build_insert_query(
                    dialect,
                    req,
                    table_sql,
                    mapped_columns,
                    key_columns,
                    &single_row,
                )?;
                match row_transaction.execute(&query).await {
                    Ok(rows_affected) => {
                        row_transaction
                            .commit()
                            .await
                            .map_err(|_| crate::tr!("excel.importer.__48"))?;
                        tally.record_inserted(req, 1, rows_affected);
                    }
                    Err(error) => {
                        row_transaction
                            .rollback()
                            .await
                            .map_err(|_| crate::tr!("excel.importer.__49"))?;
                        tally.database_failures += 1;
                        record_database_row_error(
                            validation,
                            *row_number,
                            &error,
                            mapped_columns,
                            row,
                        );
                    }
                }
                if (offset + 1) % 25 == 0 {
                    reporter.emit(
                        (processed_before_batch + offset + 1).min(total_rows),
                        total_rows,
                        tally.imported_rows,
                        validation.invalid_rows.len().max(tally.database_failures),
                        "Importando lotes".into(),
                    );
                    tokio::task::yield_now().await;
                }
            }
        }
    }
    Ok(())
}

/// Firebird, Oracle and SQL Server: one-row `MERGE INTO t USING <source> ON (keys = ?)`
/// with `WHEN MATCHED THEN UPDATE` (Append/Update, non-key columns) and
/// `WHEN NOT MATCHED THEN INSERT`. Append without update leaves out the
/// UPDATE branch, so a matched row reports 0 affected rows (= ignored).
/// Binds only appear where the target column gives them a type.
fn build_keyed_row_statement(
    source: &str,
    dialect: &dyn Dialect,
    req: &ImportRequest,
    table_sql: &str,
    quoted_columns: &[String],
    mapped_columns: &[(usize, String)],
    key_columns: &[(usize, String)],
    rows: &[(usize, &[Data])],
) -> Result<ParamQuery, String> {
    let [(_, values)] = rows else {
        return Err(crate::tr!("excel.importer.__50").into());
    };
    if key_columns.is_empty() {
        return Err(keyed_mode_needs_key().into());
    }
    let param = |excel_index: usize| import_cell_param(row_cell(values, excel_index));
    let quoted_keys = key_columns
        .iter()
        .map(|(_, column)| {
            dialect
                .quote_identifier(column)
                .map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut query = ParamQuery::new(format!(
        "MERGE INTO {table_sql} PYRO_TARGET USING {source} ON ("
    ));
    for (position, ((excel_index, _), quoted_key)) in
        key_columns.iter().zip(&quoted_keys).enumerate()
    {
        if position > 0 {
            query.push(" AND ");
        }
        query.push(&format!("PYRO_TARGET.{quoted_key} = "));
        query.push_bind(param(*excel_index));
    }
    query.push(")");
    if matches!(req.mode, ImportMode::AppendUpdate { .. }) {
        let updates = mapped_columns
            .iter()
            .zip(quoted_columns)
            .filter(|(_, quoted)| !quoted_keys.contains(quoted))
            .collect::<Vec<_>>();
        if !updates.is_empty() {
            query.push(" WHEN MATCHED THEN UPDATE SET ");
            for (position, ((excel_index, _), quoted)) in updates.into_iter().enumerate() {
                if position > 0 {
                    query.push(", ");
                }
                query.push(&format!("PYRO_TARGET.{quoted} = "));
                query.push_bind(param(*excel_index));
            }
        }
    }
    query.push(&format!(
        " WHEN NOT MATCHED THEN INSERT ({}) VALUES ",
        quoted_columns.join(", ")
    ));
    query.push_bind_tuple(
        mapped_columns
            .iter()
            .map(|(excel_index, _)| param(*excel_index)),
    );
    Ok(query)
}

fn keyed_mode_needs_key() -> String {
    crate::tr!("excel.importer.__51")
}

/// A PL/SQL batch (Oracle, see [`build_insert_query`]) reports no row
/// count: it inserts every row or fails as a whole.
fn batch_rows_affected(dialect: &dyn Dialect, rows: usize, affected: u64) -> u64 {
    if !dialect.ddl().multi_row_values && rows > 1 {
        rows as u64
    } else {
        affected
    }
}

fn build_insert_query(
    dialect: &dyn Dialect,
    req: &ImportRequest,
    table_sql: &str,
    mapped_columns: &[(usize, String)],
    key_columns: &[(usize, String)],
    rows: &[(usize, &[Data])],
) -> Result<ParamQuery, String> {
    let query = build_insert_statement(dialect, req, table_sql, mapped_columns, key_columns, rows)?;
    let column_names = mapped_columns
        .iter()
        .map(|(_, column)| column.clone())
        .collect::<Vec<_>>();
    // SQL Server rejects explicit identity values unless IDENTITY_INSERT is on.
    match dialect.explicit_identity_wrapper(table_sql, &column_names) {
        Some((prefix, suffix)) => {
            let mut wrapped = ParamQuery::new(prefix);
            wrapped
                .push_bound_fragment(query.sql(), query.params().to_vec())
                .push(&suffix);
            Ok(wrapped)
        }
        None => Ok(query),
    }
}

fn build_insert_statement(
    dialect: &dyn Dialect,
    req: &ImportRequest,
    table_sql: &str,
    mapped_columns: &[(usize, String)],
    key_columns: &[(usize, String)],
    rows: &[(usize, &[Data])],
) -> Result<ParamQuery, String> {
    let prefix = match req.mode {
        ImportMode::AppendWithoutUpdate => dialect.insert_ignore(),
        _ => "INSERT INTO",
    };
    let quoted_columns = mapped_columns
        .iter()
        .map(|(_, column)| {
            dialect
                .quote_identifier(column)
                .map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let columns = quoted_columns.join(", ");
    let keyed_mode = matches!(
        req.mode,
        ImportMode::AppendUpdate { .. } | ImportMode::AppendWithoutUpdate
    );
    if let (true, Some(source)) = (keyed_mode, dialect.keyed_merge_source()) {
        return build_keyed_row_statement(
            source,
            dialect,
            req,
            table_sql,
            &quoted_columns,
            mapped_columns,
            key_columns,
            rows,
        );
    }
    // Oracle before 23ai has no multi-row VALUES, and `INSERT ALL` gives
    // every row the same identity value: one PL/SQL block with an INSERT per
    // row keeps the batch in one round trip.
    if !dialect.ddl().multi_row_values && rows.len() > 1 {
        let mut query = ParamQuery::new("BEGIN".to_string());
        for (_, values) in rows {
            query.push(&format!(" {prefix} {table_sql} ({columns}) VALUES "));
            query.push_bind_tuple(
                mapped_columns
                    .iter()
                    .map(|(excel_index, _)| import_cell_param(row_cell(values, *excel_index))),
            );
            query.push(";");
        }
        query.push(" END;");
        return Ok(query);
    }
    let mut query = ParamQuery::new(format!("{prefix} {table_sql} ({columns}) VALUES "));
    for (row_index, (_, values)) in rows.iter().enumerate() {
        if row_index > 0 {
            query.push(", ");
        }
        query.push_bind_tuple(
            mapped_columns
                .iter()
                .map(|(excel_index, _)| import_cell_param(row_cell(values, *excel_index))),
        );
    }
    if matches!(req.mode, ImportMode::AppendUpdate { .. }) {
        let quoted_keys = key_columns
            .iter()
            .map(|(_, column)| {
                dialect
                    .quote_identifier(column)
                    .map_err(|error| error.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        query.push(&dialect.upsert_suffix(&quoted_columns, &quoted_keys));
    } else if matches!(req.mode, ImportMode::AppendWithoutUpdate)
        && dialect.insert_ignore() == "INSERT INTO"
    {
        // PostgreSQL (the only engine left here without an INSERT IGNORE
        // keyword; the MERGE engines returned above): skip rows that hit
        // any primary key or unique index. The affected-row count tells
        // how many were skipped.
        query.push(" ON CONFLICT DO NOTHING");
    }
    Ok(query)
}

fn database_error_code(error: &EngineError) -> String {
    error.code.clone().unwrap_or_else(|| "DB_ERROR".into())
}

fn database_error_column(error: &EngineError) -> Option<String> {
    error
        .server_message
        .as_deref()
        .and_then(database_error_column_from_message)
}

fn database_error_column_from_message(message: &str) -> Option<String> {
    let lowercase = message.to_ascii_lowercase();
    for marker in ["for column '", "column '"] {
        if let Some(start) = lowercase.find(marker) {
            let tail = &message[start + marker.len()..];
            let end = tail.find('\'')?;
            let column = &tail[..end];
            if !column.is_empty() && column.len() <= 256 {
                return Some(column.to_string());
            }
        }
    }
    None
}

fn estimated_row_bytes(row: &[Data], mappings: &[(usize, String)]) -> usize {
    mappings
        .iter()
        .filter_map(|(index, _)| row.get(*index))
        .map(|cell| match cell {
            Data::String(value) | Data::DateTimeIso(value) | Data::DurationIso(value) => {
                value.len()
            }
            _ => 16,
        })
        .sum()
}

struct ImportProgressReporter<'a> {
    app_handle: Option<&'a tauri::AppHandle>,
    channel: Option<&'a tauri::ipc::Channel<ImportProgressEvent>>,
    phase_start_ms: std::sync::atomic::AtomicU64,
}

impl<'a> ImportProgressReporter<'a> {
    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    fn new(
        app_handle: Option<&'a tauri::AppHandle>,
        channel: Option<&'a tauri::ipc::Channel<ImportProgressEvent>>,
    ) -> Self {
        Self {
            app_handle,
            channel,
            phase_start_ms: std::sync::atomic::AtomicU64::new(Self::now_ms()),
        }
    }

    fn reset_phase_timer(&self) {
        self.phase_start_ms
            .store(Self::now_ms(), std::sync::atomic::Ordering::Relaxed);
    }

    fn emit(
        &self,
        current_row: usize,
        total_rows: usize,
        successful_rows: usize,
        failed_rows: usize,
        stage: String,
    ) {
        if self.app_handle.is_none() && self.channel.is_none() {
            return;
        }
        let percentage = if total_rows == 0 {
            if current_row == 0 {
                0.0
            } else {
                100.0
            }
        } else {
            let raw = (current_row as f64 / total_rows as f64 * 100.0).clamp(0.0, 100.0);
            (raw * 10.0).round() / 10.0
        };
        let start = self
            .phase_start_ms
            .load(std::sync::atomic::Ordering::Relaxed);
        let now = Self::now_ms();
        let elapsed_secs = if now > start {
            (now - start) as f64 / 1000.0
        } else {
            0.0
        };
        let rows_per_sec = if elapsed_secs > 0.05 && current_row > 0 {
            (current_row as f64 / elapsed_secs).round()
        } else {
            0.0
        };

        let event = ImportProgressEvent {
            current_row,
            total_rows,
            percentage,
            successful_rows,
            failed_rows,
            stage,
            rows_per_sec,
        };
        if let Some(ch) = self.channel {
            let _ = ch.send(event.clone());
        }
        if let Some(app) = self.app_handle {
            let _ = app.emit("excel-import-progress", &event);
            let _ = app.emit("excel-progress", &event);
        }
    }
}

pub async fn import_excel(
    req: ImportRequest,
    state: &DbState,
    app_handle: Option<&tauri::AppHandle>,
    channel: Option<&tauri::ipc::Channel<ImportProgressEvent>>,
) -> Result<ImportSummary, String> {
    let session = get_session(state).await?;
    let start = Instant::now();
    let reporter = ImportProgressReporter::new(app_handle, channel);

    reporter.emit(0, 0, 0, 0, crate::tr!("excel.importer._b9").into());
    tokio::task::yield_now().await;

    let file_path = req.file_path.clone();
    let sheet_name = req.sheet_name.clone();
    let range = tokio::task::spawn_blocking(move || load_sheet(&file_path, sheet_name.as_deref()))
        .await
        .map_err(|error| crate::tr!("common.excel_importer___52", error = error))??
        .range;

    if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(crate::tr!("excel.importer.__8").into());
    }

    reporter.reset_phase_timer();
    let validation = validate_import(&req, &session, &range, &reporter).await?;
    let range = normalize_boolean_cells(range, &validation.boolean_columns);
    if matches!(
        &req.mode,
        ImportMode::Update { .. } | ImportMode::Delete { .. }
    ) && validation.key_columns.is_empty()
    {
        return Err(crate::tr!("excel.importer.__53").into());
    }

    if req.dry_run {
        reporter.emit(
            validation.total_rows,
            validation.total_rows,
            validation
                .total_rows
                .saturating_sub(validation.invalid_rows.len()),
            validation.invalid_rows.len(),
            crate::tr!("excel.importer.__54").into(),
        );
        return Ok(validation_summary(
            validation,
            start.elapsed().as_millis() as u64,
            true,
        ));
    }

    let is_batched_mode = supports_batched_insert(&req.mode);
    let has_direct_connection = session.backend.supports_transactions();
    if req.error_strategy == ImportErrorStrategy::Strict {
        let is_row_operation = matches!(
            &req.mode,
            ImportMode::Update { .. } | ImportMode::Delete { .. }
        );
        if !is_batched_mode && !is_row_operation {
            return Err(crate::tr!("excel.importer.__55").into());
        }
        if !has_direct_connection {
            return Err(crate::tr!("excel.importer.__56").into());
        }
        if is_row_operation {
            if req.new_table_config.is_some() {
                return Err(crate::tr!("excel.importer.__57").into());
            }
            if validation.error_count > 0 {
                return Ok(validation_summary(validation, 0, false));
            }
            return import_strict_row_operations(req, session, validation, &range, &reporter).await;
        }
        return import_batched(req, session, validation, &range, &reporter).await;
    }
    if is_batched_mode && has_direct_connection {
        return import_batched(req, session, validation, &range, &reporter).await;
    }
    if req.error_strategy == ImportErrorStrategy::Tolerant
        && has_direct_connection
        && matches!(
            &req.mode,
            ImportMode::Update { .. } | ImportMode::Delete { .. }
        )
    {
        return import_tolerant_row_operations(req, session, validation, &range, &reporter).await;
    }
    if validation.error_count > 0 && !has_direct_connection {
        return Ok(validation_summary(
            validation,
            start.elapsed().as_millis() as u64,
            false,
        ));
    }

    // Without bound parameters (HTTP tunnel) the update modes build MySQL
    // statements (`ON DUPLICATE KEY UPDATE`, backticks): other engines only
    // get the plain insert modes here.
    let legacy_engine = session.backend.engine();
    if legacy_engine != DbEngine::MySql {
        let supported = match &req.mode {
            ImportMode::Append | ImportMode::Copy | ImportMode::Replace => true,
            ImportMode::AppendWithoutUpdate => {
                legacy_engine.dialect().insert_ignore() != "INSERT INTO"
            }
            _ => false,
        };
        if !supported {
            return Err(crate::tr!(
                "excel.importer.__58",
                v0 = legacy_engine.display_name()
            ));
        }
    }

    let clean_db = req.database.replace('`', "``");
    let target_table_name = if let Some(ref new_tbl) = req.new_table_config {
        &new_tbl.table_name
    } else {
        &req.table
    };
    let clean_tbl = target_table_name.replace('`', "``");

    // 1. Create table if new table config is present
    if req.new_table_config.is_some() {
        reporter.emit(
            0,
            validation.total_rows,
            0,
            0,
            crate::tr!("excel.importer._b5").into(),
        );
        tokio::task::yield_now().await;

        // Same validated path as the transactional importers: column types, engine
        // and collation are checked before being interpolated into the DDL.
        create_new_table(&req, &session).await.map_err(|e| {
            crate::tr!(
                "excel.importer._b10",
                target_table_name = target_table_name,
                e = e
            )
        })?;
    }

    // 2. Mode: Copy / Replace or explicit truncate_before_import -> Truncate table first
    if should_clear_table(&req) {
        let table_sql = session
            .backend
            .engine()
            .dialect()
            .qualify_table(Some(&clean_db), &clean_tbl)
            .unwrap_or_else(|_| format!("`{clean_db}`.`{clean_tbl}`"));
        clear_target_table(
            &req,
            &session,
            &table_sql,
            None,
            validation.total_rows,
            &reporter,
        )
        .await?;
    }

    let active_mappings: Vec<&ColumnMapping> = req
        .mappings
        .iter()
        .filter(|m| !m.ignored && !m.db_column.trim().is_empty())
        .collect();

    if active_mappings.is_empty() {
        return Err(crate::tr!("excel.importer.__59").into());
    }

    // Find indices in excel header
    let header_row = range
        .rows()
        .next()
        .ok_or_else(|| crate::tr!("excel.importer.__1"))?;

    let header_names: Vec<String> = header_row
        .iter()
        .enumerate()
        .map(|(i, cell)| match cell {
            Data::String(s) => s.trim().to_string(),
            Data::Int(n) => n.to_string(),
            _ => format!("Columna_{}", i + 1),
        })
        .collect();

    let mut mapped_indices: Vec<(usize, &str)> = Vec::new();
    for m in &active_mappings {
        if let Some(idx) = header_names
            .iter()
            .position(|h| h.eq_ignore_ascii_case(&m.excel_column))
        {
            mapped_indices.push((idx, &m.db_column));
        }
    }

    if mapped_indices.is_empty() {
        return Err(crate::tr!("excel.importer.__60").into());
    }

    let effective_key_indices: Vec<(usize, &str)> = validation
        .key_columns
        .iter()
        .filter_map(|(excel_index, db_column)| {
            mapped_indices
                .iter()
                .find(|(mapped_index, mapped_column)| {
                    mapped_index == excel_index && mapped_column.eq_ignore_ascii_case(db_column)
                })
                .copied()
        })
        .collect();

    let batch_size = req.batch_size.unwrap_or(500).clamp(50, 5000);
    let mut total_processed = 0;
    let mut successful_rows = 0;
    let mut failed_rows = 0;
    let mut errors: Vec<ImportErrorDetail> = Vec::new();

    let all_data_rows: Vec<_> = range.rows().skip(1).collect();
    let total_rows_count = all_data_rows.len();

    reporter.reset_phase_timer();
    reporter.emit(
        0,
        total_rows_count,
        0,
        0,
        crate::tr!("excel.importer.__61", total_rows_count = total_rows_count),
    );
    tokio::task::yield_now().await;

    let col_names_sql: Vec<String> = mapped_indices
        .iter()
        .map(|(_, db_col)| {
            session
                .backend
                .engine()
                .dialect()
                .quote_identifier(db_col)
                .unwrap_or_else(|_| format!("`{}`", db_col.replace('`', "``")))
        })
        .collect();
    let col_list_str = col_names_sql.join(", ");
    let table_ref = session
        .backend
        .engine()
        .dialect()
        .qualify_table(Some(&clean_db), &clean_tbl)
        .unwrap_or_else(|_| format!("`{clean_db}`.`{clean_tbl}`"));

    let engine = session.backend.engine();
    let mapped_names: Vec<String> = mapped_indices
        .iter()
        .map(|(_, db_col)| db_col.to_string())
        .collect();
    // SQL Server: explicit identity values need IDENTITY_INSERT, and one
    // VALUES list takes at most 1000 rows.
    let insert_statement = |tuples: &[String]| -> String {
        if engine == DbEngine::SqlServer {
            crate::db::sqlserver::sql::insert_rows_batch(
                &table_ref,
                &col_list_str,
                &mapped_names,
                tuples,
            )
        } else {
            format!(
                "INSERT INTO {table_ref} ({col_list_str}) VALUES {};",
                tuples.join(",\n")
            )
        }
    };
    let chunks = all_data_rows.chunks(batch_size);

    for chunk in chunks {
        if super::CANCEL_EXCEL_OPERATION.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(crate::tr!("excel.importer.__8").into());
        }
        let chunk_len = chunk.len();

        match &req.mode {
            // Mode 1, 6 & Replace: Append / Copy / Replace
            ImportMode::Append | ImportMode::Copy | ImportMode::Replace => {
                let mut value_tuples = Vec::with_capacity(chunk_len);
                for row in chunk {
                    let mut row_vals = Vec::with_capacity(mapped_indices.len());
                    for (excel_idx, _) in &mapped_indices {
                        let cell = row.get(*excel_idx).unwrap_or(&Data::Empty);
                        row_vals.push(legacy_cell_literal(engine, cell));
                    }
                    value_tuples.push(format!("({})", row_vals.join(", ")));
                }

                let insert_sql = insert_statement(&value_tuples);

                match execute_query_session(&session, &insert_sql, Some(&req.database)).await {
                    Ok(res) => {
                        successful_rows += if res.affected_rows > 0 {
                            res.affected_rows as usize
                        } else {
                            chunk_len
                        };
                    }
                    Err(batch_err) => {
                        for (c_idx, row) in chunk.iter().enumerate() {
                            let row_number = total_processed + c_idx + 2;
                            let mut row_vals = Vec::with_capacity(mapped_indices.len());
                            for (excel_idx, _) in &mapped_indices {
                                let cell = row.get(*excel_idx).unwrap_or(&Data::Empty);
                                row_vals.push(legacy_cell_literal(engine, cell));
                            }
                            let single_sql =
                                insert_statement(&[format!("({})", row_vals.join(", "))]);
                            match execute_query_session(&session, &single_sql, Some(&req.database))
                                .await
                            {
                                Ok(_) => successful_rows += 1,
                                Err(row_err) => {
                                    failed_rows += 1;
                                    if errors.len() < 100 {
                                        errors.push(ImportErrorDetail {
                                            row_index: row_number,
                                            error_message: row_err.to_string(),
                                            column: None,
                                            value: None,
                                        });
                                    }
                                }
                            }
                        }
                        if failed_rows == 0 && errors.is_empty() {
                            errors.push(ImportErrorDetail {
                                row_index: total_processed + 2,
                                error_message: batch_err.to_string(),
                                column: None,
                                value: None,
                            });
                        }
                    }
                }
            }

            // Mode 4: Append without update (INSERT IGNORE)
            ImportMode::AppendWithoutUpdate => {
                let insert_ignore = session.backend.engine().dialect().insert_ignore();
                let mut value_tuples = Vec::with_capacity(chunk_len);
                for row in chunk {
                    let mut row_vals = Vec::with_capacity(mapped_indices.len());
                    for (excel_idx, _) in &mapped_indices {
                        let cell = row.get(*excel_idx).unwrap_or(&Data::Empty);
                        row_vals.push(legacy_cell_literal(engine, cell));
                    }
                    value_tuples.push(format!("({})", row_vals.join(", ")));
                }

                let insert_sql = format!(
                    "{insert_ignore} {table_ref} ({col_list_str}) VALUES {};",
                    value_tuples.join(",\n")
                );

                match execute_query_session(&session, &insert_sql, Some(&req.database)).await {
                    Ok(res) => {
                        successful_rows += if res.affected_rows > 0 {
                            res.affected_rows as usize
                        } else {
                            chunk_len
                        };
                    }
                    Err(batch_err) => {
                        for (c_idx, row) in chunk.iter().enumerate() {
                            let row_number = total_processed + c_idx + 2;
                            let mut row_vals = Vec::with_capacity(mapped_indices.len());
                            for (excel_idx, _) in &mapped_indices {
                                let cell = row.get(*excel_idx).unwrap_or(&Data::Empty);
                                row_vals.push(legacy_cell_literal(engine, cell));
                            }
                            let single_sql = format!(
                                "{insert_ignore} {table_ref} ({col_list_str}) VALUES ({});",
                                row_vals.join(", ")
                            );
                            match execute_query_session(&session, &single_sql, Some(&req.database))
                                .await
                            {
                                Ok(_) => successful_rows += 1,
                                Err(row_err) => {
                                    failed_rows += 1;
                                    if errors.len() < 100 {
                                        errors.push(ImportErrorDetail {
                                            row_index: row_number,
                                            error_message: row_err.to_string(),
                                            column: None,
                                            value: None,
                                        });
                                    }
                                }
                            }
                        }
                        if failed_rows == 0 && errors.is_empty() {
                            errors.push(ImportErrorDetail {
                                row_index: total_processed + 2,
                                error_message: batch_err.to_string(),
                                column: None,
                                value: None,
                            });
                        }
                    }
                }
            }

            // Mode 3: Append / Update (ON DUPLICATE KEY UPDATE)
            ImportMode::AppendUpdate { .. } => {
                let mut value_tuples = Vec::with_capacity(chunk_len);
                for row in chunk {
                    let mut row_vals = Vec::with_capacity(mapped_indices.len());
                    for (excel_idx, _) in &mapped_indices {
                        let cell = row.get(*excel_idx).unwrap_or(&Data::Empty);
                        row_vals.push(legacy_cell_literal(engine, cell));
                    }
                    value_tuples.push(format!("({})", row_vals.join(", ")));
                }

                let key_db_names: Vec<&str> =
                    effective_key_indices.iter().map(|(_, col)| *col).collect();
                let update_clauses: Vec<String> = mapped_indices
                    .iter()
                    .filter(|(_, db_col)| !key_db_names.contains(db_col))
                    .map(|(_, db_col)| {
                        let clean = db_col.replace('`', "``");
                        format!("`{clean}` = VALUES(`{clean}`)")
                    })
                    .collect();

                let update_part = if update_clauses.is_empty() {
                    let first_col = mapped_indices[0].1.replace('`', "``");
                    format!("`{first_col}` = VALUES(`{first_col}`)")
                } else {
                    update_clauses.join(", ")
                };

                let upsert_sql = format!(
                    "INSERT INTO {table_ref} ({col_list_str}) VALUES {}\nON DUPLICATE KEY UPDATE {};",
                    value_tuples.join(",\n"),
                    update_part
                );

                match execute_query_session(&session, &upsert_sql, Some(&req.database)).await {
                    Ok(_) => {
                        successful_rows += chunk_len;
                    }
                    Err(batch_err) => {
                        for (c_idx, row) in chunk.iter().enumerate() {
                            let row_number = total_processed + c_idx + 2;
                            let mut row_vals = Vec::with_capacity(mapped_indices.len());
                            for (excel_idx, _) in &mapped_indices {
                                let cell = row.get(*excel_idx).unwrap_or(&Data::Empty);
                                row_vals.push(legacy_cell_literal(engine, cell));
                            }
                            let single_sql = format!(
                                "INSERT INTO {table_ref} ({col_list_str}) VALUES ({})\nON DUPLICATE KEY UPDATE {};",
                                row_vals.join(", "),
                                update_part
                            );
                            match execute_query_session(&session, &single_sql, Some(&req.database))
                                .await
                            {
                                Ok(_) => successful_rows += 1,
                                Err(row_err) => {
                                    failed_rows += 1;
                                    if errors.len() < 100 {
                                        errors.push(ImportErrorDetail {
                                            row_index: row_number,
                                            error_message: row_err.to_string(),
                                            column: None,
                                            value: None,
                                        });
                                    }
                                }
                            }
                        }
                        if failed_rows == 0 && errors.is_empty() {
                            errors.push(ImportErrorDetail {
                                row_index: total_processed + 2,
                                error_message: batch_err.to_string(),
                                column: None,
                                value: None,
                            });
                        }
                    }
                }
            }

            // Mode 2: Update existing records matching Key Column(s)
            ImportMode::Update { .. } => {
                let key_db_names: Vec<&str> =
                    effective_key_indices.iter().map(|(_, col)| *col).collect();

                for (c_idx, row) in chunk.iter().enumerate() {
                    let row_number = total_processed + c_idx + 2;
                    let mut where_conditions = Vec::new();
                    let mut has_null_key = false;

                    for (k_excel_idx, k_db_col) in &effective_key_indices {
                        let pk_cell = row.get(*k_excel_idx).unwrap_or(&Data::Empty);
                        let pk_sql = legacy_cell_literal(engine, pk_cell);
                        if pk_sql == "NULL" {
                            has_null_key = true;
                            break;
                        }
                        where_conditions
                            .push(format!("`{}` = {pk_sql}", k_db_col.replace('`', "``")));
                    }

                    if has_null_key || where_conditions.is_empty() {
                        failed_rows += 1;
                        if errors.len() < 100 {
                            errors.push(ImportErrorDetail {
                                row_index: row_number,
                                error_message: crate::tr!("excel.importer.__62").into(),
                                column: None,
                                value: None,
                            });
                        }
                        continue;
                    }

                    let set_clauses: Vec<String> = mapped_indices
                        .iter()
                        .filter(|(_, db_col)| !key_db_names.contains(db_col))
                        .map(|(excel_idx, db_col)| {
                            let cell = row.get(*excel_idx).unwrap_or(&Data::Empty);
                            let val_sql = legacy_cell_literal(engine, cell);
                            format!("`{}` = {val_sql}", db_col.replace('`', "``"))
                        })
                        .collect();

                    if set_clauses.is_empty() {
                        successful_rows += 1;
                        continue;
                    }

                    let update_sql = format!(
                        "UPDATE `{clean_db}`.`{clean_tbl}` SET {} WHERE {};",
                        set_clauses.join(", "),
                        where_conditions.join(" AND ")
                    );

                    match execute_query_session(&session, &update_sql, Some(&req.database)).await {
                        Ok(_) => successful_rows += 1,
                        Err(e) => {
                            failed_rows += 1;
                            if errors.len() < 100 {
                                errors.push(ImportErrorDetail {
                                    row_index: row_number,
                                    error_message: e.to_string(),
                                    column: None,
                                    value: None,
                                });
                            }
                        }
                    }
                }
            }

            // Mode 5: Delete matching records
            ImportMode::Delete { .. } => {
                if effective_key_indices.len() == 1 {
                    let (pk_excel_idx, pk_db_col) = effective_key_indices[0];
                    let clean_pk_db = pk_db_col.replace('`', "``");
                    let mut pk_values = Vec::new();

                    for row in chunk {
                        let pk_cell = row.get(pk_excel_idx).unwrap_or(&Data::Empty);
                        let val_sql = legacy_cell_literal(engine, pk_cell);
                        if val_sql != "NULL" {
                            pk_values.push(val_sql);
                        }
                    }

                    if !pk_values.is_empty() {
                        let delete_sql = format!(
                            "DELETE FROM `{clean_db}`.`{clean_tbl}` WHERE `{clean_pk_db}` IN ({});",
                            pk_values.join(", ")
                        );

                        match execute_query_session(&session, &delete_sql, Some(&req.database))
                            .await
                        {
                            Ok(res) => {
                                successful_rows += res.affected_rows as usize;
                            }
                            Err(e) => {
                                failed_rows += chunk_len;
                                if errors.len() < 100 {
                                    errors.push(ImportErrorDetail {
                                        row_index: total_processed + 2,
                                        error_message: e.to_string(),
                                        column: None,
                                        value: None,
                                    });
                                }
                            }
                        }
                    }
                } else {
                    // Composite key delete: WHERE (`k1` = v1 AND `k2` = v2) OR ...
                    let mut tuple_conditions = Vec::new();
                    for row in chunk {
                        let mut conds = Vec::new();
                        for (k_excel_idx, k_db_col) in &effective_key_indices {
                            let pk_cell = row.get(*k_excel_idx).unwrap_or(&Data::Empty);
                            let val_sql = legacy_cell_literal(engine, pk_cell);
                            if val_sql != "NULL" {
                                conds
                                    .push(format!("`{}` = {val_sql}", k_db_col.replace('`', "``")));
                            }
                        }
                        if conds.len() == effective_key_indices.len() {
                            tuple_conditions.push(format!("({})", conds.join(" AND ")));
                        }
                    }

                    if !tuple_conditions.is_empty() {
                        let delete_sql = format!(
                            "DELETE FROM `{clean_db}`.`{clean_tbl}` WHERE {};",
                            tuple_conditions.join(" OR ")
                        );

                        match execute_query_session(&session, &delete_sql, Some(&req.database))
                            .await
                        {
                            Ok(res) => {
                                successful_rows += res.affected_rows as usize;
                            }
                            Err(e) => {
                                failed_rows += chunk_len;
                                if errors.len() < 100 {
                                    errors.push(ImportErrorDetail {
                                        row_index: total_processed + 2,
                                        error_message: e.to_string(),
                                        column: None,
                                        value: None,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }

        total_processed += chunk_len;

        reporter.emit(
            total_processed,
            total_rows_count,
            successful_rows,
            failed_rows,
            crate::tr!(
                "excel.importer._b11",
                total_processed = total_processed,
                total_rows_count = total_rows_count
            ),
        );
        tokio::task::yield_now().await;
    }

    let elapsed = start.elapsed().as_millis() as u64;

    reporter.emit(
        total_processed,
        total_rows_count,
        successful_rows,
        failed_rows,
        crate::tr!("excel.importer.__27"),
    );

    Ok(ImportSummary {
        total_processed,
        successful_rows,
        failed_rows,
        skipped_rows: failed_rows,
        error_count: failed_rows,
        execution_time_ms: elapsed,
        errors,
    })
}

/// Bound parameters allowed in one statement, with a safety margin (#40): MySQL
/// accepts 65,535 placeholders, SQLite at most 32,766 (`SQLITE_MAX_VARIABLE_NUMBER`).
fn max_bound_parameters(engine: crate::db::engine::DbEngine) -> usize {
    match engine {
        crate::db::engine::DbEngine::MySql => 60_000,
        crate::db::engine::DbEngine::Sqlite => 32_000,
        // Values are inlined as literals; keep statements a reasonable size.
        crate::db::engine::DbEngine::Postgres => 10_000,
        // DuckDB converts the values as it reads the literals.
        crate::db::engine::DbEngine::DuckDb => 10_000,
        // Oracle allows 65,535 binds per statement.
        crate::db::engine::DbEngine::Oracle => 30_000,
        // Firebird DSQL inserts one row per statement. Keep each prepared
        // statement to one row; unlike Oracle, Firebird cannot use a bare
        // BEGIN...END wrapper for a batch of INSERT statements.
        crate::db::engine::DbEngine::Firebird => 1,
        // SQL Server RPC allows at most 2,100 parameters per statement.
        crate::db::engine::DbEngine::SqlServer => 2_000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wizard_types_are_mapped_for_firebird() {
        use crate::db::engine::DbEngine;
        assert_eq!(
            crate::db::type_mapping::map_column_type(
                DbEngine::MySql,
                DbEngine::Firebird,
                "tinyint(1)",
                false
            ),
            "BOOLEAN"
        );
        assert_eq!(
            crate::db::type_mapping::map_column_type(
                DbEngine::MySql,
                DbEngine::Firebird,
                "longblob",
                false
            ),
            "BLOB SUB_TYPE BINARY"
        );
        assert_eq!(
            crate::db::type_mapping::map_column_type(
                DbEngine::MySql,
                DbEngine::Firebird,
                "datetime",
                false
            ),
            "TIMESTAMP"
        );
    }

    #[test]
    fn wizard_types_are_spelled_for_postgres() {
        assert_eq!(postgres_import_type("INT"), "INTEGER");
        assert_eq!(postgres_import_type("TINYINT(1)"), "BOOLEAN");
        assert_eq!(postgres_import_type("DOUBLE"), "DOUBLE PRECISION");
        assert_eq!(postgres_import_type("DECIMAL(12,2)"), "NUMERIC(12,2)");
        assert_eq!(postgres_import_type("DATETIME"), "TIMESTAMP");
        assert_eq!(postgres_import_type("varchar(255)"), "VARCHAR(255)");
        assert_eq!(postgres_import_type("BIGINT"), "BIGINT");
    }

    #[test]
    fn sqlite_update_and_delete_use_sqlite_quoting() {
        use crate::db::dialect::SQLITE_DIALECT;
        // #41: MySQL backticks were used for SQLite imports in Update/Delete mode.
        let row = vec![Data::Int(1), Data::String("x".into())];
        let keys = vec![(0usize, "id".to_string())];
        let update_cols = vec![(1usize, "na`me".to_string())];
        let update =
            build_update_query(&SQLITE_DIALECT, "\"t\"", &update_cols, &keys, &row).unwrap();
        assert_eq!(
            update.sql(),
            "UPDATE \"t\" SET \"na`me\" = ? WHERE \"id\" = ?"
        );
        let rows = vec![(2usize, row.as_slice())];
        let delete = build_delete_query(&SQLITE_DIALECT, "\"t\"", &keys, &rows).unwrap();
        assert_eq!(delete.sql(), "DELETE FROM \"t\" WHERE (\"id\" = ?)");
    }

    #[test]
    fn firebird_excel_import_uses_one_insert_per_statement() {
        use crate::db::engine::DbEngine;
        assert_eq!((max_bound_parameters(DbEngine::Firebird) / 12).max(1), 1);
    }

    #[test]
    fn sqlite_batches_stay_under_its_variable_limit() {
        use crate::db::engine::DbEngine;
        // #40: 70 columns x 500 rows = 35,000 variables > 32,766 in SQLite.
        let columns = 70;
        let rows = (max_bound_parameters(DbEngine::Sqlite) / columns).min(500);
        assert!(rows * columns <= 32_766);
        assert_eq!(
            (max_bound_parameters(DbEngine::MySql) / columns).min(500),
            500
        );
    }
    use crate::db::dialect::MYSQL_DIALECT;
    use rust_xlsxwriter::Workbook;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_workbook_path() -> PathBuf {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("pyrostudio-import-{timestamp}.xlsx"))
    }

    #[test]
    fn empty_workbook_preview_has_no_rows_or_headers() {
        let path = temp_workbook_path();
        let mut workbook = Workbook::new();
        workbook.add_worksheet();
        workbook.save(&path).unwrap();

        let preview = preview_excel(path.to_string_lossy().into_owned(), None).unwrap();
        let _ = std::fs::remove_file(path);
        assert_eq!(preview.total_rows, 0);
        assert!(preview.headers.is_empty());
        assert!(preview.preview_rows.is_empty());
    }

    #[test]
    fn preview_counts_ten_thousand_rows_without_copying_them_to_the_ui() {
        let path = temp_workbook_path();
        let mut workbook = Workbook::new();
        let sheet = workbook.add_worksheet();
        sheet.write_string(0, 0, "name").unwrap();
        for row in 1..=10_000 {
            sheet.write_string(row, 0, format!("row-{row}")).unwrap();
        }
        workbook.save(&path).unwrap();

        let preview = preview_excel(path.to_string_lossy().into_owned(), None).unwrap();
        let _ = std::fs::remove_file(path);
        assert_eq!(preview.total_rows, 10_000);
        assert_eq!(preview.preview_rows.len(), 50);
    }

    #[test]
    #[ignore = "performance check; generates 10k, 100k, and 1M-row XLSX fixtures"]
    fn large_excel_reader_datasets_scale_to_one_million_rows() {
        for row_count in [10_000u32, 100_000, 1_000_000] {
            let path = temp_workbook_path();
            let start = Instant::now();
            let mut workbook = Workbook::new();
            let sheet = workbook.add_worksheet_with_constant_memory();
            sheet.write_string(0, 0, "id").unwrap();
            for row in 1..=row_count {
                sheet.write_number(row, 0, row as f64).unwrap();
            }
            workbook.save(&path).unwrap();
            let preview = preview_excel(path.to_string_lossy().into_owned(), None).unwrap();
            eprintln!(
                "{row_count} input rows previewed in {} ms",
                start.elapsed().as_millis()
            );
            let _ = std::fs::remove_file(path);
            assert_eq!(preview.total_rows, row_count as usize);
            assert_eq!(preview.preview_rows.len(), 50);
        }
    }

    #[test]
    fn validates_numeric_types_nulls_and_unicode_values() {
        assert!(!is_incompatible_cell(&Data::Int(42), "INT"));
        assert!(!is_incompatible_cell(&Data::String("2.5".into()), "DOUBLE"));
        assert!(is_incompatible_cell(
            &Data::String("not a number".into()),
            "DECIMAL"
        ));
        assert_eq!(calamine_data_to_json(&Data::Empty), serde_json::Value::Null);
        assert_eq!(cell_key(&Data::String("東京".into())), "東京");
    }

    #[test]
    fn detects_duplicate_headers_and_composite_primary_keys() {
        assert_eq!(
            duplicate_headers(&["id".into(), "name".into(), "ID".into()]),
            vec!["ID"]
        );
        let key_columns = vec![(0, "tenant_id".into()), (1, "record_id".into())];
        let first = [Data::Int(4), Data::String("東京".into())];
        let duplicate = [Data::Int(4), Data::String("東京".into())];
        assert_eq!(
            import_row_key(&first, &key_columns).unwrap(),
            import_row_key(&duplicate, &key_columns).unwrap()
        );
        assert!(import_row_key(&[Data::Empty, Data::Int(2)], &key_columns).is_err());
    }

    #[test]
    fn new_table_type_validation_rejects_sql_fragments() {
        assert!(is_safe_column_type("DECIMAL(10,2)"));
        assert!(is_safe_column_type("BIGINT UNSIGNED"));
        assert!(!is_safe_column_type("INT, injected_column INT"));
        assert!(!is_safe_column_type("VARCHAR(255); DROP TABLE users"));
    }

    #[test]
    fn boolean_cells_normalize_for_boolean_targets() {
        assert_eq!(parse_boolean_cell(&Data::String(" Sí ".into())), Some(true));
        assert_eq!(parse_boolean_cell(&Data::String("0".into())), Some(false));
        assert_eq!(parse_boolean_cell(&Data::Float(1.0)), Some(true));
        assert_eq!(parse_boolean_cell(&Data::String("tal vez".into())), None);
        assert!(is_boolean_target(DbEngine::Firebird, "TINYINT(1)", true));
        assert!(is_boolean_target(DbEngine::Postgres, "TINYINT(1)", true));
        assert!(!is_boolean_target(DbEngine::MySql, "TINYINT(1)", true));
        assert!(is_boolean_target(DbEngine::Firebird, "BOOLEAN", false));

        let mut range = calamine::Range::new((0, 0), (2, 1));
        range.set_value((0, 0), Data::String("name".into()));
        range.set_value((0, 1), Data::String("active".into()));
        range.set_value((1, 0), Data::String("1".into()));
        range.set_value((1, 1), Data::String("1".into()));
        range.set_value((2, 1), Data::String("no".into()));
        let range = normalize_boolean_cells(range, &[1]);
        assert_eq!(range.get((0, 1)), Some(&Data::String("active".into())));
        assert_eq!(range.get((1, 0)), Some(&Data::String("1".into())));
        assert_eq!(range.get((1, 1)), Some(&Data::Bool(true)));
        assert_eq!(range.get((2, 1)), Some(&Data::Bool(false)));
    }

    #[test]
    fn error_details_redact_secret_columns() {
        let mut validation = ImportValidation {
            total_rows: 1,
            invalid_rows: HashSet::new(),
            mapped_columns: Vec::new(),
            boolean_columns: Vec::new(),
            key_columns: Vec::new(),
            errors: Vec::new(),
            error_count: 0,
        };
        record_row_error(
            &mut validation,
            2,
            "api_token",
            &Data::String("do-not-display".into()),
            "invalid".into(),
        );
        assert_eq!(validation.errors[0].value, None);
        assert!(validation.invalid_rows.contains(&2));
    }

    #[test]
    fn extracts_column_name_without_copying_server_echoed_values() {
        assert_eq!(
            database_error_column_from_message(
                "Incorrect integer value 'sensitive' for column 'age' at row 1"
            ),
            Some("age".into())
        );
    }

    #[test]
    fn bounded_batch_query_binds_unicode_instead_of_interpolating_values() {
        let req = ImportRequest {
            file_path: String::new(),
            sheet_name: None,
            database: "app".into(),
            table: "users".into(),
            mappings: Vec::new(),
            mode: ImportMode::Append,
            batch_size: Some(500),
            new_table_config: None,
            error_strategy: ImportErrorStrategy::Strict,
            dry_run: false,
            truncate_before_import: false,
        };
        let data = [Data::String("東京".into())];
        let rows = [(2, data.as_slice())];
        let query = build_insert_query(
            &MYSQL_DIALECT,
            &req,
            "`app`.`users`",
            &[(0, "display_name".into())],
            &[],
            &rows,
        )
        .unwrap();
        assert!(query.sql().contains("?"));
        assert!(!query.sql().contains("東京"));
    }

    #[test]
    fn batch_insert_separates_each_bound_column_once() {
        let req = ImportRequest {
            file_path: String::new(),
            sheet_name: None,
            database: "app".into(),
            table: "users".into(),
            mappings: Vec::new(),
            mode: ImportMode::Append,
            batch_size: Some(500),
            new_table_config: None,
            error_strategy: ImportErrorStrategy::Strict,
            dry_run: false,
            truncate_before_import: false,
        };
        let first = [Data::Int(1), Data::String("a".into()), Data::Empty];
        let second = [Data::Int(2), Data::String("b".into()), Data::Bool(true)];
        let rows = [(2, first.as_slice()), (3, second.as_slice())];
        let columns = [(0, "id".into()), (1, "name".into()), (2, "active".into())];
        let query = build_insert_query(&MYSQL_DIALECT, &req, "`app`.`users`", &columns, &[], &rows)
            .unwrap();
        assert!(query.sql().ends_with("VALUES (?, ?, ?), (?, ?, ?)"));
    }

    #[test]
    fn sqlite_dialect_builds_insert_or_ignore_and_upsert() {
        use crate::db::dialect::SQLITE_DIALECT;

        let mut req = ImportRequest {
            file_path: String::new(),
            sheet_name: None,
            database: "main".into(),
            table: "users".into(),
            mappings: Vec::new(),
            mode: ImportMode::AppendWithoutUpdate,
            batch_size: Some(500),
            new_table_config: None,
            error_strategy: ImportErrorStrategy::Strict,
            dry_run: false,
            truncate_before_import: false,
        };
        let data = [Data::Int(1), Data::String("Alice".into())];
        let rows = [(2, data.as_slice())];
        let columns = [(0, "id".into()), (1, "name".into())];

        let keys = [(0, "id".into())];
        let ignore_query =
            build_insert_query(&SQLITE_DIALECT, &req, "\"users\"", &columns, &keys, &rows).unwrap();
        assert!(ignore_query
            .sql()
            .starts_with("INSERT OR IGNORE INTO \"users\" (\"id\", \"name\") VALUES (?, ?)"));

        req.mode = ImportMode::AppendUpdate {
            primary_key_db: Some("id".into()),
            primary_key_excel: Some("id".into()),
        };
        let upsert_query =
            build_insert_query(&SQLITE_DIALECT, &req, "\"users\"", &columns, &keys, &rows).unwrap();
        assert!(upsert_query
            .sql()
            .contains("ON CONFLICT (\"id\") DO UPDATE SET \"name\" = excluded.\"name\""));
    }

    #[test]
    fn tunnel_import_literals_follow_the_engine() {
        let text = Data::String(" C:\\temp\\O'Neil ñ ".into());
        assert_eq!(
            legacy_cell_literal(DbEngine::SqlServer, &text),
            "N'C:\\temp\\O''Neil ñ'"
        );
        assert_eq!(
            legacy_cell_literal(DbEngine::Postgres, &text),
            "'C:\\temp\\O''Neil ñ'"
        );
        assert_eq!(
            legacy_cell_literal(DbEngine::MySql, &text),
            "'C:\\\\temp\\\\O''Neil ñ'"
        );
        assert_eq!(
            legacy_cell_literal(DbEngine::Firebird, &Data::Bool(true)),
            "TRUE"
        );
        assert_eq!(
            legacy_cell_literal(DbEngine::SqlServer, &Data::Bool(true)),
            "1"
        );
        assert_eq!(
            legacy_cell_literal(DbEngine::SqlServer, &Data::Empty),
            "NULL"
        );
    }

    fn sqlserver_request(mode: ImportMode) -> ImportRequest {
        ImportRequest {
            file_path: String::new(),
            sheet_name: None,
            database: "dbo".into(),
            table: "pyro_import_identity".into(),
            mappings: Vec::new(),
            mode,
            batch_size: Some(500),
            new_table_config: None,
            error_strategy: ImportErrorStrategy::Strict,
            dry_run: false,
            truncate_before_import: false,
        }
    }

    #[test]
    fn sqlserver_keyed_import_uses_merge_with_identity_insert() {
        use crate::db::dialect::SQLSERVER_DIALECT;

        let req = sqlserver_request(ImportMode::AppendUpdate {
            primary_key_db: Some("id".into()),
            primary_key_excel: Some("id".into()),
        });
        let data = [Data::Int(5), Data::String("Ana".into())];
        let rows = [(2, data.as_slice())];
        let columns = [(0, "id".into()), (1, "name".into())];
        let keys = [(0, "id".into())];
        let query = build_insert_query(
            &SQLSERVER_DIALECT,
            &req,
            "[dbo].[t]",
            &columns,
            &keys,
            &rows,
        )
        .unwrap();
        let sql = query.sql();
        assert!(sql.contains("SET IDENTITY_INSERT [dbo].[t] ON"));
        assert!(sql.contains(
            "MERGE INTO [dbo].[t] PYRO_TARGET USING (SELECT 1 AS pyro_one) AS PYRO_SOURCE ON (PYRO_TARGET.[id] = ?)"
        ));
        assert!(sql.contains("WHEN MATCHED THEN UPDATE SET PYRO_TARGET.[name] = ?"));
        assert!(sql.contains("WHEN NOT MATCHED THEN INSERT ([id], [name]) VALUES (?, ?);"));
        assert_eq!(query.params().len(), 4);
    }

    /// Runs the import statements against a live SQL Server (see
    /// `db::sqlserver::tests` for the environment variables).
    #[tokio::test]
    #[ignore = "Requires live SQL Server (set PYRO_TEST_MSSQL_HOST)"]
    async fn sqlserver_import_statements_accept_identity_values() {
        use crate::db::backend::DatabaseBackend;
        use crate::db::dialect::SQLSERVER_DIALECT;
        let Ok(host) = std::env::var("PYRO_TEST_MSSQL_HOST") else {
            return;
        };
        let cfg = crate::db::models::ConnectionConfig {
            engine: DbEngine::SqlServer,
            file_path: None,
            host,
            port: crate::db::sqlserver::connect::DEFAULT_PORT,
            user: std::env::var("PYRO_TEST_MSSQL_USER").unwrap_or_else(|_| "sa".into()),
            password: std::env::var("PYRO_TEST_MSSQL_PASS").ok(),
            credential_id: None,
            database: Some(std::env::var("PYRO_TEST_MSSQL_DB").unwrap_or_else(|_| "master".into())),
            tunnel: None,
            tls: None,
            ssh_tunnel: None,
            saved_connection_id: None,
            saved_connection_name: None,
            environment: None,
            read_only: false,
            role: None,
            legacy_charset: None,
        };
        let (backend, _) = crate::db::sqlserver::connect::open_backend(&cfg)
            .await
            .expect("connect");
        backend
            .execute_query(
                "IF OBJECT_ID(N'dbo.pyro_import_identity') IS NOT NULL DROP TABLE dbo.pyro_import_identity; \
                 CREATE TABLE dbo.pyro_import_identity (id int IDENTITY(1,1) PRIMARY KEY, name nvarchar(20) NOT NULL)",
                None,
            )
            .await
            .expect("create");
        let table = "[dbo].[pyro_import_identity]";
        let columns = [(0, "id".into()), (1, "name".into())];
        let keys = [(0, "id".into())];
        let first = [Data::Int(5), Data::String("Ana ñ".into())];
        let second = [Data::Int(9), Data::String("Luis".into())];

        let append = sqlserver_request(ImportMode::Append);
        let rows = [(2, first.as_slice()), (3, second.as_slice())];
        let query =
            build_insert_query(&SQLSERVER_DIALECT, &append, table, &columns, &keys, &rows).unwrap();
        assert_eq!(backend.execute_params(&query).await.expect("append"), 2);

        // A failed statement leaves IDENTITY_INSERT off.
        assert!(backend.execute_params(&query).await.is_err());
        backend
            .execute_query(
                "INSERT INTO dbo.pyro_import_identity (name) VALUES (N'auto')",
                None,
            )
            .await
            .expect("insert without id after a failed import");

        let update = sqlserver_request(ImportMode::AppendUpdate {
            primary_key_db: Some("id".into()),
            primary_key_excel: Some("id".into()),
        });
        let changed = [Data::Int(5), Data::String("Ana María".into())];
        let rows = [(2, changed.as_slice())];
        let query =
            build_insert_query(&SQLSERVER_DIALECT, &update, table, &columns, &keys, &rows).unwrap();
        assert_eq!(
            backend.execute_params(&query).await.expect("merge update"),
            1
        );
        let new_row = [Data::Int(40), Data::String("Nuevo".into())];
        let rows = [(2, new_row.as_slice())];
        let query =
            build_insert_query(&SQLSERVER_DIALECT, &update, table, &columns, &keys, &rows).unwrap();
        assert_eq!(
            backend.execute_params(&query).await.expect("merge insert"),
            1
        );

        let ignore = sqlserver_request(ImportMode::AppendWithoutUpdate);
        let duplicate = [Data::Int(9), Data::String("Otro".into())];
        let rows = [(2, duplicate.as_slice())];
        let query =
            build_insert_query(&SQLSERVER_DIALECT, &ignore, table, &columns, &keys, &rows).unwrap();
        assert_eq!(
            backend.execute_params(&query).await.expect("merge ignore"),
            0
        );

        let res = backend
            .execute_query(
                "SELECT COUNT(*), MAX(CASE WHEN id = 5 THEN name END), MAX(CASE WHEN id = 9 THEN name END) \
                 FROM dbo.pyro_import_identity",
                None,
            )
            .await
            .expect("check");
        assert_eq!(res.rows[0][0], 4);
        assert_eq!(res.rows[0][1], "Ana María");
        assert_eq!(res.rows[0][2], "Luis");
        backend
            .execute_query("DROP TABLE dbo.pyro_import_identity", None)
            .await
            .expect("drop");
        backend.close().await;
    }

    #[test]
    fn should_clear_table_handles_truncate_flag_and_copy_mode() {
        let mut req = ImportRequest {
            file_path: String::new(),
            sheet_name: None,
            database: "app".into(),
            table: "users".into(),
            mappings: Vec::new(),
            mode: ImportMode::Append,
            batch_size: Some(500),
            new_table_config: None,
            error_strategy: ImportErrorStrategy::Tolerant,
            dry_run: false,
            truncate_before_import: false,
        };
        assert!(!should_clear_table(&req));

        req.truncate_before_import = true;
        assert!(should_clear_table(&req));

        req.truncate_before_import = false;
        req.mode = ImportMode::Copy;
        assert!(should_clear_table(&req));

        req.new_table_config = Some(super::super::models::NewTableConfig {
            table_name: "new_users".into(),
            engine: None,
            collation: None,
            columns: Vec::new(),
        });
        assert!(!should_clear_table(&req));
    }
}
