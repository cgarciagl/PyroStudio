use super::backend::DatabaseBackend;
use super::engine::DbEngine;
use super::error::PyroError;
use super::models::{SqlRestoreProgressEvent, SqlRestoreRequest, SqlRestoreSummary};
use super::sql_utils::quote_identifier;
use std::path::Path;
use std::time::Instant;
use tauri::Emitter;
use tokio::io::AsyncReadExt;

/// Helper to determine if a string contains only SQL comments and whitespace
fn is_pure_comment(s: &str, engine: DbEngine) -> bool {
    let mut in_block = false;
    for line in s.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if in_block {
            if let Some(pos) = t.find("*/") {
                in_block = false;
                let after = t[pos + 2..].trim();
                if !after.is_empty() && !is_pure_comment(after, engine) {
                    return false;
                }
            }
            continue;
        }
        if let Some(stripped) = t.strip_prefix("/*") {
            if let Some(pos) = stripped.find("*/") {
                let after = stripped[pos + 2..].trim();
                if !after.is_empty() && !is_pure_comment(after, engine) {
                    return false;
                }
                continue;
            } else {
                in_block = true;
                continue;
            }
        }
        match engine {
            DbEngine::MySql => {
                if t.starts_with('#') {
                    continue;
                }
                if t.starts_with("--")
                    && t.chars()
                        .nth(2)
                        .is_none_or(|c| c.is_whitespace() || c.is_control())
                {
                    continue;
                }
                return false;
            }
            DbEngine::Sqlite
            | DbEngine::Postgres
            | DbEngine::Oracle
            | DbEngine::Firebird
            | DbEngine::SqlServer => {
                if t.starts_with("--") {
                    continue;
                }
                return false;
            }
        }
    }
    !in_block
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// Opening tag of a dollar-quoted string at the start of `chars` (`$$` or
/// `$tag$`), or `None` when `$` starts something else such as `$1`.
fn dollar_quote_tag(chars: &[char]) -> Option<Vec<char>> {
    if chars.first() != Some(&'$') {
        return None;
    }
    let mut end = 1;
    while end < chars.len() && chars[end] != '$' {
        let ch = chars[end];
        let valid = if end == 1 {
            ch.is_alphabetic() || ch == '_'
        } else {
            ch.is_alphanumeric() || ch == '_'
        };
        if !valid {
            return None;
        }
        end += 1;
    }
    (end < chars.len()).then(|| chars[..=end].to_vec())
}

