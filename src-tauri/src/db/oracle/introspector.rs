//! Oracle catalog queries over the `ALL_*` views. PyroStudio's "database"
//! level is an Oracle schema (a user); the database itself is the service
//! of the connection profile. Values are inlined as escaped literals.
//!
//! The dictionary is slow to join (`ALL_CONSTRAINTS` with
//! `ALL_CONS_COLUMNS` over a whole schema takes about a second), so queries
//! filter by owner and table and compute the rest here.

use futures_util::FutureExt;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, ORACLE_DIALECT};
use crate::db::error::PyroError;
use crate::db::introspect::{IntrospectFuture, SchemaIntrospector, TableStorage};
use crate::db::models::{
    ColumnMetadata, DatabaseSchema, ForeignKeyMetadata, IndexColumn, IndexMetadata, PrimaryKey,
    TableExtendedStats, TableMetadata, TriggerDetail, TriggerMetadata,
};
use crate::db::query::value_to_i64;

pub struct OracleIntrospector;

pub static ORACLE_INTROSPECTOR: OracleIntrospector = OracleIntrospector;

impl SchemaIntrospector for OracleIntrospector {
    fn list_databases<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
    ) -> IntrospectFuture<'a, Vec<DatabaseSchema>> {
        list_schemas(backend).boxed()
    }

    fn list_tables<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
    ) -> IntrospectFuture<'a, Vec<TableMetadata>> {
        list_tables(backend, database).boxed()
    }

    fn table_columns<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, Vec<ColumnMetadata>> {
        table_columns(backend, database, table).boxed()
    }

    fn primary_key<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, PrimaryKey> {
        async move {
            Ok(PrimaryKey {
                columns: constraint_columns(backend, database, table, "P").await?,
            })
        }
        .boxed()
    }

    fn completion_schema<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
    ) -> IntrospectFuture<'a, HashMap<String, Vec<String>>> {
        completion_schema(backend, database).boxed()
    }

    fn list_indexes<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, Vec<IndexMetadata>> {
        list_indexes(backend, database, table).boxed()
    }

    fn list_triggers<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: Option<&'a str>,
    ) -> IntrospectFuture<'a, Vec<TriggerMetadata>> {
        list_triggers(backend, database, table).boxed()
    }

    fn trigger_definition<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        name: &'a str,
        _table: Option<&'a str>,
    ) -> IntrospectFuture<'a, TriggerDetail> {
        trigger_definition(backend, database, name).boxed()
    }

    fn foreign_keys<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
    ) -> IntrospectFuture<'a, HashMap<String, Vec<ForeignKeyMetadata>>> {
        foreign_keys(backend, database).boxed()
    }

    fn table_storage<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, TableStorage> {
        table_storage(backend, database, table).boxed()
    }

    /// `XMLType` columns cannot be read by the driver, so the grid gets their
    /// serialized text instead.
    fn browse_select_list<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, String> {
        browse_select_list(backend, database, table).boxed()
    }
}

/// SQL expression for the owner: the given schema, or the session's current
/// schema when it is blank.
pub fn owner_sql(database: &str) -> String {
    if database.trim().is_empty() {
        "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')".to_string()
    } else {
        literal(database.trim())
    }
}

pub(super) fn literal(text: &str) -> String {
    ORACLE_DIALECT.string_literal(text)
}

async fn list_schemas(backend: &dyn DatabaseBackend) -> Result<Vec<DatabaseSchema>, PyroError> {
    // Schemas maintained by Oracle (SYS, SYSTEM, XDB...) are hidden; the
    // user's own schema is listed even when empty.
    let sql = "SELECT u.username, NVL(o.cnt, 0) \
         FROM all_users u \
         LEFT JOIN (SELECT owner, COUNT(*) cnt FROM all_objects \
                     WHERE object_type IN ('TABLE', 'VIEW') GROUP BY owner) o \
           ON o.owner = u.username \
         WHERE u.oracle_maintained = 'N' \
           AND (o.cnt > 0 OR u.username = SYS_CONTEXT('USERENV', 'SESSION_USER')) \
         ORDER BY u.username";
    Ok(fetch_rows(backend, sql)
        .await?
        .iter()
        .map(|row| DatabaseSchema {
            name: text(row, 0),
            tables_count: integer(row, 1).max(0) as usize,
        })
        .collect())
}

