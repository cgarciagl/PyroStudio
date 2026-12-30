//! Commands of "Local analysis". Paths only come from the native dialogs.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;

use super::files::FILE_EXTENSIONS;
use super::{connection_key, AnalysisState, Incoming, LocalAnalysis, Origin, SourceKind};
use crate::db::backend::DatabaseBackend;
use crate::db::models::QueryExecutionResult;
use crate::db::service::get_session;
use crate::db::state::ActiveSession;
use crate::db::DbState;
use crate::excel::exporter::open_rows;
use crate::excel::ExportRequest;

type Analysis<'a> = State<'a, Arc<LocalAnalysis>>;

/// What to bring from the open connection.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRequest {
    pub name: String,
    pub database: String,
    pub table: Option<String>,
    /// Columns of the table; all of them when empty.
    #[serde(default)]
    pub columns: Vec<String>,
    /// `WHERE` condition for the rows of the table.
    #[serde(default)]
    pub filter: Option<String>,
    pub query: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportProgress {
    pub rows: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportSummary {
    pub name: String,
    pub state: AnalysisState,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnalysisExport {
    pub path: String,
    pub rows: u64,
}

/// Runs blocking work of the analysis away from the interface.
async fn blocking<T: Send + 'static>(
    analysis: &Arc<LocalAnalysis>,
    work: impl FnOnce(&LocalAnalysis) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let analysis = Arc::clone(analysis);
    tokio::task::spawn_blocking(move || work(&analysis))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn local_analysis_state(analysis: Analysis<'_>) -> Result<AnalysisState, String> {
    blocking(&analysis, LocalAnalysis::state).await
}

#[tauri::command]
pub async fn pick_analysis_files_dialog() -> Result<Vec<String>, String> {
    let files = rfd::AsyncFileDialog::new()
        .add_filter(crate::tr!("localAnalysis.dataFiles"), &FILE_EXTENSIONS)
        .set_title(crate::tr!("localAnalysis.pickFiles"))
        .pick_files()
        .await
        .unwrap_or_default();
    Ok(files
        .iter()
        .map(|file| crate::file_grants::grant(file.path()))
        .collect())
}

#[tauri::command]
pub async fn local_analysis_add_files(
    paths: Vec<String>,
    as_text: bool,
    analysis: Analysis<'_>,
) -> Result<AnalysisState, String> {
    for path in &paths {
        crate::file_grants::require(path)?;
    }
    blocking(&analysis, move |analysis| {
        let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        analysis.add_files(&paths, as_text)?;
        analysis.state()
    })
    .await
}

fn origin_of(request: &ImportRequest, session: &ActiveSession) -> Origin {
    let config = &session.config;
    let text = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Origin {
        kind: if request.table.is_some() {
            SourceKind::Table
        } else {
            SourceKind::Query
        },
        taken_at: chrono::Utc::now().timestamp_millis(),
        rows: None,
        file: None,
        as_text: false,
        connection: Some(
            text(&config.saved_connection_name)
                .unwrap_or_else(|| config.engine.display_name().to_string()),
        ),
        connection_key: Some(connection_key(config)),
        engine: Some(config.engine),
        database: text(&Some(request.database.clone())),
        table: request.table.clone(),
        query: text(&request.query),
        columns: request.columns.clone(),
        filter: text(&request.filter),
        zero_dates: Vec::new(),
    }
}

/// Starts reading what the request asks for.
pub(super) async fn incoming(
    request: &ImportRequest,
    session: &ActiveSession,
) -> Result<Incoming, String> {
    let filter = request
        .filter
        .as_deref()
        .map(|f| f.trim().trim_end_matches(';').trim())
        .filter(|f| !f.is_empty());
    let engine = session.backend.engine();
    // A whole table is read by its key, in blocks that survive a dropped connection.
    let query = match &request.table {
        Some(table) if filter.is_some() || !request.columns.is_empty() => {
            let dialect = engine.dialect();
            let database = Some(request.database.trim()).filter(|name| !name.is_empty());
            let columns = if request.columns.is_empty() {
                "*".to_string()
            } else {
                request
                    .columns
                    .iter()
                    .map(|name| dialect.quote_identifier(name))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| error.to_string())?
                    .join(", ")
            };
            let table = dialect
                .qualify_table(database, table)
                .map_err(|error| error.to_string())?;
            let condition = filter.map_or_else(String::new, |f| format!(" WHERE {f}"));
            Some(format!("SELECT {columns} FROM {table}{condition}"))
        }
        Some(_) => None,
        None => request.query.clone(),
    };
    let export = ExportRequest {
        database: request.database.clone(),
        table: request
            .table
            .clone()
            .unwrap_or_else(|| request.name.clone()),
        file_path: None,
        query,
        csv_part_rows: None,
        masking: None,
    };
    let declared = match &request.table {
        Some(table) => declared_types(session, &request.database, table).await?,
        None => Vec::new(),
    };
    // Shared with the exports: a cancelled one must not stop this.
    crate::excel::CANCEL_EXCEL_OPERATION.store(false, std::sync::atomic::Ordering::Relaxed);
    let (rows, _) = open_rows(&export, session).await?;
    Ok(Incoming {
        rows,
        engine,
        declared,
    })
}

/// Name and declared type of every column of a table.
pub async fn declared_types(
    session: &ActiveSession,
    database: &str,
    table: &str,
) -> Result<Vec<(String, String)>, String> {
    let columns = crate::db::table::get_table_columns(&session.backend, database, table)
        .await
        .map_err(|error| error.to_string())?;
    Ok(columns
        .into_iter()
        .map(|column| {
            let declared = if column.column_type.is_empty() {
                column.data_type
            } else {
                column.column_type
            };
            (column.name, declared)
        })
        .collect())
}

async fn bring(
    request: ImportRequest,
    replace: bool,
    on_progress: tauri::ipc::Channel<ImportProgress>,
    analysis: &Arc<LocalAnalysis>,
    state: &DbState,
) -> Result<ImportSummary, String> {
    let session = get_session(state).await.map_err(|e| e.to_string())?;
    let origin = origin_of(&request, &session);
    // Some engines do not answer until the query has run: it can be cancelled too.
    analysis.expect_work();
    let incoming = tokio::select! {
        incoming = incoming(&request, &session) => incoming?,
        () = analysis.cancellation.requested() => {
            return Err(crate::tr!("localAnalysis.cancelled"));
        }
    };
    let runtime = tokio::runtime::Handle::current();
    blocking(analysis, move |analysis| {
        let name = analysis.import(
            &request.name,
            replace,
            incoming,
            origin,
            &runtime,
            &|rows| {
                let _ = on_progress.send(ImportProgress { rows });
            },
        )?;
        Ok(ImportSummary {
            name,
            state: analysis.state()?,
        })
    })
    .await
}

#[tauri::command]
pub async fn local_analysis_import(
    request: ImportRequest,
    on_progress: tauri::ipc::Channel<ImportProgress>,
    analysis: Analysis<'_>,
    state: State<'_, DbState>,
) -> Result<ImportSummary, String> {
    bring(request, false, on_progress, &analysis, &state).await
}

/// Brings a table or query again, from the connection it came from.
#[tauri::command]
pub async fn local_analysis_refresh(
    name: String,
    on_progress: tauri::ipc::Channel<ImportProgress>,
    analysis: Analysis<'_>,
    state: State<'_, DbState>,
) -> Result<ImportSummary, String> {
    let origin = {
        let name = name.clone();
        blocking(&analysis, move |analysis| analysis.origin(&name)).await?
    }
    .ok_or_else(|| crate::tr!("localAnalysis.noOrigin"))?;
    let label = origin.connection.clone().unwrap_or_default();
    let session = get_session(&state)
        .await
        .map_err(|_| crate::tr!("localAnalysis.connectFirst", connection = label))?;
    if origin.connection_key.as_deref() != Some(connection_key(&session.config).as_str()) {
        return Err(crate::tr!("localAnalysis.connectFirst", connection = label));
    }
    let request = ImportRequest {
        name,
        database: origin.database.unwrap_or_default(),
        table: origin.table,
        columns: origin.columns,
        filter: origin.filter,
        query: origin.query,
    };
    bring(request, true, on_progress, &analysis, &state).await
}

/// Reads a file again; `path` is the one the user picked if it had to be found.
#[tauri::command]
pub async fn local_analysis_refresh_file(
    name: String,
    path: String,
    analysis: Analysis<'_>,
) -> Result<AnalysisState, String> {
    crate::file_grants::require(&path)?;
    blocking(&analysis, move |analysis| {
        analysis.refresh_file(&name, Path::new(&path))?;
        analysis.state()
    })
    .await
}

/// Whether a file can be read without asking for it again.
#[tauri::command]
pub fn local_analysis_can_read(path: String) -> bool {
    crate::file_grants::require(&path).is_ok() && Path::new(&path).is_file()
}

#[tauri::command]
pub async fn local_analysis_remove(
    name: String,
    analysis: Analysis<'_>,
) -> Result<AnalysisState, String> {
    blocking(&analysis, move |analysis| {
        analysis.remove(&name)?;
        analysis.state()
    })
    .await
}

#[tauri::command]
pub async fn local_analysis_query(
    sql: String,
    analysis: Analysis<'_>,
) -> Result<QueryExecutionResult, String> {
    blocking(&analysis, move |analysis| analysis.query(&sql)).await
}

#[tauri::command]
pub fn local_analysis_cancel(analysis: Analysis<'_>) {
    analysis.cancellation.request();
}

#[tauri::command]
pub async fn save_analysis_dialog(default_name: String) -> Result<Option<String>, String> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter(crate::tr!("localAnalysis.copyFile"), &["duckdb"])
        .set_file_name(default_name)
        .set_title(crate::tr!("localAnalysis.saveCopy"))
        .save_file()
        .await;
    Ok(file.map(|file| crate::file_grants::grant(file.path())))
}

