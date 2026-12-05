//! Column types and defaults translated between engines through an
//! engine-neutral form. Each engine only knows how to read its own types into
//! that form and how to write the form back, so adding an engine adds one
//! reader and one writer instead of a mapping for every pair of engines.

use super::engine::DbEngine;

/// Engine-neutral family of a column type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogicalType {
    Boolean,
    Integer,
    Float,
    Decimal,
    Binary,
    /// Character type; keeps the source type when it declares a length.
    Char(Option<String>),
    /// Text and anything without a closer match (dates, JSON, enums…).
    Text,
}

/// Engine-neutral column default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogicalDefault {
    CurrentTimestamp,
    CurrentDate,
    /// Bit literal such as `b'1'`.
    Bit(bool),
    /// String literal, already unquoted.
    Literal(String),
    /// Anything else, passed through as written.
    Raw {
        value: String,
        is_expression: bool,
    },
}

fn base_type(lower: &str) -> &str {
    lower
        .split('(')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .next()
        .unwrap_or("")
}

/// Reads `raw_type` as written in `engine`.
pub fn parse_type(engine: DbEngine, raw_type: &str) -> LogicalType {
    let lower = raw_type.trim().to_ascii_lowercase();
    let base = base_type(&lower);
    let sized_char = || {
        if lower.contains('(') {
            LogicalType::Char(Some(raw_type.to_string()))
        } else {
            LogicalType::Char(None)
        }
    };
    match engine {
        DbEngine::MySql => {
            if lower.starts_with("tinyint(1)") || matches!(base, "bool" | "boolean" | "bit") {
                LogicalType::Boolean
            } else if base.contains("int") {
                LogicalType::Integer
            } else if matches!(base, "float" | "double" | "real") {
                LogicalType::Float
            } else if matches!(base, "decimal" | "numeric") {
                LogicalType::Decimal
            } else if base.contains("blob") || base.contains("binary") {
                LogicalType::Binary
            } else if base.contains("char") {
                sized_char()
            } else {
                LogicalType::Text
            }
        }
        DbEngine::Postgres => {
            if matches!(base, "boolean" | "bool") {
                LogicalType::Boolean
            } else if matches!(
                base,
                "smallint"
                    | "integer"
                    | "bigint"
                    | "int"
                    | "int2"
                    | "int4"
                    | "int8"
                    | "smallserial"
                    | "serial"
                    | "bigserial"
                    | "serial2"
                    | "serial4"
                    | "serial8"
            ) {
                LogicalType::Integer
            } else if matches!(base, "real" | "float4" | "float8" | "double" | "float") {
                LogicalType::Float
            } else if matches!(base, "numeric" | "decimal" | "money") {
                LogicalType::Decimal
            } else if base == "bytea" {
                LogicalType::Binary
            } else if base.contains("char") {
                sized_char()
            } else {
                LogicalType::Text
            }
        }
        DbEngine::Sqlite => {
            // Type affinity rules: the name is free text, matched by substrings.
            if base.contains("int") {
                LogicalType::Integer
            } else if matches!(base, "real" | "float" | "double") {
                LogicalType::Float
            } else if matches!(base, "numeric" | "decimal") {
                LogicalType::Decimal
            } else if base.contains("blob") {
                LogicalType::Binary
            } else if base.contains("char") {
                sized_char()
            } else {
                LogicalType::Text
            }
        }
    }
}

/// Writes `logical` as a column type of `engine`. `is_indexed_or_pk` lets
/// engines that cannot index unbounded text pick a bounded type.
pub fn render_type(engine: DbEngine, logical: &LogicalType, is_indexed_or_pk: bool) -> String {
    match engine {
        DbEngine::MySql => match logical {
            LogicalType::Boolean => "TINYINT(1)".into(),
            LogicalType::Integer => "BIGINT".into(),
            LogicalType::Float => "DOUBLE".into(),
            LogicalType::Decimal => "DECIMAL(18,4)".into(),
            LogicalType::Binary => "LONGBLOB".into(),
            LogicalType::Char(Some(declared)) => declared.clone(),
            LogicalType::Char(None) => "VARCHAR(255)".into(),
            // MySQL cannot index TEXT/BLOB columns without a prefix length.
            LogicalType::Text if is_indexed_or_pk => "VARCHAR(255)".into(),
            LogicalType::Text => "TEXT".into(),
        },
        DbEngine::Postgres => match logical {
            LogicalType::Boolean => "BOOLEAN".into(),
            LogicalType::Integer => "BIGINT".into(),
            LogicalType::Float => "DOUBLE PRECISION".into(),
            LogicalType::Decimal => "NUMERIC".into(),
            LogicalType::Binary => "BYTEA".into(),
            LogicalType::Char(Some(declared)) => declared.clone(),
            LogicalType::Char(None) | LogicalType::Text => "TEXT".into(),
        },
        DbEngine::Sqlite => match logical {
            LogicalType::Boolean | LogicalType::Integer => "INTEGER".into(),
            LogicalType::Float => "REAL".into(),
            LogicalType::Decimal => "NUMERIC".into(),
            LogicalType::Binary => "BLOB".into(),
            LogicalType::Char(_) | LogicalType::Text => "TEXT".into(),
        },
    }
}

