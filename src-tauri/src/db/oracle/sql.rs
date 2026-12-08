//! Statement text as Oracle expects it: SQL statements go without their
//! final `;` (ORA-00933/ORA-00911), PL/SQL units keep it, and the SQL*Plus
//! `/` terminator line is dropped.

/// Words that start a PL/SQL unit, whose body holds `;` of its own.
const PLSQL_OBJECTS: [&str; 7] = [
    "PROCEDURE",
    "FUNCTION",
    "PACKAGE",
    "TRIGGER",
    "TYPE",
    "LIBRARY",
    "JAVA",
];

/// Uppercase words of the statement, skipping leading comments.
fn leading_words(sql: &str, count: usize) -> Vec<String> {
    strip_leading_comments(sql)
        .split(|c: char| c.is_whitespace() || c == '(' || c == ';' || c == '"')
        .filter(|word| !word.is_empty())
        .take(count)
        .map(str::to_ascii_uppercase)
        .collect()
}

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

/// Anonymous blocks and `CREATE [OR REPLACE] [EDITIONABLE] PROCEDURE ...`.
pub fn is_plsql_unit(sql: &str) -> bool {
    let words = leading_words(sql, 6);
    match words.first().map(String::as_str) {
        Some("BEGIN" | "DECLARE") => true,
        Some("CREATE") => words[1..]
            .iter()
            .find(|w| {
                !matches!(
                    w.as_str(),
                    "OR" | "REPLACE"
                        | "EDITIONABLE"
                        | "NONEDITIONABLE"
                        | "EDITIONING"
                        | "AND"
                        | "COMPILE"
                        | "RESOLVE"
                        | "NOFORCE"
                        | "FORCE"
                )
            })
            .is_some_and(|w| PLSQL_OBJECTS.contains(&w.as_str())),
        _ => false,
    }
}

/// Statements that end or mark a transaction: a script holding one manages
/// its own transaction, so it is not committed after every statement.
pub fn is_transaction_control(sql: &str) -> bool {
    let words = leading_words(sql, 2);
    match words.first().map(String::as_str) {
        Some("COMMIT" | "ROLLBACK" | "SAVEPOINT") => true,
        Some("SET") => words.get(1).is_some_and(|w| w == "TRANSACTION"),
        Some("LOCK") => words.get(1).is_some_and(|w| w == "TABLE"),
        _ => false,
    }
}

/// Plain queries (`SELECT`, `WITH`), which cannot write. `SELECT ... FOR
/// UPDATE` only locks.
pub fn is_query(sql: &str) -> bool {
    matches!(
        leading_words(sql, 1).first().map(String::as_str),
        Some("SELECT" | "WITH")
    )
}

/// Statements that never write user data on a read-only connection:
/// queries, and `EXPLAIN PLAN`, which only fills the session's
/// `PLAN_TABLE` (a temporary table) and never runs the statement.
pub fn is_read_only_safe(sql: &str) -> bool {
    if is_query(sql) {
        return true;
    }
    let words = leading_words(sql, 2);
    words.first().is_some_and(|w| w == "EXPLAIN") && words.get(1).is_some_and(|w| w == "PLAN")
}

/// `ALTER SESSION` leaves settings behind that the next user of the
/// connection must not inherit.
pub fn alters_session(sql: &str) -> bool {
    let words = leading_words(sql, 2);
    words.first().is_some_and(|w| w == "ALTER") && words.get(1).is_some_and(|w| w == "SESSION")
}

/// Text sent to the server for one statement of the editor.
pub fn prepare(sql: &str) -> String {
    let mut text = sql.trim();
    // SQL*Plus terminator on its own line.
    loop {
        let trimmed = text.trim_end();
        match trimmed.strip_suffix('/') {
            Some(before)
                if before.is_empty() || before.ends_with('\n') || before.ends_with('\r') =>
            {
                text = before.trim_end();
            }
            _ => break,
        }
    }
    if is_plsql_unit(text) {
        return text.to_string();
    }
    let mut text = text.trim_end();
    while let Some(before) = text.strip_suffix(';') {
        text = before.trim_end();
    }
    text.to_string()
}

/// Closing delimiter of an alternative-quoting literal `q'[...]'`.
fn q_quote_close(open: char) -> char {
    match open {
        '[' => ']',
        '{' => '}',
        '(' => ')',
        '<' => '>',
        other => other,
    }
}

