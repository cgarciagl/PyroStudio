//! Totals per day of a table, for its chart over time. Unlike the other charts it
//! reads every row: a sample cannot tell how much was sold each month. The server
//! adds up the rows, so one row per day comes back; weeks, months and years are
//! added up from the days by the interface.

use super::*;
use sample::declared_kind;

/// Days read at most: more than any real calendar, and what the tunnel can answer.
const MAX_DAYS: u64 = 50_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineRequest {
    pub operation_id: String,
    pub database: String,
    pub table: String,
    pub date_column: String,
    /// Column to add up; without it only the rows are counted.
    #[serde(default)]
    pub value_column: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TimelineDay {
    pub day: String,
    pub rows: u64,
    /// Rows with a value, to compute averages.
    pub values: u64,
    pub sum: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Timeline {
    /// Oldest first.
    pub days: Vec<TimelineDay>,
    /// Only the most recent days fit in the answer.
    pub truncated: bool,
}

pub fn timeline_sql(engine: DbEngine, table_ref: &str, date: &str, value: Option<&str>) -> String {
    let day = match engine {
        DbEngine::MySql | DbEngine::Sqlite => format!("DATE({date})"),
        DbEngine::Oracle => format!("TRUNC({date})"),
        DbEngine::Postgres | DbEngine::SqlServer | DbEngine::Firebird | DbEngine::DuckDb => {
            format!("CAST({date} AS DATE)")
        }
    };
    let count = if engine == DbEngine::SqlServer {
        "COUNT_BIG"
    } else {
        "COUNT"
    };
    let totals = value
        .map(|value| {
            // SQL Server and Firebird would overflow adding up whole numbers.
            let sum = match engine {
                DbEngine::SqlServer => format!("CAST({value} AS FLOAT)"),
                DbEngine::Firebird => format!("CAST({value} AS DOUBLE PRECISION)"),
                _ => value.to_string(),
            };
            format!(", {count}({value}) AS value_count, SUM({sum}) AS value_sum")
        })
        .unwrap_or_default();
    // ROW_COUNT is a reserved word in Firebird.
    format!(
        "SELECT {day} AS on_day, {count}(*) AS total_rows{totals} FROM {table_ref} \
         WHERE {date} IS NOT NULL GROUP BY {day} ORDER BY 1 DESC"
    )
}

pub async fn timeline(
    backend: &SessionBackend,
    request: &TimelineRequest,
) -> Result<Timeline, PyroError> {
    let source = TableSource::open(backend, &request.database, &request.table).await?;
    let column = |name: &str| {
        source
            .columns
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| {
                PyroError::InvalidOperation(crate::tr!("db.profile.unknownColumn", column = name))
            })
    };
    let date = column(&request.date_column)?;
    // SQLite has no date type: it keeps them as text.
    let is_date = declared_kind(date) == DeclaredKind::Date || source.engine == DbEngine::Sqlite;
    if !is_date {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "db.profile.notADate",
            column = request.date_column
        )));
    }
    let dialect = source.engine.dialect();
    let date = dialect.quote_identifier(&date.name)?;
    let value = match request.value_column.as_deref() {
        Some(name) => Some(dialect.quote_identifier(&column(name)?.name)?),
        None => None,
    };
    let sql = timeline_sql(source.engine, &source.table_ref, &date, value.as_deref());
    let limit = if source.over_http {
        DEFAULT_MAX_INTERACTIVE_ROWS as u64 - 1
    } else {
        MAX_DAYS
    };
    let rows = source.read(&sql, limit).await?;
    let truncated = rows.len() as u64 >= limit;
    let mut days: Vec<TimelineDay> = rows.iter().filter_map(|row| day_of(row)).collect();
    days.reverse();
    Ok(Timeline { days, truncated })
}

/// `None` for text that is not a date (SQLite).
fn day_of(row: &[ExportCell]) -> Option<TimelineDay> {
    let ExportCell::Text { value: day, .. } = row.first()? else {
        return None;
    };
    let number = |i: usize| match row.get(i) {
        Some(ExportCell::Number(n)) => *n,
        Some(ExportCell::Text { value, .. }) => value.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    };
    Some(TimelineDay {
        day: day.chars().take(10).collect(),
        rows: number(1) as u64,
        values: number(2) as u64,
        sum: number(3),
    })
}
