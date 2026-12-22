//! Firebird catalog introspector over `RDB$` system tables.
//!
//! All `RDB$` character columns are `CHAR` padded with trailing spaces, so
//! every query trims them (`TRIM(...)`) and filters out system objects
//! (`COALESCE(RDB$SYSTEM_FLAG, 0) = 0`).
//!
//! `browse_select_list` rewrites:
//! - `CHARACTER SET NONE` CHAR/VARCHAR columns -> `CAST("col" AS VARCHAR(n) CHARACTER SET OCTETS) AS "__pyro_legacy_col"` (D5)
//! - `BLOB` columns with `SUB_TYPE` other than 0 or 1 -> `CAST("col" AS BLOB SUB_TYPE BINARY) AS "col"` (D1)
//!
//! `table_storage` synthesizes `CREATE TABLE` DDL directly from `RDB$` metadata
//! (Firebird has no `DBMS_METADATA.GET_DDL`), reused by Phase 5 logical dumps.

use futures_util::FutureExt;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

use super::connect::display_database_name;
use super::row::LEGACY_COLUMN_PREFIX;
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};
use crate::db::error::PyroError;
use crate::db::introspect::{IntrospectFuture, SchemaIntrospector, TableStorage};
use crate::db::models::{
    ColumnMetadata, DatabaseSchema, ForeignKeyMetadata, IndexColumn, IndexMetadata, PrimaryKey,
    TableExtendedStats, TableMetadata, TriggerDetail, TriggerMetadata,
};
use crate::db::query::value_to_i64;

pub struct FirebirdIntrospector;

pub static FIREBIRD_INTROSPECTOR: FirebirdIntrospector = FirebirdIntrospector;

pub(crate) fn literal(text: &str) -> String {
    FIREBIRD_DIALECT.string_literal(text)
}

pub(crate) fn text(row: &[Value], idx: usize) -> String {
    row.get(idx)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub(crate) fn optional_text(row: &[Value], idx: usize) -> Option<String> {
    row.get(idx)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn integer(row: &[Value], idx: usize) -> i64 {
    row.get(idx).and_then(value_to_i64).unwrap_or(0)
}

pub(crate) fn optional_integer(row: &[Value], idx: usize) -> Option<i64> {
    row.get(idx).and_then(value_to_i64)
}

pub(crate) async fn fetch_rows(
    backend: &dyn DatabaseBackend,
    sql: &str,
) -> Result<Vec<Vec<Value>>, PyroError> {
    Ok(backend.execute_query(sql, None).await?.rows)
}

async fn catalog_field_exists(
    backend: &dyn DatabaseBackend,
    relation: &str,
    field: &str,
) -> Result<bool, PyroError> {
    let sql = format!(
        "SELECT COUNT(*) FROM RDB$RELATION_FIELDS \
         WHERE TRIM(RDB$RELATION_NAME) = {} \
           AND TRIM(RDB$FIELD_NAME) = {}",
        literal(relation),
        literal(field)
    );
    let rows = fetch_rows(backend, &sql).await?;
    Ok(rows.first().is_some_and(|row| integer(row, 0) > 0))
}

/// Formats a Firebird column data type from `RDB$FIELDS` metadata codes.
#[allow(clippy::too_many_arguments)]
pub fn format_firebird_type(
    field_type: i64,
    sub_type: i64,
    field_length: i64,
    char_length: Option<i64>,
    precision: Option<i64>,
    scale: i64,
    charset_name: Option<&str>,
    dimensions: i64,
) -> String {
    let base = match field_type {
        7 | 8 | 16 | 26 => {
            if sub_type == 1 || sub_type == 2 || scale < 0 {
                let kind = if sub_type == 2 { "DECIMAL" } else { "NUMERIC" };
                let prec = precision.filter(|&p| p > 0).unwrap_or(match field_type {
                    7 => 4,
                    8 => 9,
                    16 => 18,
                    _ => 38,
                });
                format!("{kind}({prec},{})", -scale)
            } else {
                match field_type {
                    7 => "SMALLINT".to_string(),
                    8 => "INTEGER".to_string(),
                    16 => "BIGINT".to_string(),
                    _ => "INT128".to_string(),
                }
            }
        }
        10 => "FLOAT".to_string(),
        27 => {
            if sub_type == 1 || sub_type == 2 || scale < 0 {
                let kind = if sub_type == 2 { "DECIMAL" } else { "NUMERIC" };
                let prec = precision.filter(|&p| p > 0).unwrap_or(15);
                format!("{kind}({prec},{})", -scale)
            } else {
                "DOUBLE PRECISION".to_string()
            }
        }
        12 => "DATE".to_string(),
        13 => "TIME".to_string(),
        28 => "TIME WITH TIME ZONE".to_string(),
        29 => "TIMESTAMP WITH TIME ZONE".to_string(),
        35 => "TIMESTAMP".to_string(),
        23 => "BOOLEAN".to_string(),
        24 => "DECFLOAT(16)".to_string(),
        25 => "DECFLOAT(34)".to_string(),
        14 => {
            let len = char_length
                .filter(|&n| n > 0)
                .unwrap_or(field_length.max(1));
            if charset_name.is_some_and(|c| c.eq_ignore_ascii_case("OCTETS")) {
                format!("CHAR({len}) CHARACTER SET OCTETS")
            } else {
                format!("CHAR({len})")
            }
        }
        37 => {
            let len = char_length
                .filter(|&n| n > 0)
                .unwrap_or(field_length.max(1));
            if charset_name.is_some_and(|c| c.eq_ignore_ascii_case("OCTETS")) {
                format!("VARCHAR({len}) CHARACTER SET OCTETS")
            } else {
                format!("VARCHAR({len})")
            }
        }
        261 => match sub_type {
            1 => "BLOB SUB_TYPE TEXT".to_string(),
            0 => "BLOB SUB_TYPE BINARY".to_string(),
            other => format!("BLOB SUB_TYPE {other}"),
        },
        other => format!("TYPE_{other}"),
    };
    if dimensions > 0 {
        format!("{base} ARRAY")
    } else {
        base
    }
}

/// Bit of each DDL trigger event in `RDB$TRIGGER_TYPE`. Bits 13 to 15 are
/// the trigger kind; `ANY DDL STATEMENT` sets every event bit.
const DDL_EVENTS: [(u32, &str); 44] = [
    (1, "CREATE TABLE"),
    (2, "ALTER TABLE"),
    (3, "DROP TABLE"),
    (4, "CREATE PROCEDURE"),
    (5, "ALTER PROCEDURE"),
    (6, "DROP PROCEDURE"),
    (7, "CREATE FUNCTION"),
    (8, "ALTER FUNCTION"),
    (9, "DROP FUNCTION"),
    (10, "CREATE TRIGGER"),
    (11, "ALTER TRIGGER"),
    (12, "DROP TRIGGER"),
    (16, "CREATE EXCEPTION"),
    (17, "ALTER EXCEPTION"),
    (18, "DROP EXCEPTION"),
    (19, "CREATE VIEW"),
    (20, "ALTER VIEW"),
    (21, "DROP VIEW"),
    (22, "CREATE DOMAIN"),
    (23, "ALTER DOMAIN"),
    (24, "DROP DOMAIN"),
    (25, "CREATE ROLE"),
    (26, "ALTER ROLE"),
    (27, "DROP ROLE"),
    (28, "CREATE INDEX"),
    (29, "ALTER INDEX"),
    (30, "DROP INDEX"),
    (31, "CREATE SEQUENCE"),
    (32, "ALTER SEQUENCE"),
    (33, "DROP SEQUENCE"),
    (34, "CREATE USER"),
    (35, "ALTER USER"),
    (36, "DROP USER"),
    (37, "CREATE COLLATION"),
    (38, "DROP COLLATION"),
    (39, "ALTER CHARACTER SET"),
    (40, "CREATE PACKAGE"),
    (41, "ALTER PACKAGE"),
    (42, "DROP PACKAGE"),
    (43, "CREATE PACKAGE BODY"),
    (44, "DROP PACKAGE BODY"),
    (45, "CREATE MAPPING"),
    (46, "ALTER MAPPING"),
    (47, "DROP MAPPING"),
];

/// Decodes Firebird `RDB$TRIGGER_TYPE` into `(timing, event)`.
pub fn decode_trigger_type(trigger_type: i64) -> (String, String) {
    // Database triggers (8192..8196)
    match trigger_type {
        8192 => return ("ON".into(), "CONNECT".into()),
        8193 => return ("ON".into(), "DISCONNECT".into()),
        8194 => return ("ON".into(), "TRANSACTION START".into()),
        8195 => return ("ON".into(), "TRANSACTION COMMIT".into()),
        8196 => return ("ON".into(), "TRANSACTION ROLLBACK".into()),
        _ => {}
    }
    // DDL triggers have bit 14 set (16384); bit 0 is AFTER, and each event
    // has its own bit (read from a Firebird 5 server, see DDL_EVENTS).
    if (trigger_type & 0x4000) != 0 {
        let timing = if (trigger_type & 1) == 0 {
            "BEFORE"
        } else {
            "AFTER"
        };
        let set: Vec<&str> = DDL_EVENTS
            .iter()
            .filter(|(bit, _)| (trigger_type >> bit) & 1 == 1)
            .map(|(_, event)| *event)
            .collect();
        let event = if set.is_empty() || set.len() == DDL_EVENTS.len() {
            "ANY DDL STATEMENT".to_string()
        } else {
            set.join(" OR ")
        };
        return (timing.into(), event);
    }
    // Classic DML triggers:
    // Bit 0 (val & 1): 1 = BEFORE, 0 = AFTER
    // Slots 1..3 (2-bit groups): 1=INSERT, 2=UPDATE, 3=DELETE
    let timing = if (trigger_type & 1) == 1 {
        "BEFORE"
    } else {
        "AFTER"
    };
    let mut events = Vec::new();
    let code = (trigger_type + 1) >> 1;
    for shift in [0, 2, 4] {
        let slot = (code >> shift) & 3;
        match slot {
            1 => events.push("INSERT"),
            2 => events.push("UPDATE"),
            3 => events.push("DELETE"),
            _ => {}
        }
    }
    if events.is_empty() {
        events.push("DML");
    }
    (timing.into(), events.join(" OR "))
}

/// Strips a leading `DEFAULT ` keyword from `RDB$DEFAULT_SOURCE`.
pub(crate) fn clean_default(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let trimmed = raw.trim();
    let stripped = if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("DEFAULT") {
        trimmed[7..].trim()
    } else {
        trimmed
    };
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_string())
    }
}

