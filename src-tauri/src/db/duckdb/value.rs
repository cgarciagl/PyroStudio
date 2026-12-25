//! What the engine and "Local analysis" share: quoting, the first word of a
//! statement and DuckDB values as the cells of the interface.

use ::duckdb::types::{TimeUnit, Value as Cell};
use ::duckdb::Connection;
use serde_json::Value;
use std::path::Path;

use crate::db::query::display_bytes;

const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Queries that can go inside `SELECT * FROM (…)`.
pub const WRAPPABLE: [&str; 5] = ["SELECT", "WITH", "FROM", "VALUES", "TABLE"];

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn quote_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Path as a SQL literal, with the separators DuckDB compares.
pub fn path_literal(path: &Path) -> String {
    quote_text(&path.to_string_lossy().replace('\\', "/"))
}

/// Message of a DuckDB error, without the wrapping of the driver.
pub fn error_text(error: ::duckdb::Error) -> String {
    match error {
        ::duckdb::Error::DuckDBFailure(_, Some(message)) => message,
        other => other.to_string(),
    }
}

/// `sql` without the blanks and comments before its first word.
pub fn skip_comments(sql: &str) -> &str {
    let mut rest = sql.trim_start();
    loop {
        if let Some(line) = rest.strip_prefix("--") {
            rest = line.split_once('\n').map_or("", |(_, after)| after);
        } else if rest.starts_with("/*") {
            // DuckDB nests block comments, as PostgreSQL does.
            let bytes = rest.as_bytes();
            let (mut depth, mut at) = (0usize, 0usize);
            while at + 1 < bytes.len() {
                match &bytes[at..at + 2] {
                    b"/*" => (depth, at) = (depth + 1, at + 2),
                    b"*/" => (depth, at) = (depth - 1, at + 2),
                    _ => at += 1,
                }
                if depth == 0 {
                    break;
                }
            }
            rest = if depth == 0 { &rest[at..] } else { "" };
        } else {
            return rest;
        }
        rest = rest.trim_start();
    }
}

/// First word in capitals, and what follows it.
pub fn first_word(sql: &str) -> (String, &str) {
    let sql = skip_comments(sql).trim_start_matches(|c: char| c == '(' || c.is_whitespace());
    let end = sql
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(sql.len());
    (sql[..end].to_ascii_uppercase(), &sql[end..])
}

/// Name and type of each column of a query, without running it.
pub fn describe(conn: &Connection, sql: &str) -> Result<Vec<(String, String)>, String> {
    let described = read_rows(conn, &format!("DESCRIBE {sql}"));
    let (_, rows) = match described {
        Ok(described) => described,
        Err(error) => {
            // The same error without the word added in front.
            return Err(match conn.prepare(sql) {
                Err(own) => error_text(own),
                Ok(_) => error_text(error),
            });
        }
    };
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Ok(rows
        .iter()
        .map(|row| (text(row.first()), text(row.get(1))))
        .collect())
}

pub fn column_names(conn: &Connection, sql: &str) -> Result<Vec<String>, String> {
    let columns = describe(conn, sql)?;
    Ok(columns.into_iter().map(|(name, _)| name).collect())
}

pub fn read_rows(conn: &Connection, sql: &str) -> ::duckdb::Result<(Vec<String>, Vec<Vec<Value>>)> {
    let mut statement = conn.prepare(sql)?;
    let mut rows = statement.query([])?;
    let columns: Vec<String> = rows
        .as_ref()
        .map(|statement| statement.column_names())
        .unwrap_or_default();
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let cells = (0..columns.len())
            .map(|index| row.get::<_, Cell>(index).map(to_json))
            .collect::<::duckdb::Result<Vec<_>>>()?;
        out.push(cells);
    }
    Ok((columns, out))
}

pub fn text_cell(conn: &Connection, sql: &str) -> ::duckdb::Result<String> {
    conn.query_row(sql, [], |row| row.get(0))
}

pub fn integer(value: i128) -> Value {
    // JavaScript numbers lose digits beyond 2^53.
    match i64::try_from(value) {
        Ok(small) if small.unsigned_abs() <= MAX_SAFE_INTEGER => Value::from(small),
        _ => Value::from(value.to_string()),
    }
}

