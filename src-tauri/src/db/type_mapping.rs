//! Column types and defaults translated between engines through an
//! engine-neutral form. Each engine only knows how to read its own types into
//! that form and how to write the form back, so adding an engine adds one
//! reader and one writer instead of a mapping for every pair of engines.

use super::engine::DbEngine;

/// Engine-neutral family of a column type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogicalType {
    Boolean,
    Integer,
    /// MySQL BIGINT UNSIGNED exceeds signed 64-bit integer ranges.
    UnsignedBigInteger,
    Float,
    /// Exact number; keeps the declared `(precision,scale)`.
    Decimal(Option<String>),
    Binary,
    /// Character type; keeps the source type when it declares a length.
    Char(Option<String>),
    /// Text and anything without a closer match (intervals, enums, arrays…).
    Text,
    Date,
    Time,
    /// Time of day with a time zone.
    TimeTz,
    /// Date and time without a time zone.
    DateTime,
    /// PostgreSQL `timestamptz`.
    TimestampTz,
    Json,
    Uuid,
}

/// Engine-neutral column default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogicalDefault {
    CurrentTimestamp,
    CurrentDate,
    /// Bit literal such as `b'1'`.
    Bit(bool),
    /// String literal, already unquoted.
    Literal(String),
    /// Anything else, passed through as written.
    Raw {
        value: String,
        is_expression: bool,
    },
}

fn base_type(lower: &str) -> &str {
    lower
        .split('(')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .next()
        .unwrap_or("")
}

