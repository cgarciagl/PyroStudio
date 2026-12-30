//! Totals per day of a table, for its chart over time. Unlike the other charts it
//! reads every row: a sample cannot tell how much was sold each month. The server
//! adds up the rows, so one row per day comes back; weeks, months and years are
//! added up from the days by the interface.

use super::pivot::count_function;
use super::*;
use crate::db::query::with_max_rows;
use sample::declared_kind;

/// Days read at most: more than any real calendar, and what the tunnel can answer.
const MAX_DAYS: usize = 50_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineRequest {
    /// Id for `cancel_query`, which also stops the server.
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

/// `value` is a quoted column and its type.
pub fn timeline_sql(
    engine: DbEngine,
    table_ref: &str,
    date: &str,
    value: Option<(&str, &str)>,
) -> String {
    let day = match engine {
        DbEngine::MySql | DbEngine::Sqlite => format!("DATE({date})"),
        DbEngine::Oracle => format!("TRUNC({date})"),
        DbEngine::Postgres | DbEngine::SqlServer | DbEngine::Firebird | DbEngine::DuckDb => {
            format!("CAST({date} AS DATE)")
        }
    };
    let count = count_function(engine);
    let totals = value
        .map(|(value, data_type)| {
            let sum = format!("SUM({})", sample::addend(engine, value, data_type));
            let sum = if engine == DbEngine::Firebird {
                format!("CAST({sum} AS DOUBLE PRECISION)")
            } else {
                sum
            };
            format!(", {count}({value}) AS value_count, {sum} AS value_sum")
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
        Some(name) => {
            let known = column(name)?;
            Some((dialect.quote_identifier(&known.name)?, &known.data_type))
        }
        None => None,
    };
    let value = value
        .as_ref()
        .map(|(name, data_type)| (name.as_str(), data_type.as_str()));
    let sql = timeline_sql(source.engine, &source.table_ref, &date, value);
    let limit = if source.over_http {
        DEFAULT_MAX_INTERACTIVE_ROWS - 1
    } else {
        MAX_DAYS
    };
    let mut rows = with_max_rows(
        limit + 1,
        backend.execute_query_cancellable(&sql, source.database, Some(&request.operation_id)),
    )
    .await?
    .rows;
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    let mut days: Vec<TimelineDay> = rows.iter().filter_map(|row| day_of(row)).collect();
    days.reverse();
    Ok(Timeline { days, truncated })
}

/// `None` for text that is not a date (SQLite).
fn day_of(row: &[Value]) -> Option<TimelineDay> {
    let day = row.first()?.as_str()?;
    let number = |i: usize| row.get(i).and_then(pivot::number).unwrap_or(0.0);
    Some(TimelineDay {
        day: day.chars().take(10).collect(),
        rows: number(1) as u64,
        values: number(2) as u64,
        sum: number(3),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_up_in_a_type_that_loses_nothing() {
        let sum = |engine, data_type| {
            let sql = timeline_sql(engine, "t", "d", Some(("v", data_type)));
            let from = sql.find("value_count, ").unwrap() + 13;
            sql[from..sql.find(" AS value_sum").unwrap()].to_string()
        };
        assert_eq!(sum(DbEngine::Postgres, "money"), "SUM(CAST(v AS NUMERIC))");
        assert_eq!(
            sum(DbEngine::Postgres, "real"),
            "SUM(CAST(v AS DOUBLE PRECISION))"
        );
        assert_eq!(
            sum(DbEngine::SqlServer, "bigint"),
            "SUM(CAST(v AS DECIMAL(38, 0)))"
        );
        assert_eq!(sum(DbEngine::MySql, "decimal"), "SUM(v)");
    }
}