#[tauri::command]
pub async fn local_analysis_save(
    path: String,
    analysis: Analysis<'_>,
) -> Result<AnalysisState, String> {
    crate::file_grants::require(&path)?;
    blocking(&analysis, move |analysis| {
        analysis.save(Path::new(&path))?;
        analysis.state()
    })
    .await
}

#[tauri::command]
pub async fn open_analysis_dialog() -> Result<Option<String>, String> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter(
            crate::tr!("localAnalysis.copyFile"),
            &["duckdb", "ddb", "db"],
        )
        .set_title(crate::tr!("localAnalysis.openCopy"))
        .pick_file()
        .await;
    Ok(file.map(|file| crate::file_grants::grant(file.path())))
}

#[tauri::command]
pub async fn local_analysis_open(
    path: String,
    analysis: Analysis<'_>,
) -> Result<AnalysisState, String> {
    crate::file_grants::require(&path)?;
    blocking(&analysis, move |analysis| {
        analysis.open_copy(Path::new(&path))?;
        analysis.state()
    })
    .await
}

#[tauri::command]
pub async fn local_analysis_close(analysis: Analysis<'_>) -> Result<AnalysisState, String> {
    blocking(&analysis, |analysis| {
        analysis.close()?;
        analysis.state()
    })
    .await
}

