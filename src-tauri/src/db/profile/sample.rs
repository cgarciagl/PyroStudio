//! Which rows of a large table are read. Reading it whole or `ORDER BY RAND()`
//! take longer the larger the table is, so rows are taken from many places:
//! blocks found through the primary key index, or the engine's own sampling.

use super::stats::{DeclaredKind, Random};
use crate::db::dialect::Dialect;
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::ColumnMetadata;

/// Rows read by default. Smaller tables are read whole.
pub const SAMPLE_ROWS: u64 = 50_000;
/// Rows of each block; below the interactive limit of `execute_query` (5,000).
pub const BLOCK_ROWS: u64 = 1_000;

pub fn declared_kind(column: &ColumnMetadata) -> DeclaredKind {
    let full = if column.column_type.is_empty() {
        &column.data_type
    } else {
        &column.column_type
    };
    let full = full.trim().to_ascii_lowercase();
    if full.starts_with("tinyint(1)") {
        return DeclaredKind::Number;
    }
    // Whole words: a type of the user can be called `interest_level` or `date_kind`.
    let word: String = full
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let is = |words: &[&str]| words.contains(&word.as_str());
    let starts = |words: &[&str]| words.iter().any(|w| word.starts_with(w));
    if full.ends_with(']')
        || full.ends_with(" array")
        || full.contains("(max)")
        || starts(&["multi", "sdo_", "mdsys"])
        || is(&[
            "blob",
            "tinyblob",
            "mediumblob",
            "longblob",
            "binary",
            "varbinary",
            "bytea",
            "raw",
            "long",
            "longtext",
            "mediumtext",
            "clob",
            "nclob",
            "ntext",
            "image",
            "bfile",
            "json",
            "jsonb",
            "xml",
            "xmltype",
            "geometry",
            "geography",
            "point",
            "linestring",
            "polygon",
            "hierarchyid",
            "sql_variant",
            "vector",
            "tsvector",
            "anydata",
            "array",
            "rowversion",
        ])
    {
        return DeclaredKind::PresenceOnly;
    }
    if is(&["bool", "boolean"]) || word == "bit" && !full.contains('(') {
        return DeclaredKind::Bool;
    }
    if is(&["date", "smalldatetime"]) || starts(&["datetime", "timestamp"]) {
        return DeclaredKind::Date;
    }
    if is_integer_type(&word)
        || is(&[
            "dec",
            "decimal",
            "decfloat",
            "numeric",
            "number",
            "float",
            "float4",
            "float8",
            "double",
            "real",
            "money",
            "smallmoney",
            "binary_float",
            "binary_double",
            "bignum",
            "year",
        ])
    {
        return DeclaredKind::Number;
    }
    // "NUM" is what SQLite declares in CREATE TABLE … AS SELECT, also for dates.
    if word.is_empty() || word == "num" {
        return DeclaredKind::Unknown;
    }
    DeclaredKind::Text
}

fn is_integer_type(word: &str) -> bool {
    matches!(
        word,
        "int"
            | "integer"
            | "int2"
            | "int4"
            | "int8"
            | "int64"
            | "int128"
            | "tinyint"
            | "smallint"
            | "mediumint"
            | "bigint"
            | "serial"
            | "bigserial"
            | "smallserial"
            // DuckDB
            | "hugeint"
            | "utinyint"
            | "usmallint"
            | "uinteger"
            | "ubigint"
            | "uhugeint"
    )
}

/// Whether blocks of rows can be located by ranges of this key column.
pub fn is_range_key(column: &ColumnMetadata) -> bool {
    declared_kind(column) == DeclaredKind::Number
}

/// Keys of whole numbers: `n` consecutive values are at most `n` rows.
pub fn is_integer_key(column: &ColumnMetadata) -> bool {
    let name = if column.column_type.is_empty() {
        &column.data_type
    } else {
        &column.column_type
    };
    let name = name.trim().to_ascii_lowercase();
    let word = name
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or_default();
    is_integer_type(word) && !name.ends_with(']')
}

