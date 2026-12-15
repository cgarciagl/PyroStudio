//! Firebird SQL helpers and statement splitter with `SET TERM` support.
//!
//! Firebird scripts use isql's `SET TERM <new> <old>` directive to change the
//! statement terminator around PSQL units (`CREATE PROCEDURE`, `CREATE TRIGGER`,
//! `CREATE FUNCTION`, `CREATE PACKAGE`, `EXECUTE BLOCK`) that contain `;`
//! inside their body. `SET TERM` is a client directive and is never sent to
//! the server.

/// PSQL object kinds whose definition contains `;` inside the body.
const PSQL_OBJECTS: [&str; 4] = ["PROCEDURE", "FUNCTION", "TRIGGER", "PACKAGE"];

/// Returns `sql` with leading whitespace, `--` line comments and `/* ... */`
/// block comments skipped.
pub fn strip_leading_comments(sql: &str) -> &str {
    let mut rest = sql.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("--") {
            rest = after
                .find('\n')
                .map_or("", |i| &after[i + 1..])
                .trim_start();
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after
                .find("*/")
                .map_or("", |i| &after[i + 2..])
                .trim_start();
        } else {
            return rest;
        }
    }
}

/// First `count` uppercase SQL words, skipping leading comments.
fn leading_words(sql: &str, count: usize) -> Vec<String> {
    strip_leading_comments(sql)
        .split(|c: char| c.is_whitespace() || c == '(' || c == ';' || c == '"')
        .filter(|w| !w.is_empty())
        .take(count)
        .map(str::to_ascii_uppercase)
        .collect()
}

/// True for PSQL units (`EXECUTE BLOCK`, `CREATE [OR ALTER] / RECREATE / ALTER
/// PROCEDURE|FUNCTION|TRIGGER|PACKAGE [BODY]`).
pub fn is_psql_unit(sql: &str) -> bool {
    let words = leading_words(sql, 5);
    match words.first().map(String::as_str) {
        Some("EXECUTE") => words.get(1).is_some_and(|w| w == "BLOCK"),
        Some("CREATE") => words[1..]
            .iter()
            .find(|w| !matches!(w.as_str(), "OR" | "ALTER"))
            .is_some_and(|w| PSQL_OBJECTS.contains(&w.as_str())),
        Some("RECREATE" | "ALTER") => words
            .get(1)
            .is_some_and(|w| PSQL_OBJECTS.contains(&w.as_str())),
        _ => false,
    }
}

/// Statements that control transaction boundaries explicitly: a script holding
/// one manages its own transaction instead of auto-committing each statement.
pub fn is_transaction_control(sql: &str) -> bool {
    let words = leading_words(sql, 2);
    match words.first().map(String::as_str) {
        Some("COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE") => true,
        Some("SET") => words.get(1).is_some_and(|w| w == "TRANSACTION"),
        _ => false,
    }
}

/// Plain queries (`SELECT`, `WITH`) that do not modify data.
pub fn is_query(sql: &str) -> bool {
    matches!(
        leading_words(sql, 1).first().map(String::as_str),
        Some("SELECT" | "WITH")
    )
}

/// Statements that never write user data on a read-only connection.
pub fn is_read_only_safe(sql: &str) -> bool {
    is_query(sql)
}

/// Session-altering statements (`SET TIME ZONE`, `SET BIND`, `SET STATEMENT TIMEOUT`,
/// `SET ROLE`, `ALTER SESSION`). The pooled connection should not be reused after these.
pub fn alters_session(sql: &str) -> bool {
    let words = leading_words(sql, 2);
    match words.first().map(String::as_str) {
        Some("ALTER") => words.get(1).is_some_and(|w| w == "SESSION"),
        Some("SET") => words.get(1).is_some_and(|w| {
            matches!(
                w.as_str(),
                "BIND"
                    | "DECFLOAT"
                    | "ROLE"
                    | "SESSION"
                    | "STATEMENT"
                    | "TIME"
                    | "TRUSTED"
                    | "DEBUG"
            )
        }),
        _ => false,
    }
}

