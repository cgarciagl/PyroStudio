//! Conversion of `rsfbclient::Row` cells into JSON values for the grid and
//! `ExportCell` values for spreadsheet export.
//!
//! Key Firebird rules (docs/FIREBIRD_PLAN.md):
//! - `DATE` (`raw_type == 570`) and `TIME` (`raw_type == 560`) arrive as
//!   `SqlType::Timestamp(NaiveDateTime)` and are formatted according to
//!   `raw_type`.
//! - `INT128` and `Decimal` (`NUMERIC`/`DECIMAL`) are emitted as exact strings
//!   so JavaScript never rounds them.
//! - Columns aliased `__pyro_legacy_<name>` are `CHARACTER SET NONE` columns
//!   fetched via `CAST(col AS VARCHAR(n) CHARACTER SET OCTETS)` and decoded
//!   with the profile's legacy charset (D5, default `WIN1252`).

use chrono::{Duration, NaiveDateTime, Timelike};
use encoding_rs::Encoding;
use rsfbclient::{Column, Row, SqlType};
use serde_json::{Number, Value};

use crate::db::backend::{EngineError, ExportCell};
use crate::db::query::display_bytes;

/// Largest integer a JavaScript number holds exactly (2^53 - 1).
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Firebird SQLDA `sqltype` (without nullable bit) for `TIME` and `DATE`.
pub const RAW_TYPE_TIME: u32 = 560;
pub const RAW_TYPE_DATE: u32 = 570;

/// Prefix used when the grid rewrites `CHARACTER SET NONE` columns as `OCTETS`
/// to decode them in Rust with the legacy charset (D5).
pub const LEGACY_COLUMN_PREFIX: &str = "__pyro_legacy_";

/// Prefix used by data transfer to request raw uppercase hexadecimal text.
pub const HEX_COLUMN_PREFIX: &str = "__pyro_hex_";

pub const DEFAULT_LEGACY_CHARSET: &str = "WIN1252";

/// Resolves a Firebird charset name (e.g. `WIN1252`, `ISO8859_1`, `DOS850`)
/// to an `encoding_rs::Encoding`, falling back to `WINDOWS_1252`.
pub fn resolve_legacy_encoding(name: Option<&str>) -> &'static Encoding {
    let raw = name.unwrap_or(DEFAULT_LEGACY_CHARSET).trim();
    if raw.is_empty() {
        return encoding_rs::WINDOWS_1252;
    }
    let upper = raw.to_ascii_uppercase().replace(['-', '_', ' '], "");
    match upper.as_str() {
        "WIN1252" | "WINDOWS1252" | "CP1252" | "NONE" => encoding_rs::WINDOWS_1252,
        "WIN1250" | "WINDOWS1250" | "CP1250" => encoding_rs::WINDOWS_1250,
        "WIN1251" | "WINDOWS1251" | "CP1251" => encoding_rs::WINDOWS_1251,
        "WIN1253" | "WINDOWS1253" | "CP1253" => encoding_rs::WINDOWS_1253,
        "WIN1254" | "WINDOWS1254" | "CP1254" => encoding_rs::WINDOWS_1254,
        "WIN1255" | "WINDOWS1255" | "CP1255" => encoding_rs::WINDOWS_1255,
        "WIN1256" | "WINDOWS1256" | "CP1256" => encoding_rs::WINDOWS_1256,
        "WIN1257" | "WINDOWS1257" | "CP1257" => encoding_rs::WINDOWS_1257,
        "WIN1258" | "WINDOWS1258" | "CP1258" => encoding_rs::WINDOWS_1258,
        "ISO88591" | "LATIN1" => encoding_rs::WINDOWS_1252,
        "ISO88592" | "LATIN2" => encoding_rs::ISO_8859_2,
        "ISO885915" | "LATIN9" => encoding_rs::ISO_8859_15,
        "UTF8" => encoding_rs::UTF_8,
        "DOS850" | "DOS866" | "IBM866" => encoding_rs::IBM866,
        _ => Encoding::for_label(raw.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252),
    }
}

