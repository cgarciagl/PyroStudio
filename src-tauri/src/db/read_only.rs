//! Read-only connections.
//!
//! A connection marked `read_only` is enforced in the backend: every SQL text
//! is checked statement by statement and any data write (cell edits, row
//! deletes, transactions, bound-parameter writes) is refused before it reaches
//! the engine. The UI only mirrors this rule; it is not the authority.

use super::engine::DbEngine;
use super::error::PyroError;
use super::safe_mode::{split_statements, tokenize_sql_for_engine, Token};

/// Statements allowed as the leading keyword of a read-only statement.
const READ_LEADS: &[&str] = &[
    "SELECT",
    "SHOW",
    "DESCRIBE",
    "DESC",
    "EXPLAIN",
    "WITH",
    "VALUES",
    "TABLE",
    "USE",
    "PRAGMA",
    // DuckDB.
    "FROM",
    "SUMMARIZE",
    "PIVOT",
    "UNPIVOT",
];

/// Keywords that turn an otherwise read-only statement into a write or a lock.
const WRITE_WORDS: &[&str] = &[
    "INSERT",
    "UPDATE",
    "DELETE",
    "REPLACE",
    "DROP",
    "TRUNCATE",
    "ALTER",
    "CREATE",
    "RENAME",
    "GRANT",
    "REVOKE",
    "CALL",
    "LOAD",
    "OUTFILE",
    "DUMPFILE",
    "LOCK",
    "HANDLER",
    "DO",
    "SET",
    "ATTACH",
    "DETACH",
    "EXECUTE",
    "EXEC",
    "MERGE",
    "RECREATE",
    "BULK",
    "BACKUP",
    "RESTORE",
    "DBCC",
    "RECONFIGURE",
    "SHUTDOWN",
];

/// Read-only SQLite PRAGMAs that are safe to query without arguments (`PRAGMA name`).
const READ_ONLY_PRAGMAS: &[&str] = &[
    "TABLE_INFO",
    "TABLE_XINFO",
    "TABLE_LIST",
    "INDEX_LIST",
    "INDEX_INFO",
    "INDEX_XINFO",
    "FOREIGN_KEY_LIST",
    "FOREIGN_KEY_CHECK",
    "DATABASE_LIST",
    "COLLATION_LIST",
    "COMPILE_OPTIONS",
    "FUNCTION_LIST",
    "MODULE_LIST",
    "PRAGMA_LIST",
    "INTEGRITY_CHECK",
    "QUICK_CHECK",
    "ENCODING",
    "JOURNAL_MODE",
    "FOREIGN_KEYS",
    "QUERY_ONLY",
    "PAGE_SIZE",
    "PAGE_COUNT",
    "FREELIST_COUNT",
    "CACHE_SIZE",
    "SYNCHRONOUS",
    "TEMP_STORE",
    "USER_VERSION",
    "SCHEMA_VERSION",
    "APPLICATION_ID",
    "BUSY_TIMEOUT",
    "DATA_VERSION",
    "LOCKING_MODE",
    "AUTO_VACUUM",
    "MMAP_SIZE",
    "WAL_AUTOCHECKPOINT",
];

/// Read-only SQLite PRAGMAs that legitimately accept a parenthesized target name
/// (e.g. `PRAGMA table_info(users)`). Any other `PRAGMA name(value)` is a mutation.
const INTROSPECTION_PRAGMAS_WITH_ARG: &[&str] = &[
    "TABLE_INFO",
    "TABLE_XINFO",
    "TABLE_LIST",
    "INDEX_LIST",
    "INDEX_INFO",
    "INDEX_XINFO",
    "FOREIGN_KEY_LIST",
    "FOREIGN_KEY_CHECK",
    "INTEGRITY_CHECK",
    "QUICK_CHECK",
];

pub fn read_only_error(detail: &str) -> PyroError {
    PyroError::ReadOnlyConnection(detail.to_string())
}

/// Returns `Ok` when every statement of `sql` only reads data (using MySQL quoting rules).
pub fn ensure_read_only_sql(sql: &str) -> Result<(), PyroError> {
    ensure_read_only_sql_for_engine(sql, DbEngine::MySql)
}

/// Returns `Ok` when every statement of `sql` only reads data under `engine`'s quoting rules.
pub fn ensure_read_only_sql_for_engine(sql: &str, engine: DbEngine) -> Result<(), PyroError> {
    let tokens = tokenize_sql_for_engine(sql, engine);
    if let Some(Token::UnclosedSyntax(_)) = tokens
        .iter()
        .find(|t| matches!(t, Token::UnclosedSyntax(_)))
    {
        return Err(read_only_error(&crate::tr!("db.read_only.__1")));
    }
    for statement in split_statements(&tokens) {
        check_statement(&statement)?;
    }
    Ok(())
}

