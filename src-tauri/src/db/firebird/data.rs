//! Snapshot-consistent, bounded-page Firebird row export.
//!
//! Data export supports scalar values and lossless BLOB byte transfer. ARRAY
//! and OCTETS columns remain guarded until their dedicated serializers exist.

use encoding_rs::{
    Encoding, ISO_8859_15, ISO_8859_2, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252, WINDOWS_1253,
    WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
};
use serde_json::Value;

use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};
use crate::db::error::PyroError;
use crate::db::sql_dump::DumpWriter;

use super::introspector::{integer, optional_text, text};

const PAGE_SIZE: usize = 500;
const INSERT_BATCH_LIMIT_BYTES: usize = 24 * 1024;
const INSERT_BLOCK_OVERHEAD: usize = 32;

#[derive(Debug)]
struct ExportColumn {
    name: String,
    field_type: i64,
    field_sub_type: i64,
    field_length: i64,
    dimensions: i64,
    charset: Option<String>,
    update_flag: i64,
    identity_type: Option<i64>,
}

fn value_literal(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(true) => "TRUE".into(),
        Value::Bool(false) => "FALSE".into(),
        Value::Number(number) => number.to_string(),
        // Exact INT128/NUMERIC/DECFLOAT values are represented by row.rs as
        // strings; Firebird converts these quoted literals to the target type.
        Value::String(value) => FIREBIRD_DIALECT.string_literal(value),
        other => FIREBIRD_DIALECT.string_literal(&other.to_string()),
    }
}

async fn table_columns(
    backend: &dyn DatabaseBackend,
    table: &str,
) -> Result<Vec<ExportColumn>, PyroError> {
    let table_literal = FIREBIRD_DIALECT.string_literal(table);
    let sql = format!(
        "SELECT TRIM(rf.RDB$FIELD_NAME), f.RDB$FIELD_TYPE, \
                COALESCE(f.RDB$FIELD_LENGTH, 0), COALESCE(f.RDB$DIMENSIONS, 0), \
                TRIM(cs.RDB$CHARACTER_SET_NAME), \
                COALESCE(rf.RDB$UPDATE_FLAG, 1), rf.RDB$IDENTITY_TYPE, \
                COALESCE(f.RDB$FIELD_SUB_TYPE, 0) \
         FROM RDB$RELATION_FIELDS rf \
         JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = rf.RDB$FIELD_SOURCE \
         LEFT JOIN RDB$CHARACTER_SETS cs ON cs.RDB$CHARACTER_SET_ID = f.RDB$CHARACTER_SET_ID \
         WHERE TRIM(rf.RDB$RELATION_NAME) = {table_literal} \
         ORDER BY rf.RDB$FIELD_POSITION"
    );
    let result = backend.execute_query(&sql, None).await?;
    let mut columns = Vec::new();
    for row in result.rows {
        let column = ExportColumn {
            name: text(&row, 0),
            field_type: integer(&row, 1),
            field_sub_type: integer(&row, 7),
            field_length: integer(&row, 2),
            dimensions: integer(&row, 3),
            charset: optional_text(&row, 4),
            update_flag: integer(&row, 5),
            identity_type: row.get(6).and_then(Value::as_i64),
        };
        if column.name.is_empty() || column.update_flag == 0 {
            // Computed columns are reconstructed by their DDL, not inserted.
            continue;
        }
        if column.dimensions > 0 {
            return Err(PyroError::InvalidOperation(format!(
                "No se puede exportar {table}.{} todavía: las columnas ARRAY requieren serialización especializada.",
                column.name
            )));
        }
        if column.field_type == 261 && !matches!(column.field_sub_type, 0 | 1) {
            return Err(PyroError::InvalidOperation(format!(
                "No se puede exportar {table}.{} todavía: solo se admiten BLOB SUB_TYPE BINARY (0) y TEXT (1); se encontró subtype {}.",
                column.name, column.field_sub_type
            )));
        }
        let is_octets = column
            .charset
            .as_deref()
            .is_some_and(|charset| charset.eq_ignore_ascii_case("OCTETS"));
        if column.field_type != 261 && is_octets {
            return Err(PyroError::InvalidOperation(format!(
                "No se puede exportar {table}.{} todavía: las columnas CHARACTER SET OCTETS requieren serialización binaria sin pérdida.",
                column.name
            )));
        }
        columns.push(column);
    }
    if columns.is_empty() {
        return Err(PyroError::InvalidOperation(format!(
            "La tabla {table} no contiene columnas escalares insertables."
        )));
    }
    Ok(columns)
}