async fn list_tables(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<Vec<TableMetadata>, PyroError> {
    let owner = owner_sql(database);
    let sql = format!(
        "SELECT t.table_name, 'BASE TABLE', t.num_rows, c.comments \
         FROM all_tables t \
         LEFT JOIN all_tab_comments c ON c.owner = t.owner AND c.table_name = t.table_name \
         WHERE t.owner = {owner} AND t.dropped = 'NO' AND t.nested = 'NO' \
           AND t.secondary = 'N' AND (t.iot_type IS NULL OR t.iot_type = 'IOT') \
           AND t.table_name NOT IN (SELECT mview_name FROM all_mviews WHERE owner = {owner}) \
         UNION ALL \
         SELECT v.view_name, 'VIEW', NULL, c.comments \
         FROM all_views v \
         LEFT JOIN all_tab_comments c ON c.owner = v.owner AND c.table_name = v.view_name \
         WHERE v.owner = {owner} \
         UNION ALL \
         SELECT m.mview_name, 'MATERIALIZED VIEW', NULL, c.comments \
         FROM all_mviews m \
         LEFT JOIN all_mview_comments c ON c.owner = m.owner AND c.mview_name = m.mview_name \
         WHERE m.owner = {owner} \
         ORDER BY 1"
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| TableMetadata {
            name: text(row, 0),
            table_type: text(row, 1),
            engine: None,
            rows_count: optional_integer(row, 2),
            data_length: None,
            collation: None,
            comment: optional_text(row, 3).filter(|c| !c.is_empty()),
        })
        .collect())
}

/// Declared type as it is written in DDL (`VARCHAR2(100 CHAR)`, `NUMBER(10,2)`).
pub fn column_type(
    data_type: &str,
    data_length: i64,
    precision: Option<i64>,
    scale: Option<i64>,
    char_length: i64,
    char_used: &str,
) -> String {
    match data_type {
        // BYTE is the default length unit: written as users type it.
        "VARCHAR2" | "CHAR" => {
            let unit = if char_used == "C" { " CHAR" } else { "" };
            let length = if char_used == "C" {
                char_length
            } else {
                data_length
            };
            format!("{data_type}({length}{unit})")
        }
        "NVARCHAR2" | "NCHAR" => format!("{data_type}({char_length})"),
        "RAW" => format!("RAW({data_length})"),
        "NUMBER" => match (precision, scale) {
            (Some(p), Some(0)) => format!("NUMBER({p})"),
            (Some(p), Some(s)) => format!("NUMBER({p},{s})"),
            (None, Some(0)) => "INTEGER".to_string(),
            _ => "NUMBER".to_string(),
        },
        "FLOAT" => match precision {
            Some(p) if p != 126 => format!("FLOAT({p})"),
            _ => "FLOAT".to_string(),
        },
        // TIMESTAMP(6) is the default precision.
        other => other.replacen("TIMESTAMP(6)", "TIMESTAMP", 1),
    }
}

