//! Pivot table of a table. The server groups every row in one read and gives back
//! the count, sum, minimum and maximum of each combination of the chosen columns.
//! The interface arranges them, so changing the operation, turning the table or
//! removing a column does not read the table again.

use super::*;
use crate::db::query::with_max_rows;
use sample::declared_kind;

/// Combinations read at most: a table with more of them cannot be read by anyone.
pub const MAX_GROUPS: usize = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PivotUnit {
    Year,
    Quarter,
    Month,
    Day,
    /// January to December, whatever the year.
    MonthOfYear,
    /// Monday to Sunday.
    Weekday,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PivotField {
    pub column: String,
    /// How the dates of the column are grouped.
    #[serde(default)]
    pub unit: Option<PivotUnit>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PivotRequest {
    /// Id for `cancel_query`, which also stops the server.
    pub operation_id: String,
    pub database: String,
    pub table: String,
    pub fields: Vec<PivotField>,
    /// Columns to measure; the rows are always counted.
    pub measures: Vec<String>,
}

/// Values of the fields, number of rows and `[count, sum, min, max]` of each measure.
pub type PivotGroup = (Vec<Value>, u64, Vec<[Option<f64>; 4]>);

#[derive(Debug, Clone, Serialize)]
pub struct PivotData {
    pub groups: Vec<PivotGroup>,
    /// SQL of each field, to find the rows behind a figure.
    pub expressions: Vec<String>,
    /// More combinations than `limit`: there are no groups, because their totals
    /// would be wrong.
    pub too_many: bool,
    pub limit: usize,
    pub execution_time_ms: u64,
}

/// A date as a whole number that sorts well: 2026, 20264 (quarter), 202612 (month),
/// 20261225 (day), 12 (month of the year) or 1 to 7 (Monday to Sunday).
pub fn date_expression(engine: DbEngine, date: &str, unit: PivotUnit) -> String {
    let part = |name: &str| match engine {
        DbEngine::MySql if name == "DAY" => format!("DAYOFMONTH({date})"),
        DbEngine::MySql | DbEngine::SqlServer => format!("{name}({date})"),
        DbEngine::Postgres | DbEngine::DuckDb => {
            format!("CAST(EXTRACT({name} FROM {date}) AS INTEGER)")
        }
        // With a time zone, Oracle would extract the parts of its UTC time.
        DbEngine::Oracle => format!("EXTRACT({name} FROM CAST({date} AS DATE))"),
        DbEngine::Firebird => format!("EXTRACT({name} FROM {date})"),
        DbEngine::Sqlite => {
            let format = match name {
                "YEAR" => "%Y",
                "MONTH" => "%m",
                _ => "%d",
            };
            format!("CAST(strftime('{format}', {date}) AS INTEGER)")
        }
    };
    let (year, month) = (part("YEAR"), part("MONTH"));
    match unit {
        PivotUnit::Year => year,
        PivotUnit::Quarter => {
            let quarter = match engine {
                DbEngine::MySql => format!("QUARTER({date})"),
                DbEngine::Oracle => format!("CEIL({month} / 3)"),
                // `/` always has decimals.
                DbEngine::DuckDb => format!("({month} + 2) // 3"),
                _ => format!("({month} + 2) / 3"),
            };
            format!("{year} * 10 + {quarter}")
        }
        PivotUnit::Month => format!("{year} * 100 + {month}"),
        PivotUnit::Day => format!("{year} * 10000 + {month} * 100 + {}", part("DAY")),
        PivotUnit::MonthOfYear => month,
        PivotUnit::Weekday => match engine {
            DbEngine::MySql => format!("WEEKDAY({date}) + 1"),
            DbEngine::Postgres | DbEngine::DuckDb => {
                format!("CAST(EXTRACT(ISODOW FROM {date}) AS INTEGER)")
            }
            DbEngine::Sqlite => {
                format!("(CAST(strftime('%w', {date}) AS INTEGER) + 6) % 7 + 1")
            }
            // January 1st, 1900 was a Monday; DATEPART depends on the session.
            DbEngine::SqlServer => {
                format!("(DATEDIFF(day, '19000101', {date}) % 7 + 7) % 7 + 1")
            }
            DbEngine::Oracle => {
                format!("TRUNC(CAST({date} AS DATE)) - TRUNC(CAST({date} AS DATE), 'IW') + 1")
            }
            DbEngine::Firebird => format!("MOD(EXTRACT(WEEKDAY FROM {date}) + 6, 7) + 1"),
        },
    }
}

/// Count, sum, minimum and maximum of `value`, a column of type `data_type`.
fn measure_sql(engine: DbEngine, value: &str, data_type: &str) -> String {
    let count = count_function(engine);
    let data_type = data_type.to_ascii_lowercase();
    // PostgreSQL writes money with its currency symbol.
    let value = if engine == DbEngine::Postgres && data_type == "money" {
        format!("CAST({value} AS NUMERIC)")
    } else {
        value.to_string()
    };
    let sum = match engine {
        // Adding up whole numbers would overflow their own type.
        DbEngine::SqlServer if data_type.contains("int") => {
            format!("SUM(CAST({value} AS DECIMAL(38, 0)))")
        }
        DbEngine::Firebird => {
            format!("CAST(SUM(CAST({value} AS DECFLOAT(34))) AS DOUBLE PRECISION)")
        }
        _ => format!("SUM({value})"),
    };
    format!("{count}({value}), {sum}, MIN({value}), MAX({value})")
}

fn count_function(engine: DbEngine) -> &'static str {
    if engine == DbEngine::SqlServer {
        "COUNT_BIG"
    } else {
        "COUNT"
    }
}

/// `measures` are pairs of quoted column and type.
pub fn pivot_sql(
    engine: DbEngine,
    table_ref: &str,
    expressions: &[String],
    measures: &[(String, String)],
) -> String {
    // The fields are named in a subquery, so GROUP BY does not repeat them.
    let inner: Vec<String> = expressions
        .iter()
        .enumerate()
        .map(|(i, field)| format!("{field} AS k{i}"))
        .chain(
            measures
                .iter()
                .enumerate()
                .map(|(i, (value, _))| format!("{value} AS v{i}")),
        )
        .collect();
    let source = if inner.is_empty() {
        table_ref.to_string()
    } else {
        format!("(SELECT {} FROM {table_ref}) src", inner.join(", "))
    };
    let keys: Vec<String> = (0..expressions.len()).map(|i| format!("k{i}")).collect();
    let mut select = keys.clone();
    select.push(format!("{}(*)", count_function(engine)));
    select.extend(
        measures
            .iter()
            .enumerate()
            .map(|(i, (_, data_type))| measure_sql(engine, &format!("v{i}"), data_type)),
    );
    let group = if keys.is_empty() {
        String::new()
    } else {
        format!(" GROUP BY {}", keys.join(", "))
    };
    format!("SELECT {} FROM {source}{group}", select.join(", "))
}

pub async fn pivot(
    backend: &SessionBackend,
    request: &PivotRequest,
) -> Result<PivotData, PyroError> {
    let start = Instant::now();
    let source = TableSource::open(backend, &request.database, &request.table).await?;
    let dialect = source.engine.dialect();
    let column = |name: &str| {
        source
            .columns
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| {
                PyroError::InvalidOperation(crate::tr!("db.profile.unknownColumn", column = name))
            })
    };
    let mut expressions = Vec::with_capacity(request.fields.len());
    for field in &request.fields {
        let known = column(&field.column)?;
        let name = dialect.quote_identifier(&known.name)?;
        expressions.push(match field.unit {
            None => name,
            // SQLite has no date type: it keeps them as text.
            Some(unit)
                if declared_kind(known) == DeclaredKind::Date
                    || source.engine == DbEngine::Sqlite =>
            {
                date_expression(source.engine, &name, unit)
            }
            Some(_) => {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.profile.notADate",
                    column = field.column
                )))
            }
        });
    }
    let measures = request
        .measures
        .iter()
        .map(|name| {
            let known = column(name)?;
            Ok((
                dialect.quote_identifier(&known.name)?,
                known.data_type.clone(),
            ))
        })
        .collect::<Result<Vec<_>, PyroError>>()?;
    let sql = pivot_sql(source.engine, &source.table_ref, &expressions, &measures);
    let limit = if source.over_http {
        DEFAULT_MAX_INTERACTIVE_ROWS - 1
    } else {
        MAX_GROUPS
    };
    let result = with_max_rows(
        limit + 1,
        backend.execute_query_cancellable(&sql, source.database, Some(&request.operation_id)),
    )
    .await?;
    let too_many = result.rows.len() > limit;
    let groups = if too_many {
        Vec::new()
    } else {
        result
            .rows
            .into_iter()
            .map(|row| group_of(row, &request.fields))
            .collect()
    };
    Ok(PivotData {
        groups,
        expressions,
        too_many,
        limit,
        execution_time_ms: start.elapsed().as_millis() as u64,
    })
}

fn group_of(row: Vec<Value>, fields: &[PivotField]) -> PivotGroup {
    let mut cells = row.into_iter();
    let keys = fields
        .iter()
        .map(|field| {
            let value = cells.next().unwrap_or(Value::Null);
            match field.unit {
                // Some engines, and the tunnel, answer whole numbers as text.
                Some(_) => number(&value).map_or(Value::Null, |n| Value::from(n as i64)),
                None => value,
            }
        })
        .collect();
    let figures: Vec<Option<f64>> = cells.map(|value| number(&value)).collect();
    let (rows, measures) = figures
        .split_first()
        .map_or((0.0, &[][..]), |(rows, rest)| (rows.unwrap_or(0.0), rest));
    (
        keys,
        rows as u64,
        measures
            .chunks_exact(4)
            .map(|m| [m[0], m[1], m[2], m[3]])
            .collect(),
    )
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok().filter(|n: &f64| n.is_finite()),
        _ => None,
    }
}