/// Detects columns populated by a legacy `BEFORE INSERT` trigger using
/// `GEN_ID(...)` or `NEXT VALUE FOR ...` (Phase 3 designer hint).
async fn legacy_autoincrement_columns(
    backend: &dyn DatabaseBackend,
    table: &str,
) -> HashSet<String> {
    let sql = format!(
        "SELECT RDB$TRIGGER_SOURCE FROM RDB$TRIGGERS \
         WHERE TRIM(RDB$RELATION_NAME) = {} \
           AND COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
           AND COALESCE(RDB$TRIGGER_INACTIVE, 0) = 0 \
           AND MOD(RDB$TRIGGER_TYPE, 2) = 1",
        literal(table)
    );
    let mut cols = HashSet::new();
    let Ok(rows) = fetch_rows(backend, &sql).await else {
        return cols;
    };
    let re = regex::Regex::new(
        r#"(?i)NEW\.([A-Z0-9_$]+|"[^"]+")\s*=\s*(?:GEN_ID\s*\(|NEXT\s+VALUE\s+FOR\s+)"#,
    )
    .ok();
    let Some(re) = re else {
        return cols;
    };
    for row in rows {
        let src = text(&row, 0);
        for cap in re.captures_iter(&src) {
            if let Some(m) = cap.get(1) {
                let col = m.as_str().trim_matches('"').to_string();
                cols.insert(col.to_ascii_uppercase());
            }
        }
    }
    cols
}

async fn constraint_columns(
    backend: &dyn DatabaseBackend,
    table: &str,
    constraint_type: &str,
) -> Result<Vec<String>, PyroError> {
    let sql = format!(
        "SELECT TRIM(s.RDB$FIELD_NAME) \
         FROM RDB$RELATION_CONSTRAINTS rc \
         JOIN RDB$INDEX_SEGMENTS s ON s.RDB$INDEX_NAME = rc.RDB$INDEX_NAME \
         WHERE TRIM(rc.RDB$RELATION_NAME) = {} \
           AND TRIM(rc.RDB$CONSTRAINT_TYPE) = {} \
         ORDER BY s.RDB$FIELD_POSITION",
        literal(table),
        literal(constraint_type)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|r| text(r, 0))
        .filter(|s| !s.is_empty())
        .collect())
}