async fn table_columns(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<ColumnMetadata>, PyroError> {
    let owner = owner_sql(database);
    let table_lit = literal(table);
    let sql = format!(
        "SELECT c.column_name, c.column_id, c.data_default, c.nullable, c.data_type, \
            c.data_length, c.data_precision, c.data_scale, c.char_length, c.char_used, \
            c.identity_column, c.virtual_column, m.comments \
         FROM all_tab_cols c \
         LEFT JOIN all_col_comments m ON m.owner = c.owner AND m.table_name = c.table_name \
              AND m.column_name = c.column_name \
         WHERE c.owner = {owner} AND c.table_name = {table_lit} AND c.hidden_column = 'NO' \
         ORDER BY c.column_id"
    );
    let rows = fetch_rows(backend, &sql).await?;
    let primary: HashSet<String> = constraint_columns(backend, database, table, "P")
        .await?
        .into_iter()
        .collect();
    let unique: HashSet<String> = single_column_unique(backend, database, table).await?;
    let indexed: HashSet<String> = fetch_rows(
        backend,
        &format!(
            "SELECT DISTINCT column_name FROM all_ind_columns \
             WHERE table_owner = {owner} AND table_name = {table_lit}"
        ),
    )
    .await?
    .iter()
    .map(|row| text(row, 0))
    .collect();
    Ok(rows
        .iter()
        .map(|row| {
            let name = text(row, 0);
            let identity = text(row, 10) == "YES";
            let virtual_column = text(row, 11) == "YES";
            let default = optional_text(row, 2)
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty());
            let column_key = if primary.contains(&name) {
                "PRI"
            } else if unique.contains(&name) {
                "UNI"
            } else if indexed.contains(&name) {
                "MUL"
            } else {
                ""
            };
            let extra = if identity {
                "auto_increment GENERATED BY DEFAULT AS IDENTITY".to_string()
            } else if virtual_column {
                format!(
                    "VIRTUAL GENERATED ({})",
                    default.clone().unwrap_or_default()
                )
            } else {
                String::new()
            };
            ColumnMetadata {
                ordinal_position: integer(row, 1) as i32,
                // Identity and virtual columns show their expression in `extra`.
                column_default: if identity || virtual_column {
                    None
                } else {
                    default
                },
                is_nullable: text(row, 3) == "Y",
                data_type: text(row, 4),
                column_type: column_type(
                    &text(row, 4),
                    integer(row, 5),
                    optional_integer(row, 6),
                    optional_integer(row, 7),
                    integer(row, 8),
                    &text(row, 9),
                ),
                column_key: column_key.to_string(),
                extra,
                comment: text(row, 12),
                collation: None,
                character_set: None,
                name,
            }
        })
        .collect())
}

/// Columns of the table's constraint of `kind` (`P` primary, `U` unique),
/// in key order.
async fn constraint_columns(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
    kind: &str,
) -> Result<Vec<String>, PyroError> {
    let sql = format!(
        "SELECT cc.column_name FROM all_constraints c \
         JOIN all_cons_columns cc ON cc.owner = c.owner AND cc.constraint_name = c.constraint_name \
              AND cc.table_name = c.table_name \
         WHERE c.owner = {} AND c.table_name = {} AND c.constraint_type = {} \
         ORDER BY c.constraint_name, cc.position",
        owner_sql(database),
        literal(table),
        literal(kind)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| text(row, 0))
        .collect())
}

async fn single_column_unique(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<HashSet<String>, PyroError> {
    let sql = format!(
        "SELECT MIN(cc.column_name) FROM all_constraints c \
         JOIN all_cons_columns cc ON cc.owner = c.owner AND cc.constraint_name = c.constraint_name \
              AND cc.table_name = c.table_name \
         WHERE c.owner = {} AND c.table_name = {} AND c.constraint_type = 'U' \
         GROUP BY c.constraint_name HAVING COUNT(*) = 1",
        owner_sql(database),
        literal(table)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| text(row, 0))
        .collect())
}

