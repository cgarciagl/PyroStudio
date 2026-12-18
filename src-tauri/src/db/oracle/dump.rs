//! Logical `.sql` dump of an Oracle schema (PyroStudio's "database").
//!
//! The script runs in PyroStudio's restore and in SQL*Plus or SQLcl: SQL
//! statements end with `;`, PL/SQL units with a `/` line. Object names are
//! written without the owner, so it can be restored into any schema. The
//! order makes each statement need only what came before it:
//!
//! 1. sequences (identity sequences come with their table)
//! 2. tables with columns, primary keys, unique and check constraints
//!    (`DBMS_METADATA`, without storage clauses)
//! 3. data as `INSERT ALL` batches; identity columns `GENERATED ALWAYS` take
//!    `BY DEFAULT` during the load and restart after the highest value
//! 4. types, functions, procedures and packages
//! 5. indexes, foreign keys and comments
//! 6. views and materialized views
//! 7. triggers (after the data, so the load does not fire them)
//!
//! Data Pump is out of scope: it runs on the server and writes there.

use std::collections::HashSet;
use std::time::Instant;

use serde_json::Value;

use super::introspector::{
    fetch_rows, literal, optional_integer, optional_text, owner_sql, strip_storage, text,
};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, ORACLE_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{SqlDumpRequest, SqlDumpSummary};
use crate::db::sql_dump::DumpWriter;

/// Rows read per query.
const CHUNK_ROWS: usize = 1000;
/// Characters per string literal: at most 4 bytes each, so a piece never
/// passes the 4000-byte limit of a SQL literal.
const LITERAL_CHARS: usize = 1000;
/// Bytes of a BLOB that fit one `HEXTORAW` literal in SQL.
const SQL_RAW_BYTES: usize = 2000;
/// Bytes per `DBMS_LOB.WRITEAPPEND` in a PL/SQL block (32767-character
/// literal limit).
const PLSQL_RAW_BYTES: usize = 16000;
/// Columns across the `INTO` clauses of one `INSERT ALL`.
const MAX_INSERT_ALL_COLUMNS: usize = 999;

fn quote(name: &str) -> String {
    ORACLE_DIALECT.quote_name(name)
}

/// How a column is read and written back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColumnKind {
    Number,
    BinaryFloat,
    BinaryDouble,
    Date,
    Timestamp,
    TimestampTz,
    IntervalDs,
    IntervalYm,
    Raw,
    Blob,
    Clob,
    NClob,
    Text,
    Json,
    Xml,
    Boolean,
    Vector,
    /// Types a script cannot carry (`LONG`, `BFILE`, objects...).
    Unsupported,
}

pub(crate) fn column_kind(data_type: &str, type_owner: Option<&str>) -> ColumnKind {
    let upper = data_type.trim().to_ascii_uppercase();
    if upper == "XMLTYPE" {
        return ColumnKind::Xml;
    }
    // Object types, collections and REFs (SDO_GEOMETRY, ANYDATA...).
    if type_owner.is_some_and(|o| !o.is_empty()) {
        return ColumnKind::Unsupported;
    }
    if upper.starts_with("NUMBER") || upper.starts_with("FLOAT") || upper == "INTEGER" {
        ColumnKind::Number
    } else if upper == "BINARY_FLOAT" {
        ColumnKind::BinaryFloat
    } else if upper == "BINARY_DOUBLE" {
        ColumnKind::BinaryDouble
    } else if upper == "DATE" {
        ColumnKind::Date
    } else if upper.starts_with("TIMESTAMP") {
        if upper.contains("WITH TIME ZONE") {
            ColumnKind::TimestampTz
        } else {
            ColumnKind::Timestamp
        }
    } else if upper.starts_with("INTERVAL DAY") {
        ColumnKind::IntervalDs
    } else if upper.starts_with("INTERVAL YEAR") {
        ColumnKind::IntervalYm
    } else if upper.starts_with("RAW") {
        ColumnKind::Raw
    } else if upper == "BLOB" {
        ColumnKind::Blob
    } else if upper == "CLOB" {
        ColumnKind::Clob
    } else if upper == "NCLOB" {
        ColumnKind::NClob
    } else if upper == "JSON" {
        ColumnKind::Json
    } else if upper == "BOOLEAN" {
        ColumnKind::Boolean
    } else if upper.starts_with("VECTOR") {
        ColumnKind::Vector
    } else if upper.starts_with("VARCHAR")
        || upper.starts_with("NVARCHAR")
        || upper.starts_with("CHAR")
        || upper.starts_with("NCHAR")
        || upper == "ROWID"
        || upper.starts_with("UROWID")
    {
        ColumnKind::Text
    } else {
        ColumnKind::Unsupported
    }
}

const DATE_FORMAT: &str = "YYYY-MM-DD HH24:MI:SS";
const TIMESTAMP_FORMAT: &str = "YYYY-MM-DD HH24:MI:SS.FF9";
const TIMESTAMP_TZ_FORMAT: &str = "YYYY-MM-DD HH24:MI:SS.FF9 TZR";

/// Expressions that read a column as text the script can write back. A BLOB
/// takes two: its length and its first bytes in hexadecimal.
fn select_expressions(column: &str, kind: ColumnKind) -> Vec<String> {
    match kind {
        ColumnKind::Date => vec![format!("TO_CHAR({column}, '{DATE_FORMAT}')")],
        ColumnKind::Timestamp => vec![format!("TO_CHAR({column}, '{TIMESTAMP_FORMAT}')")],
        ColumnKind::TimestampTz => vec![format!("TO_CHAR({column}, '{TIMESTAMP_TZ_FORMAT}')")],
        ColumnKind::IntervalDs | ColumnKind::IntervalYm => vec![format!("TO_CHAR({column})")],
        ColumnKind::Blob => vec![
            format!("DBMS_LOB.GETLENGTH({column})"),
            format!(
                "CASE WHEN DBMS_LOB.GETLENGTH({column}) <= {SQL_RAW_BYTES} \
                 THEN RAWTOHEX(DBMS_LOB.SUBSTR({column}, {SQL_RAW_BYTES}, 1)) END"
            ),
        ],
        ColumnKind::Json => vec![format!("JSON_SERIALIZE({column} RETURNING CLOB)")],
        ColumnKind::Xml => vec![format!("XMLSERIALIZE(CONTENT {column} AS CLOB)")],
        _ => vec![column.to_string()],
    }
}