async fn table_columns(
    backend: &dyn DatabaseBackend,
    table: &str,
) -> Result<Vec<ColumnMetadata>, PyroError> {
    let pk_cols: HashSet<String> = constraint_columns(backend, table, "PRIMARY KEY")
        .await?
        .into_iter()
        .collect();
    let uni_cols: HashSet<String> = constraint_columns(backend, table, "UNIQUE")
        .await?
        .into_iter()
        .collect();
    let legacy_auto = legacy_autoincrement_columns(backend, table).await;

    let sql = format!(
        "SELECT TRIM(rf.RDB$FIELD_NAME), \
                rf.RDB$FIELD_POSITION, \
                f.RDB$FIELD_TYPE, \
                COALESCE(f.RDB$FIELD_SUB_TYPE, 0), \
                COALESCE(f.RDB$FIELD_LENGTH, 0), \
                f.RDB$CHARACTER_LENGTH, \
                f.RDB$FIELD_PRECISION, \
                COALESCE(f.RDB$FIELD_SCALE, 0), \
                COALESCE(rf.RDB$NULL_FLAG, f.RDB$NULL_FLAG, 0), \
                COALESCE(rf.RDB$DEFAULT_SOURCE, f.RDB$DEFAULT_SOURCE), \
                rf.RDB$IDENTITY_TYPE, \
                f.RDB$COMPUTED_SOURCE, \
                TRIM(cs.RDB$CHARACTER_SET_NAME), \
                TRIM(col.RDB$COLLATION_NAME), \
                rf.RDB$DESCRIPTION, \
                TRIM(rf.RDB$FIELD_SOURCE), \
                COALESCE(f.RDB$DIMENSIONS, 0) \
         FROM RDB$RELATION_FIELDS rf \
         JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = rf.RDB$FIELD_SOURCE \
         LEFT JOIN RDB$CHARACTER_SETS cs ON cs.RDB$CHARACTER_SET_ID = f.RDB$CHARACTER_SET_ID \
         LEFT JOIN RDB$COLLATIONS col ON col.RDB$CHARACTER_SET_ID = f.RDB$CHARACTER_SET_ID \
              AND col.RDB$COLLATION_ID = COALESCE(rf.RDB$COLLATION_ID, f.RDB$COLLATION_ID, 0) \
         WHERE TRIM(rf.RDB$RELATION_NAME) = {} \
         ORDER BY rf.RDB$FIELD_POSITION",
        literal(table)
    );
    let rows = fetch_rows(backend, &sql).await?;
    Ok(rows
        .iter()
        .enumerate()
        .map(|(idx, r)| {
            let name = text(r, 0);
            let pos = optional_integer(r, 1)
                .map(|p| (p + 1) as i32)
                .unwrap_or((idx + 1) as i32);
            let field_type = integer(r, 2);
            let sub_type = integer(r, 3);
            let field_length = integer(r, 4);
            let char_length = optional_integer(r, 5);
            let precision = optional_integer(r, 6);
            let scale = integer(r, 7);
            let null_flag = integer(r, 8);
            let default_val = clean_default(optional_text(r, 9));
            let identity_type = optional_integer(r, 10);
            let computed_source = optional_text(r, 11);
            let charset = optional_text(r, 12);
            let collation = optional_text(r, 13);
            let comment = text(r, 14);
            let domain = text(r, 15);
            let dimensions = integer(r, 16);

            let column_type = format_firebird_type(
                field_type,
                sub_type,
                field_length,
                char_length,
                precision,
                scale,
                charset.as_deref(),
                dimensions,
            );
            let data_type = column_type
                .split('(')
                .next()
                .unwrap_or(&column_type)
                .trim()
                .to_string();

            let column_key = if pk_cols.contains(&name) {
                "PRI".to_string()
            } else if uni_cols.contains(&name) {
                "UNI".to_string()
            } else {
                String::new()
            };

            let mut extras = Vec::new();
            if identity_type.is_some() {
                extras.push("auto_increment".to_string());
            } else if legacy_auto.contains(&name.to_ascii_uppercase()) {
                extras.push("auto_increment (trigger)".to_string());
            }
            if let Some(comp) = computed_source {
                extras.push(format!("COMPUTED BY {comp}"));
            }
            if !domain.is_empty() && !domain.starts_with("RDB$") {
                extras.push(format!("DOMAIN {domain}"));
            }

            ColumnMetadata {
                name,
                ordinal_position: pos,
                column_default: default_val,
                is_nullable: null_flag == 0,
                data_type,
                column_type,
                column_key,
                extra: extras.join(" "),
                comment,
                collation,
                character_set: charset,
            }
        })
        .collect())
}

async fn browse_select_list(
    backend: &dyn DatabaseBackend,
    table: &str,
) -> Result<String, PyroError> {
    let sql = format!(
        "SELECT TRIM(rf.RDB$FIELD_NAME), \
                f.RDB$FIELD_TYPE, \
                COALESCE(f.RDB$FIELD_SUB_TYPE, 0), \
                COALESCE(f.RDB$FIELD_LENGTH, 0), \
                TRIM(cs.RDB$CHARACTER_SET_NAME) \
         FROM RDB$RELATION_FIELDS rf \
         JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = rf.RDB$FIELD_SOURCE \
         LEFT JOIN RDB$CHARACTER_SETS cs ON cs.RDB$CHARACTER_SET_ID = f.RDB$CHARACTER_SET_ID \
         WHERE TRIM(rf.RDB$RELATION_NAME) = {} \
         ORDER BY rf.RDB$FIELD_POSITION",
        literal(table)
    );
    let rows = fetch_rows(backend, &sql).await?;
    if rows.is_empty() {
        return Ok("*".to_string());
    }

    let needs_rewrite = rows.iter().any(|r| {
        let ftype = integer(r, 1);
        let subtype = integer(r, 2);
        let charset = optional_text(r, 4);
        let is_legacy_none = matches!(ftype, 14 | 37)
            && charset
                .as_deref()
                .is_none_or(|c| c.eq_ignore_ascii_case("NONE"));
        let is_special_blob = ftype == 261 && subtype != 0 && subtype != 1;
        is_legacy_none || is_special_blob
    });

    if !needs_rewrite {
        return Ok("*".to_string());
    }

    Ok(rows
        .iter()
        .map(|r| {
            let name = text(r, 0);
            let qname = FIREBIRD_DIALECT.quote_name(&name);
            let ftype = integer(r, 1);
            let subtype = integer(r, 2);
            let byte_len = integer(r, 3).max(1);
            let charset = optional_text(r, 4);
            let is_legacy_none = matches!(ftype, 14 | 37)
                && charset
                    .as_deref()
                    .is_none_or(|c| c.eq_ignore_ascii_case("NONE"));
            if is_legacy_none {
                let alias = FIREBIRD_DIALECT.quote_name(&format!("{LEGACY_COLUMN_PREFIX}{name}"));
                format!("CAST({qname} AS VARCHAR({byte_len}) CHARACTER SET OCTETS) AS {alias}")
            } else if ftype == 261 && subtype != 0 && subtype != 1 {
                format!("CAST({qname} AS BLOB SUB_TYPE BINARY) AS {qname}")
            } else {
                qname
            }
        })
        .collect::<Vec<_>>()
        .join(", "))
}