/// Reads a column default as reported by `engine`.
pub fn parse_default(engine: DbEngine, value: String, is_expression: bool) -> LogicalDefault {
    let lower = value.trim().to_ascii_lowercase();
    match engine {
        DbEngine::MySql => {
            if lower.contains("current_timestamp") || lower == "now()" {
                LogicalDefault::CurrentTimestamp
            } else if lower.starts_with("b'") && lower.ends_with('\'') && lower.len() >= 3 {
                LogicalDefault::Bit(&lower[2..lower.len() - 1] == "1")
            } else {
                LogicalDefault::Raw {
                    value,
                    is_expression,
                }
            }
        }
        DbEngine::Postgres => {
            let trimmed = value.trim();
            if lower.starts_with("now()") || lower.starts_with("current_timestamp") {
                LogicalDefault::CurrentTimestamp
            } else if lower.starts_with("current_date") {
                LogicalDefault::CurrentDate
            } else if lower == "true" || lower == "false" {
                LogicalDefault::Bit(lower == "true")
            } else if let Some(quoted) = trimmed.strip_prefix('\'') {
                // Catalog defaults carry a cast: 'abc'::character varying
                match quoted.rfind('\'') {
                    Some(end) => LogicalDefault::Literal(quoted[..end].replace("''", "'")),
                    None => LogicalDefault::Raw {
                        value,
                        is_expression,
                    },
                }
            } else {
                LogicalDefault::Raw {
                    value,
                    is_expression,
                }
            }
        }
        DbEngine::Sqlite => {
            let trimmed = value.trim();
            if lower.contains("datetime('now')") || lower.contains("current_timestamp") {
                LogicalDefault::CurrentTimestamp
            } else if lower.contains("date('now')") || lower.contains("current_date") {
                LogicalDefault::CurrentDate
            } else if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
                // pragma_table_info may keep the quotes of string defaults.
                LogicalDefault::Literal(trimmed[1..trimmed.len() - 1].replace("''", "'"))
            } else {
                LogicalDefault::Raw {
                    value,
                    is_expression,
                }
            }
        }
    }
}

/// Writes `logical` as a default of `engine`: the value and whether it is an
/// expression.
pub fn render_default(engine: DbEngine, logical: LogicalDefault) -> (String, bool) {
    match (engine, logical) {
        (DbEngine::MySql, LogicalDefault::CurrentTimestamp) => ("CURRENT_TIMESTAMP".into(), true),
        (DbEngine::MySql, LogicalDefault::CurrentDate) => ("(CURDATE())".into(), true),
        (DbEngine::MySql, LogicalDefault::Bit(on)) => {
            (if on { "b'1'" } else { "b'0'" }.into(), true)
        }
        (DbEngine::Sqlite, LogicalDefault::CurrentTimestamp) => ("(datetime('now'))".into(), true),
        (DbEngine::Sqlite, LogicalDefault::CurrentDate) => ("(date('now'))".into(), true),
        (DbEngine::Postgres, LogicalDefault::CurrentTimestamp) => {
            ("CURRENT_TIMESTAMP".into(), true)
        }
        (DbEngine::Postgres, LogicalDefault::CurrentDate) => ("CURRENT_DATE".into(), true),
        (DbEngine::Postgres, LogicalDefault::Bit(on)) => {
            (if on { "true" } else { "false" }.into(), true)
        }
        (DbEngine::Sqlite, LogicalDefault::Bit(on)) => (if on { "1" } else { "0" }.into(), false),
        (_, LogicalDefault::Literal(text)) => (text, false),
        (
            _,
            LogicalDefault::Raw {
                value,
                is_expression,
            },
        ) => (value, is_expression),
    }
}

/// Maps a column type from `source` to `target`.
pub fn map_column_type(
    source: DbEngine,
    target: DbEngine,
    raw_type: &str,
    is_indexed_or_pk: bool,
) -> String {
    if source == target {
        return raw_type.to_string();
    }
    render_type(target, &parse_type(source, raw_type), is_indexed_or_pk)
}