/// Reads `raw_type` as written in `engine`.
pub fn parse_type(engine: DbEngine, raw_type: &str) -> LogicalType {
    let lower = raw_type.trim().to_ascii_lowercase();
    let base = base_type(&lower);
    // Arrays (PostgreSQL `text[]`) travel as their text form.
    if lower.ends_with("[]") || lower == "array" {
        return LogicalType::Text;
    }
    let sized_char = || {
        if lower.contains('(') {
            LogicalType::Char(Some(raw_type.to_string()))
        } else {
            LogicalType::Char(None)
        }
    };
    let temporal = || {
        if base == "date" {
            Some(LogicalType::Date)
        } else if base == "time" && lower.contains("with time zone") {
            Some(LogicalType::TimeTz)
        } else if base == "time" {
            Some(LogicalType::Time)
        } else if base == "timestamptz" || (base == "timestamp" && lower.contains("with time zone"))
        {
            Some(LogicalType::TimestampTz)
        } else if matches!(base, "datetime" | "timestamp") {
            Some(LogicalType::DateTime)
        } else {
            None
        }
    };
    if engine == DbEngine::Oracle {
        return parse_oracle_type(&lower, base, raw_type);
    }
    if let Some(logical) = temporal() {
        return logical;
    }
    match engine {
        DbEngine::Oracle => parse_oracle_type(&lower, base, raw_type),
        DbEngine::Firebird => {
            if matches!(base, "boolean" | "bool") {
                LogicalType::Boolean
            } else if base == "int128" {
                // Firebird INT128 carries up to 38 decimal digits; mapping it
                // to BIGINT would silently overflow values above i64::MAX.
                LogicalType::Decimal(Some("(38,0)".into()))
            } else if matches!(base, "smallint" | "integer" | "int" | "bigint") {
                LogicalType::Integer
            } else if matches!(base, "float" | "double" | "real") {
                LogicalType::Float
            } else if base == "decfloat" {
                // DECFLOAT is decimal floating-point: its exponent and scale
                // are value-dependent. A fixed NUMERIC(p) would imply scale
                // zero and can silently discard fractional digits, so retain
                // its textual representation when crossing engines.
                LogicalType::Text
            } else if matches!(base, "numeric" | "decimal") {
                LogicalType::Decimal(declared_precision(&lower))
            } else if base == "blob" {
                if lower.contains("sub_type text") || lower.contains("sub_type 1") {
                    LogicalType::Text
                } else {
                    LogicalType::Binary
                }
            } else if lower.contains("octets") {
                LogicalType::Binary
            } else if base.contains("char") {
                sized_char()
            } else {
                LogicalType::Text
            }
        }
        DbEngine::SqlServer => {
            if base == "bit" {
                LogicalType::Boolean
            } else if matches!(base, "tinyint" | "smallint" | "int" | "bigint") {
                LogicalType::Integer
            } else if matches!(base, "real" | "float") {
                LogicalType::Float
            } else if matches!(base, "decimal" | "numeric") {
                LogicalType::Decimal(declared_precision(&lower))
            } else if matches!(base, "money" | "smallmoney") {
                LogicalType::Decimal(Some("(19,4)".into()))
            } else if matches!(
                base,
                "binary" | "varbinary" | "image" | "rowversion" | "timestamp"
            ) {
                LogicalType::Binary
            } else if base == "uniqueidentifier" {
                LogicalType::Uuid
            } else if base == "json" {
                LogicalType::Json
            } else if base == "datetimeoffset" {
                LogicalType::TimestampTz
            } else if matches!(base, "datetime" | "datetime2" | "smalldatetime") {
                LogicalType::DateTime
            } else if base == "date" {
                LogicalType::Date
            } else if base == "time" {
                LogicalType::Time
            } else if lower.contains("(max)") || matches!(base, "text" | "ntext" | "xml") {
                LogicalType::Text
            } else if base.contains("char") {
                sized_char()
            } else {
                LogicalType::Text
            }
        }
        DbEngine::MySql => {
            if lower.starts_with("tinyint(1)")
                || matches!(base, "bool" | "boolean")
                || lower == "bit"
                || lower.starts_with("bit(1)")
            {
                LogicalType::Boolean
            } else if base == "bit" {
                LogicalType::Binary
            } else if base == "bigint" && lower.split_whitespace().any(|part| part == "unsigned") {
                LogicalType::UnsignedBigInteger
            } else if base.contains("int") || base == "year" {
                LogicalType::Integer
            } else if matches!(base, "float" | "double" | "real") {
                LogicalType::Float
            } else if matches!(base, "decimal" | "numeric") {
                LogicalType::Decimal(declared_precision(&lower))
            } else if base.contains("blob") || base.contains("binary") {
                LogicalType::Binary
            } else if base == "json" {
                LogicalType::Json
            } else if base == "uuid" {
                LogicalType::Uuid
            } else if base.contains("char") {
                sized_char()
            } else {
                LogicalType::Text
            }
        }
        DbEngine::Postgres => {
            if matches!(base, "boolean" | "bool") {
                LogicalType::Boolean
            } else if matches!(
                base,
                "smallint"
                    | "integer"
                    | "bigint"
                    | "int"
                    | "int2"
                    | "int4"
                    | "int8"
                    | "smallserial"
                    | "serial"
                    | "bigserial"
                    | "serial2"
                    | "serial4"
                    | "serial8"
            ) {
                LogicalType::Integer
            } else if matches!(base, "real" | "float4" | "float8" | "double" | "float") {
                LogicalType::Float
            } else if matches!(base, "numeric" | "decimal") {
                LogicalType::Decimal(declared_precision(&lower))
            } else if base == "bytea" {
                LogicalType::Binary
            } else if matches!(base, "json" | "jsonb") {
                LogicalType::Json
            } else if base == "uuid" {
                LogicalType::Uuid
            } else if base.contains("char") {
                sized_char()
            } else {
                // money ("$1.00"), interval, inet, ranges, enums… keep their text.
                LogicalType::Text
            }
        }
        DbEngine::DuckDb => {
            // `INTEGER[]`, `STRUCT(…)`, `MAP(…)` and enums travel as text.
            if lower.ends_with(']') || matches!(base, "struct" | "map" | "union" | "enum") {
                LogicalType::Text
            } else if base == "boolean" {
                LogicalType::Boolean
            } else if matches!(base, "ubigint" | "hugeint" | "uhugeint") {
                LogicalType::Decimal(Some(
                    if base == "ubigint" {
                        "(20,0)"
                    } else {
                        "(38,0)"
                    }
                    .into(),
                ))
            } else if matches!(
                base,
                "tinyint"
                    | "smallint"
                    | "integer"
                    | "bigint"
                    | "utinyint"
                    | "usmallint"
                    | "uinteger"
            ) {
                LogicalType::Integer
            } else if matches!(base, "float" | "real" | "double") {
                LogicalType::Float
            } else if matches!(base, "decimal" | "numeric") {
                LogicalType::Decimal(declared_precision(&lower))
            } else if base == "blob" {
                LogicalType::Binary
            } else if base == "json" {
                LogicalType::Json
            } else if base == "uuid" {
                LogicalType::Uuid
            } else if base.starts_with("timestamp_") {
                LogicalType::DateTime
            } else {
                // DuckDB does not keep the length of a text.
                LogicalType::Text
            }
        }
        DbEngine::Sqlite => {
            if matches!(base, "bool" | "boolean") {
                LogicalType::Boolean
            } else if base.contains("int") {
                LogicalType::Integer
            } else if matches!(base, "real" | "float" | "double") {
                LogicalType::Float
            } else if matches!(base, "numeric" | "decimal") {
                LogicalType::Decimal(declared_precision(&lower))
            } else if base.contains("blob") {
                LogicalType::Binary
            } else if base.contains("char") {
                sized_char()
            } else {
                LogicalType::Text
            }
        }
    }
}

/// Oracle types: `DATE` holds a time too, and `NUMBER(p)` is an integer.
fn parse_oracle_type(lower: &str, base: &str, raw_type: &str) -> LogicalType {
    match base {
        "boolean" => LogicalType::Boolean,
        "integer" | "int" | "smallint" => LogicalType::Integer,
        "number" | "numeric" | "decimal" => match declared_precision(lower) {
            Some(precision) if !precision.contains(',') || precision.ends_with(",0)") => {
                LogicalType::Integer
            }
            precision => LogicalType::Decimal(precision),
        },
        "float" | "binary_float" | "binary_double" | "real" => LogicalType::Float,
        "raw" | "blob" | "bfile" => LogicalType::Binary,
        "long" if lower.starts_with("long raw") => LogicalType::Binary,
        "varchar2" | "nvarchar2" | "varchar" | "char" | "nchar" => {
            if lower.contains('(') {
                // `VARCHAR2(100 CHAR)` travels as `VARCHAR2(100)`.
                let declared = raw_type
                    .to_ascii_uppercase()
                    .replace(" CHAR)", ")")
                    .replace(" BYTE)", ")");
                LogicalType::Char(Some(declared))
            } else {
                LogicalType::Char(None)
            }
        }
        "date" => LogicalType::DateTime,
        "timestamp" if lower.contains("time zone") => LogicalType::TimestampTz,
        "timestamp" => LogicalType::DateTime,
        "json" => LogicalType::Json,
        _ => LogicalType::Text,
    }
}

