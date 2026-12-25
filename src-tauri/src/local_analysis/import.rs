//! Rows of a server connection into DuckDB. They arrive as spreadsheet cells, so
//! they are first stored as text and each column then gets the narrowest type
//! that keeps every value as it was.

use duckdb::arrow::array::{ArrayRef, RecordBatch, StringBuilder};
use duckdb::arrow::datatypes::{DataType, Field, Schema};
use duckdb::Connection;
use futures_util::StreamExt;
use std::sync::Arc;

use super::engine::{error_text, quote_ident, text_cell};
use super::Cancellation;
use crate::db::backend::{ExportCell, RowStream, RowStreamItem};
use crate::db::engine::DbEngine;
use crate::db::type_mapping::{parse_type, LogicalType};

/// Table of texts the rows land in; temporary, so it never reaches the saved file.
const STAGING: &str = "pyro_staging";
const BATCH_ROWS: usize = 20_000;

/// What the cells of a column looked like while they arrived.
#[derive(Debug, Clone, Default)]
struct Seen {
    integer: bool,
    fraction: bool,
    boolean: bool,
    text: bool,
}

pub struct Staged {
    pub columns: Vec<String>,
    pub rows: u64,
    seen: Vec<Seen>,
}

/// Column names DuckDB accepts together: it ignores the case, and a query can
/// repeat them.
pub fn unique_names(names: &[String]) -> Vec<String> {
    let mut taken = std::collections::HashSet::new();
    names
        .iter()
        .map(|name| {
            let base = if name.trim().is_empty() {
                "column"
            } else {
                name
            };
            let mut candidate = base.to_string();
            let mut number = 2;
            while !taken.insert(candidate.to_lowercase()) {
                candidate = format!("{base}_{number}");
                number += 1;
            }
            candidate
        })
        .collect()
}

/// Reads the whole stream into the staging table. Runs on a blocking thread.
pub fn stage(
    conn: &Connection,
    mut rows: RowStream,
    runtime: &tokio::runtime::Handle,
    cancellation: &Cancellation,
    progress: &dyn Fn(u64),
) -> Result<Staged, String> {
    let mut staged = Staged {
        columns: Vec::new(),
        rows: 0,
        seen: Vec::new(),
    };
    let mut builders: Vec<StringBuilder> = Vec::new();
    let mut pending = 0usize;
    loop {
        let item = runtime.block_on(async {
            tokio::select! {
                biased;
                item = rows.next() => Some(item),
                () = cancellation.requested() => None,
            }
        });
        let Some(item) = item else {
            return Err(crate::tr!("localAnalysis.cancelled"));
        };
        match item.transpose().map_err(|error| error.to_string())? {
            Some(RowStreamItem::Columns(names)) => {
                staged.columns = unique_names(&names);
                staged.seen = vec![Seen::default(); names.len()];
                builders = names.iter().map(|_| StringBuilder::new()).collect();
                let definitions: Vec<String> = (0..names.len())
                    .map(|index| format!("c{index} VARCHAR"))
                    .collect();
                conn.execute_batch(&format!(
                    "CREATE OR REPLACE TEMP TABLE {STAGING} ({})",
                    definitions.join(", ")
                ))
                .map_err(error_text)?;
            }
            Some(RowStreamItem::Row(cells)) => {
                for (index, cell) in cells.into_iter().enumerate().take(builders.len()) {
                    add_cell(&mut builders[index], &mut staged.seen[index], cell);
                }
                staged.rows += 1;
                pending += 1;
                if cancellation.is_requested() {
                    return Err(crate::tr!("localAnalysis.cancelled"));
                }
                if pending == BATCH_ROWS {
                    append(conn, &mut builders)?;
                    pending = 0;
                    progress(staged.rows);
                }
            }
            None => break,
        }
    }
    if staged.columns.is_empty() {
        return Err(crate::tr!("localAnalysis.noColumns"));
    }
    if pending > 0 {
        append(conn, &mut builders)?;
    }
    progress(staged.rows);
    Ok(staged)
}