/// Splits a script as SQL*Plus does: SQL statements end at `;` or at a line
/// holding only `/`; PL/SQL units (blocks, `CREATE PROCEDURE`...) run until
/// that `/` line, since their bodies hold `;`. Quotes, `q'[...]'` literals and
/// comments never end a statement. SQL statements lose their final `;`.
pub fn split_script(script: &str) -> Vec<String> {
    let chars: Vec<char> = script.chars().collect();
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut i = 0;
    let mut at_line_start = true;
    let push = |current: &mut String, statements: &mut Vec<String>| {
        let text = prepare(current);
        if !strip_leading_comments(&text).is_empty() {
            statements.push(text);
        }
        current.clear();
    };
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        // `/` alone on its line ends any statement, PL/SQL included.
        if at_line_start && ch == '/' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t' || chars[j] == '\r') {
                j += 1;
            }
            if j >= chars.len() || chars[j] == '\n' {
                push(&mut current, &mut statements);
                i = j + 1;
                at_line_start = true;
                continue;
            }
        }
        if !ch.is_whitespace() {
            at_line_start = false;
        }
        if ch == '\n' {
            at_line_start = true;
        }
        match ch {
            '-' if next == Some('-') => {
                while i < chars.len() && chars[i] != '\n' {
                    current.push(chars[i]);
                    i += 1;
                }
                continue;
            }
            '/' if next == Some('*') => {
                current.push_str("/*");
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    current.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() {
                    current.push_str("*/");
                    i += 2;
                }
                continue;
            }
            'q' | 'Q' | 'n' | 'N'
                if (ch == 'q' || ch == 'Q' || matches!(next, Some('q' | 'Q')))
                    && (i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_')) =>
            {
                // q'X...X' or nq'X...X'
                let quote_at = if ch == 'q' || ch == 'Q' { i + 1 } else { i + 2 };
                if chars.get(quote_at) == Some(&'\'') {
                    if let Some(&open) = chars.get(quote_at + 1) {
                        let close = q_quote_close(open);
                        let mut j = quote_at + 2;
                        while j < chars.len()
                            && !(chars[j] == close && chars.get(j + 1) == Some(&'\''))
                        {
                            j += 1;
                        }
                        let end = (j + 2).min(chars.len());
                        current.extend(&chars[i..end]);
                        i = end;
                        continue;
                    }
                }
                current.push(ch);
            }
            '\'' | '"' => {
                current.push(ch);
                i += 1;
                while i < chars.len() {
                    current.push(chars[i]);
                    if chars[i] == ch {
                        if chars.get(i + 1) == Some(&ch) {
                            current.push(ch);
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            ';' if !is_plsql_unit(&current) => {
                push(&mut current, &mut statements);
            }
            _ => current.push(ch),
        }
        i += 1;
    }
    push(&mut current, &mut statements);
    statements
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_terminators_from_sql_only() {
        assert_eq!(prepare("SELECT 1 FROM dual;"), "SELECT 1 FROM dual");
        assert_eq!(
            prepare("  SELECT 1 FROM dual ; \n/\n"),
            "SELECT 1 FROM dual"
        );
        assert_eq!(prepare("BEGIN NULL; END;\n/"), "BEGIN NULL; END;");
        assert_eq!(
            prepare("CREATE OR REPLACE EDITIONABLE PROCEDURE p AS BEGIN NULL; END;"),
            "CREATE OR REPLACE EDITIONABLE PROCEDURE p AS BEGIN NULL; END;"
        );
        assert_eq!(prepare("SELECT 10/2 FROM dual"), "SELECT 10/2 FROM dual");
        assert_eq!(
            prepare("-- c\nCREATE TABLE t (a NUMBER);"),
            "-- c\nCREATE TABLE t (a NUMBER)"
        );
    }

    #[test]
    fn splits_scripts_like_sqlplus() {
        let script = "SELECT 'a;b' FROM dual;\n\
            INSERT INTO t VALUES (q'[it's; fine]');\n\
            -- comment; here\n\
            BEGIN\n  NULL;\n  x := 10/2;\nEND;\n/\n\
            CREATE OR REPLACE PROCEDURE p AS\nBEGIN\n  NULL;\nEND;\n/\n\
            SELECT 1 FROM dual\n/\n\
            SELECT \"a;\" FROM dual";
        assert_eq!(
            split_script(script),
            vec![
                "SELECT 'a;b' FROM dual",
                "INSERT INTO t VALUES (q'[it's; fine]')",
                "-- comment; here\nBEGIN\n  NULL;\n  x := 10/2;\nEND;",
                "CREATE OR REPLACE PROCEDURE p AS\nBEGIN\n  NULL;\nEND;",
                "SELECT 1 FROM dual",
                "SELECT \"a;\" FROM dual",
            ]
        );
        // A block without `/` runs to the end of the script.
        assert_eq!(
            split_script("DECLARE v NUMBER; BEGIN v := 1; END;"),
            vec!["DECLARE v NUMBER; BEGIN v := 1; END;"]
        );
        assert!(split_script("  -- only a comment\n").is_empty());
    }

    #[test]
    fn classifies_statements() {
        assert!(is_plsql_unit("/* x */ declare v number; begin null; end;"));
        assert!(is_plsql_unit("create or replace package body pk as end;"));
        assert!(!is_plsql_unit("CREATE TABLE procedure_log (a NUMBER)"));
        assert!(is_transaction_control("commit"));
        assert!(is_transaction_control("SET TRANSACTION READ ONLY"));
        assert!(!is_transaction_control("SET SERVEROUTPUT ON"));
        assert!(alters_session("alter session set nls_language = 'SPANISH'"));
    }
}