/// `'a' || 'b'` pieces of a long text, each a valid SQL literal.
fn text_pieces(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec!["''".into()];
    }
    chars
        .chunks(LITERAL_CHARS)
        .map(|piece| ORACLE_DIALECT.string_literal(&piece.iter().collect::<String>()))
        .collect()
}

fn text_literal(text: &str) -> String {
    text_pieces(text).join(" || ")
}

/// A LOB literal of any length: `TO_CLOB('...') || TO_CLOB('...')`.
fn lob_literal(text: &str, function: &str) -> String {
    let pieces = text_pieces(text);
    if pieces.len() == 1 {
        return pieces.into_iter().next().unwrap_or_default();
    }
    pieces
        .iter()
        .map(|piece| format!("{function}({piece})"))
        .collect::<Vec<_>>()
        .join(" || ")
}

fn is_number_text(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))
        && text.chars().any(|c| c.is_ascii_digit())
}

fn as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn float_literal(value: &Value, double: bool) -> String {
    let prefix = if double {
        "BINARY_DOUBLE"
    } else {
        "BINARY_FLOAT"
    };
    let text = as_text(value);
    let lower = text.to_ascii_lowercase();
    if lower.contains("nan") {
        format!("{prefix}_NAN")
    } else if lower.contains("inf") {
        if lower.starts_with('-') {
            format!("-{prefix}_INFINITY")
        } else {
            format!("{prefix}_INFINITY")
        }
    } else if is_number_text(&text) {
        let suffix = if double { "d" } else { "f" };
        format!("{text}{suffix}")
    } else {
        ORACLE_DIALECT.string_literal(&text)
    }
}

/// SQL literal of one read value. A BLOB longer than 2000 bytes does not fit
/// SQL and goes through a PL/SQL block instead (`blob_block`).
pub(crate) fn value_literal(kind: ColumnKind, value: &Value) -> String {
    if value.is_null() {
        return "NULL".into();
    }
    let text = as_text(value);
    match kind {
        ColumnKind::Number => {
            if is_number_text(&text) {
                text
            } else {
                ORACLE_DIALECT.string_literal(&text)
            }
        }
        ColumnKind::BinaryFloat => float_literal(value, false),
        ColumnKind::BinaryDouble => float_literal(value, true),
        ColumnKind::Date => format!(
            "TO_DATE({}, '{DATE_FORMAT}')",
            ORACLE_DIALECT.string_literal(&text)
        ),
        ColumnKind::Timestamp => format!(
            "TO_TIMESTAMP({}, '{TIMESTAMP_FORMAT}')",
            ORACLE_DIALECT.string_literal(&text)
        ),
        ColumnKind::TimestampTz => format!(
            "TO_TIMESTAMP_TZ({}, '{TIMESTAMP_TZ_FORMAT}')",
            ORACLE_DIALECT.string_literal(&text)
        ),
        ColumnKind::IntervalDs => {
            format!("TO_DSINTERVAL({})", ORACLE_DIALECT.string_literal(&text))
        }
        ColumnKind::IntervalYm => {
            format!("TO_YMINTERVAL({})", ORACLE_DIALECT.string_literal(&text))
        }
        ColumnKind::Raw => format!("HEXTORAW({})", ORACLE_DIALECT.string_literal(&text)),
        ColumnKind::Blob => {
            if text.is_empty() {
                "EMPTY_BLOB()".into()
            } else {
                format!(
                    "TO_BLOB(HEXTORAW({}))",
                    ORACLE_DIALECT.string_literal(&text)
                )
            }
        }
        ColumnKind::Clob | ColumnKind::Json => {
            if text.is_empty() {
                "EMPTY_CLOB()".into()
            } else {
                lob_literal(&text, "TO_CLOB")
            }
        }
        ColumnKind::NClob => {
            if text.is_empty() {
                "EMPTY_CLOB()".into()
            } else {
                lob_literal(&text, "TO_NCLOB")
            }
        }
        ColumnKind::Xml => format!(
            "XMLTYPE(TO_CLOB({}))",
            text_pieces(&text).join(") || TO_CLOB(")
        ),
        ColumnKind::Boolean => match value {
            Value::Bool(true) => "TRUE".into(),
            Value::Bool(false) => "FALSE".into(),
            _ => match text.to_ascii_lowercase().as_str() {
                "1" | "true" => "TRUE".into(),
                _ => "FALSE".into(),
            },
        },
        ColumnKind::Vector => format!("TO_VECTOR({})", lob_literal(&text, "TO_CLOB")),
        ColumnKind::Text | ColumnKind::Unsupported => text_literal(&text),
    }
}

pub(crate) struct DumpColumn {
    pub name: String,
    pub data_type: String,
    pub kind: ColumnKind,
    /// `ALWAYS`, `BY DEFAULT` or `BY DEFAULT ON NULL` for identity columns.
    pub identity: Option<String>,
}

struct DumpTable {
    name: String,
    iot: bool,
    temporary: bool,
    external: bool,
}

/// Session transforms for `DBMS_METADATA`: no storage clauses, no owner, and
/// foreign keys apart (they are added after the data).
const METADATA_TRANSFORMS: &str = "BEGIN\n\
    DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SEGMENT_ATTRIBUTES', FALSE);\n\
    DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'REF_CONSTRAINTS', FALSE);\n\
    DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SQLTERMINATOR', FALSE);\n\
    DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'PRETTY', TRUE);\n\
    BEGIN\n\
      DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'EMIT_SCHEMA', FALSE);\n\
    EXCEPTION WHEN OTHERS THEN NULL;\n\
    END;\n\
END;";

const METADATA_RESET: &str =
    "BEGIN DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'DEFAULT'); END;";

/// Drops the owner from names (`"PYRO"."T"` → `"T"`), for servers without
/// the `EMIT_SCHEMA` transform and for PL/SQL created with a qualified name.
pub(crate) fn unqualify(ddl: &str, owner: &str) -> String {
    let quoted = format!("{}.", quote(owner));
    let mut out = ddl.replace(&quoted, "");
    let bare = format!("{owner}.");
    let plain = owner
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '$' || c == '#');
    if plain {
        // Unquoted names are case-insensitive: `pyro.t` and `PYRO.t` too.
        let upper = out.to_ascii_uppercase();
        let mut result = String::with_capacity(out.len());
        let mut last = 0;
        let mut from = 0;
        while let Some(pos) = upper[from..].find(&bare).map(|p| p + from) {
            let before = upper[..pos].chars().last();
            let boundary = before.is_none_or(|c| {
                !(c.is_alphanumeric() || c == '_' || c == '.' || c == '"' || c == '$' || c == '#')
            });
            if boundary {
                result.push_str(&out[last..pos]);
                last = pos + bare.len();
            }
            from = pos + bare.len();
        }
        result.push_str(&out[last..]);
        out = result;
    }
    out
}