fn find_subsequence(haystack: &[char], needle: &[char]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Parses a SQL string into separate executable SQL statements using MySQL/MariaDB rules by default.
pub fn split_sql_statements(sql: &str) -> Vec<String> {
    split_sql_statements_for_engine(sql, DbEngine::MySql)
}

/// Parses a SQL string into separate executable SQL statements, respecting custom DELIMITERs,
/// single/double quotes, backticks, escaped characters, and engine-specific comment rules.
pub fn split_sql_statements_for_engine(sql: &str, engine: DbEngine) -> Vec<String> {
    if engine == DbEngine::Oracle {
        return super::oracle::sql::split_script(sql);
    }
    if engine == DbEngine::Firebird {
        return super::firebird::sql::split_script(sql);
    }
    if engine == DbEngine::SqlServer {
        return super::sqlserver::sql::split_script(sql);
    }
    let mut statements = Vec::new();
    let mut active_delimiter = ";".to_string();
    let mut current = String::with_capacity(512);

    let mut in_single_quote = false;
    let mut in_double_quote = false;
    let mut in_backtick = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut is_escaped = false;
    // PostgreSQL: backslash escapes only inside E'...' strings.
    let mut in_escape_string = false;
    let backslash_escapes = engine == DbEngine::MySql;
    let uses_backticks = engine != DbEngine::Postgres;

    let chars: Vec<char> = sql.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        let ch = chars[i];
        let next_ch = if i + 1 < len {
            Some(chars[i + 1])
        } else {
            None
        };

        // Handle escape sequence in quotes
        if (in_single_quote || in_double_quote) && is_escaped {
            current.push(ch);
            is_escaped = false;
            i += 1;
            continue;
        }

        if (in_single_quote || in_double_quote)
            && ch == '\\'
            && (backslash_escapes || (in_single_quote && in_escape_string))
        {
            current.push(ch);
            is_escaped = true;
            i += 1;
            continue;
        }

        // Handle string quotes
        if ch == '\'' && !in_double_quote && !in_backtick && !in_line_comment && !in_block_comment {
            if !in_single_quote && engine == DbEngine::Postgres {
                in_escape_string = i > 0
                    && matches!(chars[i - 1], 'E' | 'e')
                    && (i < 2 || !is_identifier_char(chars[i - 2]));
            }
            in_single_quote = !in_single_quote;
            current.push(ch);
            i += 1;
            continue;
        }

        if ch == '"' && !in_single_quote && !in_backtick && !in_line_comment && !in_block_comment {
            in_double_quote = !in_double_quote;
            current.push(ch);
            i += 1;
            continue;
        }

        if ch == '`'
            && uses_backticks
            && !in_single_quote
            && !in_double_quote
            && !in_line_comment
            && !in_block_comment
        {
            in_backtick = !in_backtick;
            current.push(ch);
            i += 1;
            continue;
        }

        // Handle line comments (-- or #)
        if !in_single_quote && !in_double_quote && !in_backtick && !in_block_comment {
            if !in_line_comment {
                let is_comment = match engine {
                    DbEngine::MySql => {
                        ch == '#'
                            || (ch == '-'
                                && next_ch == Some('-')
                                && chars
                                    .get(i + 2)
                                    .is_none_or(|c| c.is_whitespace() || c.is_control()))
                    }
                    DbEngine::Sqlite
                    | DbEngine::Postgres
                    | DbEngine::Oracle
                    | DbEngine::Firebird
                    | DbEngine::SqlServer => ch == '-' && next_ch == Some('-'),
                };

                if is_comment {
                    in_line_comment = true;
                    current.push(ch);
                    if ch == '-' {
                        current.push('-');
                        i += 1;
                    }
                    i += 1;
                    continue;
                }
            } else if ch == '\n' || ch == '\r' {
                in_line_comment = false;
                current.push(ch);
                i += 1;
                continue;
            }
        }

        // Handle block comments (/* ... */)
        if !in_single_quote && !in_double_quote && !in_backtick && !in_line_comment {
            if !in_block_comment && ch == '/' && next_ch == Some('*') {
                in_block_comment = true;
                current.push('/');
                current.push('*');
                i += 2;
                continue;
            } else if in_block_comment && ch == '*' && next_ch == Some('/') {
                in_block_comment = false;
                current.push('*');
                current.push('/');
                i += 2;
                continue;
            }
        }

        // PostgreSQL dollar-quoted bodies ($$ ... $$ or $tag$ ... $tag$) may
        // hold any number of semicolons.
        if engine == DbEngine::Postgres
            && ch == '$'
            && !in_single_quote
            && !in_double_quote
            && !in_line_comment
            && !in_block_comment
            && (i == 0 || !is_identifier_char(chars[i - 1]))
        {
            if let Some(tag) = dollar_quote_tag(&chars[i..]) {
                let body_start = i + tag.len();
                let close = find_subsequence(&chars[body_start..], &tag)
                    .map(|pos| body_start + pos + tag.len())
                    .unwrap_or(len);
                current.extend(&chars[i..close]);
                i = close;
                continue;
            }
        }

        // Check for DELIMITER change directive
        if engine != DbEngine::Postgres
            && !in_single_quote
            && !in_double_quote
            && !in_backtick
            && !in_line_comment
            && !in_block_comment
            && is_pure_comment(&current, engine)
        {
            let remaining = &chars[i..];
            let remaining_str: String = remaining.iter().take(10).collect();
            if remaining_str.to_uppercase().starts_with("DELIMITER")
                && (remaining.len() == 9 || remaining[9].is_whitespace())
            {
                // Find end of line for DELIMITER command
                let mut end_idx = i + 9;
                while end_idx < len && chars[end_idx].is_whitespace() && chars[end_idx] != '\n' {
                    end_idx += 1;
                }
                let delim_start = end_idx;
                while end_idx < len && chars[end_idx] != '\n' && chars[end_idx] != '\r' {
                    end_idx += 1;
                }
                let new_delim: String = chars[delim_start..end_idx].iter().collect();
                let trimmed_delim = new_delim.trim().to_string();
                if !trimmed_delim.is_empty() {
                    active_delimiter = trimmed_delim;
                }
                current.clear();
                i = end_idx;
                continue;
            }
        }

        current.push(ch);

        // Check if current statement ends with active delimiter
        if !in_single_quote
            && !in_double_quote
            && !in_backtick
            && !in_line_comment
            && !in_block_comment
            && current.ends_with(&active_delimiter)
        {
            let stmt_len = current.len() - active_delimiter.len();
            let stmt = current[..stmt_len].trim().to_string();
            if !stmt.is_empty() {
                statements.push(stmt);
            }
            current.clear();
        }

        i += 1;
    }

    // Trailing statement without trailing delimiter
    let remaining = current.trim().to_string();
    if !remaining.is_empty() && !is_pure_comment(&remaining, engine) {
        statements.push(remaining);
    }

    statements
}

