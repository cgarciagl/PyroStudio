mod csv_export;
pub mod exporter;
pub mod importer;
pub mod models;
pub mod source;

use crate::db::DbState;
pub use models::*;

use crate::db::backend::{json_export_cell, RowStream, RowStreamItem};
use tauri::{AppHandle, State};

#[tauri::command]
pub async fn pick_excel_file(
    dialog_title: Option<String>,
    title: Option<String>,
) -> Result<Option<String>, String> {
    let custom_title = dialog_title
        .or(title)
        .unwrap_or_else(|| crate::tr!("excel.__1"));

    let file = rfd::AsyncFileDialog::new()
        .add_filter(
            &crate::tr!("excel._b1"),
            &[
                "xlsx", "xls", "csv", "tsv", "txt", "json", "jsonl", "ndjson",
            ],
        )
        .add_filter("Excel (*.xlsx, *.xls)", &["xlsx", "xls"])
        .add_filter("CSV / TSV (*.csv, *.tsv, *.txt)", &["csv", "tsv", "txt"])
        .add_filter("JSON (*.json, *.jsonl)", &["json", "jsonl", "ndjson"])
        .set_title(&custom_title)
        .pick_file()
        .await;

    Ok(file.map(|f| crate::file_grants::grant(f.path())))
}

#[tauri::command]
pub async fn save_excel_dialog(
    default_name: Option<String>,
    default_filename: Option<String>,
) -> Result<Option<String>, String> {
    let raw_name = default_name
        .or(default_filename)
        .unwrap_or_else(|| "export.xlsx".to_string());

    let file_name = if raw_name.trim().is_empty() {
        "export.xlsx".to_string()
    } else {
        raw_name
    };

    let file = rfd::AsyncFileDialog::new()
        .add_filter("Excel Spreadsheet (*.xlsx)", &["xlsx"])
        .add_filter("CSV (*.csv)", &["csv"])
        .add_filter("CSV comprimido (*.csv.gz)", &["gz"])
        .set_file_name(&file_name)
        .set_title(&crate::tr!("excel._b2"))
        .save_file()
        .await;

    Ok(file.map(|f| crate::file_grants::grant(f.path())))
}

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub static CANCEL_EXCEL_OPERATION: AtomicBool = AtomicBool::new(false);
pub static EXCEL_OP_START_MILLIS: AtomicU64 = AtomicU64::new(0);

#[tauri::command]
pub fn cancel_excel_operation() -> Result<bool, String> {
    CANCEL_EXCEL_OPERATION.store(true, Ordering::Relaxed);
    Ok(true)
}

#[tauri::command]
pub async fn preview_excel_file(
    file_path: String,
    sheet_name: Option<String>,
) -> Result<ExcelPreviewData, String> {
    crate::file_grants::require(&file_path)?;
    tokio::task::spawn_blocking(move || importer::preview_excel(file_path, sheet_name))
        .await
        .map_err(|error| crate::tr!("common.excel_importer___52", error = error))?
}

#[tauri::command]
pub async fn import_excel_file(
    app: AppHandle,
    req: ImportRequest,
    on_progress: tauri::ipc::Channel<ImportProgressEvent>,
    state: State<'_, DbState>,
) -> Result<ImportSummary, String> {
    CANCEL_EXCEL_OPERATION.store(false, Ordering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    EXCEL_OP_START_MILLIS.store(now, Ordering::Relaxed);
    crate::file_grants::require(&req.file_path)?;
    let result = importer::import_excel(req, &state, Some(&app), Some(&on_progress)).await;
    log_outcome("Importación", result.as_ref().map(|s| s.successful_rows));
    result
}

#[tauri::command]
pub async fn export_excel_file(
    app: AppHandle,
    req: ExportRequest,
    on_progress: tauri::ipc::Channel<ExportProgressEvent>,
    state: State<'_, DbState>,
) -> Result<ExportSummary, String> {
    CANCEL_EXCEL_OPERATION.store(false, Ordering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    EXCEL_OP_START_MILLIS.store(now, Ordering::Relaxed);
    if let Some(path) = &req.file_path {
        crate::file_grants::require(path)?;
    }
    let result = exporter::export_to_excel(req, &state, Some(&app), Some(&on_progress)).await;
    log_outcome("Exportación", result.as_ref().map(|s| s.total_rows));
    result
}

/// One log line per import/export: rows on success, the error otherwise.
fn log_outcome(operation: &str, result: Result<usize, &String>) {
    match result {
        Ok(rows) => tracing::info!(rows, "{operation} terminada"),
        Err(error) => tracing::warn!("{operation} fallida: {error}"),
    }
}

/// Rows the interface can hand over: a pivot table with all its subtotals.
const MAX_DATASET_ROWS: usize = 150_000;

fn dataset_stream(columns: Vec<String>, rows: Vec<Vec<serde_json::Value>>) -> RowStream {
    let header = std::iter::once(Ok(RowStreamItem::Columns(columns)));
    let rows = rows.into_iter().map(|row| {
        Ok(RowStreamItem::Row(
            row.iter().map(json_export_cell).collect(),
        ))
    });
    futures_util::StreamExt::boxed(futures_util::stream::iter(header.chain(rows)))
}

/// Saves a table made by the interface as Excel or, by its extension, CSV.
#[tauri::command]
pub async fn export_dataset_file(
    columns: Vec<String>,
    rows: Vec<Vec<serde_json::Value>>,
    file_path: String,
) -> Result<ExportSummary, String> {
    if rows.len() > MAX_DATASET_ROWS {
        return Err(crate::tr!("excel.__3", limit = MAX_DATASET_ROWS));
    }
    if columns.len() > 16_384 {
        return Err(crate::tr!("excel.__4").into());
    }
    crate::file_grants::require(&file_path)?;
    let start = std::time::Instant::now();
    if let Some(gzip) = exporter::csv_target(file_path.as_ref()) {
        CANCEL_EXCEL_OPERATION.store(false, Ordering::Relaxed);
        let stream = dataset_stream(columns, rows);
        return csv_export::export_csv(stream, file_path.as_ref(), gzip, None, None, start).await;
    }
    tokio::task::spawn_blocking(move || {
        exporter::export_dataset_to_excel(columns, rows, file_path, start)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_table_of_the_interface_is_saved_as_csv() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tabla.csv");
        let rows = vec![vec!["a, b".into(), 1.5.into(), serde_json::Value::Null]];
        let stream = dataset_stream(vec!["x".into(), "y".into(), "z".into()], rows);
        csv_export::export_csv(stream, &path, false, None, None, std::time::Instant::now())
            .await
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.trim_start_matches('\u{feff}'),
            "x,y,z\r\n\"a, b\",1.5,\r\n"
        );
    }
}