/// Decodes raw bytes using the configured legacy charset.
pub fn decode_legacy_bytes(bytes: &[u8], encoding: &'static Encoding) -> String {
    let (decoded, _, _) = encoding.decode(bytes);
    decoded.into_owned()
}

/// Strips internal helper prefixes (`__pyro_legacy_`) from displayed column names.
pub fn display_column_name(raw: &str) -> String {
    if let Some(stripped) = raw.strip_prefix(LEGACY_COLUMN_PREFIX) {
        stripped.to_string()
    } else {
        raw.to_string()
    }
}

fn is_hex_column_alias(lower_name: &str) -> bool {
    lower_name.starts_with(HEX_COLUMN_PREFIX) || lower_name.starts_with("__pyro_pk_hex_")
}

fn format_naive_datetime(dt: NaiveDateTime, raw_type: u32) -> String {
    let base_type = raw_type & !1;
    match base_type {
        RAW_TYPE_DATE => dt.format("%Y-%m-%d").to_string(),
        RAW_TYPE_TIME => {
            let nanos = dt.nanosecond();
            if nanos == 0 {
                dt.format("%H:%M:%S").to_string()
            } else {
                let frac = format!("{:04}", nanos / 100_000);
                let frac = frac.trim_end_matches('0');
                if frac.is_empty() {
                    dt.format("%H:%M:%S").to_string()
                } else {
                    format!("{}.{frac}", dt.format("%H:%M:%S"))
                }
            }
        }
        _ => {
            let nanos = dt.nanosecond();
            if nanos == 0 {
                dt.format("%Y-%m-%d %H:%M:%S").to_string()
            } else {
                let frac = format!("{:04}", nanos / 100_000);
                let frac = frac.trim_end_matches('0');
                if frac.is_empty() {
                    dt.format("%Y-%m-%d %H:%M:%S").to_string()
                } else {
                    format!("{}.{frac}", dt.format("%Y-%m-%d %H:%M:%S"))
                }
            }
        }
    }
}

fn format_zoned_timestamp(z: rsfbclient::ZonedTimestamp, raw_type: u32) -> String {
    let Ok(utc) = z.utc() else {
        return format!("{z:?}");
    };
    let local = utc + Duration::minutes(i64::from(z.offset_minutes));
    let sign = if z.offset_minutes < 0 { '-' } else { '+' };
    let abs = z.offset_minutes.unsigned_abs();
    let hh = abs / 60;
    let mm = abs % 60;
    // SQL_TYPE_TIME_TZ is 32756; SQL_TYPE_TIMESTAMP_TZ is 32754.
    // Keep the extended TIME_TZ code (32748) for driver compatibility.
    let base_type = raw_type & !1;
    let is_time_only = matches!(base_type, 32748 | 32756);
    let body = if is_time_only {
        format_naive_datetime(local, RAW_TYPE_TIME)
    } else {
        format_naive_datetime(local, 510)
    };
    format!("{body} {sign}{hh:02}:{mm:02}")
}

fn float_json(value: f64) -> Value {
    Number::from_f64(value)
        .map(Value::Number)
        .unwrap_or_else(|| Value::String(value.to_string()))
}

