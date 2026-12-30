//! "Open in Python": a Jupyter notebook that loads a table or a query result into
//! pandas, from a CSV written next to it or live through the HTTP tunnel.
//!
//! The notebook never holds a password or a token: the live one asks for them, or
//! takes them from the environment variables `tunnel_db` already uses.

use crate::db::engine::DbEngine;
use crate::db::models::{ColumnMetadata, ConnectionConfig};
use crate::db::profile::{sample, stats::DeclaredKind};
use crate::db::{service, DbState};
use crate::excel::{ExportProgressEvent, ExportRequest, ExportSummary};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};

const TUNNEL_CLIENT: &str = "git+https://github.com/cgarciagl/Tunel-For-Python.git";
const MAX_NAME_CHARS: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotebookSource {
    /// CSV written next to the notebook.
    File,
    /// `tunnel_db` runs the query each time.
    Tunnel,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookRequest {
    pub source: NotebookSource,
    pub database: String,
    /// Name of the table, or title of the query: names the files.
    pub name: String,
    pub table: Option<String>,
    pub query: Option<String>,
    /// Columns whose values were seen to be dates (SQLite keeps them as text).
    #[serde(default)]
    pub date_columns: Vec<String>,
    /// Columns whose values were seen to be text, for query results.
    #[serde(default)]
    pub text_columns: Vec<String>,
    /// Adds a first look at the data: summary, missing values and charts.
    #[serde(default)]
    pub with_analysis: bool,
    #[serde(default)]
    pub masking: Option<crate::db::masking::MaskingRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CellKind {
    Markdown,
    Code,
}

#[derive(Debug, Clone, Serialize)]
pub struct NotebookCell {
    pub kind: CellKind,
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct NotebookPreview {
    pub file_name: String,
    pub cells: Vec<NotebookCell>,
    /// Why the live source cannot be used, when that is the case.
    pub live_unavailable: Option<LiveUnavailable>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveUnavailable {
    /// The connection does not use the HTTP tunnel.
    NotATunnel,
    /// The web server asks for its own user, which `tunnel_db` does not send.
    HttpAuthentication,
}

#[derive(Debug, Clone, Serialize)]
pub struct NotebookSummary {
    pub notebook_path: String,
    pub data: Option<ExportSummary>,
}

struct NotebookContext {
    columns: Vec<ColumnMetadata>,
    key: Vec<String>,
    config: ConnectionConfig,
}

#[tauri::command]
pub async fn preview_notebook(
    request: NotebookRequest,
    state: State<'_, DbState>,
) -> Result<NotebookPreview, String> {
    let context = context(&request, &state).await?;
    let stem = file_stem(&request.name);
    Ok(NotebookPreview {
        file_name: format!("{stem}.ipynb"),
        cells: cells(&request, &context, &format!("{stem}.csv.gz"))?,
        live_unavailable: live_unavailable(&context.config),
    })
}

#[tauri::command]
pub async fn pick_notebook_folder() -> Result<Option<String>, String> {
    let folder = rfd::AsyncFileDialog::new()
        .set_title(crate::tr!("notebook.pickFolder"))
        .pick_folder()
        .await;
    Ok(folder.map(|f| crate::file_grants::grant(f.path())))
}

/// Writes the notebook (and its data) in a folder chosen with
/// [`pick_notebook_folder`]. Existing files are never overwritten.
#[tauri::command]
pub async fn create_notebook(
    app: AppHandle,
    request: NotebookRequest,
    folder: String,
    on_progress: tauri::ipc::Channel<ExportProgressEvent>,
    state: State<'_, DbState>,
) -> Result<NotebookSummary, String> {
    crate::file_grants::require(&folder)?;
    write_notebook(
        &request,
        Path::new(&folder),
        &state,
        Some(&app),
        Some(&on_progress),
    )
    .await
}

async fn write_notebook(
    request: &NotebookRequest,
    folder: &Path,
    state: &DbState,
    app: Option<&AppHandle>,
    on_progress: Option<&tauri::ipc::Channel<ExportProgressEvent>>,
) -> Result<NotebookSummary, String> {
    let context = context(request, state).await?;
    let (notebook_path, data_path) = free_paths(folder, &file_stem(&request.name));
    let data_name = data_path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let document = document(&cells(request, &context, &data_name)?);

    let data = match request.source {
        NotebookSource::Tunnel => None,
        NotebookSource::File => {
            crate::excel::CANCEL_EXCEL_OPERATION.store(false, std::sync::atomic::Ordering::Relaxed);
            let export = ExportRequest {
                database: request.database.clone(),
                // For a query it only names the masking rules.
                table: request
                    .table
                    .clone()
                    .unwrap_or_else(|| request.name.clone()),
                file_path: Some(data_path.to_string_lossy().to_string()),
                query: request.query.clone(),
                csv_part_rows: None,
                masking: request.masking.clone(),
            };
            match crate::excel::exporter::export_to_excel(export, state, app, on_progress).await {
                Ok(summary) => Some(summary),
                Err(error) => {
                    // Cancelled or failed: half of the data is of no use.
                    let _ = std::fs::remove_file(&data_path);
                    return Err(error);
                }
            }
        }
    };
    let text = serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?;
    std::fs::write(&notebook_path, text + "\n")
        .map_err(|error| crate::tr!("notebook.writeError", error = error))?;
    Ok(NotebookSummary {
        notebook_path: notebook_path.to_string_lossy().to_string(),
        data,
    })
}

async fn context(request: &NotebookRequest, state: &DbState) -> Result<NotebookContext, String> {
    let session = service::get_session(state)
        .await
        .map_err(|e| e.to_string())?;
    let (columns, key) = match &request.table {
        Some(table) => {
            let columns =
                crate::db::table::get_table_columns(&session.backend, &request.database, table)
                    .await
                    .map_err(|e| e.to_string())?;
            let key =
                crate::db::table::get_table_primary_key(&session.backend, &request.database, table)
                    .await
                    .map(|key| key.columns)
                    .unwrap_or_default();
            (columns, key)
        }
        None => (Vec::new(), Vec::new()),
    };
    Ok(NotebookContext {
        columns,
        key,
        config: session.config.clone(),
    })
}

fn live_unavailable(config: &ConnectionConfig) -> Option<LiveUnavailable> {
    let Some(tunnel) = config.tunnel.as_ref().filter(|t| t.enabled) else {
        return Some(LiveUnavailable::NotATunnel);
    };
    let user = tunnel.http_user.as_deref().unwrap_or("").trim();
    let host = tunnel.url.split("://").nth(1).unwrap_or(&tunnel.url);
    let in_url = host.split('/').next().is_some_and(|h| h.contains('@'));
    (!user.is_empty() || in_url).then_some(LiveUnavailable::HttpAuthentication)
}

/// File name without characters that some system rejects.
fn file_stem(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(MAX_NAME_CHARS)
        .collect();
    let clean = clean.trim_matches('_');
    if clean.is_empty() {
        crate::tr!("notebook.defaultName")
    } else {
        clean.to_string()
    }
}

/// `pedidos.ipynb` and `pedidos.csv.gz`, or `pedidos_2.…` when either exists.
fn free_paths(folder: &Path, stem: &str) -> (PathBuf, PathBuf) {
    let mut number = 1;
    loop {
        let name = if number == 1 {
            stem.to_string()
        } else {
            format!("{stem}_{number}")
        };
        let paths = (
            folder.join(format!("{name}.ipynb")),
            folder.join(format!("{name}.csv.gz")),
        );
        if !paths.0.exists() && !paths.1.exists() {
            return paths;
        }
        number += 1;
    }
}

fn cells(
    request: &NotebookRequest,
    context: &NotebookContext,
    data_name: &str,
) -> Result<Vec<NotebookCell>, String> {
    let mut cells = Vec::new();
    let mut add = |kind, source: String| cells.push(NotebookCell { kind, source });
    let title = request.name.replace(['\n', '\r'], " ");
    match request.source {
        NotebookSource::File => {
            add(
                CellKind::Markdown,
                format!(
                    "# {title}\n\n{}\n\n`pip install pandas matplotlib`",
                    crate::tr!("notebook.introFile", file = data_name)
                ),
            );
            add(CellKind::Code, read_csv(request, context, data_name));
        }
        NotebookSource::Tunnel => {
            if live_unavailable(&context.config).is_some() {
                return Err(crate::tr!("notebook.liveUnavailable"));
            }
            add(
                CellKind::Markdown,
                format!(
                    "# {title}\n\n{}\n\n`pip install pandas matplotlib {TUNNEL_CLIENT}`",
                    crate::tr!("notebook.introLive")
                ),
            );
            add(CellKind::Code, tunnel_client(request, &context.config));
            add(CellKind::Code, tunnel_query(request, context)?);
        }
    }
    add(CellKind::Code, "df.head()".into());
    if request.with_analysis {
        add(
            CellKind::Markdown,
            format!("## {}", crate::tr!("notebook.summary")),
        );
        add(CellKind::Code, "df.describe(include='all').T".into());
        add(
            CellKind::Markdown,
            format!("## {}", crate::tr!("notebook.missing")),
        );
        add(
            CellKind::Code,
            "(df.isna().mean() * 100).round(1).sort_values(ascending=False)".into(),
        );
        add(
            CellKind::Markdown,
            format!("## {}", crate::tr!("notebook.distributions")),
        );
        add(
            CellKind::Code,
            "numbers = df.select_dtypes('number').astype('float64')\n\
             if not numbers.empty:\n    numbers.hist(bins=50, figsize=(12, 8))"
                .into(),
        );
        add(
            CellKind::Markdown,
            format!("## {}", crate::tr!("notebook.correlations")),
        );
        add(CellKind::Code, "numbers.corr().round(2)".into());
    }
    Ok(cells)
}

/// `pd.read_csv` with the types of the table, so codes keep their zeros, whole
/// numbers with gaps stay whole and dates are dates.
fn read_csv(request: &NotebookRequest, context: &NotebookContext, data_name: &str) -> String {
    let mut dates: Vec<&str> = Vec::new();
    let mut types: Vec<(&str, &str)> = Vec::new();
    let masked = |name: &str| {
        request
            .masking
            .as_ref()
            .is_some_and(|m| m.rules.iter().any(|rule| rule.column == name))
    };
    for column in &context.columns {
        if masked(&column.name) {
            continue;
        }
        if request.date_columns.contains(&column.name) {
            dates.push(&column.name);
            continue;
        }
        // SQLite columns accept values of any type, whatever they declare.
        let strict = context.config.engine != DbEngine::Sqlite;
        let declared = column.column_type.to_ascii_lowercase();
        match sample::declared_kind(column) {
            DeclaredKind::Date => dates.push(&column.name),
            DeclaredKind::Bool if strict => types.push((&column.name, "boolean")),
            // Larger than any whole number of pandas.
            DeclaredKind::Number if declared.contains("hugeint") => {}
            DeclaredKind::Number if strict && sample::is_integer_key(column) => types.push((
                &column.name,
                if declared.contains("unsigned") || declared == "ubigint" {
                    "UInt64"
                } else {
                    "Int64"
                },
            )),
            DeclaredKind::Text => types.push((
                &column.name,
                if declared.starts_with("enum") {
                    "category"
                } else {
                    "string"
                },
            )),
            _ => {}
        }
    }
    if context.columns.is_empty() {
        dates.extend(request.date_columns.iter().map(String::as_str));
        types.extend(request.text_columns.iter().map(|c| (c.as_str(), "string")));
    }

    let mut code = format!(
        "import pandas as pd\n\ndf = pd.read_csv(\n    {},\n    encoding='utf-8-sig',\n    keep_default_na=False,\n    na_values=[''],\n",
        python_string(data_name)
    );
    if !dates.is_empty() {
        let names: Vec<String> = dates.iter().map(|d| python_string(d)).collect();
        code.push_str(&format!("    parse_dates=[{}],\n", names.join(", ")));
    }
    if !types.is_empty() {
        code.push_str("    dtype={\n");
        for (name, dtype) in types {
            code.push_str(&format!("        {}: '{dtype}',\n", python_string(name)));
        }
        code.push_str("    },\n");
    }
    code.push(')');
    code
}

fn tunnel_client(request: &NotebookRequest, config: &ConnectionConfig) -> String {
    let url = config.tunnel.as_ref().map(|t| t.url.as_str()).unwrap_or("");
    // MariaDB/MySQL: the database of the tree. The rest qualify the schema in the query.
    let database = match config.engine {
        DbEngine::MySql => request.database.as_str(),
        DbEngine::Sqlite => config.file_path.as_deref().unwrap_or(""),
        _ => config.database.as_deref().unwrap_or(""),
    };
    let db_type = match config.engine {
        DbEngine::MySql => "mysql",
        DbEngine::Sqlite => "sqlite",
        DbEngine::Postgres => "pgsql",
        DbEngine::Oracle => "oracle",
        DbEngine::Firebird => "firebird",
        DbEngine::SqlServer => "mssql",
        // A local file: it never goes through the tunnel.
        DbEngine::DuckDb => "duckdb",
    };
    let password = if config.engine == DbEngine::Sqlite {
        String::new()
    } else {
        format!(
            "    password=os.environ.get('TUNNEL_PASSWORD') or getpass({}),\n",
            python_string(&crate::tr!("notebook.askPassword"))
        )
    };
    format!(
        "import os\nfrom getpass import getpass\n\nimport pandas as pd\nfrom tunnel_db import TunnelClient, TunnelConfig\n\n\
         client = TunnelClient(TunnelConfig(\n    url={},\n    db_type='{db_type}',\n    host={},\n    port={},\n    user={},\n    database={},\n\
         \x20   token=os.environ.get('TUNNEL_TOKEN') or getpass({}),\n{password}))",
        python_string(url),
        python_string(&config.host),
        config.port,
        python_string(&config.user),
        python_string(database),
        python_string(&crate::tr!("notebook.askToken")),
    )
}

fn tunnel_query(request: &NotebookRequest, context: &NotebookContext) -> Result<String, String> {
    if let Some(query) = request.query.as_deref().filter(|q| !q.trim().is_empty()) {
        return Ok(format!(
            "sql = {}\n\ndf = client.query_df(sql){}",
            python_text(query.trim().trim_end_matches(';')),
            tunnel_types(request, context)
        ));
    }
    let table = request.table.as_deref().unwrap_or("");
    let schema = match context.config.engine {
        DbEngine::Sqlite | DbEngine::Firebird => None,
        _ => Some(request.database.as_str()),
    };
    let table_ref = context
        .config
        .engine
        .dialect()
        .qualify_table(schema, table)
        .map_err(|e| e.to_string())?;
    let sql = python_text(&format!("SELECT * FROM {table_ref}"));
    let types = tunnel_types(request, context);
    if context.key.is_empty() {
        return Ok(format!("sql = {sql}\n\ndf = client.query_df(sql){types}"));
    }
    // The tunnel limits the rows of each answer: whole tables are read by key.
    let key: Vec<String> = context.key.iter().map(|k| python_string(k)).collect();
    Ok(format!(
        "sql = {sql}\n\npages = client.iter_pages(sql, key=[{}], page_size=10_000)\n\
         df = pd.concat([page.as_df() for page in pages], ignore_index=True){types}",
        key.join(", ")
    ))
}

/// The tunnel answers dates and decimals as text: without this they could not be
/// summarized nor charted.
fn tunnel_types(request: &NotebookRequest, context: &NotebookContext) -> String {
    let mut dates: Vec<&str> = request.date_columns.iter().map(String::as_str).collect();
    let mut decimals: Vec<&str> = Vec::new();
    for column in &context.columns {
        match sample::declared_kind(column) {
            DeclaredKind::Date if !dates.contains(&column.name.as_str()) => {
                dates.push(&column.name)
            }
            // PostgreSQL writes `money` with its currency symbol.
            DeclaredKind::Number
                if context.config.engine != DbEngine::Sqlite
                    && !sample::is_integer_key(column)
                    && !(context.config.engine == DbEngine::Postgres
                        && column.column_type == "money") =>
            {
                decimals.push(&column.name)
            }
            _ => {}
        }
    }
    let list = |names: &[&str]| {
        let quoted: Vec<String> = names.iter().map(|n| python_string(n)).collect();
        quoted.join(", ")
    };
    let mut code = String::new();
    if !dates.is_empty() {
        code.push_str(&format!(
            "\nfor column in [{}]:\n    df[column] = pd.to_datetime(df[column], format='ISO8601', errors='coerce')",
            list(&dates)
        ));
    }
    if !decimals.is_empty() {
        code.push_str(&format!(
            "\nfor column in [{}]:\n    df[column] = pd.to_numeric(df[column])",
            list(&decimals)
        ));
    }
    code
}

/// Single-quoted Python literal.
fn python_string(text: &str) -> String {
    let mut literal = String::from("'");
    for c in text.chars() {
        match c {
            '\\' => literal.push_str("\\\\"),
            '\'' => literal.push_str("\\'"),
            '\n' => literal.push_str("\\n"),
            '\r' => literal.push_str("\\r"),
            '\t' => literal.push_str("\\t"),
            c if c.is_control() => literal.push_str(&format!("\\x{:02x}", c as u32)),
            c => literal.push(c),
        }
    }
    literal.push('\'');
    literal
}

/// Triple-quoted when it reads better and nothing in it needs an escape.
fn python_text(text: &str) -> String {
    let plain = !text.contains("\"\"\"")
        && !text.ends_with('"')
        && !text.contains('\\')
        && !text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t');
    if plain {
        format!("\"\"\"{text}\"\"\"")
    } else {
        python_string(text)
    }
}

/// Jupyter notebook format 4.5.
fn document(cells: &[NotebookCell]) -> Value {
    let cells: Vec<Value> = cells
        .iter()
        .enumerate()
        .map(|(index, cell)| {
            let source: Vec<&str> = cell.source.split_inclusive('\n').collect();
            let id = format!("pyro-{index}");
            match cell.kind {
                CellKind::Markdown => json!({
                    "cell_type": "markdown", "id": id, "metadata": {}, "source": source,
                }),
                CellKind::Code => json!({
                    "cell_type": "code", "execution_count": null, "id": id,
                    "metadata": {}, "outputs": [], "source": source,
                }),
            }
        })
        .collect();
    json!({
        "cells": cells,
        "metadata": {
            "kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"},
            "language_info": {"name": "python"},
        },
        "nbformat": 4,
        "nbformat_minor": 5,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::masking::{MaskingRequest, MaskingRule, MaskingStrategy};

    fn column(name: &str, column_type: &str) -> ColumnMetadata {
        ColumnMetadata {
            name: name.into(),
            ordinal_position: 1,
            column_default: None,
            is_nullable: true,
            data_type: column_type.into(),
            column_type: column_type.into(),
            column_key: String::new(),
            extra: String::new(),
            comment: String::new(),
            collation: None,
            character_set: None,
        }
    }

    fn config(value: Value) -> ConnectionConfig {
        serde_json::from_value(value).unwrap()
    }

    fn request(source: NotebookSource) -> NotebookRequest {
        NotebookRequest {
            source,
            database: "tienda".into(),
            name: "pedidos".into(),
            table: Some("pedidos".into()),
            query: None,
            date_columns: vec![],
            text_columns: vec![],
            with_analysis: true,
            masking: None,
        }
    }

    fn code(request: &NotebookRequest, context: &NotebookContext) -> String {
        cells(request, context, "pedidos.csv.gz")
            .unwrap()
            .into_iter()
            .map(|cell| cell.source + "\n")
            .collect()
    }

    #[test]
    fn the_file_notebook_keeps_the_types_of_the_table() {
        let context = NotebookContext {
            columns: vec![
                column("id", "bigint(20) unsigned"),
                column("fecha", "datetime"),
                column("estado", "enum('a','b')"),
                column("cp", "varchar(5)"),
                column("total", "decimal(10,2)"),
                column("email", "varchar(50)"),
            ],
            key: vec!["id".into()],
            config: config(json!({"engine": "mysql"})),
        };
        let mut request = request(NotebookSource::File);
        request.masking = Some(MaskingRequest {
            rules: vec![MaskingRule {
                table: "pedidos".into(),
                column: "email".into(),
                strategy: MaskingStrategy::Hash,
                fixed_value: None,
                shift_days: None,
            }],
            ..Default::default()
        });
        let code = code(&request, &context);
        for expected in [
            "'pedidos.csv.gz'",
            "parse_dates=['fecha']",
            "'id': 'UInt64'",
            "'estado': 'category'",
            "'cp': 'string'",
        ] {
            assert!(code.contains(expected), "{expected} in {code}");
        }
        assert!(!code.contains("'total':") && !code.contains("'email':"));
    }

    #[test]
    fn the_live_notebook_never_holds_secrets() {
        let context = NotebookContext {
            columns: vec![
                column("id", "bigint"),
                column("total", "numeric(10,2)"),
                column("fecha", "timestamp without time zone"),
            ],
            key: vec!["id".into()],
            config: config(json!({
                "engine": "postgres", "host": "db", "port": 5432, "user": "ana",
                "password": "s3cret-pass", "database": "ventas",
                "tunnel": {"enabled": true, "url": "https://x.test/t.php",
                           "auth_token": "s3cret-token", "http_user": null},
            })),
        };
        let code = code(&request(NotebookSource::Tunnel), &context);
        assert!(!code.contains("s3cret"));
        assert!(code.contains("db_type='pgsql'") && code.contains("database='ventas'"));
        assert!(code.contains("SELECT * FROM \"tienda\".\"pedidos\""));
        assert!(code.contains("key=['id']"));
        assert!(code.contains("for column in ['fecha']:\n    df[column] = pd.to_datetime("));
        assert!(code.contains("for column in ['total']:\n    df[column] = pd.to_numeric("));
    }

    #[test]
    fn the_live_source_needs_a_plain_tunnel() {
        let tunnel = |value: Value| live_unavailable(&config(json!({"tunnel": value})));
        assert_eq!(tunnel(Value::Null), Some(LiveUnavailable::NotATunnel));
        assert_eq!(
            tunnel(json!({"enabled": true, "url": "https://x.test/t.php"})),
            None
        );
        for value in [
            json!({"enabled": true, "url": "https://x.test/", "http_user": "web"}),
            json!({"enabled": true, "url": "https://u:p@x.test/"}),
        ] {
            assert_eq!(tunnel(value), Some(LiveUnavailable::HttpAuthentication));
        }
    }

    #[test]
    fn literals_and_names_are_escaped() {
        assert_eq!(python_string("O'Hara\\\n"), r"'O\'Hara\\\n'");
        assert_eq!(
            python_text("SELECT 1\nFROM t"),
            "\"\"\"SELECT 1\nFROM t\"\"\""
        );
        assert_eq!(python_text("SELECT \"a\""), "'SELECT \"a\"'");
        assert_eq!(file_stem("../ventas/2026: año"), "ventas_2026__año");
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("p.csv.gz"), "").unwrap();
        assert!(free_paths(dir.path(), "p").0.ends_with("p_2.ipynb"));
    }

    #[test]
    fn the_document_is_a_valid_notebook() {
        let cell = NotebookCell {
            kind: CellKind::Code,
            source: "a = 1\nb = 2".into(),
        };
        let document = document(&[cell]);
        assert_eq!(document["cells"][0]["source"], json!(["a = 1\n", "b = 2"]));
        assert_eq!(document["nbformat"], 4);
    }

    #[tokio::test]
    async fn writes_the_notebook_next_to_its_data_without_replacing_files() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("tienda.sqlite3");
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&base)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE pedidos (id INTEGER PRIMARY KEY, total REAL, nota TEXT); \
             INSERT INTO pedidos VALUES (1, 9.5, 'a'), (2, NULL, 'b')",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
        let state = DbState::new();
        let connection = serde_json::json!({
            "engine": "sqlite", "file_path": base, "host": "", "port": 0, "user": "", "read_only": false,
        });
        crate::db::connection::connect(config(connection), &state)
            .await
            .unwrap();

        let mut request = request(NotebookSource::File);
        request.database = "main".into();
        let mut created = Vec::new();
        for _ in 0..2 {
            let summary = write_notebook(&request, dir.path(), &state, None, None)
                .await
                .unwrap();
            assert_eq!(summary.data.unwrap().total_rows, 2);
            created.push(summary.notebook_path);
        }
        assert_ne!(created[0], created[1]);
        for path in created {
            assert!(Path::new(&path).with_extension("csv.gz").exists());
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(serde_json::from_str::<Value>(&text).unwrap()["cells"].is_array());
        }

        // A query is masked by the columns of its result…
        let mut masked = NotebookRequest {
            name: "consulta".into(),
            table: None,
            query: Some("SELECT id, nota AS apunte FROM pedidos".into()),
            ..request.clone()
        };
        let rule = |column: &str| MaskingRequest {
            rules: vec![MaskingRule {
                table: "consulta".into(),
                column: column.into(),
                strategy: MaskingStrategy::Hash,
                shift_days: None,
                fixed_value: None,
            }],
            ..Default::default()
        };
        masked.masking = Some(rule("apunte"));
        let summary = write_notebook(&masked, dir.path(), &state, None, None)
            .await
            .unwrap();
        let file = std::fs::File::open(summary.data.unwrap().file_path).unwrap();
        let mut csv = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(file), &mut csv).unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[1].starts_with("1,") && !lines[1].ends_with(",a"));
        // …and nothing is written when one of them is missing.
        masked.masking = Some(rule("nota"));
        assert!(write_notebook(&masked, dir.path(), &state, None, None)
            .await
            .is_err());

        // A read that fails on its second row leaves nothing behind.
        let files = || std::fs::read_dir(dir.path()).unwrap().count();
        let before = files();
        request.table = None;
        request.query = Some(
            "SELECT CASE id WHEN 2 THEN abs(-9223372036854775807 - 1) ELSE id END FROM pedidos"
                .into(),
        );
        assert!(write_notebook(&request, dir.path(), &state, None, None)
            .await
            .is_err());
        assert_eq!(files(), before);
    }

    /// Times the profile, the chart and the notebook on a real table of any engine:
    /// `PYRO_TEST_EXPLORE_CONN` (connection as JSON), `_DB`, `_TABLE`, `_COLUMNS`
    /// (comma separated), `_DATE` and `_VALUE` (chart over time) and `_OUT` (folder of the notebook;
    /// omitted, none is written). `_LIVE` makes the
    /// notebook read through the HTTP tunnel of the connection.
    #[tokio::test]
    #[ignore]
    async fn measures_a_real_table() {
        use crate::db::profile::{
            chart_rows, pivot, profile_table,
            timeline::{timeline, TimelineRequest},
            ChartRowsRequest, TableProfileRequest,
        };
        let var = |name: &str| std::env::var(format!("PYRO_TEST_EXPLORE_{name}"));
        let state = DbState::new();
        let connection = serde_json::from_str(&var("CONN").unwrap()).unwrap();
        crate::db::connection::connect(config(connection), &state)
            .await
            .unwrap();
        let session = service::get_session(&state).await.unwrap();
        let (database, table) = (var("DB").unwrap(), var("TABLE").unwrap());

        for full in [false, true] {
            let request = TableProfileRequest {
                operation_id: "measure".into(),
                database: database.clone(),
                table: table.clone(),
                full,
            };
            let profile = profile_table(&session.backend, &request, |_| {})
                .await
                .unwrap();
            println!(
                "profile full={full}: {:?}, {} rows in {} ms",
                profile.scope, profile.rows, profile.execution_time_ms
            );
            for c in &profile.columns {
                println!(
                    "  {} {:?} nulls={} distinct={:?} {:?}..{:?} median={:?} {:?}",
                    c.name, c.kind, c.nulls, c.distinct, c.min, c.max, c.median, c.notes
                );
            }
        }
        let start = std::time::Instant::now();
        let request = ChartRowsRequest {
            operation_id: "measure".into(),
            database: database.clone(),
            table: table.clone(),
            columns: var("COLUMNS").unwrap().split(',').map(Into::into).collect(),
        };
        let rows = chart_rows(&session.backend, &request).await.unwrap();
        println!("chart: {} rows in {:?}", rows.rows.len(), start.elapsed());
        if let Ok(date_column) = var("DATE") {
            let start = std::time::Instant::now();
            let request = TimelineRequest {
                operation_id: "measure".into(),
                database: database.clone(),
                table: table.clone(),
                date_column,
                value_column: var("VALUE").ok(),
            };
            let timeline = timeline(&session.backend, &request).await.unwrap();
            println!(
                "timeline: {} days in {:?}, first {:?}, last {:?}, total {}",
                timeline.days.len(),
                start.elapsed(),
                timeline.days.first(),
                timeline.days.last(),
                timeline.days.iter().map(|day| day.sum).sum::<f64>()
            );
            let field = |column: &String, unit| pivot::PivotField {
                column: column.clone(),
                unit,
            };
            let request = pivot::PivotRequest {
                operation_id: "measure".into(),
                database: database.clone(),
                table: table.clone(),
                fields: vec![
                    field(&rows.columns[0], None),
                    field(&request.date_column, Some(pivot::PivotUnit::Year)),
                ],
                measures: request.value_column.into_iter().collect(),
            };
            let pivot = pivot::pivot(&session.backend, &request).await.unwrap();
            println!(
                "pivot: {} groups in {} ms, {} rows, first {:?}",
                pivot.groups.len(),
                pivot.execution_time_ms,
                pivot.groups.iter().map(|g| g.1).sum::<u64>(),
                pivot.groups.first()
            );
        }

        if let Ok(folder) = var("OUT") {
            let source = if var("LIVE").is_ok() {
                NotebookSource::Tunnel
            } else {
                NotebookSource::File
            };
            let mut request = super::tests::request(source);
            (request.database, request.name, request.table) =
                (database, table.clone(), Some(table));
            let start = std::time::Instant::now();
            let summary = write_notebook(&request, Path::new(&folder), &state, None, None)
                .await
                .unwrap();
            println!(
                "notebook: {} in {:?}",
                summary.notebook_path,
                start.elapsed()
            );
        }
    }
}