/// `CREATE [OR REPLACE] FUNCTION|PROCEDURE`, after any leading `--` comments.
fn creates_postgres_routine(statement: &str) -> bool {
    let code = statement
        .lines()
        .map(str::trim)
        .skip_while(|line| line.is_empty() || line.starts_with("--"))
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    let rest = code.strip_prefix("CREATE ").map(str::trim_start);
    let rest = rest.map(|r| {
        r.strip_prefix("OR REPLACE ")
            .map(str::trim_start)
            .unwrap_or(r)
    });
    matches!(rest, Some(r) if r.starts_with("FUNCTION ") || r.starts_with("PROCEDURE "))
}

fn foreign_keys_sql(engine: DbEngine, enabled: bool) -> &'static str {
    engine.dialect().bulk_load_checks(enabled)
}

/// Executes a full database restore from a `.sql` backup file.
pub async fn execute_sql_restore(
    backend: &dyn DatabaseBackend,
    app_handle: Option<&tauri::AppHandle>,
    req: SqlRestoreRequest,
) -> Result<SqlRestoreSummary, PyroError> {
    if let Ok(session) = backend.open_dedicated_session().await {
        let dedicated = crate::db::backend::DedicatedSessionBackend::new(backend, session);
        let result = execute_sql_restore_on(&dedicated, app_handle, req).await;
        dedicated.release().await;
        return result;
    }
    execute_sql_restore_on(backend, app_handle, req).await
}

