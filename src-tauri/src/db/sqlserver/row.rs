//! Conversion of `mssql-tds` column values into PyroStudio's JSON grid values
//! and streaming export cells.

use chrono::{Duration as CDuration, NaiveDate};
use mssql_tds::datatypes::column_values::{ColumnValues, SqlTime};
use serde_json::{Number, Value};

use crate::db::backend::ExportCell;

fn time_nanos(t: &SqlTime) -> u64 {
    t.time_nanoseconds * 10u64.pow(9 - t.scale.min(9) as u32)
}

fn format_sql_time(t: &SqlTime) -> String {
    let ns = time_nanos(t);
    let secs = ns / 1_000_000_000;
    let frac = ns % 1_000_000_000;
    let mut s = format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
    if t.scale > 0 {
        let f = format!("{frac:09}");
        s.push('.');
        s.push_str(&f[..t.scale.min(9) as usize]);
    }
    s
}

fn format_days_from_0001(days: u32) -> String {
    let base = NaiveDate::from_ymd_opt(1, 1, 1).expect("0001-01-01 is valid");
    (base + CDuration::days(days as i64)).to_string()
}

fn format_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(2 + bytes.len() * 2);
    out.push_str("0x");
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

/// Formats a `ColumnValues` entry as a `serde_json::Value` for the data grid.
pub fn column_value_to_json(val: &ColumnValues) -> Value {
    match val {
        ColumnValues::Null => Value::Null,
        ColumnValues::Bit(b) => Value::Bool(*b),
        ColumnValues::TinyInt(n) => Value::Number((*n).into()),
        ColumnValues::SmallInt(n) => Value::Number((*n).into()),
        ColumnValues::Int(n) => Value::Number((*n).into()),
        ColumnValues::BigInt(n) => Value::Number((*n).into()),
        ColumnValues::Real(f) => Number::from_f64(*f as f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(f.to_string())),
        ColumnValues::Float(f) => Number::from_f64(*f)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(f.to_string())),
        // Exact decimal / numeric / money preserved as strings to avoid IEEE-754 loss.
        ColumnValues::Decimal(d) | ColumnValues::Numeric(d) => Value::String(d.to_string()),
        ColumnValues::SmallMoney(m) => {
            let v = m.int_val as i64;
            Value::String(format!(
                "{}{}.{:04}",
                if v < 0 { "-" } else { "" },
                v.abs() / 10_000,
                v.abs() % 10_000
            ))
        }
        ColumnValues::Money(m) => {
            let v = ((m.msb_part as i64) << 32) | (m.lsb_part as u32 as i64);
            Value::String(format!(
                "{}{}.{:04}",
                if v < 0 { "-" } else { "" },
                v.unsigned_abs() / 10_000,
                v.unsigned_abs() % 10_000
            ))
        }
        ColumnValues::String(s) => Value::String(s.to_utf8_string()),
        ColumnValues::Date(d) => Value::String(format_days_from_0001(d.get_days())),
        ColumnValues::Time(t) => Value::String(format_sql_time(t)),
        ColumnValues::DateTime(d) => {
            // Days since 1900-01-01 and ticks of 1/300 s.
            let base = NaiveDate::from_ymd_opt(1900, 1, 1).expect("1900-01-01 is valid");
            let date = base + CDuration::days(d.days as i64);
            let ms = (d.time as u64 * 10 + 1) / 3;
            Value::String(format!(
                "{date} {:02}:{:02}:{:02}.{:03}",
                ms / 3_600_000,
                ms / 60_000 % 60,
                ms / 1000 % 60,
                ms % 1000
            ))
        }
        ColumnValues::SmallDateTime(d) => {
            let base = NaiveDate::from_ymd_opt(1900, 1, 1).expect("1900-01-01 is valid");
            let date = base + CDuration::days(d.days as i64);
            Value::String(format!("{date} {:02}:{:02}:00", d.time / 60, d.time % 60))
        }
        ColumnValues::DateTime2(d) => Value::String(format!(
            "{} {}",
            format_days_from_0001(d.days),
            format_sql_time(&d.time)
        )),
        ColumnValues::DateTimeOffset(d) => {
            let (dd, tt) = (d.datetime2.days, time_nanos(&d.datetime2.time) as i64);
            let utc = NaiveDate::from_ymd_opt(1, 1, 1)
                .expect("0001-01-01 is valid")
                .and_hms_opt(0, 0, 0)
                .expect("00:00:00 is valid")
                + CDuration::days(dd as i64)
                + CDuration::nanoseconds(tt);
            let local = utc + CDuration::minutes(d.offset as i64);
            let scale = d.datetime2.time.scale;
            let day_ns = (local
                - local
                    .date()
                    .and_hms_opt(0, 0, 0)
                    .expect("00:00:00 is valid"))
            .num_nanoseconds()
            .unwrap_or(0) as u64;
            let t = SqlTime {
                time_nanoseconds: day_ns / 10u64.pow(9 - scale.min(9) as u32),
                scale,
            };
            Value::String(format!(
                "{} {} {}{:02}:{:02}",
                local.date(),
                format_sql_time(&t),
                if d.offset < 0 { '-' } else { '+' },
                d.offset.abs() / 60,
                d.offset.abs() % 60
            ))
        }
        ColumnValues::Bytes(b) => Value::String(format_hex(b)),
        ColumnValues::Xml(x) => Value::String(x.as_string()),
        ColumnValues::Uuid(u) => Value::String(u.to_string()),
        ColumnValues::Json(j) => Value::String(j.as_string()),
        ColumnValues::Vector(v) => Value::String(format!("{:?}", v.as_f32().unwrap_or(&[]))),
    }
}

