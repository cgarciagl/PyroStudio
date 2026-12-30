use super::dialect::Dialect;
use super::error::PyroError;

/// Quotes an SQL identifier using MySQL backticks without length validation, escaping internal backticks.
pub fn quote_ident_mysql(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// Escapes special characters in an SQL string literal for MySQL/MariaDB.
pub fn escape_sql_string(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len() + 16);
    for ch in input.chars() {
        match ch {
            '\0' => escaped.push_str("\\0"),
            '\'' => escaped.push_str("\\'"),
            '\"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            '\\' => escaped.push_str("\\\\"),
            '\x1a' => escaped.push_str("\\Z"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Formats a string as a quoted SQL literal for the specified dialect.
/// Returns a string enclosed in single quotes `'...'`.
/// For MySQL/MariaDB, backslashes and single quotes are escaped using `escape_sql_string`.
/// For SQLite, single quotes are doubled and backslashes are preserved literally.
pub fn sql_string_literal(dialect: &dyn Dialect, s: &str) -> String {
    dialect.string_literal(s)
}

/// Validates that an SQL identifier (database, table, column, index name) is safe.
/// Rejects null bytes, control characters, empty strings, and overly long identifiers (>64 chars).
pub fn validate_identifier(name: &str) -> Result<(), PyroError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(PyroError::InvalidIdentifier(
            crate::tr!("db.sql_utils.__1").into(),
        ));
    }
    if trimmed.len() > 64 {
        return Err(PyroError::InvalidIdentifier(crate::tr!(
            "db.sql_utils.__2",
            trimmed = trimmed
        )));
    }
    if trimmed.contains('\0') {
        return Err(PyroError::InvalidIdentifier(
            crate::tr!("db.sql_utils.__3").into(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(PyroError::InvalidIdentifier(
            crate::tr!("db.sql_utils._b1").into(),
        ));
    }
    Ok(())
}

/// Quotes an SQL identifier using MariaDB/MySQL backticks: `name`.
/// Any internal backtick is escaped by doubling it: ``.
pub fn quote_identifier(name: &str) -> Result<String, PyroError> {
    validate_identifier(name)?;
    let escaped = name.trim().replace('`', "``");
    Ok(format!("`{escaped}`"))
}

/// Qualifies a table name as `database`.`table` if database is provided, or `table` otherwise.
pub fn qualify_table(database: Option<&str>, table: &str) -> Result<String, PyroError> {
    let quoted_table = quote_identifier(table)?;
    if let Some(db) = database {
        let db_trim = db.trim();
        if !db_trim.is_empty() {
            let quoted_db = quote_identifier(db_trim)?;
            return Ok(format!("{quoted_db}.{quoted_table}"));
        }
    }
    Ok(quoted_table)
}

/// Returns true if `sql` alters session-level state (variables, temp tables, active schema, pragmas, etc.)
/// which must not leak to subsequent pooled connections.
pub fn statement_alters_session_state(sql: &str) -> bool {
    use crate::db::safe_mode::Token;
    let tokens = crate::db::safe_mode::tokenize_sql(sql);
    // Multi-statement text (`SELECT 1; USE other;`): inspect every statement.
    tokens
        .split(|t| matches!(t, Token::Semicolon))
        .any(tokens_alter_session_state)
}

fn tokens_alter_session_state(tokens: &[crate::db::safe_mode::Token]) -> bool {
    let words: Vec<String> = tokens
        .iter()
        .filter_map(|t| match t {
            crate::db::safe_mode::Token::Word(w) => Some(w.to_ascii_uppercase()),
            _ => None,
        })
        .collect();

    // Check if the statement mutates session variables using := (e.g. SELECT @var := 1)
    let has_assignment_op = tokens.windows(2).any(|w| {
        matches!(
            (&w[0], &w[1]),
            (
                crate::db::safe_mode::Token::Symbol(':'),
                crate::db::safe_mode::Token::Symbol('=')
            )
        )
    });
    let has_at = words.iter().any(|w| w.starts_with('@'));
    if has_at && has_assignment_op {
        return true;
    }

    let Some(first) = words.first() else {
        return false;
    };

    match first.as_str() {
        "SET" | "USE" | "PRAGMA" | "ATTACH" | "DETACH" | "PREPARE" | "DEALLOCATE" | "LOCK"
        | "UNLOCK" | "BEGIN" | "START" => true,
        _ => {
            // Check for temporary tables: CREATE [TEMPORARY|TEMP] TABLE or DROP [TEMPORARY|TEMP] TABLE
            let has_temp = words.iter().any(|w| w == "TEMPORARY" || w == "TEMP");
            let has_table = words.iter().any(|w| w == "TABLE");
            has_temp && has_table
        }
    }
}

/// Functions that only compute. Any other may write rows, so it has to run to the end.
const PURE_FUNCTIONS: &[&str] = &[
    "ABS",
    "AVG",
    "CAST",
    "CEIL",
    "CEILING",
    "CHAR_LENGTH",
    "COALESCE",
    "CONCAT",
    "CONCAT_WS",
    "CONVERT",
    "COUNT",
    "DATE",
    "DATEDIFF",
    "DATE_FORMAT",
    "DATE_PART",
    "DATE_TRUNC",
    "DAY",
    "DENSE_RANK",
    "EXTRACT",
    "FIRST_VALUE",
    "FLOOR",
    "FORMAT",
    "GREATEST",
    "HOUR",
    "IF",
    "IFNULL",
    "LAG",
    "LAST_VALUE",
    "LEAD",
    "LEAST",
    "LEFT",
    "LENGTH",
    "LOWER",
    "LTRIM",
    "MAX",
    "MIN",
    "MINUTE",
    "MOD",
    "MONTH",
    "NOW",
    "NULLIF",
    "RANK",
    "REPLACE",
    "RIGHT",
    "ROUND",
    "ROW_NUMBER",
    "RTRIM",
    "SUBSTR",
    "SUBSTRING",
    "SUM",
    "TO_CHAR",
    "TO_DATE",
    "TRIM",
    "TRUNC",
    "UPPER",
    "YEAR",
];
/// Words that may stand before a parenthesis without being a function, and types.
const BEFORE_PARENTHESIS: &[&str] = &[
    "ALL",
    "AND",
    "ANY",
    "AS",
    "BY",
    "CASE",
    "CHAR",
    "DECIMAL",
    "DISTINCT",
    "ELSE",
    "EXCEPT",
    "EXISTS",
    "FROM",
    "HAVING",
    "IN",
    "INTERSECT",
    "JOIN",
    "LIKE",
    "LIMIT",
    "NOT",
    "NUMERIC",
    "OFFSET",
    "ON",
    "OR",
    "OVER",
    "SELECT",
    "SOME",
    "THEN",
    "UNION",
    "USING",
    "VARCHAR",
    "WHEN",
    "WHERE",
];

/// Words of a statement that does more than read. SQL Server needs no semicolon between
/// two statements, so any of them may start another one.
const OTHER_STATEMENTS: &[&str] = &[
    "ALTER",
    "BACKUP",
    "BEGIN",
    "BULK",
    "CALL",
    "CHECKPOINT",
    "CLOSE",
    "COMMIT",
    "CREATE",
    "DBCC",
    "DEALLOCATE",
    "DECLARE",
    "DELETE",
    "DENY",
    "DISABLE",
    "DROP",
    "ENABLE",
    "EXEC",
    "EXECUTE",
    "GRANT",
    "IF",
    "INSERT",
    "INTO",
    "KILL",
    "MERGE",
    "NEXT",
    "OPEN",
    "PRINT",
    "RAISERROR",
    "RECEIVE",
    "RECONFIGURE",
    "RESTORE",
    "REVERT",
    "REVOKE",
    "ROLLBACK",
    "SAVE",
    "SEND",
    "SET",
    "SHUTDOWN",
    "SQL_CALC_FOUND_ROWS",
    "THROW",
    "TRUNCATE",
    "UPDATE",
    "UPDATETEXT",
    "USE",
    "WAITFOR",
    "WHILE",
    "WRITETEXT",
];

/// Whether `sql` is one query that surely does nothing but read: leaving it half-way,
/// once there are enough rows to show, loses nothing. When in doubt, it is not.
pub fn only_reads(sql: &str) -> bool {
    use crate::db::safe_mode::Token;
    let tokens = crate::db::safe_mode::tokenize_sql(sql);
    let mut statements = tokens
        .split(|token| matches!(token, Token::Semicolon))
        .filter(|statement| !statement.is_empty());
    let (Some(statement), None) = (statements.next(), statements.next()) else {
        return false;
    };
    let word = |token: &Token| match token {
        Token::Word(word) => Some(word.to_ascii_uppercase()),
        _ => None,
    };
    if !matches!(
        statement.first().and_then(word).as_deref(),
        Some("SELECT" | "WITH")
    ) || tokens_alter_session_state(statement)
    {
        return false;
    }
    // A second SELECT that is neither inside parentheses nor joined by a UNION is
    // another result set.
    let (mut depth, mut selects) = (0_usize, 0_usize);
    for (index, token) in statement.iter().enumerate() {
        match token {
            Token::ParenthesisOpen => depth += 1,
            Token::ParenthesisClose => depth = depth.saturating_sub(1),
            Token::Word(name) if depth == 0 && name.eq_ignore_ascii_case("SELECT") => {
                let previous = index.checked_sub(1).and_then(|at| word(&statement[at]));
                let is_joined = matches!(
                    previous.as_deref(),
                    Some("UNION" | "ALL" | "DISTINCT" | "EXCEPT" | "INTERSECT")
                );
                selects += usize::from(!is_joined);
            }
            _ => {}
        }
    }
    if selects > 1 {
        return false;
    }
    statement.iter().enumerate().all(|(index, token)| {
        let is_call = matches!(statement.get(index + 1), Some(Token::ParenthesisOpen));
        match token {
            Token::Word(name) => {
                let name = name.to_ascii_uppercase();
                let is_known = |list: &[&str]| list.contains(&name.as_str());
                let is_own = index > 0 && matches!(statement[index - 1], Token::Symbol('.'));
                if is_call {
                    !is_own && (is_known(PURE_FUNCTIONS) || is_known(BEFORE_PARENTHESIS))
                } else {
                    !is_known(OTHER_STATEMENTS)
                }
            }
            Token::Symbol(_) | Token::ParenthesisOpen | Token::ParenthesisClose => true,
            _ => !is_call,
        }
    })
}

/// Whether `sql` names `identifier` as a whole word, case-insensitive:
/// `TR_A2` does not mention `TR_A`. Used to tell a renamed routine or
/// trigger from one saved under the same name.
pub fn mentions_identifier(sql: &str, identifier: &str) -> bool {
    let haystack = sql.to_uppercase();
    let needle = identifier.trim().to_uppercase();
    if needle.is_empty() {
        return false;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut start = 0;
    while let Some(found) = haystack[start..].find(&needle) {
        let begin = start + found;
        let end = begin + needle.len();
        let before = haystack[..begin].chars().next_back();
        let after = haystack[end..].chars().next();
        if !before.is_some_and(is_word) && !after.is_some_and(is_word) {
            return true;
        }
        start = begin + haystack[begin..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// `SHOW CREATE TRIGGER` returns the text as it was typed, so `db`.`trigger` and
/// `db`.`table` would send the copy back to the original database when restoring
/// into another one. Only the header (before FOR EACH ROW) is changed.
pub fn unqualify_trigger_ddl(ddl: &str, database: &str) -> String {
    let header_end = regex::Regex::new(r"(?i)\bFOR\s+EACH\s+ROW\b")
        .ok()
        .and_then(|re| re.find(ddl))
        .map_or(ddl.len(), |m| m.start());
    let (header, body) = ddl.split_at(header_end);
    let name = format!(
        "(?:{}|{})",
        regex::escape(&quote_ident_mysql(database)),
        regex::escape(database)
    );
    let pattern = format!(r"(?i)(\bTRIGGER\s+(?:IF\s+NOT\s+EXISTS\s+)?|\bON\s+){name}\s*\.\s*");
    let header = match regex::Regex::new(&pattern) {
        Ok(re) => re.replace_all(header, "$1").into_owned(),
        Err(_) => header.to_string(),
    };
    header + body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_read_can_be_left_half_way() {
        for sql in [
            "SELECT * FROM ventas",
            "select a.id, count(*), 'delete' from s.ventas a where a.x in (1, 2) group by a.id;",
            "WITH t AS (SELECT 1 AS x) SELECT x, ROUND(x, 2) FROM t -- all",
            "SELECT id FROM a WHERE id IN (SELECT id FROM b) UNION ALL SELECT id FROM c",
            "SELECT \"Total\" FROM \"Ventas\" ORDER BY 1",
        ] {
            assert!(only_reads(sql), "{sql}");
        }
        for sql in [
            "SELECT archive_order(id) FROM orders",
            "SELECT shop.round(id) FROM orders",
            "SELECT \"writes\"(id) FROM orders",
            "SELECT * INTO copy FROM orders",
            "SELECT * FROM orders FOR UPDATE",
            "WITH gone AS (DELETE FROM orders RETURNING id) SELECT * FROM gone",
            "SELECT @n := @n + 1 FROM orders",
            "SELECT 1; DELETE FROM orders",
            "SELECT * FROM orders EXEC archive_orders",
            "SELECT * FROM orders WHERE id IN (1) SELECT * FROM customers",
            "SELECT NEXT VALUE FOR folio FROM orders",
            "CALL report()",
            "SHOW TABLES",
            "",
        ] {
            assert!(!only_reads(sql), "{sql}");
        }
    }

    #[test]
    fn mentions_identifier_matches_whole_words() {
        assert!(mentions_identifier("CREATE TRIGGER tr_a FOR t", "TR_A"));
        assert!(mentions_identifier("CREATE TRIGGER \"TR_A\" FOR t", "TR_A"));
        assert!(!mentions_identifier("CREATE TRIGGER TR_A2 FOR t", "TR_A"));
        assert!(!mentions_identifier("CREATE TRIGGER X_TR_A FOR t", "TR_A"));
        assert!(mentions_identifier("TR_A2 y TR_A", "TR_A"));
    }

    #[test]
    fn test_quote_identifier_valid() {
        assert_eq!(quote_identifier("users").unwrap(), "`users`");
        assert_eq!(quote_identifier("my_table").unwrap(), "`my_table`");
        assert_eq!(
            quote_identifier("with`backtick").unwrap(),
            "`with``backtick`"
        );
    }

    #[test]
    fn test_quote_identifier_invalid() {
        assert!(quote_identifier("").is_err());
        assert!(quote_identifier("   ").is_err());
        assert!(quote_identifier("with\0null").is_err());
        let too_long = "a".repeat(65);
        assert!(quote_identifier(&too_long).is_err());
    }

    #[test]
    fn test_qualify_table() {
        assert_eq!(
            qualify_table(Some("my_db"), "users").unwrap(),
            "`my_db`.`users`"
        );
        assert_eq!(qualify_table(None, "users").unwrap(), "`users`");
        assert_eq!(qualify_table(Some(""), "users").unwrap(), "`users`");
    }

    #[test]
    fn trigger_copies_do_not_name_their_original_database() {
        let ddl = "CREATE DEFINER=`root`@`%` TRIGGER `shop`.`t1`\nBEFORE INSERT ON `shop`.`orders`\nFOR EACH ROW\nBEGIN INSERT INTO log SELECT 1 FROM a JOIN b ON shop.x = 1; END";
        assert_eq!(
            unqualify_trigger_ddl(ddl, "shop"),
            "CREATE DEFINER=`root`@`%` TRIGGER `t1`\nBEFORE INSERT ON `orders`\nFOR EACH ROW\nBEGIN INSERT INTO log SELECT 1 FROM a JOIN b ON shop.x = 1; END"
        );
        assert_eq!(
            unqualify_trigger_ddl(
                "CREATE TRIGGER t AFTER DELETE ON other.x FOR EACH ROW SET @a=1",
                "shop"
            ),
            "CREATE TRIGGER t AFTER DELETE ON other.x FOR EACH ROW SET @a=1"
        );
    }

    #[test]
    fn test_statement_alters_session_state() {
        // Variables and session settings
        assert!(statement_alters_session_state("SET @my_var = 42;"));
        assert!(statement_alters_session_state("set session sql_mode = '';"));
        assert!(statement_alters_session_state(
            "/* comment */ SET NAMES utf8mb4;"
        ));
        assert!(statement_alters_session_state(
            "SELECT @counter := @counter + 1;"
        ));

        // Schema navigation and locking
        assert!(statement_alters_session_state("USE production;"));
        assert!(statement_alters_session_state("LOCK TABLES users WRITE;"));
        assert!(statement_alters_session_state("UNLOCK TABLES;"));

        // Temporary tables
        assert!(statement_alters_session_state(
            "CREATE TEMPORARY TABLE #temp (id int);"
        ));
        assert!(statement_alters_session_state(
            "CREATE TEMP TABLE t (id int);"
        ));
        assert!(statement_alters_session_state(
            "DROP TEMPORARY TABLE IF EXISTS #temp;"
        ));

        // SQLite pragmas and attached databases
        assert!(statement_alters_session_state("PRAGMA foreign_keys = ON;"));
        assert!(statement_alters_session_state(
            "ATTACH DATABASE 'aux.db' AS aux;"
        ));
        assert!(statement_alters_session_state("DETACH DATABASE aux;"));

        // Normal queries do not alter session state
        assert!(!statement_alters_session_state(
            "SELECT * FROM users WHERE id = 1;"
        ));
        assert!(!statement_alters_session_state(
            "INSERT INTO logs (msg) VALUES ('ok');"
        ));
        assert!(!statement_alters_session_state(
            "UPDATE users SET name = 'Carlos' WHERE id = 1;"
        ));
        assert!(!statement_alters_session_state(
            "DELETE FROM tokens WHERE expired = 1;"
        ));
    }

    #[test]
    fn test_sql_string_literal_mysql_and_sqlite() {
        use super::super::dialect::{MYSQL_DIALECT, SQLITE_DIALECT};

        // MySQL escaping: backslashes and single quotes
        assert_eq!(sql_string_literal(&MYSQL_DIALECT, "a'b"), "'a\\'b'");
        assert_eq!(sql_string_literal(&MYSQL_DIALECT, "a\\"), "'a\\\\'");
        assert_eq!(
            sql_string_literal(&MYSQL_DIALECT, "a\\' OR 1=1 -- "),
            "'a\\\\\\' OR 1=1 -- '"
        );

        // SQLite escaping: only single quotes doubled, backslashes preserved
        assert_eq!(sql_string_literal(&SQLITE_DIALECT, "a'b"), "'a''b'");
        assert_eq!(sql_string_literal(&SQLITE_DIALECT, "a\\"), "'a\\'");
        assert_eq!(
            sql_string_literal(&SQLITE_DIALECT, "a\\' OR 1=1 -- "),
            "'a\\'' OR 1=1 -- '"
        );
    }
}

#[cfg(test)]
mod session_state_tests {
    use super::*;

    #[test]
    fn detects_state_change_in_later_statement() {
        assert!(statement_alters_session_state("SELECT 1; USE other_db;"));
        assert!(statement_alters_session_state("SELECT 1;\nSET @a = 1"));
        assert!(!statement_alters_session_state("SELECT 1; SELECT 2;"));
    }
}
