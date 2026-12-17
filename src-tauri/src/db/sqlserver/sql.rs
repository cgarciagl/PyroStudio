//! T-SQL batch splitter for SQL Server scripts (docs/SQLSERVER_PLAN.md, D5).
//!
//! In SQL Server, `GO` (optionally followed by a positive repeat count, e.g.
//! `GO 5`) is a client-side batch separator, not a T-SQL statement. A batch can
//! contain multiple semicolon-separated statements, `DECLARE` variables,
//! `BEGIN ... END` blocks, or `CREATE PROCEDURE/VIEW/FUNCTION/TRIGGER` bodies
//! (which must be the sole statement in their batch).
//!
//! This splitter mirrors `src/services/sqlServerStatements.ts` and shares the
//! same test cases:
//! - Splits on standalone lines containing `GO` (case-insensitive), optionally
//!   followed by a repeat count (`GO 3`) and/or a trailing `--` or `/* */` comment.
//! - Ignores `GO` inside `'...'` / `N'...'` string literals (with `''` escapes),
//!   `[...]` bracketed identifiers (with `]]` escapes), `"..."` quoted identifiers,
//!   `-- ...` line comments, and nested `/* ... */` block comments.
//! - Never splits on `;` inside a T-SQL batch, because `DECLARE @x` and multi-statement
//!   T-SQL batches are sent as a single batch to SQL Server.

/// Splits a T-SQL script into executable batches separated by `GO [count]`.
/// Empty or comment-only batches are omitted.
pub fn split_script(script: &str) -> Vec<String> {
    let mut batches = Vec::new();
    let mut current = String::new();

    // Lexer state carried across lines so multi-line strings and nested
    // block comments prevent a `GO` line inside them from splitting.
    let mut in_single = false;
    let mut in_double = false;
    let mut in_bracket = false;
    let mut block_comment_depth: usize = 0;

    for raw_line in script.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

        if !in_single && !in_double && !in_bracket && block_comment_depth == 0 {
            if let Some(repeat) = parse_go_line(line) {
                let trimmed = current.trim();
                if !trimmed.is_empty() && has_executable_sql(trimmed) {
                    for _ in 0..repeat {
                        batches.push(trimmed.to_string());
                    }
                }
                current.clear();
                continue;
            }
        }

        advance_lexer_state(
            line,
            &mut in_single,
            &mut in_double,
            &mut in_bracket,
            &mut block_comment_depth,
        );

        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line);
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() && has_executable_sql(trimmed) {
        batches.push(trimmed.to_string());
    }

    batches
}

/// If `line` is a standalone `GO [count]` batch separator (with optional
/// trailing `--` or single-line `/* ... */` comment), returns `Some(count)`.
/// Count defaults to 1 and is clamped to `1..=1000` to prevent accidental DoS.
fn parse_go_line(line: &str) -> Option<usize> {
    let trimmed = line.trim();
    if trimmed.len() < 2 {
        return None;
    }

    let bytes = trimmed.as_bytes();
    if !bytes[0].eq_ignore_ascii_case(&b'g') || !bytes[1].eq_ignore_ascii_case(&b'o') {
        return None;
    }

    let rest = &trimmed[2..];
    if rest.is_empty() {
        return Some(1);
    }

    // `GO` must be followed by whitespace, `;`, or a comment start (`--`, `/*`).
    let first = rest.as_bytes()[0];
    if !first.is_ascii_whitespace()
        && first != b';'
        && !rest.starts_with("--")
        && !rest.starts_with("/*")
    {
        return None;
    }

    let mut after = rest.trim_start();
    if let Some(stripped) = after.strip_prefix(';') {
        after = stripped.trim_start();
    }

    if after.is_empty() || is_only_trailing_comment(after) {
        return Some(1);
    }

    // Optional positive repeat count: `GO 5`
    let digit_end = after.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_end == 0 {
        return None;
    }

    let count_str = &after[..digit_end];
    let tail = after[digit_end..].trim_start();
    let tail = tail.strip_prefix(';').map(str::trim_start).unwrap_or(tail);
    if !tail.is_empty() && !is_only_trailing_comment(tail) {
        return None;
    }

    let count: usize = count_str.parse().ok()?;
    if count == 0 {
        return None;
    }
    Some(count.min(1000))
}

fn is_only_trailing_comment(s: &str) -> bool {
    let mut rest = s.trim_start();
    while !rest.is_empty() {
        if rest.starts_with("--") {
            return true;
        }
        if let Some(after_open) = rest.strip_prefix("/*") {
            if let Some(close_idx) = after_open.find("*/") {
                rest = after_open[close_idx + 2..].trim_start();
                continue;
            }
            return false;
        }
        return false;
    }
    true
}

