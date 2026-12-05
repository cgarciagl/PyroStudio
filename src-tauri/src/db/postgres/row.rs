use serde_json::Value;
use sqlx::postgres::{PgRow, PgValueFormat};

use crate::db::backend::{EngineError, ExportCell};
use sqlx::{Column, Row, TypeInfo, ValueRef};

/// Name and PostgreSQL type of a result column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgColumnInfo {
    pub name: String,
    pub type_name: String,
}

pub fn column_info(row: &PgRow) -> Vec<PgColumnInfo> {
    row.columns()
        .iter()
        .map(|column| PgColumnInfo {
            name: column.name().to_string(),
            type_name: column.type_info().name().to_string(),
        })
        .collect()
}

/// Text form of a cell, `None` for SQL NULL.
///
/// Values of the simple query protocol always come as text. A binary value
/// (extended protocol) is only accepted for types whose binary form is text.
pub fn cell_text(row: &PgRow, index: usize) -> Result<Option<String>, sqlx::Error> {
    let raw = row.try_get_raw(index)?;
    if raw.is_null() {
        return Ok(None);
    }
    if raw.format() == PgValueFormat::Binary {
        let type_name = raw.type_info().name().to_ascii_uppercase();
        if !matches!(
            type_name.as_str(),
            "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "UNKNOWN"
        ) {
            return Err(sqlx::Error::Decode(
                format!("valor binario de tipo {type_name}: use el protocolo simple").into(),
            ));
        }
    }
    let text = raw.as_str().map_err(sqlx::Error::Decode)?;
    Ok(Some(text.to_string()))
}

/// Every cell of `row` in text form.
pub fn row_to_text(row: &PgRow) -> Result<Vec<Option<String>>, sqlx::Error> {
    (0..row.len()).map(|index| cell_text(row, index)).collect()
}

/// Kind of JSON value a PostgreSQL type becomes in the grid. Anything not
/// listed stays text, which keeps `numeric` exact; integers beyond 2^53
/// also stay text because JavaScript numbers would round them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellKind {
    Integer,
    Float,
    Boolean,
    Text,
}

/// Largest integer a JavaScript number holds exactly (2^53 - 1).
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

fn cell_kind(type_name: &str) -> CellKind {
    match type_name {
        "INT2" | "INT4" | "INT8" | "OID" => CellKind::Integer,
        "FLOAT4" | "FLOAT8" => CellKind::Float,
        "BOOL" => CellKind::Boolean,
        _ => CellKind::Text,
    }
}

fn text_to_json(kind: CellKind, text: String) -> Value {
    match kind {
        CellKind::Integer => match text.parse::<i64>() {
            Ok(n) if n.unsigned_abs() <= MAX_SAFE_INTEGER => Value::from(n),
            _ => Value::String(text),
        },
        CellKind::Float => text
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            // NaN and Infinity have no JSON number.
            .unwrap_or(Value::String(text)),
        CellKind::Boolean => match text.as_str() {
            "t" | "true" => Value::Bool(true),
            "f" | "false" => Value::Bool(false),
            _ => Value::String(text),
        },
        CellKind::Text => Value::String(text),
    }
}

/// Grid value of a cell from `pyro_tunnel_pgsql.php`, which reports the
/// column's type OID (0 when it does not fit in 16 bits).
pub fn tunnel_cell(type_oid: u16, text: String) -> Value {
    let kind = match type_oid {
        20 | 21 | 23 | 26 => CellKind::Integer,
        700 | 701 => CellKind::Float,
        16 => CellKind::Boolean,
        _ => CellKind::Text,
    };
    text_to_json(kind, text)
}

fn column_kind(row: &PgRow, index: usize) -> CellKind {
    cell_kind(row.columns()[index].type_info().name())
}

/// Grid values of a row read through the simple query protocol.
pub fn row_to_json(row: &PgRow) -> Vec<Value> {
    (0..row.len())
        .map(|index| match cell_text(row, index) {
            Ok(Some(text)) => text_to_json(column_kind(row, index), text),
            Ok(None) | Err(_) => Value::Null,
        })
        .collect()
}

/// Spreadsheet cells of a row read through the simple query protocol.
pub fn export_row(row: &PgRow) -> Result<Vec<ExportCell>, EngineError> {
    (0..row.len())
        .map(|index| {
            let text = cell_text(row, index).map_err(|error| {
                EngineError::from(error).with_context("Error leyendo celda de PostgreSQL")
            })?;
            Ok(match text {
                None => ExportCell::Blank,
                Some(text) => match text_to_json(column_kind(row, index), text) {
                    Value::Bool(flag) => ExportCell::Bool(flag),
                    Value::Number(number) => match number.as_i64() {
                        Some(integer) => ExportCell::integer(integer),
                        None => ExportCell::Number(number.as_f64().unwrap_or_default()),
                    },
                    Value::String(value) => ExportCell::Text {
                        value,
                        autosize: true,
                    },
                    other => ExportCell::unsized_text(other.to_string()),
                },
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_floats_and_booleans_become_json_values() {
        assert_eq!(
            text_to_json(cell_kind("INT4"), "42".into()),
            Value::from(42)
        );
        assert_eq!(
            text_to_json(cell_kind("INT8"), "9007199254740991".into()),
            Value::from(9_007_199_254_740_991_i64)
        );
        assert_eq!(
            text_to_json(cell_kind("INT8"), "-9007199254740993".into()),
            Value::String("-9007199254740993".into())
        );
        assert_eq!(
            text_to_json(cell_kind("FLOAT8"), "1.5".into()),
            Value::from(1.5)
        );
        assert_eq!(
            text_to_json(cell_kind("FLOAT8"), "NaN".into()),
            Value::String("NaN".into())
        );
        assert_eq!(
            text_to_json(cell_kind("BOOL"), "t".into()),
            Value::Bool(true)
        );
        assert_eq!(
            text_to_json(cell_kind("NUMERIC"), "1.10".into()),
            Value::String("1.10".into())
        );
        assert_eq!(
            text_to_json(cell_kind("JSONB"), "{}".into()),
            Value::String("{}".into())
        );
    }
}