/// Prepares a single statement to be sent to Firebird: strips outer whitespace
/// and trailing `;` (Firebird rejects a trailing `;` on prepared statements).
pub fn prepare(sql: &str) -> String {
    let mut text = sql.trim();
    if is_set_term_directive(text) {
        return String::new();
    }
    while let Some(before) = text.strip_suffix(';') {
        text = before.trim_end();
    }
    text.to_string()
}

fn is_set_term_directive(sql: &str) -> bool {
    let words = leading_words(sql, 2);
    words.first().is_some_and(|w| w == "SET") && words.get(1).is_some_and(|w| w == "TERM")
}

/// Closing delimiter for Firebird Q-strings (`q'{...}'`, `q'[...]'`, `q'(...)'`,
/// `q'<...>'`, or `q'!...!'`).
fn q_string_closing(open: char) -> char {
    match open {
        '{' => '}',
        '[' => ']',
        '(' => ')',
        '<' => '>',
        other => other,
    }
}

/// Parses a `SET TERM <new_term>` statement (terminator already stripped) and
/// returns the new terminator if valid.
fn parse_set_term(stmt: &str) -> Option<String> {
    let rest = strip_leading_comments(stmt);
    let mut chars = rest.chars().peekable();
    // Expect "SET"
    let first: String = chars.by_ref().take_while(|c| !c.is_whitespace()).collect();
    if !first.eq_ignore_ascii_case("SET") {
        return None;
    }
    while chars.peek().is_some_and(|c| c.is_whitespace()) {
        chars.next();
    }
    let second: String = chars.by_ref().take_while(|c| !c.is_whitespace()).collect();
    if !second.eq_ignore_ascii_case("TERM") {
        return None;
    }
    while chars.peek().is_some_and(|c| c.is_whitespace()) {
        chars.next();
    }
    let remainder: String = chars.collect();
    let new_term = remainder.split_whitespace().next()?.trim();
    if new_term.is_empty() {
        None
    } else {
        Some(new_term.to_string())
    }
}

/// Checks if `bytes[i..]` starts with `term` (with case-sensitive match).
fn starts_with_term(s: &str, byte_idx: usize, term: &str) -> bool {
    s.get(byte_idx..byte_idx + term.len()) == Some(term)
}