fn advance_lexer_state(
    line: &str,
    in_single: &mut bool,
    in_double: &mut bool,
    in_bracket: &mut bool,
    block_comment_depth: &mut usize,
) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        if *in_single {
            if bytes[i] == b'\'' {
                if i + 1 < len && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                *in_single = false;
            }
            i += 1;
            continue;
        }
        if *in_double {
            if bytes[i] == b'"' {
                if i + 1 < len && bytes[i + 1] == b'"' {
                    i += 2;
                    continue;
                }
                *in_double = false;
            }
            i += 1;
            continue;
        }
        if *in_bracket {
            if bytes[i] == b']' {
                if i + 1 < len && bytes[i + 1] == b']' {
                    i += 2;
                    continue;
                }
                *in_bracket = false;
            }
            i += 1;
            continue;
        }
        if *block_comment_depth > 0 {
            if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                *block_comment_depth += 1;
                i += 2;
                continue;
            }
            if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *block_comment_depth -= 1;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }

        // Line comment runs to end of line.
        if i + 1 < len && bytes[i] == b'-' && bytes[i + 1] == b'-' {
            break;
        }
        // Block comment start (SQL Server supports nested /* /* */ */).
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            *block_comment_depth = 1;
            i += 2;
            continue;
        }
        match bytes[i] {
            b'\'' => *in_single = true,
            b'"' => *in_double = true,
            b'[' => *in_bracket = true,
            _ => {}
        }
        i += 1;
    }
}

/// Returns true if `batch` contains at least one non-whitespace token outside
/// `--` and `/* ... */` comments.
fn has_executable_sql(batch: &str) -> bool {
    let bytes = batch.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut depth: usize = 0;

    while i < len {
        if depth > 0 {
            if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                depth += 1;
                i += 2;
            } else if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if i + 1 < len && bytes[i] == b'-' && bytes[i + 1] == b'-' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth = 1;
            i += 2;
            continue;
        }
        return true;
    }
    false
}

/// Returns true when a batch opens or ends its own explicit transaction so the
/// script runner can preserve the user's transaction semantics.
pub fn manages_own_transaction(sql: &str) -> bool {
    let upper = sql.to_ascii_uppercase();
    upper.contains("BEGIN TRAN")
        || upper.contains("COMMIT")
        || upper.contains("ROLLBACK")
        || upper.contains("SAVE TRAN")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_basic_go_batches() {
        let script = "SELECT 1;\nGO\nSELECT 2;\ngo\nSELECT 3;";
        assert_eq!(
            split_script(script),
            vec!["SELECT 1;", "SELECT 2;", "SELECT 3;"]
        );
    }

    #[test]
    fn keeps_semicolons_within_a_batch() {
        let script = "DECLARE @x INT = 1;\nSELECT @x + 1;\nGO\nCREATE PROCEDURE dbo.p AS BEGIN SELECT 1; SELECT 2; END";
        let batches = split_script(script);
        assert_eq!(batches.len(), 2);
        assert!(batches[0].contains("DECLARE @x"));
        assert!(batches[1].starts_with("CREATE PROCEDURE"));
    }

    #[test]
    fn ignores_go_inside_strings_and_comments() {
        let script = "\
SELECT N'line 1\nGO\nline 2';
/* outer
   /* nested */
GO
*/
-- GO
SELECT [GO] FROM dbo.t;
GO -- end of batch
SELECT 42;";
        let batches = split_script(script);
        assert_eq!(batches.len(), 2);
        assert!(batches[0].contains("SELECT [GO]"));
        assert_eq!(batches[1], "SELECT 42;");
    }

    #[test]
    fn supports_go_repeat_count() {
        let script = "INSERT INTO dbo.t VALUES (1);\nGO 3\nSELECT COUNT(*) FROM dbo.t;";
        let batches = split_script(script);
        assert_eq!(
            batches,
            vec![
                "INSERT INTO dbo.t VALUES (1);",
                "INSERT INTO dbo.t VALUES (1);",
                "INSERT INTO dbo.t VALUES (1);",
                "SELECT COUNT(*) FROM dbo.t;",
            ]
        );
    }

    #[test]
    fn does_not_split_on_identifiers_starting_with_go() {
        let script = "GOTO label_end;\nSELECT 1;\nlabel_end:\nSELECT 2;";
        let batches = split_script(script);
        assert_eq!(batches.len(), 1);
    }

    #[test]
    fn skips_empty_and_comment_only_batches() {
        let script = "-- header comment\nGO\n/* only comment */\nGO\nSELECT 1;\nGO\n";
        assert_eq!(split_script(script), vec!["SELECT 1;"]);
    }
}