fn select_expression(column: &ExportColumn) -> String {
    let name = FIREBIRD_DIALECT.quote_name(&column.name);
    if column.field_type == 261 && matches!(column.field_sub_type, 0 | 1) {
        let alias = FIREBIRD_DIALECT.quote_name(&format!("__pyro_hex_blob_{}", column.name));
        // Firebird converts TEXT BLOBs to the connection charset when cast to
        // BINARY. column_value_literal reverses that conversion using the
        // column's declared charset before rebuilding the original TEXT BLOB.
        return format!("CAST({name} AS BLOB SUB_TYPE BINARY) AS {alias}");
    }
    let is_legacy_none = matches!(column.field_type, 14 | 37)
        && column
            .charset
            .as_deref()
            .is_none_or(|charset| charset.eq_ignore_ascii_case("NONE"));
    if is_legacy_none {
        // Match browse_select_list(): OCTETS keeps the original bytes intact
        // until row.rs decodes them with the connection's configured charset.
        let alias = FIREBIRD_DIALECT.quote_name(&format!("__pyro_legacy_{}", column.name));
        format!(
            "CAST({name} AS VARCHAR({}) CHARACTER SET OCTETS) AS {alias}",
            column.field_length.max(1)
        )
    } else {
        name
    }
}

fn blob_chunks_expression(chunks: Vec<String>, target_type: &str, use_append: bool) -> String {
    if chunks.len() == 1 {
        return chunks.into_iter().next().expect("one chunk");
    }
    if use_append {
        // Keep each BLOB_APPEND call shallow while reusing the open temporary
        // BLOB returned by the previous call.
        let mut expression = chunks[0].clone();
        for group in chunks[1..].chunks(32) {
            expression = format!("BLOB_APPEND({expression}, {})", group.join(", "));
        }
        format!("CAST(({expression}) AS {target_type})")
    } else {
        let expression = chunks.join(" || ");
        format!("CAST(({expression}) AS {target_type})")
    }
}

/// Rebuilds a binary BLOB from bounded hexadecimal literals. Firebird 4.0.0
/// compatibility is intentional: this uses BLOB concatenation, not BLOB_APPEND.
/// The outer CAST pins the resulting subtype because Firebird 4 may otherwise
/// infer TEXT for concatenated BLOB expressions.
fn binary_blob_literal(hex: &str, use_append: bool) -> Result<String, PyroError> {
    if hex.len() % 2 != 0 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(PyroError::Database(
            "Firebird devolvió una representación hexadecimal inválida para un BLOB.".into(),
        ));
    }
    const CHUNK_HEX_LEN: usize = 16 * 1024; // 8 KiB of payload per SQL literal.
    if hex.is_empty() {
        return Ok("CAST(x'' AS BLOB SUB_TYPE BINARY)".into());
    }
    let chunks = hex
        .as_bytes()
        .chunks(CHUNK_HEX_LEN)
        .map(|chunk| {
            let chunk = std::str::from_utf8(chunk).expect("hexadecimal ASCII");
            format!("CAST(x'{chunk}' AS BLOB SUB_TYPE BINARY)")
        })
        .collect::<Vec<_>>();
    Ok(blob_chunks_expression(
        chunks,
        "BLOB SUB_TYPE BINARY",
        use_append,
    ))
}

fn text_blob_literal(hex: &str, charset: &str, use_append: bool) -> Result<String, PyroError> {
    if hex.len() % 2 != 0 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(PyroError::Database(
            "Firebird devolvió una representación hexadecimal inválida para un BLOB.".into(),
        ));
    }
    const CHUNK_HEX_LEN: usize = 16 * 1024;
    if hex.is_empty() {
        return Ok(format!(
            "CAST(x'' AS BLOB SUB_TYPE TEXT CHARACTER SET {charset})"
        ));
    }
    let chunks = hex
        .as_bytes()
        .chunks(CHUNK_HEX_LEN)
        .map(|chunk| {
            let chunk = std::str::from_utf8(chunk).expect("hexadecimal ASCII");
            format!("CAST(x'{chunk}' AS BLOB SUB_TYPE TEXT CHARACTER SET {charset})")
        })
        .collect::<Vec<_>>();
    Ok(blob_chunks_expression(
        chunks,
        &format!("BLOB SUB_TYPE TEXT CHARACTER SET {charset}"),
        use_append,
    ))
}