#[tauri::command]
pub async fn save_analysis_export_dialog(default_name: String) -> Result<Option<String>, String> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter("Parquet (*.parquet)", &["parquet"])
        .add_filter("CSV (*.csv)", &["csv"])
        .set_file_name(default_name)
        .set_title(crate::tr!("localAnalysis.exportResult"))
        .save_file()
        .await;
    Ok(file.map(|file| crate::file_grants::grant(file.path())))
}

/// The dialog of Linux does not add the extension: Parquet is the first choice.
/// It did not ask about replacing that other name either, so it must be free.
pub(super) fn with_extension(path: &Path) -> PathBuf {
    if path.extension().is_some() {
        return path.to_path_buf();
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    (1..)
        .map(|number| match number {
            1 => format!("{name}.parquet"),
            _ => format!("{name} ({number}).parquet"),
        })
        .map(|name| path.with_file_name(name))
        .find(|candidate| !candidate.exists())
        .unwrap_or_else(|| path.to_path_buf())
}

#[tauri::command]
pub async fn local_analysis_export(
    sql: String,
    path: String,
    analysis: Analysis<'_>,
) -> Result<AnalysisExport, String> {
    crate::file_grants::require(&path)?;
    blocking(&analysis, move |analysis| {
        let target = with_extension(Path::new(&path));
        let rows = analysis.export(&sql, &target)?;
        Ok(AnalysisExport {
            path: target.to_string_lossy().to_string(),
            rows,
        })
    })
    .await
}
