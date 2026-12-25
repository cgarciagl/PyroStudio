//! Rows of a query. Every column reaches the app as a number, a boolean, bytes or
//! the text DuckDB itself gives a value, which it also reads back: lists, structs
//! and dates can then be edited and compared as they are shown.

use ::duckdb::arrow::array::{Array, AsArray, RecordBatch};
use ::duckdb::arrow::datatypes::{
    DataType, Float32Type, Float64Type, Int16Type, Int32Type, Int64Type, Int8Type, UInt16Type,
    UInt32Type, UInt8Type,
};
use ::duckdb::Connection;
use serde_json::Value;

use super::value::{describe, first_word, float, integer, quote_ident, WRAPPABLE};
use crate::db::backend::{json_export_cell, ExportCell};
use crate::db::query::display_bytes;

/// Types that travel as they are; the others are read as text.
const NATIVE_TYPES: [&str; 13] = [
    "BOOLEAN",
    "TINYINT",
    "SMALLINT",
    "INTEGER",
    "BIGINT",
    "UTINYINT",
    "USMALLINT",
    "UINTEGER",
    "FLOAT",
    "DOUBLE",
    "VARCHAR",
    "BLOB",
    "\"NULL\"",
];

/// A query ready to be read, with the names of its columns.
pub struct TypedQuery {
    pub columns: Vec<String>,
    pub sql: String,
}

/// Rewrites a query so that its columns arrive in the types above. `None` when the
/// statement (`SHOW`, `PRAGMA`…) cannot go inside another one.
pub fn typed_query(
    conn: &Connection,
    sql: &str,
    limit: Option<usize>,
) -> Result<Option<TypedQuery>, String> {
    let word = first_word(sql).0;
    // `WITH … INSERT` changes data and cannot go inside a query either.
    if !WRAPPABLE.contains(&word.as_str())
        || (word == "WITH" && !crate::db::safe_mode::returns_result_set(sql))
    {
        return Ok(None);
    }
    // Asked for unwrapped first: its errors point at the text the user wrote.
    let (columns, types): (Vec<String>, Vec<String>) = describe(conn, sql)?.into_iter().unzip();
    let names: Vec<String> = (0..columns.len())
        .map(|index| format!("c{index}"))
        .collect();
    let selected: Vec<String> = types
        .iter()
        .zip(&names)
        .map(|(kind, name)| {
            if NATIVE_TYPES.contains(&kind.as_str()) {
                name.clone()
            } else {
                format!("CAST({name} AS VARCHAR) AS {name}")
            }
        })
        .collect();
    let limit = limit.map_or_else(String::new, |limit| format!(" LIMIT {limit}"));
    Ok(Some(TypedQuery {
        columns,
        sql: format!(
            "SELECT {} FROM (\n{sql}\n) AS {}({}){limit}",
            selected.join(", "),
            quote_ident("pyro rows"),
            names.join(", ")
        ),
    }))
}

/// Reads a query batch by batch. `on_row` returns `false` to stop.
pub fn for_each_row(
    conn: &Connection,
    query: &TypedQuery,
    mut on_row: impl FnMut(Vec<Value>) -> bool,
) -> Result<(), String> {
    let mut statement = conn.prepare(&query.sql).map_err(super::error_text)?;
    for batch in statement.stream_arrow([]).map_err(super::error_text)? {
        let batch = batch.map_err(super::error_text)?;
        for row in 0..batch.num_rows() {
            if !on_row(row_values(&batch, row)) {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn row_values(batch: &RecordBatch, row: usize) -> Vec<Value> {
    batch
        .columns()
        .iter()
        .map(|column| cell(column.as_ref(), row))
        .collect()
}

fn cell(column: &dyn Array, row: usize) -> Value {
    if column.is_null(row) {
        return Value::Null;
    }
    macro_rules! int {
        ($kind:ty) => {
            integer(column.as_primitive::<$kind>().value(row).into())
        };
    }
    match column.data_type() {
        DataType::Boolean => Value::Bool(column.as_boolean().value(row)),
        DataType::Int8 => int!(Int8Type),
        DataType::Int16 => int!(Int16Type),
        DataType::Int32 => int!(Int32Type),
        DataType::Int64 => int!(Int64Type),
        DataType::UInt8 => int!(UInt8Type),
        DataType::UInt16 => int!(UInt16Type),
        DataType::UInt32 => int!(UInt32Type),
        // Through its text: 0.1 as f32 is not 0.1 as f64.
        DataType::Float32 => {
            let number = column.as_primitive::<Float32Type>().value(row);
            float(number.to_string().parse().unwrap_or(f64::from(number)))
        }
        DataType::Float64 => float(column.as_primitive::<Float64Type>().value(row)),
        DataType::Utf8 => Value::from(column.as_string::<i32>().value(row)),
        DataType::LargeUtf8 => Value::from(column.as_string::<i64>().value(row)),
        DataType::Utf8View => Value::from(column.as_string_view().value(row)),
        DataType::Binary => Value::from(display_bytes(column.as_binary::<i32>().value(row))),
        DataType::LargeBinary => Value::from(display_bytes(column.as_binary::<i64>().value(row))),
        DataType::BinaryView => Value::from(display_bytes(column.as_binary_view().value(row))),
        _ => Value::Null,
    }
}

pub fn export_cells(row: &[Value]) -> Vec<ExportCell> {
    row.iter().map(json_export_cell).collect()
}