fn add_cell(builder: &mut StringBuilder, seen: &mut Seen, cell: ExportCell) {
    match cell {
        ExportCell::Blank => builder.append_null(),
        ExportCell::Bool(flag) => {
            seen.boolean = true;
            builder.append_value(if flag { "true" } else { "false" });
        }
        ExportCell::Number(number) => {
            if number.fract() == 0.0 && number.abs() <= ExportCell::EXACT_INTEGER_LIMIT as f64 {
                seen.integer = true;
                builder.append_value((number as i64).to_string());
            } else {
                seen.fraction = true;
                // Shortest text that reads back as the same number.
                builder.append_value(format!("{number:?}"));
            }
        }
        ExportCell::Text { value, .. } => {
            seen.text = true;
            builder.append_value(value);
        }
    }
}

fn append(conn: &Connection, builders: &mut [StringBuilder]) -> Result<(), String> {
    let fields: Vec<Field> = (0..builders.len())
        .map(|index| Field::new(format!("c{index}"), DataType::Utf8, true))
        .collect();
    let arrays: Vec<ArrayRef> = builders
        .iter_mut()
        .map(|builder| Arc::new(builder.finish()) as ArrayRef)
        .collect();
    let batch = RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays)
        .map_err(|error| error.to_string())?;
    let mut appender = conn
        .appender_to_catalog_and_db(STAGING, "temp", "main")
        .map_err(error_text)?;
    appender.append_record_batch(batch).map_err(error_text)?;
    appender.flush().map_err(error_text)
}

/// Column list of a `SELECT` over the staging table with every value in its type,
/// and the names of the date columns whose zero dates became empty.
pub struct Typed {
    pub select: String,
    pub zero_dates: Vec<String>,
}

pub fn drop_staging(conn: &Connection) {
    let _ = conn.execute_batch(&format!("DROP TABLE IF EXISTS temp.main.{STAGING}"));
}

/// Decides the type of every column. `declared` has the types of the source table
/// by column name; a query has none.
pub fn typed_select(
    conn: &Connection,
    staged: &Staged,
    engine: DbEngine,
    declared: &[(String, String)],
) -> Result<Typed, String> {
    let mut columns = Vec::new();
    let mut zero_dates = Vec::new();
    for (index, name) in staged.columns.iter().enumerate() {
        let source = format!("c{index}");
        let logical = declared
            .iter()
            .find(|(column, _)| column.eq_ignore_ascii_case(name))
            .map(|(_, raw)| parse_type(engine, raw));
        let is_date = matches!(
            logical,
            Some(LogicalType::Date | LogicalType::DateTime | LogicalType::TimestampTz)
        );
        // MySQL's 0000-00-00 is its way to say there is no date.
        let zero = format!("starts_with({source}, '0000-00-00')");
        let has_zero = is_date && count(conn, &format!("count(*) FILTER ({zero})"))? > 0;
        let value = if has_zero {
            zero_dates.push(name.clone());
            format!("(CASE WHEN {zero} THEN NULL ELSE {source} END)")
        } else {
            source
        };
        let expression = match column_type(conn, &value, logical, &staged.seen[index])? {
            Some(kind) => format!("CAST({value} AS {kind})"),
            None => value,
        };
        columns.push(format!("{expression} AS {}", quote_ident(name)));
    }
    Ok(Typed {
        select: format!("SELECT {} FROM temp.main.{STAGING}", columns.join(", ")),
        zero_dates,
    })
}

fn count(conn: &Connection, expression: &str) -> Result<i64, String> {
    super::engine::count_cell(
        conn,
        &format!("SELECT {expression} FROM temp.main.{STAGING}"),
    )
    .map_err(error_text)
}