async fn completion_schema(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, Vec<String>>, PyroError> {
    let sql = format!(
        "SELECT table_name, column_name FROM all_tab_columns \
         WHERE owner = {} ORDER BY table_name, column_id",
        owner_sql(database)
    );
    let mut schema: HashMap<String, Vec<String>> = HashMap::new();
    for row in fetch_rows(backend, &sql).await? {
        schema.entry(text(&row, 0)).or_default().push(text(&row, 1));
    }
    // Private synonyms of the schema complete with their target's columns.
    // A missing privilege on the target leaves the synonym without columns.
    let synonyms = format!(
        "SELECT s.synonym_name, c.column_name FROM all_synonyms s \
         LEFT JOIN all_tab_columns c ON c.owner = s.table_owner AND c.table_name = s.table_name \
         WHERE s.owner = {} AND s.db_link IS NULL ORDER BY s.synonym_name, c.column_id",
        owner_sql(database)
    );
    if let Ok(rows) = fetch_rows(backend, &synonyms).await {
        for row in rows {
            let columns = schema.entry(text(&row, 0)).or_default();
            if let Some(column) = optional_text(&row, 1) {
                columns.push(column);
            }
        }
    }
    Ok(schema)
}

async fn list_indexes(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<IndexMetadata>, PyroError> {
    let owner = owner_sql(database);
    let sql = format!(
        "SELECT i.index_name, \
            CASE WHEN EXISTS (SELECT 1 FROM all_constraints k WHERE k.owner = i.table_owner \
                AND k.table_name = i.table_name AND k.index_name = i.index_name \
                AND k.constraint_type = 'P') THEN 1 ELSE 0 END, \
            CASE i.uniqueness WHEN 'UNIQUE' THEN 1 ELSE 0 END, \
            i.index_type, ic.column_position, ic.column_name, ic.descend, e.column_expression \
         FROM all_indexes i \
         JOIN all_ind_columns ic ON ic.index_owner = i.owner AND ic.index_name = i.index_name \
         LEFT JOIN all_ind_expressions e ON e.index_owner = ic.index_owner \
              AND e.index_name = ic.index_name AND e.column_position = ic.column_position \
         WHERE i.table_owner = {owner} AND i.table_name = {} AND i.index_type <> 'LOB' \
         ORDER BY 2 DESC, i.index_name, ic.column_position",
        literal(table)
    );
    let mut indexes: Vec<IndexMetadata> = Vec::new();
    for row in fetch_rows(backend, &sql).await? {
        let name = text(&row, 0);
        let column = IndexColumn {
            seq_in_index: integer(&row, 4) as u32,
            column_name: index_column_name(&text(&row, 5), optional_text(&row, 7).as_deref()),
            sub_part: None,
            collation: None,
        };
        match indexes.iter_mut().find(|index| index.key_name == name) {
            Some(index) => index.columns.push(column),
            None => indexes.push(IndexMetadata {
                key_name: name,
                is_primary: integer(&row, 1) == 1,
                is_unique: integer(&row, 2) == 1,
                index_type: text(&row, 3),
                columns: vec![column],
                comment: None,
            }),
        }
    }
    Ok(indexes)
}

/// Name of an index column. Function-based and `DESC` entries sit on a
/// hidden column (`SYS_NC00004$`): they show their expression instead, and
/// a `DESC` entry over a plain column shows that column.
pub fn index_column_name(column: &str, expression: Option<&str>) -> String {
    let Some(expression) = expression.map(str::trim).filter(|e| !e.is_empty()) else {
        return column.to_string();
    };
    match expression
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        Some(name) if !name.contains('"') => name.to_string(),
        _ => expression.to_string(),
    }
}

/// `BEFORE EACH ROW` → `BEFORE`.
fn trigger_timing(trigger_type: &str) -> String {
    let upper = trigger_type.to_ascii_uppercase();
    if upper.starts_with("INSTEAD OF") {
        "INSTEAD OF".into()
    } else if upper.starts_with("BEFORE") {
        "BEFORE".into()
    } else if upper.starts_with("AFTER") {
        "AFTER".into()
    } else {
        upper
    }
}

async fn list_triggers(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: Option<&str>,
) -> Result<Vec<TriggerMetadata>, PyroError> {
    let table_filter = table
        .map(|table| format!(" AND table_name = {}", literal(table)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT trigger_name, table_name, trigger_type, triggering_event, owner \
         FROM all_triggers \
         WHERE owner = {} AND base_object_type IN ('TABLE', 'VIEW'){table_filter} \
         ORDER BY table_name, trigger_name",
        owner_sql(database)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| TriggerMetadata {
            name: text(row, 0),
            table_name: text(row, 1),
            timing: trigger_timing(&text(row, 2)),
            event: text(row, 3),
            definer: optional_text(row, 4),
            created: None,
        })
        .collect())
}

async fn trigger_definition(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
) -> Result<TriggerDetail, PyroError> {
    let sql = format!(
        "SELECT trigger_name, table_name, trigger_type, triggering_event, description, \
            when_clause, trigger_body \
         FROM all_triggers WHERE owner = {} AND trigger_name = {}",
        owner_sql(database),
        literal(name)
    );
    let rows = fetch_rows(backend, &sql).await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!("common.db_trigger___1", name = name))
    })?;
    let mut ddl = format!("CREATE OR REPLACE TRIGGER {}", text(row, 4).trim_end());
    if let Some(when) = optional_text(row, 5).filter(|w| !w.trim().is_empty()) {
        ddl.push_str(&format!("\nWHEN ({})", when.trim()));
    }
    ddl.push('\n');
    ddl.push_str(text(row, 6).trim_end());
    Ok(TriggerDetail {
        name: text(row, 0),
        table_name: text(row, 1),
        timing: trigger_timing(&text(row, 2)),
        event: text(row, 3),
        ddl,
    })
}