async fn metadata_ddl(
    backend: &dyn DatabaseBackend,
    object_type: &str,
    name: &str,
    owner: &str,
) -> Result<String, PyroError> {
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT DBMS_METADATA.GET_DDL({}, {}, {}) FROM dual",
            literal(object_type),
            literal(name),
            literal(owner)
        ),
    )
    .await?;
    let ddl = rows.first().map(|row| text(row, 0)).unwrap_or_default();
    Ok(unqualify(ddl.trim(), owner))
}

/// PL/SQL sources of `owner`, one `CREATE OR REPLACE` per unit, keyed by
/// (type, name).
async fn plsql_sources(
    backend: &dyn DatabaseBackend,
    owner_lit: &str,
    types: &[&str],
) -> Result<Vec<(String, String, String)>, PyroError> {
    let type_list = types
        .iter()
        .map(|t| literal(t))
        .collect::<Vec<_>>()
        .join(", ");
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT s.type, s.name, s.text FROM all_source s \
             JOIN all_objects o ON o.owner = s.owner AND o.object_name = s.name AND o.object_type = s.type \
             WHERE s.owner = {owner_lit} AND s.type IN ({type_list}) \
             ORDER BY o.object_id, s.line"
        ),
    )
    .await?;
    let mut units: Vec<(String, String, String)> = Vec::new();
    for row in &rows {
        let kind = text(row, 0);
        let name = text(row, 1);
        let line = text(row, 2);
        match units.last_mut() {
            Some((k, n, body)) if *k == kind && *n == name => body.push_str(&line),
            _ => units.push((kind, name, line)),
        }
    }
    Ok(units)
}

fn plsql_statement(source: &str, owner: &str) -> String {
    let body = unqualify(source.trim_end(), owner);
    format!("CREATE OR REPLACE {body}\n/\n")
}

fn drop_block(statement: &str, ignored_code: i32) -> String {
    format!(
        "BEGIN\n  EXECUTE IMMEDIATE {};\nEXCEPTION WHEN OTHERS THEN\n  IF SQLCODE != {ignored_code} THEN RAISE; END IF;\nEND;\n/\n",
        literal(statement)
    )
}

pub async fn write_dump(
    backend: &dyn DatabaseBackend,
    req: SqlDumpRequest,
    consistent_snapshot: bool,
) -> Result<SqlDumpSummary, PyroError> {
    let start = Instant::now();
    let mode = req.export_mode.as_str();
    let structure = mode == "structure_and_data" || mode == "structure_only";
    let data = mode == "structure_and_data" || mode == "data_only";
    let batch_size = req.insert_batch_size.unwrap_or(250).clamp(10, 5000);
    let mut warnings = Vec::new();

    let owner = fetch_rows(
        backend,
        &format!("SELECT {} FROM dual", owner_sql(&req.database)),
    )
    .await?
    .first()
    .map(|row| text(row, 0))
    .filter(|o| !o.is_empty())
    .ok_or_else(|| PyroError::InvalidOperation(crate::tr!("db.oracle.dump.__1").into()))?;
    let owner_lit = literal(&owner);

    let version = fetch_rows(backend, "SELECT banner FROM v$version WHERE ROWNUM = 1")
        .await
        .ok()
        .and_then(|rows| rows.first().map(|row| text(row, 0)))
        .unwrap_or_else(|| "Oracle".into());

    let mut writer = DumpWriter::open(req.output_file_path.as_deref()).await?;
    writer
        .write_str(&format!(
            "-- ----------------------------------------------------------------------------\n\
             -- PyroStudio Database Backup & Export (Oracle)\n\
             -- Server Version: {}\n\
             -- Schema: {}\n\
             -- Export Mode: {mode}\n\
             -- Consistent Snapshot: {}\n\
             -- Restore with PyroStudio, SQL*Plus or SQLcl. Object names carry no\n\
             -- schema: the script creates them in the current schema.\n\
             -- ----------------------------------------------------------------------------\n\n\
             SET DEFINE OFF\n\
             SET SQLBLANKLINES ON\n\n",
            version.replace(['\n', '\r'], " "),
            owner.replace(['\n', '\r'], " "),
            if consistent_snapshot {
                "ACTIVE (READ ONLY TRANSACTION)"
            } else {
                "NOT AVAILABLE"
            },
        ))
        .await?;

    if structure {
        backend.execute_query(METADATA_TRANSFORMS, None).await?;
    }
    let result = write_body(
        backend,
        &req,
        &owner,
        &owner_lit,
        structure,
        data,
        batch_size,
        &mut writer,
        &mut warnings,
    )
    .await;
    if structure {
        let _ = backend.execute_query(METADATA_RESET, None).await;
    }
    let counts = result?;

    writer.write_str("\n-- Dump completed\n").await?;
    writer.flush().await?;
    let (file_size_bytes, sql_preview) = writer.finish(req.output_file_path.as_deref()).await;

    Ok(SqlDumpSummary {
        database: req.database.clone(),
        tables_exported: counts.exported,
        total_tables: counts.tables,
        total_views: counts.views,
        total_routines: counts.routines,
        total_triggers: counts.triggers,
        total_rows_exported: counts.rows,
        file_path: req.output_file_path,
        file_size_bytes,
        duration_ms: start.elapsed().as_millis() as u64,
        sql_preview,
        consistent_snapshot,
        binlog_coordinates: None,
        non_transactional_tables: Vec::new(),
        warnings,
        masked_columns: counts.masked_columns,
        masking_notes: counts.masking_notes,
    })
}