/// Most rows one `INSERT ... VALUES` takes in SQL Server (error 10738 above).
pub const MAX_VALUES_ROWS: usize = 1000;

/// One T-SQL batch that inserts `rows` (each a `(...)` literal tuple) into
/// `table_ref`, in chunks of [`MAX_VALUES_ROWS`], inside one transaction.
/// When an identity column of the table is among `column_names`, the batch
/// turns `IDENTITY_INSERT` on around the inserts and off again even when one
/// fails (error 544 otherwise; only one table per session may have it on).
/// Text around one parameterized `INSERT`/`MERGE` (Excel import): when an
/// identity column of `table_ref` is among `column_names`, `IDENTITY_INSERT`
/// is on for the statement and off again afterwards, also when it fails. The
/// statement must not end in `;` (the suffix ends it, as MERGE requires).
pub fn identity_insert_wrapper(table_ref: &str, column_names: &[String]) -> (String, String) {
    let n = |text: &str| format!("N'{}'", text.replace('\0', "").replace('\'', "''"));
    let names = column_names
        .iter()
        .map(|name| n(name))
        .collect::<Vec<_>>()
        .join(", ");
    let prefix = format!(
        "DECLARE @pyro_identity_insert bit = CASE WHEN EXISTS (SELECT 1 FROM sys.identity_columns \
         WHERE object_id = OBJECT_ID({}) AND name IN ({names})) THEN 1 ELSE 0 END;\n\
         IF @pyro_identity_insert = 1 SET IDENTITY_INSERT {table_ref} ON;\n\
         BEGIN TRY\n",
        n(table_ref)
    );
    let suffix = format!(
        ";\nEND TRY\n\
         BEGIN CATCH\n\
         IF @pyro_identity_insert = 1 SET IDENTITY_INSERT {table_ref} OFF;\n\
         THROW;\n\
         END CATCH;\n\
         IF @pyro_identity_insert = 1 SET IDENTITY_INSERT {table_ref} OFF;"
    );
    (prefix, suffix)
}