async fn foreign_keys(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, Vec<ForeignKeyMetadata>>, PyroError> {
    let sql = format!(
        "SELECT c.constraint_name, c.table_name, cc.column_name, rc.table_name, rcc.column_name, \
            c.delete_rule, CASE WHEN rc.owner <> c.owner THEN rc.owner END \
         FROM all_constraints c \
         JOIN all_cons_columns cc ON cc.owner = c.owner AND cc.constraint_name = c.constraint_name \
         JOIN all_constraints rc ON rc.owner = c.r_owner AND rc.constraint_name = c.r_constraint_name \
         JOIN all_cons_columns rcc ON rcc.owner = rc.owner \
              AND rcc.constraint_name = rc.constraint_name AND rcc.position = cc.position \
         WHERE c.owner = {} AND c.constraint_type = 'R' \
         ORDER BY c.table_name, c.constraint_name, cc.position",
        owner_sql(database)
    );
    let mut keys: HashMap<String, Vec<ForeignKeyMetadata>> = HashMap::new();
    for row in fetch_rows(backend, &sql).await? {
        keys.entry(text(&row, 1))
            .or_default()
            .push(ForeignKeyMetadata {
                name: text(&row, 0),
                column_name: text(&row, 2),
                referenced_table: text(&row, 3),
                referenced_column: text(&row, 4),
                // Oracle foreign keys never act on update.
                update_rule: "NO ACTION".into(),
                delete_rule: text(&row, 5),
                referenced_schema: optional_text(&row, 6),
            });
    }
    Ok(keys)
}

async fn browse_select_list(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<String, PyroError> {
    let sql = format!(
        "SELECT column_name, data_type FROM all_tab_cols \
         WHERE owner = {} AND table_name = {} AND hidden_column = 'NO' ORDER BY column_id",
        owner_sql(database),
        literal(table)
    );
    let rows = fetch_rows(backend, &sql).await?;
    if !rows
        .iter()
        .any(|row| browse_expression("", &text(row, 1)).is_some())
    {
        return Ok("*".to_string());
    }
    Ok(rows
        .iter()
        .map(|row| {
            let column = ORACLE_DIALECT.quote_name(&text(row, 0));
            match browse_expression(&column, &text(row, 1)) {
                Some(expression) => format!("{expression} AS {column}"),
                None => column,
            }
        })
        .collect::<Vec<_>>()
        .join(", "))
}

/// Expression the grid reads instead of a column the driver cannot return
/// as the grid needs: `XMLType` is not supported by the driver, and
/// `TIMESTAMP WITH TIME ZONE` would arrive converted to UTC, losing the
/// offset it was stored with.
pub fn browse_expression(column: &str, data_type: &str) -> Option<String> {
    let upper = data_type.to_ascii_uppercase();
    if upper == "XMLTYPE" {
        Some(format!("XMLSERIALIZE(CONTENT {column} AS CLOB)"))
    } else if upper.contains("WITH TIME ZONE") && !upper.contains("LOCAL") {
        // Trailing zeros trimmed, but at least one fraction digit: Oracle
        // only casts the text back (for grid keys) when the fraction exists.
        Some(format!(
            "TO_CHAR({column}, 'YYYY-MM-DD HH24:MI:SS') \
             || REGEXP_REPLACE(RTRIM(TO_CHAR({column}, '.FF9'), '0'), '\\.$', '.0') \
             || TO_CHAR({column}, ' TZH:TZM')"
        ))
    } else {
        None
    }
}

/// Statistics from `ALL_TABLES` and the DDL from `DBMS_METADATA`, without
/// storage clauses. The first `DBMS_METADATA` call of a server can take
/// several seconds.
async fn table_storage(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<TableStorage, PyroError> {
    let owner = owner_sql(database);
    let table_lit = literal(table);
    let info_sql = format!(
        "SELECT o.owner, o.object_type, t.num_rows, t.avg_row_len, \
            TO_CHAR(o.created, 'YYYY-MM-DD HH24:MI:SS'), \
            TO_CHAR(o.last_ddl_time, 'YYYY-MM-DD HH24:MI:SS'), \
            TO_CHAR(t.last_analyzed, 'YYYY-MM-DD HH24:MI:SS'), c.comments \
         FROM all_objects o \
         LEFT JOIN all_tables t ON t.owner = o.owner AND t.table_name = o.object_name \
         LEFT JOIN all_tab_comments c ON c.owner = o.owner AND c.table_name = o.object_name \
         WHERE o.owner = {owner} AND o.object_name = {table_lit} \
           AND o.object_type IN ('TABLE', 'VIEW', 'MATERIALIZED VIEW') \
         ORDER BY CASE o.object_type WHEN 'MATERIALIZED VIEW' THEN 0 ELSE 1 END"
    );
    let rows = fetch_rows(backend, &info_sql).await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!("common.db_table___2", table = table))
    })?;
    let schema = text(row, 0);
    let object_type = text(row, 1);
    let mut statistics = TableExtendedStats::empty(&schema, table, "Oracle");
    statistics.table_rows = optional_integer(row, 2).unwrap_or(0).max(0);
    statistics.avg_row_length = optional_integer(row, 3).unwrap_or(0);
    statistics.create_time = optional_text(row, 4);
    statistics.update_time = optional_text(row, 5);
    statistics.check_time = optional_text(row, 6);
    statistics.comment = optional_text(row, 7).filter(|c| !c.is_empty());
    let metadata_type = match object_type.as_str() {
        "MATERIALIZED VIEW" => "MATERIALIZED_VIEW",
        other => other,
    };
    let ddl_sql = format!(
        "SELECT DBMS_METADATA.GET_DDL({}, {table_lit}, {owner}) FROM dual",
        literal(metadata_type)
    );
    let ddl = match fetch_rows(backend, &ddl_sql).await {
        Ok(rows) => rows
            .first()
            .map(|row| strip_storage(&text(row, 0)))
            .unwrap_or_default(),
        Err(error) => crate::tr!("db.oracle.introspector.__3", error = error),
    };
    Ok(TableStorage { statistics, ddl })
}