async fn completion_schema(
    backend: &dyn DatabaseBackend,
) -> Result<HashMap<String, Vec<String>>, PyroError> {
    let sql = "SELECT TRIM(rf.RDB$RELATION_NAME), TRIM(rf.RDB$FIELD_NAME) \
         FROM RDB$RELATION_FIELDS rf \
         JOIN RDB$RELATIONS r ON r.RDB$RELATION_NAME = rf.RDB$RELATION_NAME \
         WHERE COALESCE(r.RDB$SYSTEM_FLAG, 0) = 0 \
         ORDER BY rf.RDB$RELATION_NAME, rf.RDB$FIELD_POSITION";
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for row in fetch_rows(backend, sql).await? {
        let rel = text(&row, 0);
        let col = text(&row, 1);
        if !rel.is_empty() && !col.is_empty() {
            map.entry(rel).or_default().push(col);
        }
    }
    Ok(map)
}

async fn list_indexes(
    backend: &dyn DatabaseBackend,
    table: &str,
) -> Result<Vec<IndexMetadata>, PyroError> {
    // Detect Firebird 5's partial-index catalog field explicitly. Do not
    // interpret arbitrary catalog/query failures as an older server version.
    let has_condition_source =
        catalog_field_exists(backend, "RDB$INDICES", "RDB$CONDITION_SOURCE").await?;
    let condition_expression = if has_condition_source {
        "i.RDB$CONDITION_SOURCE"
    } else {
        "CAST(NULL AS VARCHAR(1))"
    };
    let sql = format!(
        "SELECT TRIM(i.RDB$INDEX_NAME), \
                COALESCE(i.RDB$UNIQUE_FLAG, 0), \
                COALESCE(i.RDB$INDEX_TYPE, 0), \
                COALESCE(i.RDB$INDEX_INACTIVE, 0), \
                TRIM(rc.RDB$CONSTRAINT_TYPE), \
                s.RDB$FIELD_POSITION, \
                TRIM(s.RDB$FIELD_NAME), \
                i.RDB$EXPRESSION_SOURCE, \
                {condition_expression} \
         FROM RDB$INDICES i \
         LEFT JOIN RDB$RELATION_CONSTRAINTS rc ON rc.RDB$INDEX_NAME = i.RDB$INDEX_NAME \
         LEFT JOIN RDB$INDEX_SEGMENTS s ON s.RDB$INDEX_NAME = i.RDB$INDEX_NAME \
         WHERE TRIM(i.RDB$RELATION_NAME) = {} \
           AND COALESCE(i.RDB$SYSTEM_FLAG, 0) = 0 \
         ORDER BY i.RDB$INDEX_NAME, s.RDB$FIELD_POSITION",
        literal(table)
    );
    let rows = fetch_rows(backend, &sql).await?;

    let mut indexes: Vec<IndexMetadata> = Vec::new();
    for r in rows {
        let name = text(&r, 0);
        if name.is_empty() {
            continue;
        }
        let is_unique = integer(&r, 1) == 1;
        let is_desc = integer(&r, 2) == 1;
        let is_inactive = integer(&r, 3) == 1;
        let constraint_type = text(&r, 4);
        let is_primary = constraint_type == "PRIMARY KEY";
        let pos = optional_integer(&r, 5).map(|p| (p + 1) as u32).unwrap_or(1);
        let seg_col = optional_text(&r, 6);
        let expr = optional_text(&r, 7);
        let condition = optional_text(&r, 8);

        let col_name = seg_col.or(expr).unwrap_or_default();
        let col = IndexColumn {
            seq_in_index: pos,
            column_name: col_name,
            sub_part: None,
            collation: Some(if is_desc { "D".into() } else { "A".into() }),
        };

        let mut notes = Vec::new();
        if is_inactive {
            notes.push("INACTIVE".to_string());
        }
        if let Some(cond) = condition {
            notes.push(format!("WHERE {cond}"));
        }
        let comment = (!notes.is_empty()).then(|| notes.join(" · "));

        let index_type = if is_desc { "BTREE DESC" } else { "BTREE" }.to_string();

        match indexes.iter_mut().find(|ix| ix.key_name == name) {
            Some(ix) => {
                if !col.column_name.is_empty() {
                    ix.columns.push(col);
                }
            }
            None => indexes.push(IndexMetadata {
                key_name: name,
                is_primary,
                is_unique: is_unique || is_primary,
                index_type,
                columns: if col.column_name.is_empty() {
                    vec![]
                } else {
                    vec![col]
                },
                comment,
            }),
        }
    }
    Ok(indexes)
}

async fn list_triggers(
    backend: &dyn DatabaseBackend,
    table: Option<&str>,
) -> Result<Vec<TriggerMetadata>, PyroError> {
    let table_filter = table
        .map(|t| format!(" AND TRIM(RDB$RELATION_NAME) = {}", literal(t)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT TRIM(RDB$TRIGGER_NAME), TRIM(RDB$RELATION_NAME), RDB$TRIGGER_TYPE, \
                COALESCE(RDB$TRIGGER_INACTIVE, 0) \
         FROM RDB$TRIGGERS \
         WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0{table_filter} \
         ORDER BY RDB$RELATION_NAME, RDB$TRIGGER_NAME"
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|r| {
            let (timing, event) = decode_trigger_type(integer(r, 2));
            TriggerMetadata {
                name: text(r, 0),
                table_name: text(r, 1),
                timing,
                event,
                definer: None,
                created: None,
            }
        })
        .collect())
}