/// Maps a column default from `source` to `target`.
pub fn translate_default(
    source: DbEngine,
    target: DbEngine,
    default_val: Option<String>,
    is_expr: bool,
) -> (Option<String>, bool) {
    let Some(value) = default_val else {
        return (None, false);
    };
    if source == target {
        return (Some(value), is_expr);
    }
    let (value, is_expression) = render_default(target, parse_default(source, value, is_expr));
    (Some(value), is_expression)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysql_types_map_to_sqlite_affinities() {
        let map = |t| map_column_type(DbEngine::MySql, DbEngine::Sqlite, t, false);
        assert_eq!(map("tinyint(1)"), "INTEGER");
        assert_eq!(map("bigint unsigned"), "INTEGER");
        assert_eq!(map("double"), "REAL");
        assert_eq!(map("decimal(10,2)"), "NUMERIC");
        assert_eq!(map("varbinary(16)"), "BLOB");
        assert_eq!(map("varchar(40)"), "TEXT");
        assert_eq!(map("datetime"), "TEXT");
    }

    #[test]
    fn sqlite_types_map_to_mysql() {
        let map = |t, idx| map_column_type(DbEngine::Sqlite, DbEngine::MySql, t, idx);
        assert_eq!(map("INTEGER", true), "BIGINT");
        assert_eq!(map("REAL", false), "DOUBLE");
        assert_eq!(map("NUMERIC", false), "DECIMAL(18,4)");
        assert_eq!(map("BLOB", false), "LONGBLOB");
        assert_eq!(map("VARCHAR(40)", false), "VARCHAR(40)");
        assert_eq!(map("NVARCHAR", false), "VARCHAR(255)");
        assert_eq!(map("TEXT", false), "TEXT");
        assert_eq!(map("TEXT", true), "VARCHAR(255)");
    }

    #[test]
    fn postgres_types_cross_engines() {
        let to_pg = |t| map_column_type(DbEngine::MySql, DbEngine::Postgres, t, false);
        assert_eq!(to_pg("tinyint(1)"), "BOOLEAN");
        assert_eq!(to_pg("int(11)"), "BIGINT");
        assert_eq!(to_pg("varchar(40)"), "varchar(40)");
        assert_eq!(to_pg("longblob"), "BYTEA");
        assert_eq!(to_pg("datetime"), "TEXT");
        let from_pg = |t, idx| map_column_type(DbEngine::Postgres, DbEngine::MySql, t, idx);
        assert_eq!(from_pg("integer", true), "BIGINT");
        assert_eq!(
            from_pg("character varying(30)", false),
            "character varying(30)"
        );
        assert_eq!(from_pg("bytea", false), "LONGBLOB");
        assert_eq!(from_pg("boolean", false), "TINYINT(1)");
        assert_eq!(
            map_column_type(
                DbEngine::Postgres,
                DbEngine::Sqlite,
                "double precision",
                false
            ),
            "REAL"
        );
        assert_eq!(
            translate_default(
                DbEngine::Postgres,
                DbEngine::MySql,
                Some("'it''s'::character varying".into()),
                true
            ),
            (Some("it's".into()), false)
        );
        assert_eq!(
            translate_default(
                DbEngine::MySql,
                DbEngine::Postgres,
                Some("b'1'".into()),
                true
            ),
            (Some("true".into()), true)
        );
    }

    #[test]
    fn defaults_cross_engines() {
        let to_sqlite =
            |v: &str, e| translate_default(DbEngine::MySql, DbEngine::Sqlite, Some(v.into()), e);
        assert_eq!(
            to_sqlite("current_timestamp()", true),
            (Some("(datetime('now'))".into()), true)
        );
        assert_eq!(to_sqlite("b'1'", true), (Some("1".into()), false));
        assert_eq!(to_sqlite("abc", false), (Some("abc".into()), false));

        let to_mysql =
            |v: &str, e| translate_default(DbEngine::Sqlite, DbEngine::MySql, Some(v.into()), e);
        assert_eq!(
            to_mysql("datetime('now')", true),
            (Some("CURRENT_TIMESTAMP".into()), true)
        );
        assert_eq!(
            to_mysql("date('now')", true),
            (Some("(CURDATE())".into()), true)
        );
        assert_eq!(to_mysql("'it''s'", true), (Some("it's".into()), false));
        assert_eq!(
            translate_default(
                DbEngine::Postgres,
                DbEngine::Sqlite,
                Some("true".into()),
                true
            ),
            (Some("1".into()), false)
        );
        assert_eq!(
            translate_default(DbEngine::MySql, DbEngine::MySql, Some("x".into()), true),
            (Some("x".into()), true)
        );
    }
}