/// Every column by name, except documents and binaries: moving them would cost
/// far more than the rest of the row, so only their presence is asked for.
pub fn select_list(engine: DbEngine, columns: &[ColumnMetadata]) -> Result<String, PyroError> {
    let dialect = engine.dialect();
    let parts = columns
        .iter()
        .map(|column| {
            let name = dialect.quote_identifier(&column.name)?;
            Ok(match declared_kind(column) {
                DeclaredKind::PresenceOnly => {
                    format!("CASE WHEN {name} IS NULL THEN 0 ELSE 1 END AS {name}")
                }
                _ if is_pg_money(engine, &column.data_type) => {
                    format!("CAST({name} AS NUMERIC) AS {name}")
                }
                _ => name,
            })
        })
        .collect::<Result<Vec<_>, PyroError>>()?;
    Ok(parts.join(", "))
}

/// PostgreSQL writes money with its currency symbol: `$1,234.50`.
pub fn is_pg_money(engine: DbEngine, data_type: &str) -> bool {
    engine == DbEngine::Postgres && data_type.trim().eq_ignore_ascii_case("money")
}

/// `value` ready to be added up with every digit: some engines add in the type of
/// the column, where a large table loses rows (`real`) or whole numbers overflow.
pub fn addend(engine: DbEngine, value: &str, data_type: &str) -> String {
    let data_type = data_type.trim().to_ascii_lowercase();
    match engine {
        DbEngine::Postgres if is_pg_money(engine, &data_type) => {
            format!("CAST({value} AS NUMERIC)")
        }
        DbEngine::Postgres if matches!(data_type.as_str(), "real" | "float4") => {
            format!("CAST({value} AS DOUBLE PRECISION)")
        }
        DbEngine::Oracle if data_type == "binary_float" => format!("TO_BINARY_DOUBLE({value})"),
        DbEngine::SqlServer if data_type.contains("int") => {
            format!("CAST({value} AS DECIMAL(38, 0))")
        }
        DbEngine::Firebird => format!("CAST({value} AS DECFLOAT(34))"),
        _ => value.to_string(),
    }
}

/// One range of the key per block, `[from, to)`, spread over the whole table.
/// Each block starts at a random place of its part, leaving room for its rows.
pub fn key_blocks(min: i64, max: i64, blocks: u64) -> Vec<(i128, i128)> {
    let mut random = Random::new(0xB10C);
    let span = max as i128 - min as i128 + 1;
    let blocks = (blocks as i128).clamp(1, span);
    (0..blocks)
        .map(|i| {
            let start = min as i128 + span * i / blocks;
            let end = min as i128 + span * (i + 1) / blocks;
            let room = (end - start - BLOCK_ROWS as i128).clamp(0, u64::MAX as i128 - 1);
            (start + random.below(room as u64 + 1) as i128, end)
        })
        .collect()
}

pub fn block_sql(
    dialect: &dyn Dialect,
    select: &str,
    table_ref: &str,
    key: &str,
    (from, to): (i128, i128),
) -> String {
    format!(
        "SELECT {select} FROM {table_ref} WHERE {key} >= {from} AND {key} < {to} ORDER BY {key}{}",
        dialect.page_clause(BLOCK_ROWS, 0)
    )
}

/// The engine's own random sampling of pages, for tables without a numeric key.
/// `None` when the engine has none or the size of the table is unknown.
pub fn native_sample_sql(
    engine: DbEngine,
    select: &str,
    table_ref: &str,
    estimated_rows: Option<i64>,
) -> Option<String> {
    let rows = estimated_rows.filter(|rows| *rows > 0)? as f64;
    let percent = (SAMPLE_ROWS as f64 * 100.0 / rows).clamp(0.000_001, 99.0);
    match engine {
        DbEngine::Postgres => Some(format!(
            "SELECT {select} FROM {table_ref} TABLESAMPLE SYSTEM ({percent:.6}) REPEATABLE (1)"
        )),
        DbEngine::SqlServer => Some(format!(
            "SELECT {select} FROM {table_ref} TABLESAMPLE ({percent:.6} PERCENT) REPEATABLE (1)"
        )),
        DbEngine::Oracle => Some(format!(
            "SELECT {select} FROM {table_ref} SAMPLE BLOCK ({percent:.6}) SEED (1)"
        )),
        DbEngine::DuckDb => Some(format!(
            "SELECT {select} FROM {table_ref} TABLESAMPLE reservoir({SAMPLE_ROWS} ROWS) REPEATABLE (1)"
        )),
        _ => None,
    }
}

