//! Grid values of Oracle rows. The driver decodes each column by its type;
//! here every value becomes the JSON the grid expects: exact numbers stay
//! text (JavaScript would round them), dates use ISO text and binary values
//! go through `display_bytes` like the other engines.

use oracledb::{
    JsonValue, OracleIntervalDS, OracleIntervalYM, OracleNumber, OracleTimestamp, Row, Vector,
    VectorData,
};
use serde_json::{Map, Number, Value};

use crate::db::backend::{EngineError, ExportCell};
use crate::db::query::display_bytes;

/// Largest integer a JavaScript number holds exactly (2^53 - 1).
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// How a column's values are read, from its declared type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellKind {
    Number,
    Float,
    Boolean,
    Timestamp,
    IntervalDs,
    IntervalYm,
    Binary,
    Json,
    Vector,
    Text,
    /// `RAW`: always hexadecimal, as Oracle writes it, so the text converts
    /// back implicitly (`HEXTORAW`) in edits and key filters.
    Raw,
}

fn cell_kind(data_type: &str) -> CellKind {
    let upper = data_type.to_ascii_uppercase();
    let upper = upper.trim();
    if upper.starts_with("NUMBER") || upper.starts_with("FLOAT") || upper == "BINARY_INTEGER" {
        CellKind::Number
    } else if upper.starts_with("BINARY_DOUBLE") || upper.starts_with("BINARY_FLOAT") {
        CellKind::Float
    } else if upper.starts_with("BOOLEAN") {
        CellKind::Boolean
    } else if upper.starts_with("DATE") || upper.starts_with("TIMESTAMP") {
        CellKind::Timestamp
    } else if upper.starts_with("INTERVAL DAY") {
        CellKind::IntervalDs
    } else if upper.starts_with("INTERVAL YEAR") {
        CellKind::IntervalYm
    } else if upper.starts_with("RAW") {
        CellKind::Raw
    } else if upper.starts_with("LONG RAW")
        || upper.starts_with("BLOB")
        || upper.starts_with("BFILE")
    {
        CellKind::Binary
    } else if upper.starts_with("JSON") {
        CellKind::Json
    } else if upper.starts_with("VECTOR") {
        CellKind::Vector
    } else {
        CellKind::Text
    }
}

pub fn column_names(row: &Row) -> Vec<String> {
    row.columns().iter().map(|c| c.name().to_string()).collect()
}

/// Kind of a result column. Binary columns aliased `__pyro_hex_N` (data
/// transfer) are read as hexadecimal, whatever their bytes hold.
fn named_kind(name: &str, data_type: &str) -> u8 {
    let kind = cell_kind(data_type);
    if kind == CellKind::Binary && name.to_ascii_lowercase().starts_with("__pyro_hex_") {
        CellKind::Raw as u8
    } else {
        kind as u8
    }
}

/// Column kinds of a result, computed once per query.
pub fn column_kinds(row: &Row) -> Vec<u8> {
    row.columns()
        .iter()
        .map(|c| named_kind(c.name(), &c.data_type()))
        .collect()
}

/// Column kinds from a cursor's metadata, before any row is read.
pub fn metadata_kinds(columns: &[oracledb::Metadata]) -> Vec<u8> {
    columns
        .iter()
        .map(|c| named_kind(c.name(), &c.data_type()))
        .collect()
}

fn kind_from(code: u8) -> CellKind {
    match code {
        0 => CellKind::Number,
        1 => CellKind::Float,
        2 => CellKind::Boolean,
        3 => CellKind::Timestamp,
        4 => CellKind::IntervalDs,
        5 => CellKind::IntervalYm,
        6 => CellKind::Binary,
        7 => CellKind::Json,
        8 => CellKind::Vector,
        10 => CellKind::Raw,
        _ => CellKind::Text,
    }
}