pub fn insert_rows_batch(
    table_ref: &str,
    quoted_columns: &str,
    column_names: &[String],
    rows: &[String],
) -> String {
    let n = |text: &str| format!("N'{}'", text.replace('\0', "").replace('\'', "''"));
    let names = column_names
        .iter()
        .map(|name| n(name))
        .collect::<Vec<_>>()
        .join(", ");
    let has_identity = format!(
        "IF EXISTS (SELECT 1 FROM sys.identity_columns WHERE object_id = OBJECT_ID({}) AND name IN ({names}))",
        n(table_ref)
    );
    let inserts = rows
        .chunks(MAX_VALUES_ROWS)
        .map(|chunk| {
            format!(
                "INSERT INTO {table_ref} ({quoted_columns}) VALUES {};",
                chunk.join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "BEGIN TRY\n\
         BEGIN TRANSACTION;\n\
         {has_identity} SET IDENTITY_INSERT {table_ref} ON;\n\
         {inserts}\n\
         {has_identity} SET IDENTITY_INSERT {table_ref} OFF;\n\
         COMMIT TRANSACTION;\n\
         END TRY\n\
         BEGIN CATCH\n\
         IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;\n\
         {has_identity} SET IDENTITY_INSERT {table_ref} OFF;\n\
         THROW;\n\
         END CATCH"
    )
}

#[cfg(test)]
mod insert_rows_batch_tests {
    use super::*;

    #[test]
    fn identity_wrapper_turns_identity_insert_off_on_both_paths() {
        let (prefix, suffix) =
            identity_insert_wrapper("[dbo].[t]", &["id".to_string(), "o'k".to_string()]);
        assert!(prefix.contains("OBJECT_ID(N'[dbo].[t]')"));
        assert!(prefix.contains("name IN (N'id', N'o''k')"));
        assert!(prefix.contains("SET IDENTITY_INSERT [dbo].[t] ON"));
        assert_eq!(
            suffix.matches("SET IDENTITY_INSERT [dbo].[t] OFF").count(),
            2
        );
        assert!(suffix.starts_with(';'));
        assert!(suffix.contains("THROW;"));
    }

    #[test]
    fn wraps_identity_insert_and_chunks_rows() {
        let rows: Vec<String> = (0..1001).map(|i| format!("({i})")).collect();
        let sql = insert_rows_batch("[dbo].[t]", "[id]", &["id".to_string()], &rows);
        assert_eq!(
            sql.matches("INSERT INTO [dbo].[t] ([id]) VALUES").count(),
            2
        );
        assert!(sql.contains(
            "IF EXISTS (SELECT 1 FROM sys.identity_columns WHERE object_id = OBJECT_ID(N'[dbo].[t]') AND name IN (N'id')) SET IDENTITY_INSERT [dbo].[t] ON;"
        ));
        assert_eq!(sql.matches("SET IDENTITY_INSERT [dbo].[t] OFF").count(), 2);
        assert!(sql.ends_with("THROW;\nEND CATCH"));
    }
}

/// T-SQL literal for a bound import/transfer value: `N'…'` text, `0x…`
/// binary, `1`/`0` booleans and finite floats (`NULL` otherwise).
pub fn param_literal(param: &crate::db::param_query::SqlParam) -> String {
    use crate::db::param_query::SqlParam;
    match param {
        SqlParam::Null => "NULL".into(),
        SqlParam::Bool(flag) => if *flag { "1" } else { "0" }.into(),
        SqlParam::Int(value) => value.to_string(),
        SqlParam::UInt(value) => value.to_string(),
        SqlParam::Float(value) if !value.is_finite() => "NULL".into(),
        // Whole numbers stay exact integers; others use float notation, which
        // never overflows a decimal literal (38 digits).
        SqlParam::Float(value) if value.fract() == 0.0 && value.abs() < 1e15 => {
            format!("{}", *value as i64)
        }
        SqlParam::Float(value) => format!("{value:e}"),
        SqlParam::Text(text) => format!("N'{}'", text.replace('\0', "").replace('\'', "''")),
        SqlParam::Binary(bytes) => {
            let mut hex = String::with_capacity(2 + bytes.len() * 2);
            hex.push_str("0x");
            for byte in bytes {
                hex.push_str(&format!("{byte:02X}"));
            }
            hex
        }
    }
}

/// Replaces each `?` of `query` outside strings, `[identifiers]`, quoted
/// identifiers and comments with the T-SQL literal of its parameter.
pub fn inline_params(
    query: &crate::db::param_query::ParamQuery,
) -> Result<String, crate::db::backend::EngineError> {
    use crate::db::backend::EngineError;
    let sql = query.sql();
    let params = query.params();
    let mut out = String::with_capacity(sql.len() + params.len() * 8);
    let mut next = 0;
    let mut chars = sql.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' | '"' | '[' => {
                let close = if ch == '[' { ']' } else { ch };
                out.push(ch);
                while let Some(inner) = chars.next() {
                    out.push(inner);
                    if inner == close {
                        if chars.peek() == Some(&close) {
                            out.push(chars.next().unwrap_or(close));
                        } else {
                            break;
                        }
                    }
                }
            }
            '-' if chars.peek() == Some(&'-') => {
                out.push(ch);
                for inner in chars.by_ref() {
                    out.push(inner);
                    if inner == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                out.push(ch);
                out.push(chars.next().unwrap_or('*'));
                let mut previous = '\0';
                for inner in chars.by_ref() {
                    out.push(inner);
                    if previous == '*' && inner == '/' {
                        break;
                    }
                    previous = inner;
                }
            }
            '?' => {
                let param = params.get(next).ok_or_else(|| {
                    EngineError::new("La consulta tiene más marcadores que parámetros.")
                })?;
                out.push_str(&param_literal(param));
                next += 1;
            }
            _ => out.push(ch),
        }
    }
    if next != params.len() {
        return Err(EngineError::new(
            "La consulta tiene menos marcadores que parámetros.",
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod inline_params_tests {
    use super::*;
    use crate::db::param_query::{ParamQuery, SqlParam};

    #[test]
    fn inlines_literals_outside_strings_identifiers_and_comments() {
        let mut query = ParamQuery::new("INSERT INTO [t?] (a, b, c, d, e) VALUES ");
        query
            .push_bind_tuple([
                SqlParam::Text("O'Neil ñ".into()),
                SqlParam::Float(2.5),
                SqlParam::Float(3.0),
                SqlParam::Binary(vec![0xAB, 0x01]),
                SqlParam::Null,
            ])
            .push(" -- ¿?\n/* ? */ SELECT N'?'");
        assert_eq!(
            inline_params(&query).unwrap(),
            "INSERT INTO [t?] (a, b, c, d, e) VALUES (N'O''Neil ñ', 2.5e0, 3, 0xAB01, NULL) -- ¿?\n/* ? */ SELECT N'?'"
        );
    }

    #[test]
    fn rejects_placeholder_count_mismatch() {
        let mut query = ParamQuery::new("SELECT ");
        query.push_bind(SqlParam::Int(1)).push(", ?");
        assert!(inline_params(&query).is_err());
    }
}