pub fn column_to_json(col: &Column, legacy_encoding: &'static Encoding) -> Value {
    let lower_name = col.name.to_ascii_lowercase();
    match &col.value {
        SqlType::Null => Value::Null,
        SqlType::Integer(i) => {
            if i.unsigned_abs() <= MAX_SAFE_INTEGER {
                Value::from(*i)
            } else {
                Value::String(i.to_string())
            }
        }
        SqlType::Int128(i) => Value::String(i.to_string()),
        SqlType::Decimal(d) => Value::String(d.to_string()),
        SqlType::Floating(f) => float_json(*f),
        SqlType::Boolean(b) => Value::Bool(*b),
        SqlType::Timestamp(dt) => Value::String(format_naive_datetime(*dt, col.raw_type)),
        SqlType::ZonedTimestamp(z) => Value::String(format_zoned_timestamp(*z, col.raw_type)),
        SqlType::Text(s) | SqlType::TextBlob(s) => Value::String(s.clone()),
        SqlType::Binary(bytes) | SqlType::Octets(bytes) => {
            if lower_name.starts_with(LEGACY_COLUMN_PREFIX) {
                Value::String(decode_legacy_bytes(bytes, legacy_encoding))
            } else if is_hex_column_alias(&lower_name) {
                // Data transfer uses __pyro_hex_N; Excel keyset export uses
                // __pyro_pk_hex_N. Both aliases must preserve exact bytes.
                Value::String(bytes.iter().map(|b| format!("{b:02X}")).collect())
            } else {
                Value::String(display_bytes(bytes))
            }
        }
        SqlType::Array(_) => Value::String("<ARRAY>".into()),
        // Only produced with `BlobFetchMode::Deferred`, which Pyro never
        // enables; BLOBs arrive eagerly as `Binary`/`Text`.
        SqlType::BlobRef(_) => Value::String("<BLOB>".into()),
    }
}

/// Decodes a cell of `pyro_tunnel_fb.php`: the script sends PHP's type
/// (16 boolean, 2 integer, 4 float, 1 text) and raw bytes, so legacy-charset,
/// hex-alias and binary columns are handled here as on direct connections.
pub fn tunnel_cell(
    type_code: u16,
    column: &str,
    bytes: &[u8],
    legacy_encoding: &'static Encoding,
) -> Value {
    let lower_name = column.to_ascii_lowercase();
    if lower_name.starts_with(LEGACY_COLUMN_PREFIX) {
        return Value::String(decode_legacy_bytes(bytes, legacy_encoding));
    }
    if is_hex_column_alias(&lower_name) {
        return Value::String(bytes.iter().map(|b| format!("{b:02X}")).collect());
    }
    let text = display_bytes(bytes);
    match type_code {
        16 => Value::Bool(text == "1"),
        2 => match text.parse::<i64>() {
            Ok(n) if n.unsigned_abs() <= MAX_SAFE_INTEGER => Value::from(n),
            _ => Value::String(text),
        },
        4 => text
            .parse::<f64>()
            .map(float_json)
            .unwrap_or(Value::String(text)),
        _ => Value::String(text),
    }
}

pub fn row_to_json(row: &Row, legacy_encoding: &'static Encoding) -> Vec<Value> {
    row.cols
        .iter()
        .map(|col| column_to_json(col, legacy_encoding))
        .collect()
}