#[derive(Default)]
struct Counts {
    exported: Vec<String>,
    tables: usize,
    views: usize,
    routines: usize,
    triggers: usize,
    rows: u64,
    masked_columns: usize,
    masking_notes: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
async fn write_body(
    backend: &dyn DatabaseBackend,
    req: &SqlDumpRequest,
    owner: &str,
    owner_lit: &str,
    structure: bool,
    data: bool,
    batch_size: usize,
    writer: &mut DumpWriter,
    warnings: &mut Vec<String>,
) -> Result<Counts, PyroError> {
    let mut counts = Counts::default();
    let selected = |name: &str| match &req.tables {
        Some(tables) if !tables.is_empty() => tables.iter().any(|t| t == name),
        _ => true,
    };
    let whole_schema = req.tables.as_ref().is_none_or(|t| t.is_empty());

    let tables: Vec<DumpTable> = fetch_rows(
        backend,
        &format!(
            "SELECT t.table_name, t.iot_type, t.temporary, \
                CASE WHEN EXISTS (SELECT 1 FROM all_external_tables e \
                    WHERE e.owner = t.owner AND e.table_name = t.table_name) THEN 'Y' ELSE 'N' END \
             FROM all_tables t \
             JOIN all_objects o ON o.owner = t.owner AND o.object_name = t.table_name \
                AND o.object_type = 'TABLE' \
             WHERE t.owner = {owner_lit} AND t.nested = 'NO' AND t.secondary = 'N' \
               AND t.dropped = 'NO' AND (t.iot_type IS NULL OR t.iot_type = 'IOT') \
               AND t.table_name NOT LIKE 'MLOG$\\_%' ESCAPE '\\' \
               AND t.table_name NOT LIKE 'RUPD$\\_%' ESCAPE '\\' \
               AND NOT EXISTS (SELECT 1 FROM all_mviews m \
                    WHERE m.owner = t.owner AND m.mview_name = t.table_name) \
             ORDER BY o.object_id"
        ),
    )
    .await?
    .iter()
    .map(|row| DumpTable {
        name: text(row, 0),
        iot: optional_text(row, 1).is_some(),
        temporary: text(row, 2) == "Y",
        external: text(row, 3) == "Y",
    })
    .filter(|t| selected(&t.name))
    .collect();
    let table_names: HashSet<&str> = tables.iter().map(|t| t.name.as_str()).collect();

    // (name, materialized?)
    let views: Vec<(String, bool)> = fetch_rows(
        backend,
        &format!(
            "SELECT o.object_name, CASE o.object_type WHEN 'MATERIALIZED VIEW' THEN 'Y' ELSE 'N' END \
             FROM all_objects o WHERE o.owner = {owner_lit} \
               AND o.object_type IN ('VIEW', 'MATERIALIZED VIEW') ORDER BY o.object_id"
        ),
    )
    .await?
    .iter()
    .map(|row| (text(row, 0), text(row, 1) == "Y"))
    .filter(|(name, _)| selected(name))
    .collect();

    if structure && req.include_drop_table {
        writer.write_str("-- Drop existing objects\n").await?;
        if req.include_views {
            for (name, materialized) in views.iter().rev() {
                let kind = if *materialized {
                    "MATERIALIZED VIEW"
                } else {
                    "VIEW"
                };
                let code = if *materialized { -12003 } else { -942 };
                writer
                    .write_str(&drop_block(&format!("DROP {kind} {}", quote(name)), code))
                    .await?;
            }
        }
        for t in tables.iter().rev() {
            writer
                .write_str(&drop_block(
                    &format!("DROP TABLE {} CASCADE CONSTRAINTS", quote(&t.name)),
                    -942,
                ))
                .await?;
        }
        writer.write_str("\n").await?;
    }

    // 1. Sequences.
    if structure && whole_schema {
        let sequences = fetch_rows(
            backend,
            &format!(
                "SELECT sequence_name FROM all_sequences WHERE sequence_owner = {owner_lit} \
                 AND sequence_name NOT LIKE 'ISEQ$$\\_%' ESCAPE '\\' ORDER BY sequence_name"
            ),
        )
        .await?;
        if !sequences.is_empty() {
            writer.write_str("-- Sequences\n").await?;
            for row in &sequences {
                let name = text(row, 0);
                if req.include_drop_table {
                    writer
                        .write_str(&drop_block(
                            &format!("DROP SEQUENCE {}", quote(&name)),
                            -2289,
                        ))
                        .await?;
                }
                let ddl = metadata_ddl(backend, "SEQUENCE", &name, owner).await?;
                writer.write_str(&format!("{ddl};\n")).await?;
            }
            writer.write_str("\n").await?;
        }
    }

    // 2. Tables.
    if structure {
        for t in &tables {
            let ddl = metadata_ddl(backend, "TABLE", &t.name, owner).await?;
            writer
                .write_str(&format!("-- Table {}\n{ddl};\n\n", t.name))
                .await?;
        }
    }

    // 3. Data.
    let mut masker = build_masker(backend, req, writer).await?;
    if data {
        for t in &tables {
            if t.temporary || t.external {
                continue;
            }
            let (rows, masked) = write_table_data(
                backend,
                owner,
                owner_lit,
                t,
                batch_size,
                masker.as_mut(),
                writer,
                warnings,
            )
            .await?;
            counts.rows += rows;
            counts.masked_columns += masked;
        }
    }
    counts.masking_notes = masker.map(|m| m.notes).unwrap_or_default();

    // 4. Types and PL/SQL units (before indexes: function-based indexes
    // may call them).
    if structure && whole_schema && req.include_routines {
        let units = plsql_sources(
            backend,
            owner_lit,
            &[
                "TYPE",
                "TYPE BODY",
                "FUNCTION",
                "PROCEDURE",
                "PACKAGE",
                "PACKAGE BODY",
            ],
        )
        .await?;
        if !units.is_empty() {
            writer
                .write_str("-- Types, functions, procedures and packages\n")
                .await?;
        }
        for (kind, _, source) in &units {
            if !kind.ends_with("BODY") {
                counts.routines += 1;
            }
            writer.write_str(&plsql_statement(source, owner)).await?;
            writer.write_str("\n").await?;
        }
    }

    // 5. Indexes, foreign keys and comments.
    if structure && !tables.is_empty() {
        let indexes = fetch_rows(
            backend,
            &format!(
                "SELECT i.index_name, i.table_name FROM all_indexes i \
                 JOIN all_objects o ON o.owner = i.owner AND o.object_name = i.index_name \
                    AND o.object_type = 'INDEX' \
                 WHERE i.table_owner = {owner_lit} AND i.owner = {owner_lit} \
                   AND i.index_type NOT IN ('LOB', 'IOT - TOP', 'CLUSTER') AND i.generated = 'N' \
                   AND NOT EXISTS (SELECT 1 FROM all_constraints c WHERE c.owner = i.table_owner \
                        AND c.table_name = i.table_name AND c.index_name = i.index_name \
                        AND c.constraint_type IN ('P', 'U')) \
                 ORDER BY o.object_id"
            ),
        )
        .await?;
        let foreign_keys = fetch_rows(
            backend,
            &format!(
                "SELECT constraint_name, table_name FROM all_constraints \
                 WHERE owner = {owner_lit} AND constraint_type = 'R' ORDER BY table_name, constraint_name"
            ),
        )
        .await?;
        let mut deferred = Vec::new();
        for row in &indexes {
            if table_names.contains(text(row, 1).as_str()) {
                deferred.push(metadata_ddl(backend, "INDEX", &text(row, 0), owner).await?);
            }
        }
        for row in &foreign_keys {
            if table_names.contains(text(row, 1).as_str()) {
                deferred.push(metadata_ddl(backend, "REF_CONSTRAINT", &text(row, 0), owner).await?);
            }
        }
        if !deferred.is_empty() {
            writer.write_str("-- Indexes and foreign keys\n").await?;
            for statement in &deferred {
                writer.write_str(&format!("{statement};\n")).await?;
            }
            writer.write_str("\n").await?;
        }

        let mut comments = Vec::new();
        for row in fetch_rows(
            backend,
            &format!(
                "SELECT table_name, comments FROM all_tab_comments \
                 WHERE owner = {owner_lit} AND comments IS NOT NULL ORDER BY table_name"
            ),
        )
        .await?
        {
            let table = text(&row, 0);
            if table_names.contains(table.as_str()) {
                comments.push(format!(
                    "COMMENT ON TABLE {} IS {};",
                    quote(&table),
                    text_literal(&text(&row, 1))
                ));
            }
        }
        for row in fetch_rows(
            backend,
            &format!(
                "SELECT c.table_name, c.column_name, c.comments FROM all_col_comments c \
                 JOIN all_tab_cols t ON t.owner = c.owner AND t.table_name = c.table_name \
                    AND t.column_name = c.column_name \
                 WHERE c.owner = {owner_lit} AND c.comments IS NOT NULL \
                 ORDER BY c.table_name, t.column_id"
            ),
        )
        .await?
        {
            let table = text(&row, 0);
            if table_names.contains(table.as_str()) {
                comments.push(format!(
                    "COMMENT ON COLUMN {}.{} IS {};",
                    quote(&table),
                    quote(&text(&row, 1)),
                    text_literal(&text(&row, 2))
                ));
            }
        }
        if !comments.is_empty() {
            writer.write_str("-- Comments\n").await?;
            for statement in &comments {
                writer.write_str(statement).await?;
                writer.write_str("\n").await?;
            }
            writer.write_str("\n").await?;
        }
    }

    // 6. Views.
    if structure && req.include_views {
        for (name, materialized) in &views {
            let object_type = if *materialized {
                "MATERIALIZED_VIEW"
            } else {
                "VIEW"
            };
            let mut ddl = metadata_ddl(backend, object_type, name, owner).await?;
            if *materialized {
                // The segment transform leaves storage clauses on
                // materialized views.
                ddl = strip_storage(&ddl).trim_end_matches(';').to_string();
            }
            counts.views += 1;
            writer
                .write_str(&format!("-- View {name}\n{ddl};\n\n"))
                .await?;
        }
    } else if structure && !views.is_empty() {
        warnings.push(crate::tr!(
            "common.db_postgres_dump__b1",
            views_len = views.len()
        ));
    }

    // 7. Triggers of the dumped tables.
    if structure && req.include_triggers && !tables.is_empty() {
        let triggers = fetch_rows(
            backend,
            &format!(
                "SELECT trigger_name, table_name, status FROM all_triggers \
                 WHERE owner = {owner_lit} AND table_owner = {owner_lit} \
                   AND base_object_type IN ('TABLE', 'VIEW')"
            ),
        )
        .await?;
        let wanted: Vec<(String, bool)> = triggers
            .iter()
            .filter(|row| {
                let table = text(row, 1);
                table_names.contains(table.as_str())
                    || (req.include_views && views.iter().any(|(v, _)| *v == table))
            })
            .map(|row| (text(row, 0), text(row, 2) == "DISABLED"))
            .collect();
        if !wanted.is_empty() {
            let sources = plsql_sources(backend, owner_lit, &["TRIGGER"]).await?;
            for (_, name, source) in &sources {
                let Some((_, disabled)) = wanted.iter().find(|(n, _)| n == name) else {
                    continue;
                };
                counts.triggers += 1;
                writer.write_str(&format!("-- Trigger {name}\n")).await?;
                writer.write_str(&plsql_statement(source, owner)).await?;
                if *disabled {
                    writer
                        .write_str(&format!("ALTER TRIGGER {} DISABLE;\n", quote(name)))
                        .await?;
                }
                writer.write_str("\n").await?;
            }
        }
    }

    counts.tables = tables.len();
    counts.exported = tables.iter().map(|t| t.name.clone()).collect();
    if structure && req.include_views {
        counts.exported.extend(views.iter().map(|(v, _)| v.clone()));
    }
    Ok(counts)
}

async fn build_masker(
    backend: &dyn DatabaseBackend,
    req: &SqlDumpRequest,
    writer: &mut DumpWriter,
) -> Result<Option<crate::db::masking::Masker>, PyroError> {
    let Some(masking) = req.masking.as_ref().filter(|m| !m.rules.is_empty()) else {
        return Ok(None);
    };
    let seed = crate::db::masking::resolve_seed(masking)?;
    let mut masker = crate::db::masking::Masker::new(masking, seed)?;
    if masker.is_empty() {
        return Ok(None);
    }
    if let Ok(fks) = backend
        .engine()
        .introspector()
        .foreign_keys(backend, &req.database)
        .await
    {
        masker.propagate_foreign_keys(&fks);
        masker.align_fk_metadata(backend, &req.database, &fks).await;
    }
    writer
        .write_str(&format!(
            "-- DATA MASKING: ACTIVE — {} column rule(s). Personal data in this file is synthetic.\n\n",
            masker.rule_count()
        ))
        .await?;
    Ok(Some(masker))
}

/// Columns of a table that the script can write, with identity details.
/// Virtual columns are left out, but XMLType and object columns, which the
/// dictionary also marks virtual, stay.
pub(crate) async fn dump_columns(
    backend: &dyn DatabaseBackend,
    owner_lit: &str,
    table: &str,
) -> Result<Vec<DumpColumn>, PyroError> {
    Ok(fetch_rows(
        backend,
        &format!(
            "SELECT c.column_name, c.data_type, c.data_type_owner, i.generation_type, c.default_on_null \
             FROM all_tab_cols c \
             LEFT JOIN all_tab_identity_cols i ON i.owner = c.owner AND i.table_name = c.table_name \
                AND i.column_name = c.column_name \
             WHERE c.owner = {owner_lit} AND c.table_name = {} \
               AND c.hidden_column = 'NO' \
               AND (c.virtual_column = 'NO' OR c.data_type_owner IS NOT NULL) \
             ORDER BY c.column_id",
            literal(table)
        ),
    )
    .await?
    .iter()
    .map(|row| {
        let data_type = text(row, 1);
        let identity = optional_text(row, 3).map(|generation| {
            if generation == "BY DEFAULT" && text(row, 4) == "YES" {
                "BY DEFAULT ON NULL".to_string()
            } else {
                generation
            }
        });
        DumpColumn {
            name: text(row, 0),
            kind: column_kind(&data_type, optional_text(row, 2).as_deref()),
            data_type,
            identity,
        }
    })
    .collect())
}

/// Hex text of a whole BLOB, read in 2000-byte pieces.
async fn blob_hex(
    backend: &dyn DatabaseBackend,
    qualified: &str,
    column: &str,
    rowid: &str,
    length: i64,
) -> Result<String, PyroError> {
    let pieces = (length as usize).div_ceil(SQL_RAW_BYTES);
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT RAWTOHEX(DBMS_LOB.SUBSTR(t.{column}, {SQL_RAW_BYTES}, (p.n - 1) * {SQL_RAW_BYTES} + 1)) \
             FROM {qualified} t, (SELECT LEVEL n FROM dual CONNECT BY LEVEL <= {pieces}) p \
             WHERE t.ROWID = CHARTOROWID({}) ORDER BY p.n",
            literal(rowid)
        ),
    )
    .await?;
    Ok(rows.iter().map(|row| text(row, 0)).collect())
}