fn decode_hex_bytes(hex: &str) -> Result<Vec<u8>, PyroError> {
    if hex.len() % 2 != 0 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(PyroError::Database(
            "Firebird devolvió una representación hexadecimal inválida para un BLOB.".into(),
        ));
    }
    (0..hex.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&hex[index..index + 2], 16).map_err(|_| {
                PyroError::Database(
                    "Firebird devolvió una representación hexadecimal inválida para un BLOB."
                        .into(),
                )
            })
        })
        .collect()
}

fn encode_text_blob_charset(text: &str, charset: &str) -> Result<Vec<u8>, PyroError> {
    let normalized = charset.to_ascii_uppercase().replace(['-', '_', ' '], "");
    if matches!(normalized.as_str(), "UTF8" | "NONE" | "OCTETS") {
        return Ok(text.as_bytes().to_vec());
    }
    if normalized == "ASCII" {
        return text
            .chars()
            .map(|ch| {
                if ch as u32 > 0x7F {
                    return Err(PyroError::InvalidOperation(
                        "El BLOB TEXT contiene caracteres que no caben en ASCII.".into(),
                    ));
                }
                Ok(ch as u8)
            })
            .collect();
    }
    // encoding_rs follows WHATWG and maps ISO-8859-1 to Windows-1252, while
    // Firebird's ISO8859_1 is true Latin-1. Keep the C1 range byte-exact.
    if normalized == "ISO88591" {
        return text
            .chars()
            .map(|ch| {
                u8::try_from(ch as u32).map_err(|_| {
                    PyroError::InvalidOperation(
                        "El BLOB TEXT contiene caracteres fuera de ISO8859_1.".into(),
                    )
                })
            })
            .collect();
    }
    let encoding: &'static Encoding = match normalized.as_str() {
        "WIN1250" => WINDOWS_1250,
        "WIN1251" => WINDOWS_1251,
        "WIN1252" => WINDOWS_1252,
        "WIN1253" => WINDOWS_1253,
        "WIN1254" => WINDOWS_1254,
        "WIN1255" => WINDOWS_1255,
        "WIN1256" => WINDOWS_1256,
        "WIN1257" => WINDOWS_1257,
        "WIN1258" => WINDOWS_1258,
        "ISO88592" => ISO_8859_2,
        "ISO885915" => ISO_8859_15,
        _ => Encoding::for_label(charset.as_bytes()).ok_or_else(|| {
            PyroError::InvalidOperation(format!(
                "No se puede preservar un BLOB TEXT con el charset {charset}: no hay un codificador compatible."
            ))
        })?,
    };
    let (bytes, _, had_errors) = encoding.encode(text);
    if had_errors {
        return Err(PyroError::InvalidOperation(format!(
            "El BLOB TEXT contiene caracteres que no se pueden representar en {charset}."
        )));
    }
    Ok(bytes.into_owned())
}

/// Firebird returns TEXT BLOBs cast to BINARY in the connection charset.
/// Convert those UTF-8 bytes back to the column charset before writing SQL.
fn reencode_text_blob_hex(hex: &str, charset: &str) -> Result<String, PyroError> {
    let bytes = decode_hex_bytes(hex)?;
    if matches!(charset.to_ascii_uppercase().as_str(), "NONE" | "OCTETS") {
        return Ok(hex.to_ascii_uppercase());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        PyroError::InvalidOperation(format!(
            "Firebird devolvió bytes que no son UTF-8 al exportar un BLOB TEXT {charset}."
        ))
    })?;
    let encoded = encode_text_blob_charset(text, charset)?;
    Ok(encoded.iter().map(|byte| format!("{byte:02X}")).collect())
}

fn text_blob_charset(column: &ExportColumn) -> Result<&str, PyroError> {
    let charset = column.charset.as_deref().unwrap_or("NONE");
    if charset.is_empty()
        || !charset
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(PyroError::InvalidOperation(format!(
            "Juego de caracteres no válido para el BLOB de texto {}.",
            column.name
        )));
    }
    Ok(charset)
}

