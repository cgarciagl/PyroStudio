use sqlx::postgres::{PgRow, PgValueFormat};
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