/// Rows of one table as `INSERT ALL` batches, read in ROWID order (or by
/// offset for index-organized tables, whose rows have no physical ROWID).
#[allow(clippy::too_many_arguments)]
async fn write_table_data(
    backend: &dyn DatabaseBackend,
    owner: &str,
    owner_lit: &str,
    table: &DumpTable,
    batch_size: usize,
    mut masker: Option<&mut crate::db::masking::Masker>,
    writer: &mut DumpWriter,
    warnings: &mut Vec<String>,
) -> Result<(u64, usize), PyroError> {
    let all_columns = dump_columns(backend, owner_lit, &table.name).await?;
    let (columns, skipped): (Vec<DumpColumn>, Vec<DumpColumn>) = all_columns
        .into_iter()
        .partition(|c| c.kind != ColumnKind::Unsupported);
    for column in &skipped {
        warnings.push(crate::tr!(
            "db.oracle.dump.__2",
            name = table.name,
            name2 = column.name,
            data_type = column.data_type
        ));
    }
    if columns.is_empty() {
        return Ok((0, 0));
    }
    let table_ref = quote(&table.name);
    let qualified = format!("{}.{}", quote(owner), table_ref);
    let column_list = columns
        .iter()
        .map(|c| quote(&c.name))
        .collect::<Vec<_>>()
        .join(", ");
    let mut select = Vec::new();
    // Index of each column's first value in the read row.
    let mut slots = Vec::with_capacity(columns.len());
    for column in &columns {
        slots.push(select.len());
        select.extend(select_expressions(&quote(&column.name), column.kind));
    }
    let rowid_slot = select.len();
    let has_blob = columns.iter().any(|c| c.kind == ColumnKind::Blob);
    let use_rowid = !table.iot;
    if use_rowid {
        select.push("ROWIDTOCHAR(ROWID)".into());
    }
    let select_list = select.join(", ");
    let rows_per_insert = (MAX_INSERT_ALL_COLUMNS / columns.len()).clamp(1, batch_size);

    let pk: Vec<String> = if table.iot {
        crate::db::table::get_table_primary_key(backend, owner, &table.name)
            .await?
            .columns
    } else {
        Vec::new()
    };
    let pk_names: Vec<String> = pk.clone();

    let mask_plan = masker
        .as_deref_mut()
        .filter(|m| m.has_rules_for(&table.name))
        .map(|m| {
            let cols: Vec<(String, String)> = columns
                .iter()
                .map(|c| (c.name.clone(), c.data_type.clone()))
                .collect();
            m.column_plan(&table.name, &cols, &pk_names)
        });
    let masked = mask_plan
        .as_ref()
        .map_or(0, |p| p.iter().filter(|r| r.is_some()).count());

    let always: Vec<&DumpColumn> = columns
        .iter()
        .filter(|c| c.identity.as_deref() == Some("ALWAYS"))
        .collect();
    let identities: Vec<&DumpColumn> = columns.iter().filter(|c| c.identity.is_some()).collect();

    let mut total: u64 = 0;
    let mut offset = 0usize;
    let mut last_rowid: Option<String> = None;
    let mut pending: Vec<String> = Vec::new();
    loop {
        let sql = if use_rowid {
            let filter = last_rowid
                .as_deref()
                .map(|r| format!(" WHERE ROWID > CHARTOROWID({})", literal(r)))
                .unwrap_or_default();
            format!(
                "SELECT {select_list} FROM {qualified}{filter} ORDER BY ROWID FETCH FIRST {CHUNK_ROWS} ROWS ONLY"
            )
        } else {
            let order = if pk.is_empty() {
                "1".to_string()
            } else {
                pk.iter().map(|c| quote(c)).collect::<Vec<_>>().join(", ")
            };
            format!(
                "SELECT {select_list} FROM {qualified} ORDER BY {order} \
                 OFFSET {offset} ROWS FETCH NEXT {CHUNK_ROWS} ROWS ONLY"
            )
        };
        let chunk = backend.execute_query(&sql, None).await.map_err(|e| {
            PyroError::Database(crate::tr!(
                "common.db_postgres_dump__b2",
                name = table.name,
                offset = offset,
                e = e
            ))
        })?;
        let count = chunk.rows.len();
        if count == 0 {
            break;
        }
        if total == 0 {
            writer
                .write_str(&format!("-- Data for {}\n", table.name))
                .await?;
            for column in &always {
                writer
                    .write_str(&format!(
                        "ALTER TABLE {table_ref} MODIFY ({} GENERATED BY DEFAULT AS IDENTITY);\n",
                        quote(&column.name)
                    ))
                    .await?;
            }
        }
        for row in &chunk.rows {
            total += 1;
            let rowid = row.get(rowid_slot).map(as_text).unwrap_or_default();
            let mut values = Vec::with_capacity(columns.len());
            // BLOBs too long for SQL: (variable, hex).
            let mut big_blobs: Vec<(String, String)> = Vec::new();
            for (i, column) in columns.iter().enumerate() {
                let slot = slots[i];
                let value = row.get(slot).cloned().unwrap_or(Value::Null);
                if column.kind == ColumnKind::Blob {
                    let length = optional_integer(row, slot);
                    let hex = row.get(slot + 1).cloned().unwrap_or(Value::Null);
                    match length {
                        None => values.push("NULL".into()),
                        Some(length) if length as usize > SQL_RAW_BYTES && has_blob => {
                            let hex = if use_rowid {
                                blob_hex(backend, &qualified, &quote(&column.name), &rowid, length)
                                    .await?
                            } else {
                                warnings.push(crate::tr!(
                                    "db.oracle.dump.__3",
                                    name = table.name,
                                    name2 = column.name,
                                    sql_raw_bytes = SQL_RAW_BYTES
                                ));
                                String::new()
                            };
                            let variable = format!("b{}", big_blobs.len() + 1);
                            values.push(variable.clone());
                            big_blobs.push((variable, hex));
                        }
                        Some(_) => values.push(value_literal(ColumnKind::Blob, &hex)),
                    }
                    continue;
                }
                let rule = mask_plan.as_ref().and_then(|p| p.get(i).copied().flatten());
                let value = match (rule, masker.as_deref()) {
                    (Some(rule), Some(m)) => m.mask_json(&table.name, &column.name, rule, &value),
                    _ => value,
                };
                values.push(value_literal(column.kind, &value));
            }
            let into = format!(
                "  INTO {table_ref} ({column_list}) VALUES ({})",
                values.join(", ")
            );
            if big_blobs.is_empty() {
                pending.push(into);
                if pending.len() >= rows_per_insert {
                    flush_insert_all(&mut pending, writer).await?;
                }
            } else {
                flush_insert_all(&mut pending, writer).await?;
                writer
                    .write_str(&blob_block(&big_blobs, &into["  INTO ".len()..]))
                    .await?;
            }
        }
        if use_rowid {
            last_rowid = chunk
                .rows
                .last()
                .and_then(|row| row.get(rowid_slot))
                .map(as_text);
        }
        offset += count;
        if count < CHUNK_ROWS {
            break;
        }
    }
    flush_insert_all(&mut pending, writer).await?;
    if total > 0 {
        for column in &identities {
            let generation = column.identity.as_deref().unwrap_or("BY DEFAULT");
            writer
                .write_str(&format!(
                    "ALTER TABLE {table_ref} MODIFY ({} GENERATED {generation} AS IDENTITY (START WITH LIMIT VALUE));\n",
                    quote(&column.name)
                ))
                .await?;
        }
        writer.write_str("COMMIT;\n\n").await?;
    }
    Ok((total, masked))
}