async fn trigger_definition(
    backend: &dyn DatabaseBackend,
    name: &str,
) -> Result<TriggerDetail, PyroError> {
    let sql = format!(
        "SELECT TRIM(RDB$TRIGGER_NAME), TRIM(RDB$RELATION_NAME), RDB$TRIGGER_TYPE, \
                COALESCE(RDB$TRIGGER_INACTIVE, 0), COALESCE(RDB$TRIGGER_SEQUENCE, 0), \
                RDB$TRIGGER_SOURCE, RDB$SQL_SECURITY, TRIM(RDB$ENGINE_NAME), \
                TRIM(RDB$ENTRYPOINT) \
         FROM RDB$TRIGGERS \
         WHERE TRIM(RDB$TRIGGER_NAME) = {}",
        literal(name)
    );
    let rows = fetch_rows(backend, &sql).await?;
    let r = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!("common.db_trigger___1", name = name))
    })?;
    let trig_name = text(r, 0);
    let rel_name = text(r, 1);
    let (timing, event) = decode_trigger_type(integer(r, 2));
    let active = if integer(r, 3) == 0 {
        "ACTIVE"
    } else {
        "INACTIVE"
    };
    let seq = integer(r, 4);
    let source = text(r, 5);
    let q_trig = FIREBIRD_DIALECT.quote_name(&trig_name);
    // ALTER keeps a trigger's SQL SECURITY when the clause is left out, but
    // the script shows it so that it reads as the whole definition.
    let security = match r.get(6) {
        Some(Value::Bool(true)) => "\nSQL SECURITY DEFINER",
        Some(Value::Bool(false)) => "\nSQL SECURITY INVOKER",
        _ => "",
    };
    let header = if rel_name.is_empty() {
        format!(
            "CREATE OR ALTER TRIGGER {q_trig}\n{active} {timing} {event} POSITION {seq}{security}"
        )
    } else {
        let q_rel = FIREBIRD_DIALECT.quote_name(&rel_name);
        format!("CREATE OR ALTER TRIGGER {q_trig} FOR {q_rel}\n{active} {timing} {event} POSITION {seq}{security}")
    };
    let body = match optional_text(r, 7) {
        // UDR trigger: no PSQL body, only the external entry point.
        Some(engine) => format!(
            "EXTERNAL NAME {} ENGINE {}",
            literal(&text(r, 8)),
            FIREBIRD_DIALECT.quote_name(&engine)
        ),
        None => source,
    };
    let ddl = format!("SET TERM ^ ;\n{header}\n{body}^\nSET TERM ; ^");
    Ok(TriggerDetail {
        name: trig_name,
        table_name: rel_name,
        timing,
        event,
        ddl,
    })
}

/// Firebird stores the default action (NO ACTION) as `RESTRICT`, a keyword
/// it does not accept back in DDL.
fn fk_rule(rule: Option<String>) -> String {
    match rule {
        Some(r) if !r.eq_ignore_ascii_case("RESTRICT") => r,
        _ => "NO ACTION".into(),
    }
}

pub(crate) async fn foreign_keys(
    backend: &dyn DatabaseBackend,
) -> Result<HashMap<String, Vec<ForeignKeyMetadata>>, PyroError> {
    let sql = "SELECT TRIM(rc.RDB$CONSTRAINT_NAME), \
                TRIM(rc.RDB$RELATION_NAME), \
                TRIM(s.RDB$FIELD_NAME), \
                TRIM(rc2.RDB$RELATION_NAME), \
                TRIM(s2.RDB$FIELD_NAME), \
                TRIM(refc.RDB$UPDATE_RULE), \
                TRIM(refc.RDB$DELETE_RULE) \
         FROM RDB$RELATION_CONSTRAINTS rc \
         JOIN RDB$REF_CONSTRAINTS refc ON refc.RDB$CONSTRAINT_NAME = rc.RDB$CONSTRAINT_NAME \
         JOIN RDB$RELATION_CONSTRAINTS rc2 ON rc2.RDB$CONSTRAINT_NAME = refc.RDB$CONST_NAME_UQ \
         JOIN RDB$INDEX_SEGMENTS s ON s.RDB$INDEX_NAME = rc.RDB$INDEX_NAME \
         JOIN RDB$INDEX_SEGMENTS s2 ON s2.RDB$INDEX_NAME = rc2.RDB$INDEX_NAME \
              AND s2.RDB$FIELD_POSITION = s.RDB$FIELD_POSITION \
         WHERE TRIM(rc.RDB$CONSTRAINT_TYPE) = 'FOREIGN KEY' \
         ORDER BY rc.RDB$RELATION_NAME, rc.RDB$CONSTRAINT_NAME, s.RDB$FIELD_POSITION";
    let mut keys: HashMap<String, Vec<ForeignKeyMetadata>> = HashMap::new();
    for r in fetch_rows(backend, sql).await? {
        keys.entry(text(&r, 1))
            .or_default()
            .push(ForeignKeyMetadata {
                name: text(&r, 0),
                column_name: text(&r, 2),
                referenced_table: text(&r, 3),
                referenced_column: text(&r, 4),
                update_rule: fk_rule(optional_text(&r, 5)),
                delete_rule: fk_rule(optional_text(&r, 6)),
                referenced_schema: None,
            });
    }
    Ok(keys)
}

/// Text of the table's CHECK constraints (`CHECK (ACTIVE IN (0, 1))`).
pub(crate) async fn check_sources(
    backend: &dyn DatabaseBackend,
    table: &str,
) -> Result<Vec<String>, PyroError> {
    let sql = format!(
        "SELECT t.RDB$TRIGGER_SOURCE \
         FROM RDB$RELATION_CONSTRAINTS rc \
         JOIN RDB$CHECK_CONSTRAINTS cc ON cc.RDB$CONSTRAINT_NAME = rc.RDB$CONSTRAINT_NAME \
         JOIN RDB$TRIGGERS t ON t.RDB$TRIGGER_NAME = cc.RDB$TRIGGER_NAME \
         WHERE TRIM(rc.RDB$RELATION_NAME) = {} \
           AND TRIM(rc.RDB$CONSTRAINT_TYPE) = 'CHECK' \
           AND t.RDB$TRIGGER_TYPE = 1",
        literal(table)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|r| text(r, 0))
        .collect())
}