pub fn export_row(
    row: &Row,
    legacy_encoding: &'static Encoding,
) -> Result<Vec<ExportCell>, EngineError> {
    Ok(row_to_json(row, legacy_encoding)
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
    use chrono::NaiveDate;

    #[test]
    fn recognizes_transfer_and_excel_binary_aliases() {
        assert!(is_hex_column_alias("__pyro_hex_0"));
        assert!(is_hex_column_alias("__pyro_pk_hex_2"));
        assert!(!is_hex_column_alias("binary_data"));
    }

    #[test]
    fn distinguishes_time_tz_from_timestamp_tz_raw_types() {
        let is_time_only = |raw_type: u32| matches!(raw_type & !1, 32748 | 32756);
        assert!(is_time_only(32756));
        assert!(is_time_only(32756 + 1));
        assert!(!is_time_only(32754));
        assert!(!is_time_only(32754 + 1));
    }

    #[test]
    fn formats_date_time_and_timestamp_by_raw_type() {
        let dt = NaiveDate::from_ymd_opt(2026, 12, 11)
            .unwrap()
            .and_hms_milli_opt(13, 45, 10, 123)
            .unwrap();
        assert_eq!(format_naive_datetime(dt, RAW_TYPE_DATE), "2026-12-11");
        assert_eq!(format_naive_datetime(dt, RAW_TYPE_DATE + 1), "2026-12-11");
        assert_eq!(format_naive_datetime(dt, RAW_TYPE_TIME), "13:45:10.123");
        assert_eq!(format_naive_datetime(dt, 510), "2026-12-11 13:45:10.123");

        let exact = NaiveDate::from_ymd_opt(2026, 12, 11)
            .unwrap()
            .and_hms_opt(8, 5, 0)
            .unwrap();
        assert_eq!(format_naive_datetime(exact, RAW_TYPE_TIME), "08:05:00");
        assert_eq!(format_naive_datetime(exact, 510), "2026-12-11 08:05:00");
    }

    #[test]
    fn preserves_exact_int128_decimal_and_decfloat_text_values() {
        let encoding = resolve_legacy_encoding(Some("UTF8"));
        let int128 = Column::new("wide_int", 32752, SqlType::Int128(i128::MAX));
        let decimal_value =
            rsfbclient::FixedDecimal::new(12_345_678_901_234_567_890_123_456_789_012_345_678, -4);
        let decimal = Column::new("wide_decimal", 32752, SqlType::Decimal(decimal_value));
        let decfloat_text = "1.234567890123456789012345678901234E+120";
        let decfloat = Column::new("decfloat_value", 448, SqlType::Text(decfloat_text.into()));

        assert_eq!(
            column_to_json(&int128, encoding),
            Value::String(i128::MAX.to_string())
        );
        assert_eq!(
            column_to_json(&decimal, encoding),
            Value::String(decimal_value.to_string())
        );
        assert_eq!(
            column_to_json(&decfloat, encoding),
            Value::String(decfloat_text.into())
        );
    }

    #[test]
    fn encodes_raw_binary_values_for_transfer_and_excel_aliases() {
        let encoding = resolve_legacy_encoding(Some("UTF8"));
        let transfer = Column::new(
            "__pyro_hex_0",
            520,
            SqlType::Binary(vec![0x00, 0x7F, 0x80, 0xFF]),
        );
        let excel = Column::new(
            "__pyro_pk_hex_0",
            520,
            SqlType::Octets(vec![0x01, 0xAB, 0xCD]),
        );

        assert_eq!(
            column_to_json(&transfer, encoding),
            Value::String("007F80FF".into())
        );
        assert_eq!(
            column_to_json(&excel, encoding),
            Value::String("01ABCD".into())
        );
    }

    #[test]
    fn decodes_tunnel_cells_like_direct_rows() {
        let win = resolve_legacy_encoding(None);
        assert_eq!(tunnel_cell(16, "ACTIVO", b"1", win), Value::Bool(true));
        assert_eq!(tunnel_cell(16, "ACTIVO", b"0", win), Value::Bool(false));
        assert_eq!(tunnel_cell(2, "ID", b"42", win), Value::from(42));
        assert_eq!(
            tunnel_cell(2, "ID", b"9007199254740993", win),
            Value::String("9007199254740993".into())
        );
        assert_eq!(tunnel_cell(4, "F", b"1.5", win), serde_json::json!(1.5));
        assert_eq!(
            tunnel_cell(1, "N", b"12.30", win),
            Value::String("12.30".into())
        );
        assert_eq!(
            tunnel_cell(1, "B", &[0xCA, 0xFE], win),
            Value::String("0xCAFE".into())
        );
        assert_eq!(
            tunnel_cell(1, "__pyro_hex_0", b"AB", win),
            Value::String("4142".into())
        );
        assert_eq!(
            tunnel_cell(1, "__pyro_legacy_NOMBRE", &[0x41, 0xF1], win),
            Value::String("Añ".into())
        );
    }

    #[test]
    fn decodes_win1252_legacy_bytes() {
        let enc = resolve_legacy_encoding(Some("WIN1252"));
        // 0xF1='ñ', 0x61='a', 0x6E='n', 0x64='d', 0xFA='ú'
        assert_eq!(
            decode_legacy_bytes(&[0xF1, 0x61, 0x6E, 0x64, 0xFA], enc),
            "ñandú"
        );
    }
}