/// `(10,2)` of `numeric(10,2)`, when the type declares it.
fn declared_precision(lower: &str) -> Option<String> {
    let open = lower.find('(')?;
    let close = lower[open..].find(')')? + open;
    let inner = &lower[open + 1..close];
    inner
        .split(',')
        .all(|part| part.trim().parse::<u32>().is_ok())
        .then(|| format!("({})", inner.replace(' ', "")))
}

/// Oracle caps NUMBER at 38 digits.
fn precision_fits_oracle(precision: &str) -> bool {
    let mut parts = precision
        .trim_matches(|c| c == '(' || c == ')')
        .split(',')
        .map(|p| p.parse::<i64>().unwrap_or(i64::MAX));
    let digits = parts.next().unwrap_or(i64::MAX);
    let scale = parts.next().unwrap_or(0);
    (1..=38).contains(&digits) && (-84..=127).contains(&scale)
}

/// DuckDB caps DECIMAL at 38 digits.
fn precision_fits_duckdb(precision: &str) -> bool {
    let mut parts = precision
        .trim_matches(|c| c == '(' || c == ')')
        .split(',')
        .map(|p| p.parse::<u32>().unwrap_or(u32::MAX));
    let digits = parts.next().unwrap_or(u32::MAX);
    digits <= 38 && parts.next().unwrap_or(0) <= digits
}

/// MySQL caps DECIMAL at 65 digits and 30 decimals.
fn precision_fits_mysql(precision: &str) -> bool {
    let mut parts = precision
        .trim_matches(|c| c == '(' || c == ')')
        .split(',')
        .map(|p| p.parse::<u32>().unwrap_or(u32::MAX));
    let digits = parts.next().unwrap_or(u32::MAX);
    let scale = parts.next().unwrap_or(0);
    digits <= 65 && scale <= 30
}

/// Declared character type rewritten with the names `target` accepts
/// (`nvarchar(40)` and `character varying(40)` become `VARCHAR(40)`).
fn char_type_for(declared: &str) -> String {
    let lower = declared.trim().to_ascii_lowercase();
    let size = lower
        .find('(')
        .map(|open| lower[open..].split(')').next().unwrap_or("").to_string() + ")")
        .unwrap_or_default();
    let fixed = !lower.contains("var")
        && (lower.starts_with("char")
            || lower.starts_with("nchar")
            || lower.starts_with("character("));
    if size.is_empty() {
        return declared.to_string();
    }
    if fixed {
        format!("CHAR{size}")
    } else {
        format!("VARCHAR{size}")
    }
}