async fn flush_insert_all(
    pending: &mut Vec<String>,
    writer: &mut DumpWriter,
) -> Result<(), PyroError> {
    if pending.is_empty() {
        return Ok(());
    }
    if pending.len() == 1 {
        let single = pending.remove(0);
        writer
            .write_str(&format!("INSERT {};\n", single.trim_start()))
            .await?;
        return Ok(());
    }
    writer.write_str("INSERT ALL\n").await?;
    for into in pending.drain(..) {
        writer.write_str(&into).await?;
        writer.write_str("\n").await?;
    }
    writer.write_str("SELECT 1 FROM dual;\n").await
}

/// PL/SQL block that builds long BLOBs piece by piece and inserts the row.
fn blob_block(blobs: &[(String, String)], insert_into: &str) -> String {
    let mut out = String::from("DECLARE\n");
    for (variable, _) in blobs {
        out.push_str(&format!("  {variable} BLOB;\n"));
    }
    out.push_str("BEGIN\n");
    for (variable, hex) in blobs {
        out.push_str(&format!("  DBMS_LOB.CREATETEMPORARY({variable}, TRUE);\n"));
        for piece in hex.as_bytes().chunks(PLSQL_RAW_BYTES * 2) {
            let piece = std::str::from_utf8(piece).unwrap_or_default();
            out.push_str(&format!(
                "  DBMS_LOB.WRITEAPPEND({variable}, {}, HEXTORAW('{piece}'));\n",
                piece.len() / 2
            ));
        }
    }
    out.push_str(&format!("  INSERT INTO {insert_into};\nEND;\n/\n"));
    out
}