fn column_value_literal(
    value: &Value,
    column: &ExportColumn,
    use_append: bool,
) -> Result<String, PyroError> {
    if column.field_type == 261 && matches!(column.field_sub_type, 0 | 1) {
        return match value {
            Value::Null => Ok("NULL".into()),
            Value::String(hex) if column.field_sub_type == 0 => {
                binary_blob_literal(hex, use_append)
            }
            Value::String(hex) => {
                let charset = text_blob_charset(column)?;
                let original_hex = reencode_text_blob_hex(hex, charset)?;
                text_blob_literal(&original_hex, charset, use_append)
            }
            _ => Err(PyroError::Database(format!(
                "Valor inesperado al exportar el BLOB {}.",
                column.name
            ))),
        };
    }
    Ok(value_literal(value))
}

/// BLOB_APPEND was introduced in Firebird 4.0.2; retain the concatenation
/// fallback for the supported 4.0.0/4.0.1 servers.
async fn supports_blob_append(backend: &dyn DatabaseBackend) -> Result<bool, PyroError> {
    let result = backend
        .execute_query(
            "SELECT RDB$GET_CONTEXT('SYSTEM', 'ENGINE_VERSION') FROM RDB$DATABASE",
            None,
        )
        .await?;
    let version = result
        .rows
        .first()
        .and_then(|row| row.first())
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut parts = version.split('.').map(|part| {
        part.chars()
            .take_while(|ch| ch.is_ascii_digit())
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0)
    });
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    Ok(major > 4 || (major == 4 && minor == 0 && patch >= 2))
}

/// Flushes a bounded group of row inserts as one server-side PSQL block.
async fn flush_insert_batch(
    writer: &mut DumpWriter,
    batch: &mut String,
) -> Result<(), PyroError> {
    if batch.is_empty() {
        return Ok(());
    }
    writer
        .write_str(&format!("EXECUTE BLOCK AS\nBEGIN\n{batch}END;\n"))
        .await?;
    batch.clear();
    Ok(())
}