pub fn render_type(engine: DbEngine, logical: &LogicalType, is_indexed_or_pk: bool) -> String {
    match engine {
        DbEngine::Oracle => match logical {
            LogicalType::Boolean => "NUMBER(1)".into(),
            LogicalType::Integer => "NUMBER(19)".into(),
            LogicalType::UnsignedBigInteger => "NUMBER(20,0)".into(),
            LogicalType::Float => "BINARY_DOUBLE".into(),
            LogicalType::Decimal(Some(precision)) if precision_fits_oracle(precision) => {
                format!("NUMBER{precision}")
            }
            LogicalType::Decimal(_) => "NUMBER".into(),
            LogicalType::Binary => "BLOB".into(),
            LogicalType::Char(Some(declared)) => {
                let declared = char_type_for(declared);
                match declared.strip_prefix("VARCHAR") {
                    Some(size) => format!("VARCHAR2{size}"),
                    None => declared,
                }
            }
            LogicalType::Char(None) | LogicalType::Text if is_indexed_or_pk => {
                "VARCHAR2(4000)".into()
            }
            LogicalType::Char(None) | LogicalType::Text | LogicalType::Json => "CLOB".into(),
            LogicalType::Date => "DATE".into(),
            LogicalType::Time => "VARCHAR2(16)".into(),
            LogicalType::TimeTz => "VARCHAR2(32)".into(),
            LogicalType::DateTime => "TIMESTAMP".into(),
            LogicalType::TimestampTz => "TIMESTAMP WITH TIME ZONE".into(),
            LogicalType::Uuid => "VARCHAR2(36)".into(),
        },
        DbEngine::MySql => match logical {
            LogicalType::Boolean => "TINYINT(1)".into(),
            LogicalType::Integer => "BIGINT".into(),
            LogicalType::UnsignedBigInteger => "DECIMAL(20,0)".into(),
            LogicalType::Float => "DOUBLE".into(),
            LogicalType::Decimal(Some(precision)) if precision_fits_mysql(precision) => {
                format!("DECIMAL{precision}")
            }
            LogicalType::Decimal(_) => "DECIMAL(18,4)".into(),
            LogicalType::Binary => "LONGBLOB".into(),
            LogicalType::Char(Some(declared)) => char_type_for(declared),
            // Without a declared size the source column is unbounded: only
            // keys get VARCHAR(255), which MySQL needs to index them.
            LogicalType::Char(None) | LogicalType::Text if is_indexed_or_pk => {
                "VARCHAR(255)".into()
            }
            // LONGTEXT (4 GB) like the source: TEXT stops at 64 KB and would
            // truncate a CLOB or a PostgreSQL text.
            LogicalType::Char(None) | LogicalType::Text => "LONGTEXT".into(),
            LogicalType::Date => "DATE".into(),
            LogicalType::Time => "TIME(6)".into(),
            LogicalType::TimeTz => "VARCHAR(32)".into(),
            LogicalType::DateTime | LogicalType::TimestampTz => "DATETIME(6)".into(),
            LogicalType::Json => "JSON".into(),
            LogicalType::Uuid => "CHAR(36)".into(),
        },
        DbEngine::Firebird => match logical {
            LogicalType::Boolean => "BOOLEAN".into(),
            // BIGINT UNSIGNED becomes signed BIGINT so identity columns keep
            // working; values above 2^63-1 make the insert fail visibly.
            LogicalType::Integer | LogicalType::UnsignedBigInteger => "BIGINT".into(),
            LogicalType::Float => "DOUBLE PRECISION".into(),
            LogicalType::Decimal(Some(precision)) => format!("NUMERIC{precision}"),
            LogicalType::Decimal(None) => "NUMERIC(18,4)".into(),
            LogicalType::Binary => "BLOB SUB_TYPE BINARY".into(),
            LogicalType::Char(Some(declared)) => char_type_for(declared),
            LogicalType::Char(None) | LogicalType::Text if is_indexed_or_pk => {
                "VARCHAR(255)".into()
            }
            LogicalType::Char(None) | LogicalType::Text | LogicalType::Json => {
                "BLOB SUB_TYPE TEXT".into()
            }
            LogicalType::Date => "DATE".into(),
            LogicalType::Time => "TIME".into(),
            LogicalType::TimeTz => "TIME WITH TIME ZONE".into(),
            LogicalType::DateTime => "TIMESTAMP".into(),
            LogicalType::TimestampTz => "TIMESTAMP WITH TIME ZONE".into(),
            LogicalType::Uuid => "CHAR(36)".into(),
        },
        DbEngine::SqlServer => match logical {
            LogicalType::Boolean => "BIT".into(),
            LogicalType::Integer | LogicalType::UnsignedBigInteger => "BIGINT".into(),
            LogicalType::Float => "FLOAT".into(),
            LogicalType::Decimal(Some(precision)) => format!("DECIMAL{precision}"),
            LogicalType::Decimal(None) => "DECIMAL(18,4)".into(),
            LogicalType::Binary => "VARBINARY(MAX)".into(),
            LogicalType::Char(Some(declared)) => {
                let upper = declared.to_ascii_uppercase();
                if upper.starts_with("N") {
                    upper
                } else {
                    format!("N{upper}")
                }
            }
            LogicalType::Char(None) | LogicalType::Text | LogicalType::Json if is_indexed_or_pk => {
                "NVARCHAR(255)".into()
            }
            LogicalType::Char(None) | LogicalType::Text | LogicalType::Json => {
                "NVARCHAR(MAX)".into()
            }
            LogicalType::Date => "DATE".into(),
            LogicalType::Time | LogicalType::TimeTz => "TIME".into(),
            LogicalType::DateTime => "DATETIME2".into(),
            LogicalType::TimestampTz => "DATETIMEOFFSET".into(),
            LogicalType::Uuid => "UNIQUEIDENTIFIER".into(),
        },
        DbEngine::Postgres => match logical {
            LogicalType::Boolean => "BOOLEAN".into(),
            LogicalType::Integer | LogicalType::UnsignedBigInteger => "BIGINT".into(),
            LogicalType::Float => "DOUBLE PRECISION".into(),
            LogicalType::Decimal(Some(precision)) => format!("NUMERIC{precision}"),
            LogicalType::Decimal(None) => "NUMERIC".into(),
            LogicalType::Binary => "BYTEA".into(),
            LogicalType::Char(Some(declared)) => char_type_for(declared),
            LogicalType::Char(None) | LogicalType::Text => "TEXT".into(),
            LogicalType::Date => "DATE".into(),
            LogicalType::Time => "TIME".into(),
            LogicalType::TimeTz => "TIME WITH TIME ZONE".into(),
            LogicalType::DateTime => "TIMESTAMP".into(),
            LogicalType::TimestampTz => "TIMESTAMPTZ".into(),
            LogicalType::Json => "JSONB".into(),
            LogicalType::Uuid => "UUID".into(),
        },
        DbEngine::DuckDb => match logical {
            LogicalType::Boolean => "BOOLEAN".into(),
            LogicalType::Integer => "BIGINT".into(),
            LogicalType::UnsignedBigInteger => "UBIGINT".into(),
            LogicalType::Float => "DOUBLE".into(),
            LogicalType::Decimal(Some(precision)) if precision_fits_duckdb(precision) => {
                format!("DECIMAL{precision}")
            }
            LogicalType::Decimal(_) => "DECIMAL(38,10)".into(),
            LogicalType::Binary => "BLOB".into(),
            LogicalType::Char(_) | LogicalType::Text => "VARCHAR".into(),
            LogicalType::Date => "DATE".into(),
            LogicalType::Time => "TIME".into(),
            LogicalType::TimeTz => "TIME WITH TIME ZONE".into(),
            LogicalType::DateTime => "TIMESTAMP".into(),
            LogicalType::TimestampTz => "TIMESTAMP WITH TIME ZONE".into(),
            LogicalType::Json => "JSON".into(),
            LogicalType::Uuid => "UUID".into(),
        },
        DbEngine::Sqlite => match logical {
            // SQLite INTEGER is signed 64-bit, like BIGINT in PG/Firebird.
            LogicalType::Boolean | LogicalType::Integer | LogicalType::UnsignedBigInteger => {
                "INTEGER".into()
            }
            LogicalType::Float => "REAL".into(),
            LogicalType::Decimal(_) => "NUMERIC".into(),
            LogicalType::Binary => "BLOB".into(),
            // SQLite has no date or JSON types: they are stored as text.
            LogicalType::Char(_)
            | LogicalType::Text
            | LogicalType::Date
            | LogicalType::Time
            | LogicalType::TimeTz
            | LogicalType::DateTime
            | LogicalType::TimestampTz
            | LogicalType::Json
            | LogicalType::Uuid => "TEXT".into(),
        },
    }
}