/// Literal for a value copied from another engine into an Oracle column of
/// `logical` type. A binary value too long for SQL comes back as `Err(hex)`:
/// its row goes through [`blob_block`].
pub(crate) fn transfer_literal(
    logical: &crate::db::type_mapping::LogicalType,
    value: &Value,
) -> Result<String, String> {
    use crate::db::type_mapping::LogicalType;
    if value.is_null() {
        return Ok("NULL".into());
    }
    let text = as_text(value);
    Ok(match logical {
        LogicalType::Boolean => match value {
            Value::Bool(flag) => if *flag { "1" } else { "0" }.into(),
            _ => match text.to_ascii_lowercase().as_str() {
                "1" | "true" | "t" | "y" | "yes" => "1".into(),
                "0" | "false" | "f" | "n" | "no" => "0".into(),
                _ => value_literal(ColumnKind::Number, value),
            },
        },
        LogicalType::Integer | LogicalType::Decimal(_) => value_literal(ColumnKind::Number, value),
        LogicalType::Float => float_literal(value, true),
        LogicalType::Binary => {
            // SQLite's HEX(NULL) is ''; Oracle has no empty value either.
            if text.is_empty() {
                return Ok("NULL".into());
            }
            if text.len() > SQL_RAW_BYTES * 2 {
                return Err(text);
            }
            value_literal(ColumnKind::Blob, &Value::String(text))
        }
        LogicalType::Date => value_literal(ColumnKind::Date, &Value::String(iso_text(&text))),
        LogicalType::DateTime => {
            value_literal(ColumnKind::Timestamp, &Value::String(iso_text(&text)))
        }
        LogicalType::TimestampTz => {
            let text = iso_text(&text);
            let has_offset = text
                .rsplit(' ')
                .next()
                .is_some_and(|part| part.starts_with('+') || part.starts_with('-'));
            if has_offset {
                format!(
                    "TO_TIMESTAMP_TZ({}, 'YYYY-MM-DD HH24:MI:SS.FF9 TZH:TZM')",
                    ORACLE_DIALECT.string_literal(&text)
                )
            } else {
                // Already converted to UTC by the transfer.
                format!(
                    "FROM_TZ(TO_TIMESTAMP({}, '{TIMESTAMP_FORMAT}'), '+00:00')",
                    ORACLE_DIALECT.string_literal(&text)
                )
            }
        }
        _ => {
            if text.len() > 4000 {
                lob_literal(&text, "TO_CLOB")
            } else {
                text_literal(&text)
            }
        }
    })
}