/// Drops the physical attributes `DBMS_METADATA` appends (`SEGMENT CREATION`,
/// `PCTFREE`, `STORAGE (...)`, `TABLESPACE`), which only fit the original
/// server.
pub fn strip_storage(ddl: &str) -> String {
    let mut out = Vec::new();
    let mut skipping_storage = 0usize;
    for line in ddl.trim().lines() {
        let trimmed = line.trim();
        if skipping_storage > 0 {
            skipping_storage += trimmed.matches('(').count();
            skipping_storage = skipping_storage.saturating_sub(trimmed.matches(')').count());
            continue;
        }
        let upper = trimmed.to_ascii_uppercase();
        if upper.starts_with("STORAGE(") || upper.starts_with("STORAGE (") {
            let opens = trimmed.matches('(').count();
            let closes = trimmed.matches(')').count();
            skipping_storage = opens.saturating_sub(closes);
            continue;
        }
        if upper.starts_with("SEGMENT CREATION")
            || upper.starts_with("PCTFREE")
            || upper.starts_with("NOCOMPRESS")
            || upper.starts_with("TABLESPACE")
            || upper.starts_with("PCTINCREASE")
            || upper.starts_with("BUFFER_POOL")
        {
            continue;
        }
        if upper.starts_with("USING INDEX") && upper.contains("PCTFREE") {
            out.push(
                line[..line.to_ascii_uppercase().find("USING INDEX").unwrap_or(0)].to_string()
                    + "USING INDEX",
            );
            continue;
        }
        out.push(line.to_string());
    }
    let mut text = out.join("\n").trim_end().to_string();
    if !text.ends_with(';') {
        text.push(';');
    }
    text
}