/// Generates a clean `CREATE TABLE` DDL statement from `RDB$` catalog tables.
/// Reused by `table_storage`, `duplicate_table`, and Phase 5 logical dump.
pub async fn build_table_ddl(
    backend: &dyn DatabaseBackend,
    table: &str,
    include_foreign_keys: bool,
) -> Result<String, PyroError> {
    let q_table = FIREBIRD_DIALECT.quote_name(table);

    // Check if it is a view first.
    let rel_rows = fetch_rows(
        backend,
        &format!(
            "SELECT RDB$VIEW_SOURCE, RDB$DESCRIPTION FROM RDB$RELATIONS \
             WHERE TRIM(RDB$RELATION_NAME) = {}",
            literal(table)
        ),
    )
    .await?;
    if let Some(rel) = rel_rows.first() {
        if let Some(view_src) = optional_text(rel, 0) {
            return Ok(format!("CREATE OR ALTER VIEW {q_table} AS\n{view_src};"));
        }
    }
    let table_comment = rel_rows.first().and_then(|r| optional_text(r, 1));

    // Columns
    let col_rows = fetch_rows(
        backend,
        &format!(
            "SELECT TRIM(rf.RDB$FIELD_NAME), \
                    f.RDB$FIELD_TYPE, \
                    COALESCE(f.RDB$FIELD_SUB_TYPE, 0), \
                    COALESCE(f.RDB$FIELD_LENGTH, 0), \
                    f.RDB$CHARACTER_LENGTH, \
                    f.RDB$FIELD_PRECISION, \
                    COALESCE(f.RDB$FIELD_SCALE, 0), \
                    COALESCE(rf.RDB$NULL_FLAG, f.RDB$NULL_FLAG, 0), \
                    COALESCE(rf.RDB$DEFAULT_SOURCE, f.RDB$DEFAULT_SOURCE), \
                    rf.RDB$IDENTITY_TYPE, \
                    f.RDB$COMPUTED_SOURCE, \
                    TRIM(cs.RDB$CHARACTER_SET_NAME), \
                    rf.RDB$DESCRIPTION, \
                    TRIM(rf.RDB$FIELD_SOURCE), \
                    COALESCE(f.RDB$DIMENSIONS, 0) \
             FROM RDB$RELATION_FIELDS rf \
             JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = rf.RDB$FIELD_SOURCE \
             LEFT JOIN RDB$CHARACTER_SETS cs ON cs.RDB$CHARACTER_SET_ID = f.RDB$CHARACTER_SET_ID \
             WHERE TRIM(rf.RDB$RELATION_NAME) = {} \
             ORDER BY rf.RDB$FIELD_POSITION",
            literal(table)
        ),
    )
    .await?;

    let mut defs: Vec<String> = Vec::new();
    let mut col_comments: Vec<(String, String)> = Vec::new();

    for r in &col_rows {
        let name = text(r, 0);
        let q_col = FIREBIRD_DIALECT.quote_name(&name);
        let computed = optional_text(r, 10);
        let domain = text(r, 13);
        if let Some(comment) = optional_text(r, 12) {
            col_comments.push((name.clone(), comment));
        }

        if let Some(comp) = computed {
            defs.push(format!("  {q_col} COMPUTED BY {comp}"));
            continue;
        }

        let mut line = format!("  {q_col} ");
        if !domain.is_empty() && !domain.starts_with("RDB$") {
            line.push_str(&FIREBIRD_DIALECT.quote_name(&domain));
        } else {
            let ty = format_firebird_type(
                integer(r, 1),
                integer(r, 2),
                integer(r, 3),
                optional_integer(r, 4),
                optional_integer(r, 5),
                integer(r, 6),
                optional_text(r, 11).as_deref(),
                integer(r, 14),
            );
            line.push_str(&ty);
        }

        if let Some(id_type) = optional_integer(r, 9) {
            if id_type == 0 {
                line.push_str(" GENERATED ALWAYS AS IDENTITY");
            } else {
                line.push_str(" GENERATED BY DEFAULT AS IDENTITY");
            }
        } else if let Some(def) = clean_default(optional_text(r, 8)) {
            line.push_str(&format!(" DEFAULT {def}"));
        }

        if integer(r, 7) != 0 {
            line.push_str(" NOT NULL");
        }
        defs.push(line);
    }

    // Primary Key
    let pk_rows = fetch_rows(
        backend,
        &format!(
            "SELECT TRIM(rc.RDB$CONSTRAINT_NAME), TRIM(s.RDB$FIELD_NAME) \
             FROM RDB$RELATION_CONSTRAINTS rc \
             JOIN RDB$INDEX_SEGMENTS s ON s.RDB$INDEX_NAME = rc.RDB$INDEX_NAME \
             WHERE TRIM(rc.RDB$RELATION_NAME) = {} \
               AND TRIM(rc.RDB$CONSTRAINT_TYPE) = 'PRIMARY KEY' \
             ORDER BY s.RDB$FIELD_POSITION",
            literal(table)
        ),
    )
    .await?;
    if !pk_rows.is_empty() {
        let cname = text(&pk_rows[0], 0);
        let cols: Vec<String> = pk_rows
            .iter()
            .map(|r| FIREBIRD_DIALECT.quote_name(&text(r, 1)))
            .collect();
        if cname.starts_with("INTEG_") {
            defs.push(format!("  PRIMARY KEY ({})", cols.join(", ")));
        } else {
            defs.push(format!(
                "  CONSTRAINT {} PRIMARY KEY ({})",
                FIREBIRD_DIALECT.quote_name(&cname),
                cols.join(", ")
            ));
        }
    }

    // Unique constraints
    let uk_rows = fetch_rows(
        backend,
        &format!(
            "SELECT TRIM(rc.RDB$CONSTRAINT_NAME), TRIM(s.RDB$FIELD_NAME) \
             FROM RDB$RELATION_CONSTRAINTS rc \
             JOIN RDB$INDEX_SEGMENTS s ON s.RDB$INDEX_NAME = rc.RDB$INDEX_NAME \
             WHERE TRIM(rc.RDB$RELATION_NAME) = {} \
               AND TRIM(rc.RDB$CONSTRAINT_TYPE) = 'UNIQUE' \
             ORDER BY rc.RDB$CONSTRAINT_NAME, s.RDB$FIELD_POSITION",
            literal(table)
        ),
    )
    .await?;
    let mut uks: Vec<(String, Vec<String>)> = Vec::new();
    for r in uk_rows {
        let cname = text(&r, 0);
        let col = FIREBIRD_DIALECT.quote_name(&text(&r, 1));
        match uks.iter_mut().find(|(n, _)| n == &cname) {
            Some((_, cols)) => cols.push(col),
            None => uks.push((cname, vec![col])),
        }
    }
    for (cname, cols) in uks {
        if cname.starts_with("INTEG_") {
            defs.push(format!("  UNIQUE ({})", cols.join(", ")));
        } else {
            defs.push(format!(
                "  CONSTRAINT {} UNIQUE ({})",
                FIREBIRD_DIALECT.quote_name(&cname),
                cols.join(", ")
            ));
        }
    }

    // Check constraints
    let chk_rows = fetch_rows(
        backend,
        &format!(
            "SELECT TRIM(rc.RDB$CONSTRAINT_NAME), t.RDB$TRIGGER_SOURCE \
             FROM RDB$RELATION_CONSTRAINTS rc \
             JOIN RDB$CHECK_CONSTRAINTS cc ON cc.RDB$CONSTRAINT_NAME = rc.RDB$CONSTRAINT_NAME \
             JOIN RDB$TRIGGERS t ON t.RDB$TRIGGER_NAME = cc.RDB$TRIGGER_NAME \
             WHERE TRIM(rc.RDB$RELATION_NAME) = {} \
               AND TRIM(rc.RDB$CONSTRAINT_TYPE) = 'CHECK' \
               AND t.RDB$TRIGGER_TYPE = 1 \
             ORDER BY rc.RDB$CONSTRAINT_NAME",
            literal(table)
        ),
    )
    .await?;
    let mut seen_chk = HashSet::new();
    for r in chk_rows {
        let cname = text(&r, 0);
        if !seen_chk.insert(cname.clone()) {
            continue;
        }
        let src = text(&r, 1);
        if !src.is_empty() {
            if cname.starts_with("INTEG_") {
                defs.push(format!("  {src}"));
            } else {
                defs.push(format!(
                    "  CONSTRAINT {} {src}",
                    FIREBIRD_DIALECT.quote_name(&cname)
                ));
            }
        }
    }

    // Foreign keys (optional; dump emits them separately after data)
    if include_foreign_keys {
        let all_fks = foreign_keys(backend).await?;
        if let Some(table_fks) = all_fks.get(table) {
            let mut grouped: Vec<(String, Vec<String>, String, Vec<String>, String, String)> =
                Vec::new();
            for fk in table_fks {
                match grouped.iter_mut().find(|g| g.0 == fk.name) {
                    Some(g) => {
                        g.1.push(FIREBIRD_DIALECT.quote_name(&fk.column_name));
                        g.3.push(FIREBIRD_DIALECT.quote_name(&fk.referenced_column));
                    }
                    None => grouped.push((
                        fk.name.clone(),
                        vec![FIREBIRD_DIALECT.quote_name(&fk.column_name)],
                        fk.referenced_table.clone(),
                        vec![FIREBIRD_DIALECT.quote_name(&fk.referenced_column)],
                        fk.update_rule.clone(),
                        fk.delete_rule.clone(),
                    )),
                }
            }
            for (cname, cols, ref_tbl, ref_cols, upd, del) in grouped {
                let mut fk_line = if cname.starts_with("INTEG_") {
                    format!(
                        "  FOREIGN KEY ({}) REFERENCES {} ({})",
                        cols.join(", "),
                        FIREBIRD_DIALECT.quote_name(&ref_tbl),
                        ref_cols.join(", ")
                    )
                } else {
                    format!(
                        "  CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
                        FIREBIRD_DIALECT.quote_name(&cname),
                        cols.join(", "),
                        FIREBIRD_DIALECT.quote_name(&ref_tbl),
                        ref_cols.join(", ")
                    )
                };
                if upd != "RESTRICT" && upd != "NO ACTION" && !upd.is_empty() {
                    fk_line.push_str(&format!(" ON UPDATE {upd}"));
                }
                if del != "RESTRICT" && del != "NO ACTION" && !del.is_empty() {
                    fk_line.push_str(&format!(" ON DELETE {del}"));
                }
                defs.push(fk_line);
            }
        }
    }

    let mut out = format!("CREATE TABLE {q_table} (\n{}\n);", defs.join(",\n"));
    if let Some(comment) = table_comment {
        out.push_str(&format!(
            "\nCOMMENT ON TABLE {q_table} IS {};",
            literal(&comment)
        ));
    }
    for (col, comment) in col_comments {
        out.push_str(&format!(
            "\nCOMMENT ON COLUMN {q_table}.{} IS {};",
            FIREBIRD_DIALECT.quote_name(&col),
            literal(&comment)
        ));
    }
    Ok(out)
}