/// Converts a row of `ColumnValues` into a `Vec<Value>` matching
/// PyroStudio's `QueryExecutionResult.rows` shape.
pub fn row_to_json(values: &[ColumnValues]) -> Vec<Value> {
    values.iter().map(column_value_to_json).collect()
}

/// Converts a row into `ExportCell`s for streaming Excel/CSV export.
pub fn row_to_export_cells(values: &[ColumnValues]) -> Vec<ExportCell> {
    values
        .iter()
        .map(|val| match val {
            ColumnValues::Null => ExportCell::Blank,
            ColumnValues::Bit(b) => ExportCell::Bool(*b),
            ColumnValues::TinyInt(n) => ExportCell::Number(*n as f64),
            ColumnValues::SmallInt(n) => ExportCell::Number(*n as f64),
            ColumnValues::Int(n) => ExportCell::Number(*n as f64),
            ColumnValues::BigInt(n) => ExportCell::integer(*n),
            ColumnValues::Real(f) => ExportCell::Number(*f as f64),
            ColumnValues::Float(f) => ExportCell::Number(*f),
            other => match column_value_to_json(other) {
                Value::Null => ExportCell::Blank,
                Value::Bool(b) => ExportCell::Bool(b),
                Value::Number(n) => n
                    .as_f64()
                    .map(ExportCell::Number)
                    .unwrap_or_else(|| ExportCell::unsized_text(n.to_string())),
                Value::String(s) => ExportCell::Text {
                    value: s,
                    autosize: true,
                },
                v => ExportCell::Text {
                    value: v.to_string(),
                    autosize: true,
                },
            },
        })
        .collect()
}

/// Assigns unique display names when a query returns unnamed or duplicate columns.
pub fn unique_column_names(raw: &[String]) -> Vec<String> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out = Vec::with_capacity(raw.len());
    for (idx, name) in raw.iter().enumerate() {
        let base = if name.is_empty() {
            format!("column_{}", idx + 1)
        } else {
            name.clone()
        };
        let count = seen.entry(base.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            out.push(base);
        } else {
            out.push(format!("{base}_{count}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_unique_column_names() {
        let names = vec![
            "".to_string(),
            "id".to_string(),
            "id".to_string(),
            "name".to_string(),
        ];
        assert_eq!(
            unique_column_names(&names),
            vec!["column_1", "id", "id_2", "name"]
        );
    }

    #[test]
    fn converts_primitives_and_hex() {
        assert_eq!(column_value_to_json(&ColumnValues::Null), Value::Null);
        assert_eq!(
            column_value_to_json(&ColumnValues::Bit(true)),
            Value::Bool(true)
        );
        assert_eq!(
            column_value_to_json(&ColumnValues::Int(42)),
            Value::Number(42.into())
        );
        assert_eq!(
            column_value_to_json(&ColumnValues::Bytes(vec![0xDE, 0xAD, 0xBE, 0xEF])),
            Value::String("0xDEADBEEF".into())
        );
    }
}