/// ISO text of a date or timestamp: `DATE` keeps its time, fractions only
/// when present.
pub fn timestamp_text(ts: &OracleTimestamp) -> String {
    let mut text = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        ts.year(),
        ts.month(),
        ts.day(),
        ts.hour(),
        ts.minute(),
        ts.second()
    );
    if ts.nanoseconds() != 0 {
        let fraction = format!("{:09}", ts.nanoseconds());
        text.push('.');
        text.push_str(fraction.trim_end_matches('0'));
    }
    if ts.is_utc() {
        text.push_str(" +00:00");
    }
    text
}

fn number_json(text: String) -> Value {
    if !text.contains(['.', 'E', 'e']) {
        if let Ok(n) = text.parse::<i64>() {
            if n.unsigned_abs() <= MAX_SAFE_INTEGER {
                return Value::from(n);
            }
        }
    }
    Value::String(text)
}

fn float_json(value: f64) -> Value {
    Number::from_f64(value)
        .map(Value::Number)
        // NaN and Infinity have no JSON number.
        .unwrap_or_else(|| Value::String(value.to_string()))
}

pub fn json_value(value: &JsonValue) -> Value {
    match value {
        JsonValue::Null => Value::Null,
        JsonValue::Boolean(flag) => Value::Bool(*flag),
        JsonValue::BinaryDouble(v) => float_json(*v),
        JsonValue::BinaryFloat(v) => float_json(f64::from(*v)),
        JsonValue::Number(n) => {
            let text = n.to_string();
            text.parse::<serde_json::Number>()
                .map(Value::Number)
                .unwrap_or(Value::String(text))
        }
        JsonValue::String(s) => Value::String(s.clone()),
        JsonValue::Timestamp(ts) => Value::String(timestamp_text(ts)),
        JsonValue::IntervalDS(i) => Value::String(i.to_string()),
        JsonValue::IntervalYM(i) => Value::String(i.to_string()),
        JsonValue::Raw(bytes) | JsonValue::JsonId(bytes) => Value::String(display_bytes(bytes)),
        JsonValue::JsonArray(items) => Value::Array(items.iter().map(json_value).collect()),
        JsonValue::JsonObject(map) => {
            let mut object = Map::new();
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            for key in keys {
                object.insert(key.clone(), json_value(&map[key]));
            }
            Value::Object(object)
        }
        JsonValue::Vector(v) => Value::String(vector_text(v)),
    }
}

pub fn vector_text(vector: &Vector) -> String {
    fn join<T: ToString>(items: &[T]) -> String {
        let parts: Vec<String> = items.iter().map(ToString::to_string).collect();
        format!("[{}]", parts.join(","))
    }
    match vector {
        Vector::Dense(VectorData::Float32(v)) => join(v),
        Vector::Dense(VectorData::Float64(v)) => join(v),
        Vector::Dense(VectorData::Int8(v)) => join(v),
        Vector::Dense(VectorData::Binary(v)) => join(v),
        Vector::Sparse(sparse) => format!("{sparse:?}"),
    }
}

