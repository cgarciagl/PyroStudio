//! The DuckDB database behind "Local analysis": one file, opened with everything
//! outside it locked except the files the user picked.

use duckdb::{Config, Connection};
use std::path::Path;
use std::time::Instant;

use crate::db::duckdb::value::{column_names, first_word, skip_comments, WRAPPABLE};
pub use crate::db::duckdb::value::{
    error_text, path_literal, quote_ident, quote_text, read_rows, text_cell,
};
use crate::db::engine::DbEngine;
use crate::db::models::QueryExecutionResult;
use crate::db::query::DEFAULT_MAX_INTERACTIVE_ROWS;
use crate::db::sqlx_support::{result_set_message, statement_result};

/// DuckDB takes 80 % of the memory by default; the rest of the system needs some.
const MEMORY_LIMIT: &str = "60%";

/// First words of the statements a user may run. Reading is free, and so is
/// writing inside the analysis; `COPY`, `EXPORT` or `ATTACH` could overwrite the
/// very files being analysed, and `SET`, `INSTALL` or `LOAD` change the engine.
const ALLOWED_STATEMENTS: [&str; 18] = [
    "SELECT",
    "WITH",
    "FROM",
    "VALUES",
    "TABLE",
    "DESCRIBE",
    "DESC",
    "SHOW",
    "SUMMARIZE",
    "PIVOT",
    "UNPIVOT",
    "CREATE",
    "DROP",
    "ALTER",
    "INSERT",
    "UPDATE",
    "DELETE",
    "MERGE",
];

/// Opens (or creates) the database file. SQL can only reach `files` and the `outbox`
/// folder, and nothing can lift that until the file is opened again.
pub fn open(path: &Path, files: &[&Path], outbox: &Path) -> duckdb::Result<Connection> {
    let config = Config::default()
        .enable_autoload_extension(false)?
        .with("autoinstall_known_extensions", "false")?
        .with("memory_limit", MEMORY_LIMIT)?;
    let conn = Connection::open_with_flags(path, config)?;
    let list: Vec<String> = files.iter().map(|file| path_literal(file)).collect();
    conn.execute_batch(&format!(
        "SET allowed_paths = [{}]; SET allowed_directories = [{}]; \
         SET enable_external_access = false; SET lock_configuration = true;",
        list.join(", "),
        path_literal(outbox)
    ))?;
    Ok(conn)
}

/// Word that decides what the statement does; refuses the ones not allowed here.
fn check_statement(sql: &str) -> Result<String, String> {
    let (word, rest) = first_word(sql);
    if word == "EXPLAIN" {
        let (mut next, after) = first_word(rest);
        if next == "ANALYZE" {
            next = first_word(after).0;
        }
        if !ALLOWED_STATEMENTS.contains(&next.as_str()) {
            return Err(crate::tr!("localAnalysis.notAllowed", statement = next));
        }
        return Ok(word);
    }
    if !ALLOWED_STATEMENTS.contains(&word.as_str()) {
        return Err(crate::tr!("localAnalysis.notAllowed", statement = word));
    }
    Ok(word)
}

/// The statements of a script.
pub fn statements(script: &str) -> Vec<String> {
    crate::db::restore::split_sql_statements_for_engine(script, DbEngine::DuckDb)
        .into_iter()
        .map(|sql| sql.trim().trim_end_matches(';').to_string())
        .filter(|sql| !skip_comments(sql).is_empty())
        .collect()
}

/// The only statement of `script`, when it is a query whose rows can be exported.
pub fn single_query(script: &str) -> Result<String, String> {
    let mut all = statements(script);
    match (all.pop(), all.is_empty()) {
        (Some(sql), true) if WRAPPABLE.contains(&check_statement(&sql)?.as_str()) => Ok(sql),
        _ => Err(crate::tr!("localAnalysis.exportOneQuery")),
    }
}

/// Runs a script and returns the last result set, or the last count.
pub fn run_script(conn: &Connection, script: &str) -> Result<QueryExecutionResult, String> {
    let all = statements(script);
    for sql in &all {
        check_statement(sql)?;
    }
    let mut last: Option<QueryExecutionResult> = None;
    for sql in &all {
        let result = run_statement(conn, sql)?;
        // A later statement without rows does not hide the rows already read.
        if !result.columns.is_empty() || last.as_ref().is_none_or(|l| l.columns.is_empty()) {
            last = Some(result);
        }
    }
    last.ok_or_else(|| crate::tr!("localAnalysis.emptyQuery"))
}

fn run_statement(conn: &Connection, sql: &str) -> Result<QueryExecutionResult, String> {
    let start = Instant::now();
    let word = check_statement(sql)?;
    let modifies = [
        "CREATE", "DROP", "ALTER", "INSERT", "UPDATE", "DELETE", "MERGE",
    ];
    if modifies.contains(&word.as_str()) {
        let affected = conn.execute(sql, []).map_err(error_text)?;
        return Ok(statement_result(affected as u64, start));
    }
    let limit = DEFAULT_MAX_INTERACTIVE_ROWS;
    let (columns, mut rows) = if WRAPPABLE.contains(&word.as_str()) {
        // Asked for unwrapped first: its errors point at the text the user wrote,
        // and a subquery would rename repeated columns.
        let names = column_names(conn, sql)?;
        let wrapped = format!("SELECT * FROM (\n{sql}\n) LIMIT {}", limit + 1);
        let (_, rows) = read_rows(conn, &wrapped).map_err(error_text)?;
        (names, rows)
    } else {
        read_rows(conn, sql).map_err(error_text)?
    };
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    let elapsed = start.elapsed().as_millis() as u64;
    let count = rows.len() as u64;
    Ok(QueryExecutionResult {
        columns,
        rows,
        affected_rows: count,
        execution_time_ms: elapsed,
        message: result_set_message(count, elapsed, truncated),
        warning: None,
    })
}

pub fn count_cell(conn: &Connection, sql: &str) -> duckdb::Result<i64> {
    conn.query_row(sql, [], |row| row.get(0))
}