/// Type for a column, or `None` to leave it as text.
fn column_type(
    conn: &Connection,
    value: &str,
    logical: Option<LogicalType>,
    seen: &Seen,
) -> Result<Option<String>, String> {
    let candidates: &[&str] = match logical {
        Some(LogicalType::Boolean) => &["BOOLEAN", "BIGINT"],
        Some(LogicalType::Integer) => &["BIGINT", "HUGEINT"],
        Some(LogicalType::UnsignedBigInteger) => &["UBIGINT"],
        Some(LogicalType::Float) => &["DOUBLE"],
        Some(LogicalType::Decimal(_)) => return decimal_type(conn, value),
        Some(LogicalType::Date) => &["DATE", "TIMESTAMP"],
        Some(LogicalType::Time) => &["TIME"],
        Some(LogicalType::DateTime) => &["TIMESTAMP"],
        Some(LogicalType::TimestampTz) => &["TIMESTAMPTZ"],
        Some(LogicalType::Json) => &["JSON"],
        Some(LogicalType::Uuid) => &["UUID"],
        // A time with its zone, a binary shown as text and any text stay as they came.
        Some(
            LogicalType::Binary | LogicalType::Char(_) | LogicalType::Text | LogicalType::TimeTz,
        ) => &[],
        None => return inferred_type(conn, value, seen),
    };
    for kind in candidates {
        if keeps_values(conn, value, kind)? {
            return Ok(Some((*kind).to_string()));
        }
    }
    Ok(None)
}

fn keeps_values(conn: &Connection, value: &str, kind: &str) -> Result<bool, String> {
    Ok(count(
        conn,
        &format!("count({value}) - count(TRY_CAST({value} AS {kind}))"),
    )? == 0)
}

/// Query results carry no type, only cells: numbers and booleans say what they are,
/// and a text is a date or a decimal only when every value is written as one.
fn inferred_type(conn: &Connection, value: &str, seen: &Seen) -> Result<Option<String>, String> {
    if seen.boolean {
        return Ok((!seen.integer && !seen.fraction && !seen.text).then(|| "BOOLEAN".to_string()));
    }
    if !seen.text {
        return Ok(if seen.fraction {
            Some("DOUBLE".to_string())
        } else {
            seen.integer.then(|| "BIGINT".to_string())
        });
    }
    let matches = |pattern: &str| {
        count(
            conn,
            &format!("count(*) FILTER ({value} IS NOT NULL AND NOT regexp_full_match({value}, '{pattern}'))"),
        )
        .map(|others| others == 0)
    };
    if seen.integer || seen.fraction {
        // Large or exact numbers arrive as text among the small ones.
        return decimal_type(conn, value);
    }
    if matches(r"\d{4}-\d{2}-\d{2}")? {
        return Ok(keeps_values(conn, value, "DATE")?.then(|| "DATE".to_string()));
    }
    if matches(r"\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}(\.\d{1,6})?")? {
        return Ok(keeps_values(conn, value, "TIMESTAMP")?.then(|| "TIMESTAMP".to_string()));
    }
    if matches(r"-?(0|[1-9]\d*)\.\d+")? {
        // The same decimals in every value: an amount, not a version number.
        let scales = count(
            conn,
            &format!("count(DISTINCT length(split_part({value}, '.', 2)))"),
        )?;
        if scales == 1 {
            return decimal_type(conn, value);
        }
    }
    Ok(None)
}

/// `DECIMAL(p,s)` with room for every value as written: casting to fewer decimals
/// would round them without a word.
fn decimal_type(conn: &Connection, value: &str) -> Result<Option<String>, String> {
    let sql = format!(
        "SELECT concat_ws(' ', \
           count(*) FILTER ({value} IS NOT NULL AND NOT regexp_full_match({value}, '[+-]?\\d+(\\.\\d*)?')), \
           coalesce(max(length(ltrim(split_part({value}, '.', 1), '+-0'))), 0), \
           coalesce(max(length(split_part({value}, '.', 2))), 0)) \
         FROM temp.main.{STAGING}"
    );
    let text = text_cell(conn, &sql).map_err(error_text)?;
    let figures: Vec<u32> = text.split(' ').filter_map(|n| n.parse().ok()).collect();
    let [strange, integers, scale] = figures[..] else {
        return Ok(None);
    };
    if strange > 0 {
        // 1.5e300, or a value such as Infinity.
        return Ok(keeps_values(conn, value, "DOUBLE")?.then(|| "DOUBLE".to_string()));
    }
    Ok(match (integers, scale) {
        (0..=18, 0) => Some("BIGINT".to_string()),
        (integers, scale) if integers + scale <= 38 => {
            Some(format!("DECIMAL({},{scale})", (integers + scale).max(1)))
        }
        _ => None,
    })
}