pub fn parse_default(engine: DbEngine, value: String, is_expression: bool) -> LogicalDefault {
    let lower = value.trim().to_ascii_lowercase();
    match engine {
        DbEngine::MySql => {
            if lower.contains("current_timestamp") || lower == "now()" {
                LogicalDefault::CurrentTimestamp
            } else if lower.starts_with("b'") && lower.ends_with('\'') && lower.len() >= 3 {
                LogicalDefault::Bit(&lower[2..lower.len() - 1] == "1")
            } else {
                LogicalDefault::Raw {
                    value,
                    is_expression,
                }
            }
        }
        // DuckDB writes them like PostgreSQL, without the casts.
        DbEngine::Postgres | DbEngine::DuckDb => {
            let trimmed = value.trim();
            if lower.starts_with("now()") || lower.starts_with("current_timestamp") {
                LogicalDefault::CurrentTimestamp
            } else if lower.starts_with("current_date") {
                LogicalDefault::CurrentDate
            } else if lower == "true" || lower == "false" {
                LogicalDefault::Bit(lower == "true")
            } else if let Some(quoted) = trimmed.strip_prefix('\'') {
                // Catalog defaults carry a cast: 'abc'::character varying
                match quoted.rfind('\'') {
                    Some(end) => LogicalDefault::Literal(quoted[..end].replace("''", "'")),
                    None => LogicalDefault::Raw {
                        value,
                        is_expression,
                    },
                }
            } else {
                LogicalDefault::Raw {
                    value,
                    is_expression,
                }
            }
        }
        DbEngine::Oracle => {
            let trimmed = value.trim();
            if matches!(
                lower.as_str(),
                "sysdate" | "systimestamp" | "current_timestamp" | "localtimestamp"
            ) {
                LogicalDefault::CurrentTimestamp
            } else if lower == "trunc(sysdate)" {
                LogicalDefault::CurrentDate
            } else if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
                LogicalDefault::Literal(trimmed[1..trimmed.len() - 1].replace("''", "'"))
            } else {
                LogicalDefault::Raw {
                    value,
                    is_expression,
                }
            }
        }
        DbEngine::Firebird => {
            let trimmed = value.trim();
            let stripped = trimmed
                .strip_prefix("DEFAULT ")
                .or_else(|| trimmed.strip_prefix("default "))
                .unwrap_or(trimmed)
                .trim();
            let stripped_lower = stripped.to_ascii_lowercase();
            if matches!(
                stripped_lower.as_str(),
                "current_timestamp" | "localtimestamp" | "'now'"
            ) {
                LogicalDefault::CurrentTimestamp
            } else if matches!(stripped_lower.as_str(), "current_date" | "'today'") {
                LogicalDefault::CurrentDate
            } else if stripped_lower == "true" {
                LogicalDefault::Bit(true)
            } else if stripped_lower == "false" {
                LogicalDefault::Bit(false)
            } else if stripped.len() >= 2 && stripped.starts_with('\'') && stripped.ends_with('\'')
            {
                LogicalDefault::Literal(stripped[1..stripped.len() - 1].replace("''", "'"))
            } else {
                LogicalDefault::Raw {
                    value: stripped.to_string(),
                    is_expression,
                }
            }
        }
        DbEngine::Sqlite => {
            let trimmed = value.trim();
            if lower.contains("datetime('now')") || lower.contains("current_timestamp") {
                LogicalDefault::CurrentTimestamp
            } else if lower.contains("date('now')") || lower.contains("current_date") {
                LogicalDefault::CurrentDate
            } else if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
                // pragma_table_info may keep the quotes of string defaults.
                LogicalDefault::Literal(trimmed[1..trimmed.len() - 1].replace("''", "'"))
            } else {
                LogicalDefault::Raw {
                    value,
                    is_expression,
                }
            }
        }
        DbEngine::SqlServer => {
            // SQL Server stores defaults wrapped in parentheses, e.g. `(getdate())` or `(N'abc')`.
            let mut inner = value.trim();
            while inner.len() >= 2 && inner.starts_with('(') && inner.ends_with(')') {
                inner = inner[1..inner.len() - 1].trim();
            }
            let inner_lower = inner.to_ascii_lowercase();
            if matches!(
                inner_lower.as_str(),
                "getdate()"
                    | "sysdatetime()"
                    | "sysutcdatetime()"
                    | "getutcdate()"
                    | "current_timestamp"
            ) {
                LogicalDefault::CurrentTimestamp
            } else if inner_lower == "1" {
                LogicalDefault::Bit(true)
            } else if inner_lower == "0" {
                LogicalDefault::Bit(false)
            } else if let Some(rest) = inner
                .strip_prefix("N'")
                .or_else(|| inner.strip_prefix("n'"))
            {
                if let Some(body) = rest.strip_suffix('\'') {
                    LogicalDefault::Literal(body.replace("''", "'"))
                } else {
                    LogicalDefault::Raw {
                        value: inner.to_string(),
                        is_expression,
                    }
                }
            } else if inner.len() >= 2 && inner.starts_with('\'') && inner.ends_with('\'') {
                LogicalDefault::Literal(inner[1..inner.len() - 1].replace("''", "'"))
            } else {
                LogicalDefault::Raw {
                    value: inner.to_string(),
                    is_expression,
                }
            }
        }
    }
}