/// Writes scalar rows and binary BLOBs through a backend bound to one SNAPSHOT READ ONLY session.
/// Every page uses an ordered ROWS window in the same snapshot session, so all
/// tables share the same MVCC read view.
pub(crate) async fn write_data(
    backend: &dyn DatabaseBackend,
    tables: &[String],
    writer: &mut DumpWriter,
) -> Result<u64, PyroError> {
    let mut total_rows = 0_u64;
    let use_append = supports_blob_append(backend).await?;
    for table in tables {
        let columns = table_columns(backend, table).await?;
        let table_name = FIREBIRD_DIALECT.quote_name(table);
        let column_names = columns
            .iter()
            .map(|column| FIREBIRD_DIALECT.quote_name(&column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let select_columns = columns
            .iter()
            .map(select_expression)
            .collect::<Vec<_>>()
            .join(", ");
        let overriding = if columns.iter().any(|column| column.identity_type == Some(0)) {
            " OVERRIDING SYSTEM VALUE"
        } else {
            ""
        };

        writer.write_str(&format!("-- Data: {table}\n")).await?;
        // RDB$DB_KEY is an opaque physical locator. Its comparison semantics
        // are not a reliable ordered cursor across supported Firebird versions.
        // Use bounded ROWS windows over the same stable snapshot instead.
        let mut offset = 0_usize;
        let mut insert_batch = String::new();
        loop {
            let first = offset + 1;
            let last = offset + PAGE_SIZE;
            let page_sql = format!(
                "SELECT RDB$DB_KEY AS \"__pyro_hex_db_key\", {select_columns} \
                 FROM {table_name} ORDER BY RDB$DB_KEY ROWS {first} TO {last}"
            );
            let page = backend.execute_query(&page_sql, None).await?;
            if page.rows.is_empty() {
                break;
            }

            for row in &page.rows {
                let key = row.first().and_then(Value::as_str).ok_or_else(|| {
                    PyroError::Database(format!(
                        "Firebird no devolvió RDB$DB_KEY hexadecimal al exportar {table}."
                    ))
                })?;
                if key.len() != 16 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err(PyroError::Database(format!(
                        "RDB$DB_KEY inválido al exportar {table}; se canceló el dump."
                    )));
                }
                let values = row
                    .iter()
                    .skip(1)
                    .zip(&columns)
                    .map(|(value, column)| column_value_literal(value, column, use_append))
                    .collect::<Result<Vec<_>, _>>()?;
                if values.len() != columns.len() {
                    return Err(PyroError::Database(format!(
                        "Cantidad inesperada de valores al exportar {table}; se canceló el dump."
                    )));
                }
                let statement = format!(
                    "INSERT INTO {table_name} ({column_names}){overriding} VALUES ({});\n",
                    values.join(", ")
                );
                if statement.len() > INSERT_BATCH_LIMIT_BYTES {
                    flush_insert_batch(writer, &mut insert_batch).await?;
                    writer.write_str(&statement).await?;
                } else {
                    if !insert_batch.is_empty()
                        && insert_batch.len() + statement.len() + INSERT_BLOCK_OVERHEAD
                            > INSERT_BATCH_LIMIT_BYTES
                    {
                        flush_insert_batch(writer, &mut insert_batch).await?;
                    }
                    insert_batch.push_str(&statement);
                }
                total_rows += 1;
            }
            offset += page.rows.len();
            if page.rows.len() < PAGE_SIZE {
                break;
            }
        }
        flush_insert_batch(writer, &mut insert_batch).await?;
        writer.write_str("\n").await?;
    }
    Ok(total_rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_text_blob_bytes_after_connection_charset_conversion() {
        assert_eq!(
            reencode_text_blob_hex("6E69C3B16F", "UTF8").unwrap(),
            "6E69C3B16F"
        );
        assert_eq!(
            reencode_text_blob_hex("6E69C3B16F", "WIN1252").unwrap(),
            "6E69F16F"
        );
        assert_eq!(
            reencode_text_blob_hex("6E69C3B16F", "ISO8859_1").unwrap(),
            "6E69F16F"
        );
        assert!(reencode_text_blob_hex("FF", "UTF8").is_err());
    }

    #[test]
    fn serializes_scalar_values_without_losing_exact_numeric_text() {
        assert_eq!(value_literal(&Value::Null), "NULL");
        assert_eq!(value_literal(&Value::Bool(true)), "TRUE");
        assert_eq!(value_literal(&Value::Bool(false)), "FALSE");
        assert_eq!(
            value_literal(&Value::String("O'Brien".into())),
            "'O''Brien'"
        );
        assert_eq!(
            value_literal(&Value::String("123456789012345678901234567890.1234".into())),
            "'123456789012345678901234567890.1234'"
        );
        assert_eq!(value_literal(&serde_json::json!(42)), "42");
        assert_eq!(
            binary_blob_literal("", false).unwrap(),
            "CAST(x'' AS BLOB SUB_TYPE BINARY)"
        );
        assert_eq!(
            binary_blob_literal("00FF", false).unwrap(),
            "CAST(x'00FF' AS BLOB SUB_TYPE BINARY)"
        );
        let large = "AB".repeat(9000);
        let literal = binary_blob_literal(&large, false).unwrap();
        assert!(literal.contains(" || "), "large BLOB must be chunked");
        assert!(literal.starts_with("CAST(("));
        assert!(literal.ends_with(") AS BLOB SUB_TYPE BINARY)"));
        let appended = binary_blob_literal(&large, true).unwrap();
        assert!(appended.contains("BLOB_APPEND("));
        assert!(!appended.contains(" || "));
        assert!(appended.ends_with("AS BLOB SUB_TYPE BINARY)"));
        assert!(binary_blob_literal("0", false).is_err());
        assert!(binary_blob_literal("GG", false).is_err());
        let text_column = ExportColumn {
            name: "NOTES".into(),
            field_type: 261,
            field_sub_type: 1,
            field_length: 0,
            dimensions: 0,
            charset: Some("UTF8".into()),
            update_flag: 1,
            identity_type: None,
        };
        assert_eq!(
            column_value_literal(&Value::String("C3B1".into()), &text_column, false).unwrap(),
            "CAST(x'C3B1' AS BLOB SUB_TYPE TEXT CHARACTER SET UTF8)"
        );
        let large_text = "AB".repeat(9000);
        let large_literal = text_blob_literal(&large_text, "UTF8", false).unwrap();
        assert!(
            large_literal.contains(" || "),
            "large text BLOB must be chunked"
        );
        assert!(large_literal.starts_with("CAST(("));
        assert!(large_literal.ends_with("AS BLOB SUB_TYPE TEXT CHARACTER SET UTF8)"));
        let appended_text = text_blob_literal(&large_text, "UTF8", true).unwrap();
        assert!(appended_text.contains("BLOB_APPEND("));
        assert!(!appended_text.contains(" || "));
        assert!(appended_text.ends_with("AS BLOB SUB_TYPE TEXT CHARACTER SET UTF8)"));
        let mut invalid_charset = text_column;
        invalid_charset.charset = Some("UTF8); DROP TABLE T; --".into());
        assert!(text_blob_charset(&invalid_charset).is_err());
    }
}