/// Splits a Firebird SQL script into individual executable statements.
///
/// Supports:
/// - `SET TERM <new> <old>` (client directive, not emitted)
/// - `--` line comments and `/* ... */` block comments
/// - Single-quoted strings `'...'` with `''` escapes
/// - Firebird Q-strings `q'{...}'`, `Q'[...]'`, `q'(...)'`, `q'<...>'`, `q'!...!'`
/// - Double-quoted identifiers `"..."` with `""` escapes
/// - Standalone PSQL units without `SET TERM` (when a single statement in the
///   editor is `CREATE PROCEDURE ... BEGIN ... END;` or `EXECUTE BLOCK ... END;`)
pub fn split_script(script: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut term = ";".to_string();
    let bytes = script.as_bytes();
    let len = script.len();
    let mut i = 0;
    let mut start = 0;

    // Track PSQL BEGIN/END nesting only when terminator is still `;` and the
    // current statement starts as a PSQL unit (e.g. user ran a single
    // `EXECUTE BLOCK` or `CREATE PROCEDURE` without `SET TERM`).
    let mut psql_mode: Option<bool> = None;
    let mut begin_depth: usize = 0;

    while i < len {
        let ch = script[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();

        // 1. Line comment `-- ... \n`
        if ch == '-' && bytes.get(i + 1) == Some(&b'-') {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // 2. Block comment `/* ... */`
        if ch == '/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }

        // 3. Firebird Q-string: `q'<delim>...<close>'` or `Q'<delim>...<close>'`
        if (ch == 'q' || ch == 'Q') && bytes.get(i + 1) == Some(&b'\'') {
            // Ensure `q` is not part of an identifier (preceded by alphanumeric/_/$)
            let prev_ident = i > 0
                && script[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|p| p.is_ascii_alphanumeric() || p == '_' || p == '$');
            if !prev_ident {
                if let Some(open) = script.get(i + 2..).and_then(|s| s.chars().next()) {
                    let close = q_string_closing(open);
                    i += 2 + open.len_utf8();
                    while i < len {
                        let c = script[i..].chars().next().unwrap();
                        let cl = c.len_utf8();
                        if c == close && bytes.get(i + cl) == Some(&b'\'') {
                            i += cl + 1;
                            break;
                        }
                        i += cl;
                    }
                    continue;
                }
            }
        }

        // 4. Single-quoted string `'...'` with `''` escape
        if ch == '\'' {
            i += 1;
            while i < len {
                if bytes[i] == b'\'' {
                    i += 1;
                    if bytes.get(i) == Some(&b'\'') {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            continue;
        }

        // 5. Double-quoted identifier `"..."` with `""` escape
        if ch == '"' {
            i += 1;
            while i < len {
                if bytes[i] == b'"' {
                    i += 1;
                    if bytes.get(i) == Some(&b'"') {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            continue;
        }

        // 6. Track BEGIN / CASE / END depth when in default `;` mode for PSQL units
        if term == ";" && (ch.is_ascii_alphabetic() || ch == '_') {
            let word_start = i;
            while i < len {
                let b = bytes[i];
                if b.is_ascii_alphanumeric() || b == b'_' || b == b'$' {
                    i += 1;
                } else {
                    break;
                }
            }
            let word = &script[word_start..i];
            if psql_mode.is_none() {
                let candidate = &script[start..i];
                let words = leading_words(candidate, 5);
                if words.len() >= 2 {
                    if is_psql_unit(candidate) {
                        psql_mode = Some(true);
                    } else if !matches!(
                        words[0].as_str(),
                        "CREATE" | "RECREATE" | "ALTER" | "EXECUTE"
                    ) || (words[0] == "CREATE"
                        && words.len() >= 4
                        && !is_psql_unit(candidate))
                    {
                        psql_mode = Some(false);
                    }
                }
            }
            if psql_mode == Some(true) {
                if word.eq_ignore_ascii_case("BEGIN") || word.eq_ignore_ascii_case("CASE") {
                    begin_depth += 1;
                } else if word.eq_ignore_ascii_case("END") && begin_depth > 0 {
                    begin_depth -= 1;
                }
            }
            continue;
        }

        // 7. Terminator match
        if starts_with_term(script, i, &term)
            && !(term == ";" && psql_mode == Some(true) && begin_depth > 0)
        {
            let raw = script[start..i].trim();
            i += term.len();
            start = i;
            psql_mode = None;
            begin_depth = 0;

            if raw.is_empty() || strip_leading_comments(raw).is_empty() {
                continue;
            }
            if let Some(new_term) = parse_set_term(raw) {
                term = new_term;
                continue;
            }
            statements.push(raw.to_string());
            continue;
        }

        i += ch_len;
    }

    let tail = script[start..].trim();
    if !tail.is_empty()
        && !strip_leading_comments(tail).is_empty()
        && parse_set_term(tail).is_none()
    {
        statements.push(tail.to_string());
    }

    statements
}

/// Rewrites the portable DDL the transfer builds (`IF [NOT] EXISTS`,
/// `CREATE OR REPLACE VIEW`) into what Firebird 4/5 accept: they have no
/// `IF [NOT] EXISTS`, so the statement runs inside an `EXECUTE BLOCK` that
/// first looks the object up in the catalog.
pub fn portable_ddl(statement: &str) -> String {
    let text = statement.trim().trim_end_matches(';').trim_end();
    let upper = text.to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix("CREATE OR REPLACE VIEW ") {
        return format!("CREATE OR ALTER VIEW {}", &text[text.len() - rest.len()..]);
    }
    let guarded = |sql: &str, catalog: (&str, &str), name: &str, must_exist: bool| {
        let (table, column) = catalog;
        format!(
            "EXECUTE BLOCK AS BEGIN IF ({}EXISTS (SELECT 1 FROM {table} WHERE {column} = '{}')) THEN EXECUTE STATEMENT '{}'; END",
            if must_exist { "" } else { "NOT " },
            name.replace('\'', "''"),
            sql.replace('\'', "''")
        )
    };
    let catalog_for = |kind: &str| match kind {
        "TABLE" | "VIEW" => Some(("RDB$RELATIONS", "RDB$RELATION_NAME")),
        "INDEX" | "UNIQUE INDEX" | "ASC INDEX" | "DESC INDEX" | "DESCENDING INDEX" => {
            Some(("RDB$INDICES", "RDB$INDEX_NAME"))
        }
        "SEQUENCE" | "GENERATOR" => Some(("RDB$GENERATORS", "RDB$GENERATOR_NAME")),
        _ => None,
    };
    if let Some(rest) = upper.strip_prefix("DROP ") {
        if let Some(pos) = rest.find(" IF EXISTS ") {
            let kind = rest[..pos].trim();
            let target = text[5 + pos + " IF EXISTS ".len()..].trim();
            if let (Some(catalog), Some(name)) = (catalog_for(kind), object_name(target)) {
                let sql = format!("DROP {} {target}", &text[5..5 + pos]);
                return guarded(&sql, catalog, &name, true);
            }
        }
    }
    if let Some(rest) = upper.strip_prefix("CREATE ") {
        if let Some(pos) = rest.find(" IF NOT EXISTS ") {
            let kind = rest[..pos].trim();
            let after = &text[7 + pos + " IF NOT EXISTS ".len()..];
            if let (Some(catalog), Some(name)) = (catalog_for(kind), object_name(after)) {
                let sql = format!("CREATE {} {after}", &text[7..7 + pos]);
                return guarded(&sql, catalog, &name, false);
            }
        }
    }
    statement.to_string()
}

/// Catalog name of the first identifier in `text`: `"Mixed"` keeps its case,
/// a bare name is stored in uppercase.
pub(crate) fn object_name(text: &str) -> Option<String> {
    let text = text.trim_start();
    if let Some(rest) = text.strip_prefix('"') {
        let mut name = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    name.push('"');
                } else {
                    return Some(name);
                }
            } else {
                name.push(c);
            }
        }
        None
    } else {
        let name: String = text
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
            .collect();
        (!name.is_empty()).then(|| name.to_ascii_uppercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_plain_statements() {
        let sql = "SELECT 1 FROM RDB$DATABASE; SELECT 2 FROM RDB$DATABASE;";
        assert_eq!(
            split_script(sql),
            vec!["SELECT 1 FROM RDB$DATABASE", "SELECT 2 FROM RDB$DATABASE"]
        );
    }

    #[test]
    fn handles_set_term_for_procedure_and_trigger() {
        let sql = r#"
CREATE TABLE T (ID INTEGER);
SET TERM ^ ;
CREATE OR ALTER PROCEDURE P_ADD (A INTEGER) RETURNS (B INTEGER) AS
BEGIN
  B = A + 1;
  SUSPEND;
END^
SET TERM ; ^
SELECT * FROM P_ADD(41);
"#;
        let parts = split_script(sql);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], "CREATE TABLE T (ID INTEGER)");
        assert!(parts[1].starts_with("CREATE OR ALTER PROCEDURE P_ADD"));
        assert!(parts[1].ends_with("END"));
        assert_eq!(parts[2], "SELECT * FROM P_ADD(41)");
    }

    #[test]
    fn handles_execute_block_without_set_term() {
        let sql = r#"
EXECUTE BLOCK RETURNS (X INTEGER) AS
BEGIN
  X = 1;
  IF (X = 1) THEN
  BEGIN
    X = 2;
  END
  SUSPEND;
END;
SELECT 1 FROM RDB$DATABASE;
"#;
        let parts = split_script(sql);
        assert_eq!(parts.len(), 2);
        assert!(parts[0].starts_with("EXECUTE BLOCK"));
        assert!(parts[0].ends_with("END"));
        assert_eq!(parts[1], "SELECT 1 FROM RDB$DATABASE");
    }

    #[test]
    fn handles_comments_quotes_and_q_strings() {
        let sql = r#"
-- comment with ; inside
SELECT 'a;b''c', q'{hello; world}', Q'[semi;colon]', "col;name" /* ; */ FROM RDB$DATABASE;
SELECT q'!bang;test!' FROM RDB$DATABASE;
"#;
        let parts = split_script(sql);
        assert_eq!(parts.len(), 2);
        assert!(parts[0].contains("q'{hello; world}'"));
        assert!(parts[1].contains("q'!bang;test!'"));
    }

    #[test]
    fn classifies_psql_and_transaction_and_session() {
        assert!(is_psql_unit("EXECUTE BLOCK AS BEGIN END"));
        assert!(is_psql_unit("CREATE OR ALTER PROCEDURE p AS BEGIN END"));
        assert!(is_psql_unit(
            "RECREATE TRIGGER t FOR x BEFORE INSERT AS BEGIN END"
        ));
        assert!(is_psql_unit("CREATE PACKAGE BODY pkg AS BEGIN END"));
        assert!(!is_psql_unit("SELECT * FROM RDB$DATABASE"));

        assert!(is_transaction_control("COMMIT"));
        assert!(is_transaction_control("ROLLBACK WORK"));
        assert!(is_transaction_control("SET TRANSACTION READ ONLY"));
        assert!(is_transaction_control("SAVEPOINT sp1"));
        assert!(!is_transaction_control("SELECT 1 FROM RDB$DATABASE"));

        assert!(alters_session("SET STATEMENT TIMEOUT 500 MILLISECOND"));
        assert!(alters_session("SET BIND OF INT128 TO VARCHAR"));
        assert!(alters_session("SET TIME ZONE 'UTC'"));
        assert!(alters_session("ALTER SESSION RESET"));
        assert!(!alters_session("SELECT 1 FROM RDB$DATABASE"));
    }

    #[test]
    fn portable_ddl_guards_missing_if_exists() {
        assert_eq!(
            portable_ddl("CREATE TABLE IF NOT EXISTS \"T_X\" (\n  \"ID\" INTEGER\n);"),
            "EXECUTE BLOCK AS BEGIN IF (NOT EXISTS (SELECT 1 FROM RDB$RELATIONS WHERE RDB$RELATION_NAME = 'T_X')) THEN EXECUTE STATEMENT 'CREATE TABLE \"T_X\" (\n  \"ID\" INTEGER\n)'; END"
        );
        assert_eq!(
            portable_ddl("DROP TABLE IF EXISTS \"it's\";"),
            "EXECUTE BLOCK AS BEGIN IF (EXISTS (SELECT 1 FROM RDB$RELATIONS WHERE RDB$RELATION_NAME = 'it''s')) THEN EXECUTE STATEMENT 'DROP TABLE \"it''s\"'; END"
        );
        assert!(
            portable_ddl("CREATE UNIQUE INDEX IF NOT EXISTS \"IX\" ON \"T\" (\"A\");")
                .contains("FROM RDB$INDICES WHERE RDB$INDEX_NAME = 'IX'")
        );
        assert_eq!(
            portable_ddl("CREATE OR REPLACE VIEW \"V\" AS SELECT 1 FROM RDB$DATABASE;"),
            "CREATE OR ALTER VIEW \"V\" AS SELECT 1 FROM RDB$DATABASE"
        );
        assert_eq!(
            portable_ddl("ALTER TABLE \"T\" ADD \"B\" INTEGER"),
            "ALTER TABLE \"T\" ADD \"B\" INTEGER"
        );
    }
}