/// Writes `logical` as a default of `engine`: the value and whether it is an
/// expression.
pub fn render_default(engine: DbEngine, logical: LogicalDefault) -> (String, bool) {
    match (engine, logical) {
        (DbEngine::MySql, LogicalDefault::CurrentTimestamp) => ("CURRENT_TIMESTAMP".into(), true),
        (DbEngine::MySql, LogicalDefault::CurrentDate) => ("(CURDATE())".into(), true),
        (DbEngine::MySql, LogicalDefault::Bit(on)) => {
            (if on { "b'1'" } else { "b'0'" }.into(), true)
        }
        (DbEngine::Sqlite, LogicalDefault::CurrentTimestamp) => ("(datetime('now'))".into(), true),
        (DbEngine::Sqlite, LogicalDefault::CurrentDate) => ("(date('now'))".into(), true),
        (DbEngine::Postgres | DbEngine::DuckDb, LogicalDefault::CurrentTimestamp) => {
            ("CURRENT_TIMESTAMP".into(), true)
        }
        (DbEngine::Postgres | DbEngine::DuckDb, LogicalDefault::CurrentDate) => {
            ("CURRENT_DATE".into(), true)
        }
        (DbEngine::Postgres | DbEngine::DuckDb, LogicalDefault::Bit(on)) => {
            (if on { "true" } else { "false" }.into(), true)
        }
        (DbEngine::Oracle, LogicalDefault::CurrentTimestamp) => ("CURRENT_TIMESTAMP".into(), true),
        (DbEngine::Oracle, LogicalDefault::CurrentDate) => ("TRUNC(SYSDATE)".into(), true),
        (DbEngine::Oracle, LogicalDefault::Bit(on)) => (if on { "1" } else { "0" }.into(), true),
        (DbEngine::Firebird, LogicalDefault::CurrentTimestamp) => {
            ("CURRENT_TIMESTAMP".into(), true)
        }
        (DbEngine::Firebird, LogicalDefault::CurrentDate) => ("CURRENT_DATE".into(), true),
        (DbEngine::Firebird, LogicalDefault::Bit(on)) => {
            (if on { "TRUE" } else { "FALSE" }.into(), true)
        }
        (DbEngine::SqlServer, LogicalDefault::CurrentTimestamp) => ("GETDATE()".into(), true),
        (DbEngine::SqlServer, LogicalDefault::CurrentDate) => {
            ("CAST(GETDATE() AS DATE)".into(), true)
        }
        (DbEngine::SqlServer, LogicalDefault::Bit(on)) => (if on { "1" } else { "0" }.into(), true),
        (DbEngine::Sqlite, LogicalDefault::Bit(on)) => (if on { "1" } else { "0" }.into(), false),
        (_, LogicalDefault::Literal(text)) => (text, false),
        (
            _,
            LogicalDefault::Raw {
                value,
                is_expression,
            },
        ) => (value, is_expression),
    }
}

/// Maps a column type from `source` to `target`.
pub fn map_column_type(
    source: DbEngine,
    target: DbEngine,
    raw_type: &str,
    is_indexed_or_pk: bool,
) -> String {
    if source == target {
        return raw_type.to_string();
    }
    render_type(target, &parse_type(source, raw_type), is_indexed_or_pk)
}