pub fn first_rows_sql(engine: DbEngine, select: &str, table_ref: &str, limit: u64) -> String {
    let order = if engine == DbEngine::SqlServer {
        " ORDER BY (SELECT NULL)"
    } else {
        ""
    };
    format!(
        "SELECT {select} FROM {table_ref}{order}{}",
        engine.dialect().page_clause(limit, 0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, column_type: &str) -> ColumnMetadata {
        ColumnMetadata {
            name: name.into(),
            ordinal_position: 1,
            column_default: None,
            is_nullable: true,
            data_type: column_type.into(),
            column_type: column_type.into(),
            column_key: String::new(),
            extra: String::new(),
            comment: String::new(),
            collation: None,
            character_set: None,
        }
    }

    #[test]
    fn classifies_types_of_every_engine() {
        for (kind, types) in [
            (
                DeclaredKind::Number,
                &[
                    "BINARY_DOUBLE",
                    "int(11) unsigned",
                    "tinyint(1)",
                    "BIGINT",
                    "numeric(10,2)",
                    "NUMBER(10)",
                    "double precision",
                    "money",
                    "INTEGER",
                    "real",
                    "UBIGINT",
                    "HUGEINT",
                    "float8",
                ][..],
            ),
            (DeclaredKind::Bool, &["boolean", "bit", "BOOLEAN"]),
            (
                DeclaredKind::Date,
                &[
                    "date",
                    "datetime2(7)",
                    "timestamp without time zone",
                    "TIMESTAMP(6)",
                    "datetimeoffset",
                ],
            ),
            (
                DeclaredKind::Text,
                &[
                    "varchar(20)",
                    "text",
                    "enum('a','b')",
                    "character varying",
                    "NVARCHAR2(10)",
                    "uuid",
                    "time",
                    "interval",
                    "bit(8)",
                    // Types of the user, and others that start like a number.
                    "interest_level",
                    "decision",
                    "date_kind",
                    "raw_material",
                    "int4range",
                    "STRUCT(a INTEGER)",
                ],
            ),
            (
                DeclaredKind::PresenceOnly,
                &[
                    "longtext",
                    "BLOB SUB_TYPE TEXT",
                    "nvarchar(max)",
                    "jsonb",
                    "bytea",
                    "integer[]",
                    "INTEGER[3]",
                    "INTEGER ARRAY",
                    "XMLTYPE",
                    "LONG RAW",
                    "CLOB",
                    "varbinary(16)",
                    "xml",
                ],
            ),
            (DeclaredKind::Unknown, &[""]),
        ] {
            for name in types {
                assert_eq!(declared_kind(&column("c", name)), kind, "{name}");
            }
        }
    }

    #[test]
    fn heavy_columns_are_only_checked_for_presence() {
        let columns = [column("id", "int"), column("foto", "longblob")];
        assert_eq!(
            select_list(DbEngine::MySql, &columns).unwrap(),
            "`id`, CASE WHEN `foto` IS NULL THEN 0 ELSE 1 END AS `foto`"
        );
    }

    #[test]
    fn blocks_cover_the_table_without_overlapping() {
        let blocks = key_blocks(1, 10_000_000, 50);
        assert_eq!(blocks.len(), 50);
        assert!(blocks.windows(2).all(|w| w[0].1 <= w[1].0));
        assert!(blocks
            .iter()
            .all(|(from, to)| to - from >= BLOCK_ROWS as i128));
        assert_eq!(blocks[49].1, 10_000_001);
        assert_eq!(key_blocks(i64::MIN, i64::MAX, 50).len(), 50);
        assert_eq!(key_blocks(7, 7, 50), [(7, 8)]);
    }

    #[test]
    fn sampling_follows_each_dialect() {
        let sql = native_sample_sql(DbEngine::Oracle, "\"A\"", "\"T\"", Some(5_000_000)).unwrap();
        assert_eq!(
            sql,
            "SELECT \"A\" FROM \"T\" SAMPLE BLOCK (1.000000) SEED (1)"
        );
        assert!(native_sample_sql(DbEngine::MySql, "*", "t", Some(5_000_000)).is_none());
        assert!(native_sample_sql(DbEngine::Postgres, "*", "t", None).is_none());
        assert!(first_rows_sql(DbEngine::SqlServer, "*", "t", 10)
            .contains("ORDER BY (SELECT NULL) OFFSET 0"));
    }
}
