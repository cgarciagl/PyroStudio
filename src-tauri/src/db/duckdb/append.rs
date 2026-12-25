//! Loads many rows at once: they go as texts to a temporary table and DuckDB gives
//! them their type. Reading them from an `INSERT` takes several times longer.

use std::sync::Arc;

use ::duckdb::arrow::array::{ArrayRef, StringArray};
use ::duckdb::arrow::datatypes::{DataType, Field, Schema};
use ::duckdb::arrow::record_batch::RecordBatch;
use ::duckdb::Connection;

use super::value::error_text;
use crate::db::backend::AppendRows;
use crate::db::error::PyroError;

const ARRIVING: &str = "pyro_arriving_rows";

pub fn append_rows(conn: &Connection, batch: AppendRows) -> Result<(), PyroError> {
    if batch.rows.is_empty() || batch.columns.is_empty() {
        return Ok(());
    }
    let result = load(conn, &batch);
    let _ = conn.execute_batch(&format!("DROP TABLE IF EXISTS temp.main.{ARRIVING}"));
    result.map_err(PyroError::Database)
}

fn load(conn: &Connection, batch: &AppendRows) -> Result<(), String> {
    let width = batch.columns.len();
    let definitions: Vec<String> = (0..width)
        .map(|index| format!("c{index} VARCHAR"))
        .collect();
    conn.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {ARRIVING} ({})",
        definitions.join(", ")
    ))
    .map_err(error_text)?;

    let fields: Vec<Field> = (0..width)
        .map(|index| Field::new(format!("c{index}"), DataType::Utf8, true))
        .collect();
    let schema = Arc::new(Schema::new(fields));
    // Arrow holds the texts of a column in one block of at most 2 GB.
    for rows in batch.rows.chunks(1_000) {
        let arrays: Vec<ArrayRef> = (0..width)
            .map(|index| {
                let texts = rows
                    .iter()
                    .map(|row| row.get(index).and_then(Option::as_deref));
                Arc::new(texts.collect::<StringArray>()) as ArrayRef
            })
            .collect();
        let record =
            RecordBatch::try_new(Arc::clone(&schema), arrays).map_err(|error| error.to_string())?;
        let mut appender = conn
            .appender_to_catalog_and_db(ARRIVING, "temp", "main")
            .map_err(error_text)?;
        appender.append_record_batch(record).map_err(error_text)?;
        appender.flush().map_err(error_text)?;
    }

    let values: Vec<String> = (0..width)
        .map(|index| match batch.binary.get(index) {
            Some(true) => format!("from_hex(c{index})"),
            _ => format!("c{index}"),
        })
        .collect();
    // In the order they came: it is the one of the tables without a key.
    conn.execute_batch(&format!(
        "INSERT INTO {} ({}) SELECT {} FROM temp.main.{ARRIVING} ORDER BY rowid",
        batch.table,
        batch.columns.join(", "),
        values.join(", ")
    ))
    .map_err(error_text)
}