/// Maps a column default from `source` to `target`.
pub fn translate_default(
    source: DbEngine,
    target: DbEngine,
    default_val: Option<String>,
    is_expr: bool,
) -> (Option<String>, bool) {
    let Some(value) = default_val else {
        return (None, false);
    };
    if source == target {
        return (Some(value), is_expr);
    }
    let (value, is_expression) = render_default(target, parse_default(source, value, is_expr));
    (Some(value), is_expression)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysql_types_map_to_sqlite_affinities() {
        let map = |t| map_column_type(DbEngine::MySql, DbEngine::Sqlite, t, false);
        assert_eq!(map("tinyint(1)"), "INTEGER");
        assert_eq!(map("bigint unsigned"), "INTEGER");
        assert_eq!(map("double"), "REAL");
        assert_eq!(map("decimal(10,2)"), "NUMERIC");
        assert_eq!(map("varbinary(16)"), "BLOB");
        assert_eq!(map("varchar(40)"), "TEXT");
        assert_eq!(map("datetime"), "TEXT");
    }

    #[test]
    fn mysql_unsigned_bigint_preserves_the_full_u64_range() {
        let map = |target| map_column_type(DbEngine::MySql, target, "bigint unsigned", false);
        assert_eq!(
            parse_type(DbEngine::MySql, "bigint unsigned"),
            LogicalType::UnsignedBigInteger
        );
        assert_eq!(map(DbEngine::Oracle), "NUMBER(20,0)");
        // Same-engine mappings preserve the original MySQL declaration.
        assert_eq!(map(DbEngine::MySql), "bigint unsigned");
        assert_eq!(map(DbEngine::Firebird), "BIGINT");
        assert_eq!(map(DbEngine::Postgres), "BIGINT");
        assert_eq!(map(DbEngine::Sqlite), "INTEGER");
        assert_eq!(
            map_column_type(DbEngine::MySql, DbEngine::Postgres, "int unsigned", false),
            "BIGINT"
        );
    }

    #[test]
    fn sqlite_types_map_to_mysql() {
        let map = |t, idx| map_column_type(DbEngine::Sqlite, DbEngine::MySql, t, idx);
        assert_eq!(map("INTEGER", true), "BIGINT");
        assert_eq!(map("REAL", false), "DOUBLE");
        assert_eq!(map("NUMERIC", false), "DECIMAL(18,4)");
        assert_eq!(map("BLOB", false), "LONGBLOB");
        assert_eq!(map("VARCHAR(40)", false), "VARCHAR(40)");
        assert_eq!(map("NVARCHAR", false), "LONGTEXT");
        assert_eq!(map("NVARCHAR", true), "VARCHAR(255)");
        assert_eq!(map("TEXT", false), "LONGTEXT");
        assert_eq!(map("TEXT", true), "VARCHAR(255)");
    }

    #[test]
    fn oracle_types_cross_engines() {
        let to_pg = |t| map_column_type(DbEngine::Oracle, DbEngine::Postgres, t, false);
        let to_mysql = |t, idx| map_column_type(DbEngine::Oracle, DbEngine::MySql, t, idx);
        assert_eq!(to_mysql("NUMBER(10)", false), "BIGINT");
        assert_eq!(to_mysql("NUMBER(10,2)", false), "DECIMAL(10,2)");
        assert_eq!(to_mysql("VARCHAR2(80 CHAR)", false), "VARCHAR(80)");
        assert_eq!(to_mysql("CLOB", false), "LONGTEXT");
        assert_eq!(to_pg("DATE").to_lowercase(), "timestamp");
        assert_eq!(
            to_pg("TIMESTAMP WITH TIME ZONE").to_lowercase(),
            "timestamptz"
        );
        assert_eq!(to_pg("RAW(16)").to_lowercase(), "bytea");
        let from_mysql = |t, idx| map_column_type(DbEngine::MySql, DbEngine::Oracle, t, idx);
        assert_eq!(from_mysql("varchar(50)", false), "VARCHAR2(50)");
        assert_eq!(from_mysql("int(11)", true), "NUMBER(19)");
        assert_eq!(from_mysql("decimal(12,2)", false), "NUMBER(12,2)");
        assert_eq!(from_mysql("text", true), "VARCHAR2(4000)");
        assert_eq!(from_mysql("text", false), "CLOB");
        assert_eq!(from_mysql("datetime", false), "TIMESTAMP");
    }

    #[test]
    fn postgres_types_cross_engines() {
        let to_pg = |t| map_column_type(DbEngine::MySql, DbEngine::Postgres, t, false);
        assert_eq!(to_pg("tinyint(1)"), "BOOLEAN");
        assert_eq!(to_pg("int(11)"), "BIGINT");
        assert_eq!(to_pg("varchar(40)"), "VARCHAR(40)");
        assert_eq!(to_pg("longblob"), "BYTEA");
        assert_eq!(to_pg("datetime"), "TIMESTAMP");
        assert_eq!(to_pg("timestamp"), "TIMESTAMP");
        assert_eq!(to_pg("date"), "DATE");
        assert_eq!(to_pg("time"), "TIME");
        assert_eq!(to_pg("json"), "JSONB");
        assert_eq!(to_pg("uuid"), "UUID");
        assert_eq!(to_pg("year(4)"), "BIGINT");
        assert_eq!(to_pg("bit(8)"), "BYTEA");
        assert_eq!(to_pg("bit(1)"), "BOOLEAN");
        let from_pg = |t, idx| map_column_type(DbEngine::Postgres, DbEngine::MySql, t, idx);
        assert_eq!(from_pg("integer", true), "BIGINT");
        assert_eq!(from_pg("character varying(30)", false), "VARCHAR(30)");
        assert_eq!(from_pg("character(2)", false), "CHAR(2)");
        assert_eq!(from_pg("character varying", false), "LONGTEXT");
        assert_eq!(from_pg("timestamp with time zone", false), "DATETIME(6)");
        assert_eq!(from_pg("timestamp without time zone", false), "DATETIME(6)");
        assert_eq!(from_pg("time with time zone", false), "VARCHAR(32)");
        assert_eq!(from_pg("jsonb", false), "JSON");
        assert_eq!(from_pg("uuid", true), "CHAR(36)");
        assert_eq!(from_pg("text[]", false), "LONGTEXT");
        assert_eq!(from_pg("character varying[]", false), "LONGTEXT");
        assert_eq!(from_pg("money", false), "LONGTEXT");
        let sqlite_to_pg = |t| map_column_type(DbEngine::Sqlite, DbEngine::Postgres, t, false);
        assert_eq!(sqlite_to_pg("NVARCHAR(120)"), "VARCHAR(120)");
        assert_eq!(sqlite_to_pg("NCHAR(3)"), "CHAR(3)");
        assert_eq!(sqlite_to_pg("DATETIME"), "TIMESTAMP");
        assert_eq!(sqlite_to_pg("NUMERIC(10,2)"), "NUMERIC(10,2)");
        assert_eq!(from_pg("numeric(5,2)", false), "DECIMAL(5,2)");
        assert_eq!(from_pg("numeric(100,2)", false), "DECIMAL(18,4)");
        assert_eq!(from_pg("numeric", false), "DECIMAL(18,4)");
        assert_eq!(to_pg("decimal(12,4)"), "NUMERIC(12,4)");
        assert_eq!(from_pg("bytea", false), "LONGBLOB");
        assert_eq!(from_pg("boolean", false), "TINYINT(1)");
        assert_eq!(
            map_column_type(
                DbEngine::Postgres,
                DbEngine::Sqlite,
                "double precision",
                false
            ),
            "REAL"
        );
        assert_eq!(
            translate_default(
                DbEngine::Postgres,
                DbEngine::MySql,
                Some("'it''s'::character varying".into()),
                true
            ),
            (Some("it's".into()), false)
        );
        assert_eq!(
            translate_default(
                DbEngine::MySql,
                DbEngine::Postgres,
                Some("b'1'".into()),
                true
            ),
            (Some("true".into()), true)
        );
    }

    #[test]
    fn defaults_cross_engines() {
        let to_sqlite =
            |v: &str, e| translate_default(DbEngine::MySql, DbEngine::Sqlite, Some(v.into()), e);
        assert_eq!(
            to_sqlite("current_timestamp()", true),
            (Some("(datetime('now'))".into()), true)
        );
        assert_eq!(to_sqlite("b'1'", true), (Some("1".into()), false));
        assert_eq!(to_sqlite("abc", false), (Some("abc".into()), false));

        let to_mysql =
            |v: &str, e| translate_default(DbEngine::Sqlite, DbEngine::MySql, Some(v.into()), e);
        assert_eq!(
            to_mysql("datetime('now')", true),
            (Some("CURRENT_TIMESTAMP".into()), true)
        );
        assert_eq!(
            to_mysql("date('now')", true),
            (Some("(CURDATE())".into()), true)
        );
        assert_eq!(to_mysql("'it''s'", true), (Some("it's".into()), false));
        assert_eq!(
            translate_default(
                DbEngine::Postgres,
                DbEngine::Sqlite,
                Some("true".into()),
                true
            ),
            (Some("1".into()), false)
        );
        assert_eq!(
            translate_default(DbEngine::MySql, DbEngine::MySql, Some("x".into()), true),
            (Some("x".into()), true)
        );
    }

    #[test]
    fn firebird_type_and_default_mapping() {
        assert_eq!(
            map_column_type(DbEngine::MySql, DbEngine::Firebird, "varchar(120)", false),
            "VARCHAR(120)"
        );
        assert_eq!(
            map_column_type(DbEngine::MySql, DbEngine::Firebird, "text", false),
            "BLOB SUB_TYPE TEXT"
        );
        assert_eq!(
            map_column_type(DbEngine::MySql, DbEngine::Firebird, "tinyint(1)", false),
            "BOOLEAN"
        );
        assert_eq!(
            map_column_type(DbEngine::Postgres, DbEngine::Firebird, "timestamptz", false),
            "TIMESTAMP WITH TIME ZONE"
        );
        assert_eq!(
            map_column_type(
                DbEngine::Firebird,
                DbEngine::Postgres,
                "TIME WITH TIME ZONE",
                false
            ),
            "TIME WITH TIME ZONE"
        );
        assert_eq!(
            map_column_type(
                DbEngine::Firebird,
                DbEngine::MySql,
                "TIME WITH TIME ZONE",
                false
            ),
            "VARCHAR(32)"
        );
        assert_eq!(
            map_column_type(
                DbEngine::Firebird,
                DbEngine::Sqlite,
                "TIME WITH TIME ZONE",
                false
            ),
            "TEXT"
        );
        assert_eq!(
            map_column_type(
                DbEngine::Firebird,
                DbEngine::Postgres,
                "BLOB SUB_TYPE TEXT",
                false
            ),
            "TEXT"
        );
        assert_eq!(
            map_column_type(DbEngine::Firebird, DbEngine::MySql, "INT128", false),
            "DECIMAL(38,0)"
        );
        assert_eq!(
            map_column_type(DbEngine::Firebird, DbEngine::Postgres, "INT128", false),
            "NUMERIC(38,0)"
        );
        assert_eq!(
            map_column_type(DbEngine::Firebird, DbEngine::MySql, "DECFLOAT(16)", false),
            "LONGTEXT"
        );
        assert_eq!(
            map_column_type(
                DbEngine::Firebird,
                DbEngine::Postgres,
                "DECFLOAT(34)",
                false
            ),
            "TEXT"
        );
        assert_eq!(
            map_column_type(DbEngine::Firebird, DbEngine::Oracle, "DECFLOAT(34)", false),
            "CLOB"
        );
        assert_eq!(
            map_column_type(DbEngine::Firebird, DbEngine::Sqlite, "DECFLOAT(16)", false),
            "TEXT"
        );
        assert_eq!(
            translate_default(
                DbEngine::Firebird,
                DbEngine::Postgres,
                Some("DEFAULT CURRENT_TIMESTAMP".into()),
                true
            ),
            (Some("CURRENT_TIMESTAMP".into()), true)
        );
        assert_eq!(
            translate_default(
                DbEngine::MySql,
                DbEngine::Firebird,
                Some("b'1'".into()),
                true
            ),
            (Some("TRUE".into()), true)
        );
    }
}