/// `2024-01-02T03:04:05` → `2024-01-02 03:04:05`.
fn iso_text(text: &str) -> String {
    let text = text.trim();
    if text.len() > 10 && text.as_bytes().get(10) == Some(&b'T') {
        format!("{} {}", &text[..10], &text[11..])
    } else {
        text.to_string()
    }
}

/// Insert statements for copied rows: `INSERT ALL` batches, and a PL/SQL
/// block for each row with a binary value too long for SQL.
pub(crate) fn insert_statements(
    table_ref: &str,
    column_list: &str,
    rows: Vec<Vec<Result<String, String>>>,
) -> Vec<String> {
    let columns = rows.first().map_or(1, Vec::len).max(1);
    let per_insert = (MAX_INSERT_ALL_COLUMNS / columns).max(1);
    let mut statements = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let flush = |pending: &mut Vec<String>, statements: &mut Vec<String>| match pending.len() {
        0 => {}
        1 => statements.push(format!("INSERT {}", pending.remove(0).trim_start())),
        _ => {
            let mut sql = String::from("INSERT ALL\n");
            for into in pending.drain(..) {
                sql.push_str(&into);
                sql.push('\n');
            }
            sql.push_str("SELECT 1 FROM dual");
            statements.push(sql);
        }
    };
    for row in rows {
        let mut blobs = Vec::new();
        let values: Vec<String> = row
            .into_iter()
            .map(|literal| match literal {
                Ok(sql) => sql,
                Err(hex) => {
                    let variable = format!("b{}", blobs.len() + 1);
                    blobs.push((variable.clone(), hex));
                    variable
                }
            })
            .collect();
        let into = format!(
            "  INTO {table_ref} ({column_list}) VALUES ({})",
            values.join(", ")
        );
        if blobs.is_empty() {
            pending.push(into);
            if pending.len() >= per_insert {
                flush(&mut pending, &mut statements);
            }
        } else {
            flush(&mut pending, &mut statements);
            let block = blob_block(&blobs, &into["  INTO ".len()..]);
            statements.push(
                block
                    .trim_end()
                    .trim_end_matches('/')
                    .trim_end()
                    .to_string(),
            );
        }
    }
    flush(&mut pending, &mut statements);
    statements
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_columns() {
        assert_eq!(column_kind("NUMBER", None), ColumnKind::Number);
        assert_eq!(
            column_kind("TIMESTAMP(6) WITH TIME ZONE", None),
            ColumnKind::TimestampTz
        );
        assert_eq!(
            column_kind("TIMESTAMP(6) WITH LOCAL TIME ZONE", None),
            ColumnKind::Timestamp
        );
        assert_eq!(
            column_kind("INTERVAL DAY(2) TO SECOND(6)", None),
            ColumnKind::IntervalDs
        );
        assert_eq!(column_kind("XMLTYPE", Some("SYS")), ColumnKind::Xml);
        assert_eq!(
            column_kind("SDO_GEOMETRY", Some("MDSYS")),
            ColumnKind::Unsupported
        );
        assert_eq!(column_kind("LONG", None), ColumnKind::Unsupported);
        assert_eq!(column_kind("NVARCHAR2", None), ColumnKind::Text);
    }

    #[test]
    fn writes_literals() {
        assert_eq!(value_literal(ColumnKind::Number, &json!(12)), "12");
        assert_eq!(
            value_literal(ColumnKind::Number, &json!("123456789012345678901.5")),
            "123456789012345678901.5"
        );
        assert_eq!(value_literal(ColumnKind::Text, &json!("it's")), "'it''s'");
        assert_eq!(value_literal(ColumnKind::Text, &Value::Null), "NULL");
        assert_eq!(
            value_literal(ColumnKind::Date, &json!("2024-01-02 03:04:05")),
            "TO_DATE('2024-01-02 03:04:05', 'YYYY-MM-DD HH24:MI:SS')"
        );
        assert_eq!(
            value_literal(ColumnKind::Raw, &json!("0AFF")),
            "HEXTORAW('0AFF')"
        );
        assert_eq!(value_literal(ColumnKind::Blob, &json!("")), "EMPTY_BLOB()");
        assert_eq!(
            value_literal(ColumnKind::BinaryDouble, &json!("NaN")),
            "BINARY_DOUBLE_NAN"
        );
        assert_eq!(value_literal(ColumnKind::BinaryDouble, &json!(1.5)), "1.5d");
        assert_eq!(
            value_literal(ColumnKind::BinaryFloat, &json!("-inf")),
            "-BINARY_FLOAT_INFINITY"
        );
        assert_eq!(value_literal(ColumnKind::Boolean, &json!(true)), "TRUE");
        let long = "x".repeat(2500);
        let clob = value_literal(ColumnKind::Clob, &json!(long));
        assert_eq!(clob.matches("TO_CLOB(").count(), 3);
        assert_eq!(
            value_literal(ColumnKind::Text, &json!("a".repeat(1001)))
                .matches("' || '")
                .count(),
            1
        );
    }

    #[test]
    fn removes_the_owner() {
        assert_eq!(
            unqualify("CREATE TABLE \"PYRO\".\"T\" (x number)", "PYRO"),
            "CREATE TABLE \"T\" (x number)"
        );
        assert_eq!(
            unqualify("procedure pyro.p is begin xpyro.q; end;", "PYRO"),
            "procedure p is begin xpyro.q; end;"
        );
    }

    #[test]
    fn builds_blob_blocks() {
        let block = blob_block(
            &[("b1".into(), "AB".repeat(20000))],
            "\"T\" (\"B\") VALUES (b1)",
        );
        assert!(block.starts_with("DECLARE\n  b1 BLOB;"));
        assert_eq!(block.matches("WRITEAPPEND").count(), 2);
        assert!(block.ends_with("INSERT INTO \"T\" (\"B\") VALUES (b1);\nEND;\n/\n"));
    }
}