pub(super) async fn fetch_rows(
    backend: &dyn DatabaseBackend,
    sql: &str,
) -> Result<Vec<Vec<Value>>, PyroError> {
    Ok(backend.execute_query(sql, None).await?.rows)
}

pub(super) fn optional_text(row: &[Value], index: usize) -> Option<String> {
    match row.get(index)? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

pub(super) fn text(row: &[Value], index: usize) -> String {
    optional_text(row, index).unwrap_or_default()
}

pub(super) fn optional_integer(row: &[Value], index: usize) -> Option<i64> {
    row.get(index).and_then(value_to_i64)
}

pub(super) fn integer(row: &[Value], index: usize) -> i64 {
    optional_integer(row, index).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_schema_means_the_current_schema() {
        assert_eq!(owner_sql(""), "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')");
        assert_eq!(owner_sql("HR"), "'HR'");
    }

    #[test]
    fn writes_declared_types() {
        assert_eq!(
            column_type("VARCHAR2", 400, None, None, 100, "C"),
            "VARCHAR2(100 CHAR)"
        );
        assert_eq!(
            column_type("VARCHAR2", 100, None, None, 100, "B"),
            "VARCHAR2(100)"
        );
        assert_eq!(
            column_type("NUMBER", 22, Some(10), Some(2), 0, ""),
            "NUMBER(10,2)"
        );
        assert_eq!(
            column_type("NUMBER", 22, Some(10), Some(0), 0, ""),
            "NUMBER(10)"
        );
        assert_eq!(column_type("NUMBER", 22, None, None, 0, ""), "NUMBER");
        assert_eq!(column_type("NUMBER", 22, None, Some(0), 0, ""), "INTEGER");
        assert_eq!(column_type("RAW", 16, None, None, 0, ""), "RAW(16)");
        assert_eq!(column_type("DATE", 7, None, None, 0, ""), "DATE");
    }

    #[test]
    fn names_expression_index_columns() {
        assert_eq!(index_column_name("NAME", None), "NAME");
        assert_eq!(
            index_column_name("SYS_NC00004$", Some("\"AMOUNT\"")),
            "AMOUNT"
        );
        assert_eq!(
            index_column_name("SYS_NC00005$", Some("UPPER(\"NAME\")")),
            "UPPER(\"NAME\")"
        );
    }

    #[test]
    fn maps_trigger_timing() {
        assert_eq!(trigger_timing("BEFORE EACH ROW"), "BEFORE");
        assert_eq!(trigger_timing("AFTER STATEMENT"), "AFTER");
        assert_eq!(trigger_timing("INSTEAD OF"), "INSTEAD OF");
    }

    #[test]
    fn strips_storage_clauses() {
        let ddl = "\n  CREATE TABLE \"HR\".\"T\" \n   (\t\"ID\" NUMBER\n   ) SEGMENT CREATION IMMEDIATE \n  PCTFREE 10 PCTUSED 40 INITRANS 1 MAXTRANS 255 \n NOCOMPRESS LOGGING\n  STORAGE(INITIAL 65536 NEXT 1048576\n  BUFFER_POOL DEFAULT FLASH_CACHE DEFAULT)\n  TABLESPACE \"USERS\" ";
        assert_eq!(
            strip_storage(ddl),
            "CREATE TABLE \"HR\".\"T\" \n   (\t\"ID\" NUMBER\n   ) SEGMENT CREATION IMMEDIATE;"
        );
    }
}