pub fn float(value: f64) -> Value {
    serde_json::Number::from_f64(value)
        .map_or_else(|| Value::from(value.to_string()), Value::Number)
}

fn to_json(cell: Cell) -> Value {
    match cell {
        Cell::Null => Value::Null,
        Cell::Boolean(flag) => Value::Bool(flag),
        Cell::TinyInt(n) => integer(n.into()),
        Cell::SmallInt(n) => integer(n.into()),
        Cell::Int(n) => integer(n.into()),
        Cell::BigInt(n) => integer(n.into()),
        Cell::HugeInt(n) => integer(n),
        Cell::UTinyInt(n) => integer(n.into()),
        Cell::USmallInt(n) => integer(n.into()),
        Cell::UInt(n) => integer(n.into()),
        Cell::UBigInt(n) => integer(n.into()),
        // Through its text: 0.1 as f32 is not 0.1 as f64.
        Cell::Float(n) => float(n.to_string().parse().unwrap_or(f64::from(n))),
        Cell::Double(n) => float(n),
        Cell::Union(inner) => to_json(*inner),
        other => Value::from(to_text(&other)),
    }
}

fn to_text(cell: &Cell) -> String {
    let list = |items: &[Cell]| {
        let items: Vec<String> = items.iter().map(to_text).collect();
        format!("[{}]", items.join(", "))
    };
    match cell {
        Cell::Text(text) | Cell::Enum(text) => text.clone(),
        Cell::UHugeInt(n) => n.to_string(),
        Cell::Decimal(n) => n.to_string(),
        Cell::Timestamp(unit, n) => timestamp_text(*unit, *n),
        Cell::Date32(days) => chrono::DateTime::from_timestamp(i64::from(*days) * 86_400, 0)
            .map_or_else(|| days.to_string(), |d| d.format("%Y-%m-%d").to_string()),
        Cell::Time64(unit, n) => {
            let text = timestamp_text(*unit, *n);
            text.split_once(' ')
                .map_or(text.clone(), |(_, t)| t.to_string())
        }
        Cell::Blob(bytes) | Cell::Geometry(bytes) => display_bytes(bytes),
        Cell::Interval {
            months,
            days,
            nanos,
        } => interval_text(*months, *days, *nanos),
        Cell::List(items) | Cell::Array(items) => list(items),
        Cell::Struct(fields) => {
            let fields: Vec<String> = fields
                .iter()
                .map(|(name, value)| format!("{name}: {}", to_text(value)))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        Cell::Map(entries) => {
            let entries: Vec<String> = entries
                .iter()
                .map(|(key, value)| format!("{}: {}", to_text(key), to_text(value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        simple => match to_json(simple.clone()) {
            Value::Null => "NULL".to_string(),
            Value::String(text) => text,
            other => other.to_string(),
        },
    }
}

fn timestamp_text(unit: TimeUnit, value: i64) -> String {
    let per_second: i64 = match unit {
        TimeUnit::Second => 1,
        TimeUnit::Millisecond => 1_000,
        TimeUnit::Microsecond => 1_000_000,
        TimeUnit::Nanosecond => 1_000_000_000,
    };
    let nanos = value.rem_euclid(per_second) * (1_000_000_000 / per_second);
    chrono::DateTime::from_timestamp(value.div_euclid(per_second), nanos as u32).map_or_else(
        || value.to_string(),
        |moment| moment.format("%Y-%m-%d %H:%M:%S%.f").to_string(),
    )
}

fn interval_text(months: i32, days: i32, nanos: i64) -> String {
    let mut parts = Vec::new();
    if months != 0 {
        parts.push(format!("{months} mon"));
    }
    if days != 0 {
        parts.push(format!("{days} d"));
    }
    if nanos != 0 || parts.is_empty() {
        let sign = if nanos < 0 { "-" } else { "" };
        let seconds = nanos.unsigned_abs() / 1_000_000_000;
        parts.push(format!(
            "{sign}{:02}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        ));
    }
    parts.join(" ")
}