async fn execute_sql_restore_on(
    backend: &dyn DatabaseBackend,
    app_handle: Option<&tauri::AppHandle>,
    req: SqlRestoreRequest,
) -> Result<SqlRestoreSummary, PyroError> {
    let start_time = Instant::now();
    let file_path = Path::new(&req.file_path);

    if !file_path.exists() {
        return Err(PyroError::InvalidIdentifier(format!(
            "El archivo de respaldo no existe: {}",
            req.file_path
        )));
    }

    // Read SQL file
    let mut file = tokio::fs::File::open(file_path).await.map_err(|e| {
        PyroError::Io(format!(
            "No se pudo abrir el archivo de respaldo '{}': {e}",
            req.file_path
        ))
    })?;

    let metadata = file.metadata().await.map_err(|e| {
        PyroError::Io(format!(
            "No se pudieron leer los metadatos del archivo: {e}"
        ))
    })?;
    let total_bytes = metadata.len();

    if let Some(app) = app_handle {
        let _ = app.emit(
            "sql-restore-progress",
            SqlRestoreProgressEvent {
                stage: "Leyendo y analizando archivo SQL...".to_string(),
                bytes_read: 0,
                total_bytes,
                statements_executed: 0,
                current_statement_preview: String::new(),
                percent_complete: 0.0,
            },
        );
        tokio::task::yield_now().await;
    }

    let mut sql_content = String::with_capacity(total_bytes as usize);
    file.read_to_string(&mut sql_content).await.map_err(|e| {
        PyroError::Io(format!(
            "No se pudo leer el contenido del archivo de respaldo: {e}"
        ))
    })?;

    // Create database if requested
    let target_db = req.target_database.trim();
    let engine = backend.engine();
    if engine == DbEngine::Oracle && !target_db.is_empty() {
        // Oracle schemas are users: PyroStudio does not create them here.
        let check = format!(
            "SELECT 1 FROM all_users WHERE username = {}",
            engine.dialect().string_literal(target_db)
        );
        let exists = backend
            .execute_query(&check, None)
            .await
            .map(|result| !result.rows.is_empty())
            .unwrap_or(false);
        if !exists {
            return Err(PyroError::InvalidOperation(format!(
                "El esquema destino '{target_db}' no existe en Oracle. Cree el usuario antes de restaurar."
            )));
        }
    } else if engine == DbEngine::Firebird
        && req.create_database_if_not_exists
        && !target_db.is_empty()
    {
        // Firebird connections are already bound to one database (D2); there
        // is no server-side CREATE DATABASE workflow in this restore path.
        return Err(PyroError::InvalidOperation(
            "Firebird: la restauración se ejecuta sobre la base de datos de la conexión. Cree o seleccione la base desde el perfil de conexión; PyroStudio no puede crearla desde aquí.".into(),
        ));
    } else if req.create_database_if_not_exists && !target_db.is_empty() {
        // PyroStudio's database level is a schema in PostgreSQL.
        let create_sql = if engine == DbEngine::Postgres {
            format!(
                "CREATE SCHEMA IF NOT EXISTS {};",
                engine.dialect().quote_identifier(target_db)?
            )
        } else if engine == DbEngine::SqlServer {
            // Also a schema in SQL Server; CREATE SCHEMA must start its batch.
            format!(
                "DECLARE @pyro_schema sysname = {};\n\
                 IF SCHEMA_ID(@pyro_schema) IS NULL\n\
                 BEGIN\n\
                     DECLARE @pyro_create nvarchar(400) = N'CREATE SCHEMA ' + QUOTENAME(@pyro_schema);\n\
                     EXEC (@pyro_create);\n\
                 END",
                engine.dialect().string_literal(target_db)
            )
        } else {
            format!(
                "CREATE DATABASE IF NOT EXISTS {} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;",
                quote_identifier(target_db)?
            )
        };
        backend.execute_query(&create_sql, None).await?;
    }

    // With a missing schema the search path falls back to `public`, so the
    // file's statements would run against the wrong schema.
    if matches!(engine, DbEngine::Postgres | DbEngine::SqlServer) && !target_db.is_empty() {
        let check = if engine == DbEngine::Postgres {
            format!(
                "SELECT 1 FROM pg_namespace WHERE nspname = {}",
                engine.dialect().string_literal(target_db)
            )
        } else {
            format!(
                "SELECT 1 WHERE SCHEMA_ID({}) IS NOT NULL",
                engine.dialect().string_literal(target_db)
            )
        };
        let exists = backend
            .execute_query(&check, None)
            .await
            .map(|result| !result.rows.is_empty())
            .unwrap_or(false);
        if !exists {
            let engine_name = if engine == DbEngine::Postgres {
                "PostgreSQL"
            } else {
                "SQL Server"
            };
            return Err(PyroError::InvalidOperation(format!(
                "El esquema destino '{target_db}' no existe en {engine_name}. Créelo o marque la opción para crearlo antes de restaurar."
            )));
        }
    }

    // Disable foreign keys if requested
    if req.disable_foreign_keys {
        let _ = backend
            .execute_query(
                foreign_keys_sql(engine, false),
                if target_db.is_empty() {
                    None
                } else {
                    Some(target_db)
                },
            )
            .await;
    }

    // Split SQL content into executable statements off the async runtime thread.
    // A SQL Server dump names its schema in every statement, so restoring it
    // into another schema renames them (`-- Source schema:` header).
    let remap_target =
        (engine == DbEngine::SqlServer && !target_db.is_empty()).then(|| target_db.to_string());
    let statements = tokio::task::spawn_blocking(move || {
        let statements = split_sql_statements_for_engine(&sql_content, engine);
        let source = remap_target
            .as_ref()
            .and(super::sqlserver::dump::source_schema(&sql_content));
        match (source, remap_target) {
            (Some(source), Some(target)) if source != target => statements
                .iter()
                .map(|s| super::sqlserver::dump::remap_schema(s, &source, &target))
                .collect(),
            _ => statements,
        }
    })
    .await
    .map_err(|e| PyroError::Io(format!("No se pudo analizar el archivo SQL: {e}")))?;
    let total_stmts = statements.len();

    let mut successful_statements = 0;
    let mut failed_statements = 0;
    let mut errors = Vec::new();

    let db_context = if target_db.is_empty() {
        None
    } else {
        Some(target_db)
    };

    let mut last_progress_emit: Option<Instant> = None;

    for (idx, stmt) in statements.iter().enumerate() {
        let trimmed = stmt.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Preview string for progress
        let preview: String = trimmed.chars().take(80).collect();

        // Emit throttled progress (~20Hz max, plus first/last statement) to avoid flooding WebView IPC
        let should_emit = idx == 0
            || idx + 1 == total_stmts
            || last_progress_emit
                .map(|t| t.elapsed().as_millis() >= 50)
                .unwrap_or(true);
        if should_emit {
            if let Some(app) = app_handle {
                let pct = if total_stmts > 0 {
                    ((idx as f64) / (total_stmts as f64)) * 100.0
                } else {
                    0.0
                };

                let _ = app.emit(
                    "sql-restore-progress",
                    SqlRestoreProgressEvent {
                        stage: "Ejecutando sentencias SQL...".to_string(),
                        bytes_read: (total_bytes * (idx as u64)) / (total_stmts.max(1) as u64),
                        total_bytes,
                        statements_executed: (idx + 1) as u64,
                        current_statement_preview: preview.clone(),
                        percent_complete: pct,
                    },
                );
                last_progress_emit = Some(Instant::now());
                tokio::task::yield_now().await;
            }
        }

        // Execute statement
        let with_setup;
        let statement = if engine == DbEngine::Postgres && creates_postgres_routine(trimmed) {
            // Over the HTTP tunnel every statement is its own request, so the
            // dump's `SET check_function_bodies = false` is gone by now and a
            // LANGUAGE sql body that names a later table would be rejected.
            with_setup = format!("SET check_function_bodies = false; {trimmed}");
            with_setup.as_str()
        } else {
            trimmed
        };
        match backend.execute_query(statement, db_context).await {
            Ok(_) => {
                successful_statements += 1;
            }
            Err(e) => {
                failed_statements += 1;
                let err_msg = format!("Error en sentencia #{}: {} (SQL: {})", idx + 1, e, preview);
                errors.push(err_msg.clone());

                if req.stop_on_error {
                    // Re-enable foreign keys before exiting if needed
                    if req.disable_foreign_keys {
                        let _ = backend
                            .execute_query(foreign_keys_sql(engine, true), db_context)
                            .await;
                    }
                    return Err(PyroError::Database(format!(
                        "Restauración detenida por error en sentencia #{}: {e}",
                        idx + 1
                    )));
                }
            }
        }
    }

    // Re-enable foreign keys if disabled
    if req.disable_foreign_keys {
        let _ = backend
            .execute_query(foreign_keys_sql(engine, true), db_context)
            .await;
    }

    // Final completion event
    if let Some(app) = app_handle {
        let _ = app.emit(
            "sql-restore-progress",
            SqlRestoreProgressEvent {
                stage: "Restauración finalizada.".to_string(),
                bytes_read: total_bytes,
                total_bytes,
                statements_executed: total_stmts as u64,
                current_statement_preview: "Completado".to_string(),
                percent_complete: 100.0,
            },
        );
    }

    Ok(SqlRestoreSummary {
        target_database: req.target_database,
        total_statements: total_stmts,
        successful_statements,
        failed_statements,
        errors,
        duration_ms: start_time.elapsed().as_millis() as u64,
        bytes_processed: total_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_dollar_quoted_bodies_keep_their_semicolons() {
        let sql = "CREATE FUNCTION f() RETURNS int AS $$\nBEGIN\n  RETURN 1; -- x;\nEND;\n$$ LANGUAGE plpgsql;\n\
                   DO $body$ BEGIN PERFORM 1; END $body$;\n\
                   SELECT $1::int, 'a;b', E'it\\'s;', \"col;name\" FROM t;\n\
                   -- final; comment\n\
                   SELECT `x;y`";
        let stmts = split_sql_statements_for_engine(sql, DbEngine::Postgres);
        assert_eq!(stmts.len(), 5, "{stmts:?}");
        assert!(stmts[0].starts_with("CREATE FUNCTION") && stmts[0].ends_with("LANGUAGE plpgsql"));
        assert_eq!(stmts[1], "DO $body$ BEGIN PERFORM 1; END $body$");
        assert_eq!(
            stmts[2],
            "SELECT $1::int, 'a;b', E'it\\'s;', \"col;name\" FROM t"
        );
        // Backticks mean nothing in PostgreSQL.
        assert!(stmts[3].ends_with("SELECT `x"));
        assert_eq!(stmts[4], "y`");
    }

    #[test]
    fn postgres_backslash_is_literal_in_standard_strings() {
        let stmts = split_sql_statements_for_engine("SELECT 'C:\\'; SELECT 2;", DbEngine::Postgres);
        assert_eq!(stmts, vec!["SELECT 'C:\\'", "SELECT 2"]);
    }

    #[test]
    fn postgres_routine_statements_are_detected() {
        assert!(creates_postgres_routine(
            "-- Routine x\nCREATE OR REPLACE FUNCTION x() RETURNS int LANGUAGE sql AS $$ SELECT 1 $$"
        ));
        assert!(creates_postgres_routine(
            "create procedure p() language sql as $$ $$"
        ));
        assert!(!creates_postgres_routine("CREATE TABLE functions (id int)"));
        assert!(!creates_postgres_routine("-- CREATE FUNCTION\nSELECT 1"));
    }

    #[test]
    fn dollar_tags_are_recognized() {
        let tag = |s: &str| {
            dollar_quote_tag(&s.chars().collect::<Vec<_>>())
                .map(|t| t.into_iter().collect::<String>())
        };
        assert_eq!(tag("$$ x"), Some("$$".into()));
        assert_eq!(tag("$fn_1$ x"), Some("$fn_1$".into()));
        assert_eq!(tag("$1 x"), None);
        assert_eq!(tag("$a b$"), None);
    }

    #[test]
    fn sqlite_backslash_is_literal() {
        let sql = "INSERT INTO t VALUES ('C:\\'); SELECT 1;";
        assert_eq!(
            split_sql_statements_for_engine(sql, DbEngine::Sqlite).len(),
            2
        );
    }

    #[test]
    fn test_split_simple_statements() {
        let sql = "CREATE TABLE users (id INT PRIMARY KEY); INSERT INTO users VALUES (1); SELECT * FROM users;";
        let stmts = split_sql_statements(sql);
        assert_eq!(stmts.len(), 3);
        assert_eq!(stmts[0], "CREATE TABLE users (id INT PRIMARY KEY)");
        assert_eq!(stmts[1], "INSERT INTO users VALUES (1)");
        assert_eq!(stmts[2], "SELECT * FROM users");
    }

    #[test]
    fn test_split_statements_with_quoted_semicolons() {
        let sql = "INSERT INTO logs (message) VALUES ('Hello; World;'); INSERT INTO logs VALUES (\"Another; one;\");";
        let stmts = split_sql_statements(sql);
        assert_eq!(stmts.len(), 2);
        assert_eq!(
            stmts[0],
            "INSERT INTO logs (message) VALUES ('Hello; World;')"
        );
        assert_eq!(stmts[1], "INSERT INTO logs VALUES (\"Another; one;\")");
    }

    #[test]
    fn frontend_delimiter_wrapper_keeps_the_trigger_whole() {
        // #51: the editor wraps a BEGIN ... END statement like this before sending it.
        let body = "CREATE TRIGGER trg BEFORE INSERT ON t FOR EACH ROW\nBEGIN\n  SET NEW.a = 0;\n  SET NEW.b = 1;\nEND";
        let wrapped = format!("DELIMITER $$\n{body}\n$$\nDELIMITER ;");
        assert_eq!(split_sql_statements(&wrapped), vec![body.to_string()]);
        assert_eq!(
            split_sql_statements_for_engine(&wrapped, DbEngine::Sqlite),
            vec![body.to_string()]
        );
    }

    #[test]
    fn test_split_statements_with_custom_delimiters() {
        let sql = r#"
CREATE TABLE t1 (id INT);

DELIMITER //
CREATE PROCEDURE get_users()
BEGIN
    SELECT * FROM users;
    SELECT * FROM logs;
END //
DELIMITER ;

SELECT 1;
"#;
        let stmts = split_sql_statements(sql);
        assert_eq!(stmts.len(), 3);
        assert_eq!(stmts[0], "CREATE TABLE t1 (id INT)");
        assert!(stmts[1].contains("CREATE PROCEDURE get_users()"));
        assert!(stmts[1].contains("SELECT * FROM users;"));
        assert_eq!(stmts[2], "SELECT 1");
    }

    #[test]
    fn test_split_statements_with_comments() {
        let sql = r#"
-- This is a comment with a ; semicolon
# Another comment with ;
/* Multi-line comment ;
   with semicolon */
CREATE TABLE test (id INT);
SELECT 1; -- inline comment ;
"#;
        let stmts = split_sql_statements(sql);
        assert_eq!(stmts.len(), 2);
        assert!(stmts[0].contains("CREATE TABLE test (id INT)"));
        assert!(stmts[1].contains("SELECT 1"));
    }

    #[test]
    fn test_mysql_double_dash_requires_whitespace() {
        // In MySQL/MariaDB, `--` without following whitespace is not a comment.
        let sql = "SELECT 1--x;\nSELECT 2;";
        let stmts_mysql = split_sql_statements_for_engine(sql, DbEngine::MySql);
        assert_eq!(stmts_mysql.len(), 2);
        assert_eq!(stmts_mysql[0], "SELECT 1--x");
        assert_eq!(stmts_mysql[1], "SELECT 2");

        // In SQLite, `--` starts a comment even without whitespace.
        let sql_sqlite = "SELECT 1--x;\nSELECT 2;";
        let stmts_sqlite = split_sql_statements_for_engine(sql_sqlite, DbEngine::Sqlite);
        assert_eq!(stmts_sqlite.len(), 1);
    }

    #[test]
    fn test_mysql_double_dash_with_whitespace_is_comment() {
        let sql = "SELECT 1; -- this is a comment\nSELECT 2;";
        let stmts = split_sql_statements_for_engine(sql, DbEngine::MySql);
        assert_eq!(stmts.len(), 2);
        assert_eq!(stmts[0], "SELECT 1");
        assert!(stmts[1].contains("SELECT 2"));

        let sql_tab = "SELECT 1; --\tcomment with tab\nSELECT 2;";
        let stmts_tab = split_sql_statements_for_engine(sql_tab, DbEngine::MySql);
        assert_eq!(stmts_tab.len(), 2);
        assert_eq!(stmts_tab[0], "SELECT 1");
    }

    #[test]
    fn test_mysql_hash_comment() {
        let sql = "SELECT 1; # this is a hash comment\nSELECT 2;";
        let stmts = split_sql_statements_for_engine(sql, DbEngine::MySql);
        assert_eq!(stmts.len(), 2);
        assert_eq!(stmts[0], "SELECT 1");
        assert!(stmts[1].contains("SELECT 2"));
    }

    #[test]
    fn test_delimiter_with_comments() {
        let sql = r#"
-- Preceding comment
DELIMITER $$
-- Inside delimiter switch
CREATE FUNCTION f() RETURNS INT
BEGIN
    RETURN 1; -- inside body comment
END $$
DELIMITER ;
-- Trailing comment
"#;
        let stmts = split_sql_statements_for_engine(sql, DbEngine::MySql);
        assert_eq!(stmts.len(), 1);
        assert!(stmts[0].contains("CREATE FUNCTION f()"));
        assert!(stmts[0].contains("RETURN 1;"));
    }

    #[test]
    fn test_block_comment_handling() {
        let sql = "/* Block comment with ; semicolon */ SELECT 1; /* inline block ; */ SELECT 2;";
        let stmts = split_sql_statements_for_engine(sql, DbEngine::MySql);
        assert_eq!(stmts.len(), 2);
        assert!(stmts[0].contains("SELECT 1"));
        assert!(stmts[1].contains("SELECT 2"));
    }

    #[tokio::test]
    async fn sqlite_restore_disable_foreign_keys_persists_on_dedicated_session() {
        let dir = std::env::temp_dir().join(format!(
            "pyro_restore_fk_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.sqlite");
        let sql_path = dir.join("dump.sql");

        crate::db::sqlite::connect::create_database_file(db_path.to_str().unwrap())
            .await
            .unwrap();
        let (backend, _) =
            crate::db::sqlite::connect::open_backend(db_path.to_str().unwrap(), false)
                .await
                .unwrap();

        // Insert child row BEFORE parent row — fails unless PRAGMA foreign_keys = OFF persists.
        std::fs::write(
            &sql_path,
            "CREATE TABLE parent (id INTEGER PRIMARY KEY);\n\
             CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER NOT NULL REFERENCES parent(id));\n\
             INSERT INTO child (id, parent_id) VALUES (1, 10);\n\
             INSERT INTO parent (id) VALUES (10);\n",
        )
        .unwrap();

        let summary = execute_sql_restore(
            &backend,
            None,
            SqlRestoreRequest {
                file_path: sql_path.to_string_lossy().to_string(),
                target_database: String::new(),
                create_database_if_not_exists: false,
                disable_foreign_keys: true,
                stop_on_error: true,
            },
        )
        .await
        .expect("restore with disable_foreign_keys should succeed");
        assert_eq!(summary.failed_statements, 0);
        assert_eq!(summary.successful_statements, 4);

        // Verify foreign_keys was re-enabled after restore
        let check = backend
            .execute_query("PRAGMA foreign_keys;", None)
            .await
            .unwrap();
        assert_eq!(check.rows[0][0], serde_json::json!(1));

        backend.close().await;
        std::fs::remove_dir_all(&dir).ok();
    }
}