impl SchemaIntrospector for FirebirdIntrospector {
    fn list_databases<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
    ) -> IntrospectFuture<'a, Vec<DatabaseSchema>> {
        async move {
            let rows = fetch_rows(
                backend,
                "SELECT TRIM(MON$DATABASE_NAME), \
                 (SELECT COUNT(*) FROM RDB$RELATIONS \
                  WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0) \
                 FROM MON$DATABASE",
            )
            .await?;
            let row = rows.first();
            let raw_name = row.map(|r| text(r, 0)).unwrap_or_default();
            let count = row.map(|r| integer(r, 1)).unwrap_or(0).max(0) as usize;
            Ok(vec![DatabaseSchema {
                name: display_database_name(&raw_name),
                tables_count: count,
            }])
        }
        .boxed()
    }

    fn list_tables<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
    ) -> IntrospectFuture<'a, Vec<TableMetadata>> {
        async move {
            let rows = fetch_rows(
                backend,
                "SELECT TRIM(RDB$RELATION_NAME), \
                 CASE WHEN RDB$VIEW_BLR IS NOT NULL THEN 'VIEW' ELSE 'BASE TABLE' END, \
                 RDB$DESCRIPTION \
                 FROM RDB$RELATIONS \
                 WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
                 ORDER BY RDB$RELATION_NAME",
            )
            .await?;
            Ok(rows
                .iter()
                .map(|r| TableMetadata {
                    name: text(r, 0),
                    table_type: text(r, 1),
                    engine: None,
                    rows_count: None,
                    data_length: None,
                    collation: None,
                    comment: optional_text(r, 2),
                })
                .collect())
        }
        .boxed()
    }

    fn table_columns<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, Vec<ColumnMetadata>> {
        table_columns(backend, table).boxed()
    }

    fn primary_key<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, PrimaryKey> {
        async move {
            Ok(PrimaryKey {
                columns: constraint_columns(backend, table, "PRIMARY KEY").await?,
            })
        }
        .boxed()
    }

    fn completion_schema<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
    ) -> IntrospectFuture<'a, HashMap<String, Vec<String>>> {
        completion_schema(backend).boxed()
    }

    fn list_indexes<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, Vec<IndexMetadata>> {
        list_indexes(backend, table).boxed()
    }

    fn list_triggers<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        table: Option<&'a str>,
    ) -> IntrospectFuture<'a, Vec<TriggerMetadata>> {
        list_triggers(backend, table).boxed()
    }

    fn trigger_definition<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        name: &'a str,
        _table: Option<&'a str>,
    ) -> IntrospectFuture<'a, TriggerDetail> {
        trigger_definition(backend, name).boxed()
    }

    fn foreign_keys<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
    ) -> IntrospectFuture<'a, HashMap<String, Vec<ForeignKeyMetadata>>> {
        foreign_keys(backend).boxed()
    }

    fn table_storage<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, TableStorage> {
        let database = database.to_string();
        let table_owned = table.to_string();
        async move {
            let ddl = build_table_ddl(backend, &table_owned, true).await?;
            let comment = fetch_rows(
                backend,
                &format!(
                    "SELECT RDB$DESCRIPTION FROM RDB$RELATIONS WHERE TRIM(RDB$RELATION_NAME) = {}",
                    literal(&table_owned)
                ),
            )
            .await
            .ok()
            .and_then(|rows| rows.first().and_then(|r| optional_text(r, 0)));

            Ok(TableStorage {
                statistics: TableExtendedStats {
                    table_name: table_owned,
                    database_name: database,
                    engine: "Firebird".into(),
                    row_format: None,
                    table_rows: 0,
                    avg_row_length: 0,
                    data_length: 0,
                    index_length: 0,
                    data_free: 0,
                    auto_increment: None,
                    create_time: None,
                    update_time: None,
                    check_time: None,
                    collation: None,
                    comment,
                },
                ddl,
            })
        }
        .boxed()
    }

    fn browse_select_list<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, String> {
        browse_select_list(backend, table).boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_all_firebird_field_types() {
        assert_eq!(
            format_firebird_type(7, 0, 2, None, None, 0, None, 0),
            "SMALLINT"
        );
        assert_eq!(
            format_firebird_type(8, 0, 4, None, None, 0, None, 0),
            "INTEGER"
        );
        assert_eq!(
            format_firebird_type(16, 0, 8, None, None, 0, None, 0),
            "BIGINT"
        );
        assert_eq!(
            format_firebird_type(26, 0, 16, None, None, 0, None, 0),
            "INT128"
        );
        assert_eq!(
            format_firebird_type(16, 1, 8, None, Some(18), -4, None, 0),
            "NUMERIC(18,4)"
        );
        assert_eq!(
            format_firebird_type(26, 2, 16, None, Some(38), -6, None, 0),
            "DECIMAL(38,6)"
        );
        assert_eq!(
            format_firebird_type(24, 0, 8, None, None, 0, None, 0),
            "DECFLOAT(16)"
        );
        assert_eq!(
            format_firebird_type(25, 0, 16, None, None, 0, None, 0),
            "DECFLOAT(34)"
        );
        assert_eq!(
            format_firebird_type(10, 0, 4, None, None, 0, None, 0),
            "FLOAT"
        );
        assert_eq!(
            format_firebird_type(27, 0, 8, None, None, 0, None, 0),
            "DOUBLE PRECISION"
        );
        assert_eq!(
            format_firebird_type(12, 0, 4, None, None, 0, None, 0),
            "DATE"
        );
        assert_eq!(
            format_firebird_type(13, 0, 4, None, None, 0, None, 0),
            "TIME"
        );
        assert_eq!(
            format_firebird_type(28, 0, 8, None, None, 0, None, 0),
            "TIME WITH TIME ZONE"
        );
        assert_eq!(
            format_firebird_type(29, 0, 12, None, None, 0, None, 0),
            "TIMESTAMP WITH TIME ZONE"
        );
        assert_eq!(
            format_firebird_type(35, 0, 8, None, None, 0, None, 0),
            "TIMESTAMP"
        );
        assert_eq!(
            format_firebird_type(23, 0, 1, None, None, 0, None, 0),
            "BOOLEAN"
        );
        assert_eq!(
            format_firebird_type(37, 0, 160, Some(40), None, 0, Some("UTF8"), 0),
            "VARCHAR(40)"
        );
        assert_eq!(
            format_firebird_type(14, 0, 16, Some(16), None, 0, Some("OCTETS"), 0),
            "CHAR(16) CHARACTER SET OCTETS"
        );
        assert_eq!(
            format_firebird_type(261, 1, 8, None, None, 0, None, 0),
            "BLOB SUB_TYPE TEXT"
        );
        assert_eq!(
            format_firebird_type(261, 0, 8, None, None, 0, None, 0),
            "BLOB SUB_TYPE BINARY"
        );
        assert_eq!(
            format_firebird_type(261, 2, 8, None, None, 0, None, 0),
            "BLOB SUB_TYPE 2"
        );
        assert_eq!(
            format_firebird_type(8, 0, 4, None, None, 0, None, 1),
            "INTEGER ARRAY"
        );
    }

    #[test]
    fn decodes_trigger_types() {
        assert_eq!(decode_trigger_type(1), ("BEFORE".into(), "INSERT".into()));
        assert_eq!(decode_trigger_type(2), ("AFTER".into(), "INSERT".into()));
        assert_eq!(decode_trigger_type(3), ("BEFORE".into(), "UPDATE".into()));
        assert_eq!(decode_trigger_type(4), ("AFTER".into(), "UPDATE".into()));
        assert_eq!(decode_trigger_type(5), ("BEFORE".into(), "DELETE".into()));
        assert_eq!(decode_trigger_type(6), ("AFTER".into(), "DELETE".into()));
        assert_eq!(
            decode_trigger_type(17),
            ("BEFORE".into(), "INSERT OR UPDATE".into())
        );
        assert_eq!(decode_trigger_type(8192), ("ON".into(), "CONNECT".into()));
        assert_eq!(
            decode_trigger_type(113),
            ("BEFORE".into(), "INSERT OR UPDATE OR DELETE".into())
        );
        // Values read from Firebird 5.0.4.
        assert_eq!(
            decode_trigger_type(16399),
            (
                "AFTER".into(),
                "CREATE TABLE OR ALTER TABLE OR DROP TABLE".into()
            )
        );
        assert_eq!(
            decode_trigger_type(9223372036854767614),
            ("BEFORE".into(), "ANY DDL STATEMENT".into())
        );
        assert_eq!(
            decode_trigger_type(549755830273),
            ("AFTER".into(), "ALTER CHARACTER SET".into())
        );
        assert_eq!(
            decode_trigger_type(140737488371713),
            ("AFTER".into(), "DROP MAPPING".into())
        );
    }
}