fn check_pragma(tokens: &[Token]) -> Result<(), PyroError> {
    if tokens.iter().any(|t| matches!(t, Token::Symbol('='))) {
        return Err(read_only_error(&crate::tr!("db.read_only.__2")));
    }
    // Extract pragma name, skipping optional `schema.` prefix.
    let mut i = 1;
    if matches!(tokens.get(i + 1), Some(Token::Symbol('.'))) {
        i += 2;
    }
    let pragma_name = match tokens.get(i) {
        Some(Token::Word(w)) | Some(Token::BacktickIdentifier(w)) => w.to_ascii_uppercase(),
        _ => return Err(read_only_error(&crate::tr!("db.read_only.__3"))),
    };
    if !READ_ONLY_PRAGMAS.contains(&pragma_name.as_str()) {
        return Err(read_only_error(&crate::tr!(
            "db.read_only._b1",
            pragma_name = pragma_name
        )));
    }
    let has_parens = tokens
        .iter()
        .any(|t| matches!(t, Token::ParenthesisOpen | Token::ParenthesisClose));
    if has_parens && !INTROSPECTION_PRAGMAS_WITH_ARG.contains(&pragma_name.as_str()) {
        return Err(read_only_error(&crate::tr!(
            "db.read_only.__4",
            pragma_name = pragma_name
        )));
    }
    Ok(())
}

fn check_statement(tokens: &[Token]) -> Result<(), PyroError> {
    let mut words = tokens.iter().enumerate().filter_map(|(i, t)| match t {
        Token::Word(w) => Some((i, w.to_ascii_uppercase())),
        _ => None,
    });
    let Some((_, lead)) = words.next() else {
        return Ok(());
    };
    if !READ_LEADS.contains(&lead.as_str()) {
        return Err(read_only_error(&crate::tr!(
            "db.read_only._b2",
            lead = lead
        )));
    }
    if lead == "PRAGMA" {
        return check_pragma(tokens);
    }
    let mut first_after_lead = true;
    for (index, word) in words {
        if lead == "EXPLAIN" && first_after_lead && word == "ANALYZE" {
            return Err(read_only_error(&crate::tr!("db.read_only.__5")));
        }
        first_after_lead = false;
        // REPLACE(), INSERT() and friends are string functions, not statements.
        let is_call = matches!(tokens.get(index + 1), Some(Token::ParenthesisOpen));
        if !is_call && WRITE_WORDS.contains(&word.as_str()) {
            return Err(read_only_error(&format!("contiene '{word}'")));
        }
        if word == "INTO" {
            return Err(read_only_error("SELECT ... INTO"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duckdb_queries_without_select_only_read() {
        let check = |sql: &str| ensure_read_only_sql_for_engine(sql, DbEngine::DuckDb).is_ok();
        assert!(check("FROM ventas"));
        assert!(check(
            "SUMMARIZE ventas; PIVOT ventas ON anio USING sum(monto)"
        ));
        assert!(check("SELECT * REPLACE (monto * 2 AS monto) FROM ventas"));
        for sql in [
            "COPY ventas TO 'a.csv'",
            "EXPORT DATABASE 'x'",
            "INSTALL httpfs",
            "LOAD httpfs",
            "CHECKPOINT",
            "EXPLAIN ANALYZE DELETE FROM ventas",
        ] {
            assert!(!check(sql), "{sql}");
        }
    }

    fn allowed(sql: &str) -> bool {
        ensure_read_only_sql(sql).is_ok()
    }

    fn allowed_sqlite(sql: &str) -> bool {
        ensure_read_only_sql_for_engine(sql, DbEngine::Sqlite).is_ok()
    }

    #[test]
    fn allows_plain_reads() {
        assert!(allowed("SELECT * FROM t WHERE a = 1"));
        assert!(allowed("SHOW TABLES; DESCRIBE t"));
        assert!(allowed("EXPLAIN SELECT 1"));
        assert!(allowed("WITH x AS (SELECT 1) SELECT * FROM x"));
        assert!(allowed("USE `shop`"));
        assert!(allowed("PRAGMA table_info(t)"));
        assert!(allowed_sqlite("PRAGMA main.table_info('users')"));
        assert!(allowed_sqlite("PRAGMA query_only"));
        assert!(allowed_sqlite("PRAGMA journal_mode"));
        assert!(allowed(
            "SELECT REPLACE(name, 'a', 'b'), INSERT(s, 1, 2, 'x') FROM t"
        ));
        assert!(allowed("SELECT 'DROP TABLE t' AS texto"));
        assert!(allowed("SELECT `update` FROM t"));
    }

    #[test]
    fn rejects_writes_and_side_effects() {
        assert!(!allowed("UPDATE t SET a = 1"));
        assert!(!allowed("SELECT 1; DROP TABLE t"));
        assert!(!allowed("WITH x AS (SELECT 1) DELETE FROM t"));
        assert!(!allowed("SELECT * FROM t INTO OUTFILE '/tmp/x'"));
        assert!(!allowed("SELECT * FROM t FOR UPDATE"));
        assert!(!allowed("SELECT * FROM t LOCK IN SHARE MODE"));
        assert!(!allowed("SET GLOBAL read_only = 0"));
        assert!(!allowed("CALL purge()"));
        assert!(!allowed("PRAGMA journal_mode = WAL"));
        assert!(!allowed_sqlite("PRAGMA query_only(0)"));
        assert!(!allowed_sqlite("PRAGMA writable_schema(1)"));
        assert!(!allowed_sqlite("PRAGMA journal_mode(DELETE)"));
        assert!(!allowed_sqlite("PRAGMA user_version(99)"));
        assert!(!allowed_sqlite("PRAGMA wal_checkpoint(TRUNCATE)"));
        assert!(!allowed_sqlite("SELECT '\\'; DROP TABLE users; --'"));
        assert!(!allowed("EXPLAIN DELETE FROM t"));
        assert!(!allowed("EXPLAIN ANALYZE SELECT 1"));
        assert!(!allowed("SELECT 'sin cerrar"));
    }
}