/// Grid value of one cell. A value that cannot be read becomes its error
/// text instead of failing the whole result.
fn cell_json(row: &Row, index: usize, kind: CellKind) -> Value {
    fn get<'a, T: oracledb::FromDbValue<'a>>(
        row: &'a Row,
        index: usize,
    ) -> Result<Option<T>, oracledb::Error> {
        row.get::<Option<T>>(index)
    }
    let result: Result<Value, oracledb::Error> = (|| {
        Ok(match kind {
            CellKind::Number => {
                get::<OracleNumber>(row, index)?.map_or(Value::Null, |n| number_json(n.to_string()))
            }
            CellKind::Float => get::<f64>(row, index)?.map_or(Value::Null, float_json),
            CellKind::Boolean => get::<bool>(row, index)?.map_or(Value::Null, Value::Bool),
            CellKind::Timestamp => get::<OracleTimestamp>(row, index)?
                .map_or(Value::Null, |ts| Value::String(timestamp_text(&ts))),
            CellKind::IntervalDs => get::<OracleIntervalDS>(row, index)?
                .map_or(Value::Null, |i| Value::String(i.to_string())),
            CellKind::IntervalYm => get::<OracleIntervalYM>(row, index)?
                .map_or(Value::Null, |i| Value::String(i.to_string())),
            CellKind::Raw => get::<Vec<u8>>(row, index)?.map_or(Value::Null, |bytes| {
                Value::String(bytes.iter().map(|b| format!("{b:02X}")).collect())
            }),
            CellKind::Binary => get::<Vec<u8>>(row, index)?
                .map_or(Value::Null, |bytes| Value::String(display_bytes(&bytes))),
            CellKind::Json => get::<JsonValue>(row, index)?.map_or(Value::Null, |json| {
                Value::String(json_value(&json).to_string())
            }),
            CellKind::Vector => {
                get::<Vector>(row, index)?.map_or(Value::Null, |v| Value::String(vector_text(&v)))
            }
            CellKind::Text => match get::<String>(row, index) {
                Ok(text) => text.map_or(Value::Null, Value::String),
                // Types without a text conversion (objects, collections).
                Err(_) => match get::<Vec<u8>>(row, index) {
                    Ok(bytes) => bytes.map_or(Value::Null, |b| Value::String(display_bytes(&b))),
                    Err(error) => return Err(error),
                },
            },
        })
    })();
    result.unwrap_or_else(|error| Value::String(format!("<{}>", first_line(&error.to_string()))))
}

pub fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or(text)
}

/// Grid values of a row; `kinds` comes from `column_kinds` of the first row.
pub fn row_to_json(row: &Row, kinds: &[u8]) -> Vec<Value> {
    (0..row.columns().len())
        .map(|index| {
            cell_json(
                row,
                index,
                kind_from(kinds.get(index).copied().unwrap_or(9)),
            )
        })
        .collect()
}

/// Spreadsheet cells of a row.
pub fn export_row(row: &Row, kinds: &[u8]) -> Result<Vec<ExportCell>, EngineError> {
    Ok(row_to_json(row, kinds)
        .into_iter()
        .map(|value| match value {
            Value::Null => ExportCell::Blank,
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
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_declared_types() {
        assert_eq!(cell_kind("NUMBER(10)"), CellKind::Number);
        assert_eq!(cell_kind("BINARY_DOUBLE"), CellKind::Float);
        assert_eq!(
            cell_kind("TIMESTAMP(6) WITH TIME ZONE"),
            CellKind::Timestamp
        );
        assert_eq!(cell_kind("DATE"), CellKind::Timestamp);
        assert_eq!(
            cell_kind("INTERVAL DAY(2) TO SECOND(6)"),
            CellKind::IntervalDs
        );
        assert_eq!(cell_kind("INTERVAL YEAR(2) TO MONTH"), CellKind::IntervalYm);
        assert_eq!(cell_kind("LONG RAW"), CellKind::Binary);
        assert_eq!(cell_kind("LONG"), CellKind::Text);
        assert_eq!(cell_kind("VARCHAR2(10)"), CellKind::Text);
        assert_eq!(cell_kind("VECTOR(3,float32)"), CellKind::Vector);
        assert_eq!(cell_kind("RAW(16)"), CellKind::Raw);
        for kind in 0..11u8 {
            assert_eq!(kind_from(kind) as u8, kind);
        }
    }

    #[test]
    fn keeps_numbers_exact() {
        assert_eq!(number_json("42".into()), Value::from(42));
        assert_eq!(
            number_json("-9007199254740991".into()),
            Value::from(-9_007_199_254_740_991_i64)
        );
        assert_eq!(
            number_json("9007199254740993".into()),
            Value::String("9007199254740993".into())
        );
        assert_eq!(number_json("3.10".into()), Value::String("3.10".into()));
        assert_eq!(float_json(f64::NAN), Value::String("NaN".into()));
    }
}
