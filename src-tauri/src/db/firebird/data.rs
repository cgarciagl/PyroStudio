//! Snapshot-consistent, bounded-page Firebird row export.
//!
//! Data export supports scalar values and lossless BLOB byte transfer. ARRAY
//! and OCTETS columns remain guarded until their dedicated serializers exist.

use serde_json::Value;

use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};
use crate::db::error::PyroError;
use crate::db::sql_dump::DumpWriter;

use super::introspector::{integer, optional_text, text};

const PAGE_SIZE: usize = 500;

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
        // A BINARY cast transcodes text BLOBs to the connection charset.
        // OCTETS exposes the payload unchanged for lossless hexadecimal export.
        return if column.field_sub_type == 1 {
            format!("CAST({name} AS BLOB SUB_TYPE BINARY CHARACTER SET OCTETS) AS {alias}")
        } else {
            format!("CAST({name} AS BLOB SUB_TYPE BINARY) AS {alias}")
        };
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

/// Rebuilds a binary BLOB from bounded hexadecimal literals. Firebird 4.0.0
/// compatibility is intentional: this uses BLOB concatenation, not BLOB_APPEND.
/// The outer CAST pins the resulting subtype because Firebird 4 may otherwise
/// infer TEXT for concatenated BLOB expressions.
fn binary_blob_literal(hex: &str) -> Result<String, PyroError> {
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
    let expression = chunks.join(" || ");
    if chunks.len() == 1 {
        Ok(expression)
    } else {
        Ok(format!("CAST(({expression}) AS BLOB SUB_TYPE BINARY)"))
    }
}

fn text_blob_literal(hex: &str, charset: &str) -> Result<String, PyroError> {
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
    let expression = chunks.join(" || ");
    if chunks.len() == 1 {
        Ok(expression)
    } else {
        Ok(format!(
            "CAST(({expression}) AS BLOB SUB_TYPE TEXT CHARACTER SET {charset})"
        ))
    }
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

fn column_value_literal(value: &Value, column: &ExportColumn) -> Result<String, PyroError> {
    if column.field_type == 261 && matches!(column.field_sub_type, 0 | 1) {
        return match value {
            Value::Null => Ok("NULL".into()),
            Value::String(hex) if column.field_sub_type == 0 => binary_blob_literal(hex),
            Value::String(hex) => {
                let charset = text_blob_charset(column)?;
                text_blob_literal(hex, charset)
            }
            _ => Err(PyroError::Database(format!(
                "Valor inesperado al exportar el BLOB {}.",
                column.name
            ))),
        };
    }
    Ok(value_literal(value))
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
                    .map(|(value, column)| column_value_literal(value, column))
                    .collect::<Result<Vec<_>, _>>()?;
                if values.len() != columns.len() {
                    return Err(PyroError::Database(format!(
                        "Cantidad inesperada de valores al exportar {table}; se canceló el dump."
                    )));
                }
                writer
                    .write_str(&format!(
                        "INSERT INTO {table_name} ({column_names}){overriding} VALUES ({});\n",
                        values.join(", ")
                    ))
                    .await?;
                total_rows += 1;
            }
            offset += page.rows.len();
            if page.rows.len() < PAGE_SIZE {
                break;
            }
        }
        writer.write_str("\n").await?;
    }
    Ok(total_rows)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            binary_blob_literal("").unwrap(),
            "CAST(x'' AS BLOB SUB_TYPE BINARY)"
        );
        assert_eq!(
            binary_blob_literal("00FF").unwrap(),
            "CAST(x'00FF' AS BLOB SUB_TYPE BINARY)"
        );
        let large = "AB".repeat(9000);
        let literal = binary_blob_literal(&large).unwrap();
        assert!(literal.contains(" || "), "large BLOB must be chunked");
        assert!(literal.starts_with("CAST(("));
        assert!(literal.ends_with(") AS BLOB SUB_TYPE BINARY)"));
        assert!(binary_blob_literal("0").is_err());
        assert!(binary_blob_literal("GG").is_err());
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
            column_value_literal(&Value::String("C3B1".into()), &text_column).unwrap(),
            "CAST(x'C3B1' AS BLOB SUB_TYPE TEXT CHARACTER SET UTF8)"
        );
        let large_text = "AB".repeat(9000);
        let large_literal = text_blob_literal(&large_text, "UTF8").unwrap();
        assert!(
            large_literal.contains(" || "),
            "large text BLOB must be chunked"
        );
        assert!(large_literal.starts_with("CAST(("));
        assert!(large_literal.ends_with("AS BLOB SUB_TYPE TEXT CHARACTER SET UTF8)"));
        let mut invalid_charset = text_column;
        invalid_charset.charset = Some("UTF8); DROP TABLE T; --".into());
        assert!(text_blob_charset(&invalid_charset).is_err());
    }
}
