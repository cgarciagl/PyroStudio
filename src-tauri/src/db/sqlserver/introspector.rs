//! Microsoft SQL Server catalog queries over `sys.*` views.
//!
//! PyroStudio's "database" level maps to SQL Server **schemas** (`dbo`, `sales`, …)
//! inside the database selected in the connection profile (docs/SQLSERVER_PLAN.md, D2).

use futures_util::FutureExt;
use serde_json::Value;
use std::collections::HashMap;

use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, SQLSERVER_DIALECT};
use crate::db::error::PyroError;
use crate::db::introspect::{IntrospectFuture, SchemaIntrospector, TableStorage};
use crate::db::models::{
    ColumnMetadata, DatabaseSchema, ForeignKeyMetadata, IndexColumn, IndexMetadata, PrimaryKey,
    TableExtendedStats, TableMetadata, TriggerDetail, TriggerMetadata,
};
use crate::db::query::value_to_i64;

pub struct SqlServerIntrospector;

pub static SQLSERVER_INTROSPECTOR: SqlServerIntrospector = SqlServerIntrospector;

/// Built-in SQL Server system/fixed-role schemas hidden from the tree.
const SYSTEM_SCHEMAS_SQL: &str = "\
('sys', 'INFORMATION_SCHEMA', 'guest', 'db_owner', 'db_accessadmin', \
 'db_securityadmin', 'db_ddladmin', 'db_backupoperator', 'db_datareader', \
 'db_datawriter', 'db_denydatareader', 'db_denydatawriter')";

impl SchemaIntrospector for SqlServerIntrospector {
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
        primary_key(backend, database, table).boxed()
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
        table: Option<&'a str>,
    ) -> IntrospectFuture<'a, TriggerDetail> {
        trigger_definition(backend, database, name, table).boxed()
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

    fn browse_select_list<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, String> {
        browse_select_list(backend, database, table).boxed()
    }
}

pub(super) fn literal(text: &str) -> String {
    SQLSERVER_DIALECT.string_literal(text)
}

pub(super) fn schema_expr(database: &str) -> String {
    let trimmed = database.trim();
    if trimmed.is_empty() {
        "N'dbo'".to_string()
    } else {
        literal(trimmed)
    }
}

pub(super) async fn fetch_rows(
    backend: &dyn DatabaseBackend,
    sql: &str,
) -> Result<Vec<Vec<Value>>, PyroError> {
    let res = backend.execute_query(sql, None).await?;
    Ok(res.rows)
}

pub(super) fn text(row: &[Value], idx: usize) -> String {
    match row.get(idx) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

pub(super) fn optional_text(row: &[Value], idx: usize) -> Option<String> {
    match row.get(idx) {
        Some(Value::Null) | None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => Some(other.to_string()),
    }
}

pub(super) fn integer(row: &[Value], idx: usize) -> i64 {
    row.get(idx).and_then(value_to_i64).unwrap_or(0)
}

pub(super) fn optional_integer(row: &[Value], idx: usize) -> Option<i64> {
    row.get(idx).and_then(value_to_i64)
}

pub(super) fn flag(row: &[Value], idx: usize) -> bool {
    match row.get(idx) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.as_str(), "1" | "true" | "TRUE" | "YES"),
        _ => false,
    }
}

async fn list_schemas(backend: &dyn DatabaseBackend) -> Result<Vec<DatabaseSchema>, PyroError> {
    let sql = format!(
        "SELECT s.name, \
                (SELECT COUNT(*) FROM sys.objects o WHERE o.schema_id = s.schema_id AND o.type IN ('U', 'V') AND o.is_ms_shipped = 0) AS tbl_cnt \
         FROM sys.schemas s \
         WHERE s.name NOT IN {SYSTEM_SCHEMAS_SQL} \
         ORDER BY CASE WHEN s.name = N'dbo' THEN 0 ELSE 1 END, s.name"
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .into_iter()
        .map(|row| DatabaseSchema {
            name: text(&row, 0),
            tables_count: integer(&row, 1).max(0) as usize,
        })
        .collect())
}

async fn list_tables(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<Vec<TableMetadata>, PyroError> {
    let sql = format!(
        "SELECT o.name, \
                CASE o.type WHEN 'V' THEN 'VIEW' ELSE 'BASE TABLE' END AS table_type, \
                ISNULL(p.row_count, 0) AS row_count, \
                CAST(ep.value AS nvarchar(4000)) AS comment_text \
         FROM sys.objects o \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN ( \
             SELECT object_id, SUM(row_count) AS row_count \
             FROM sys.dm_db_partition_stats \
             WHERE index_id IN (0, 1) \
             GROUP BY object_id \
         ) p ON p.object_id = o.object_id \
         LEFT JOIN sys.extended_properties ep \
           ON ep.major_id = o.object_id AND ep.minor_id = 0 AND ep.class = 1 AND ep.name = N'MS_Description' \
         WHERE s.name = {} AND o.type IN ('U', 'V') AND o.is_ms_shipped = 0 \
         ORDER BY o.type, o.name",
        schema_expr(database)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .into_iter()
        .map(|row| TableMetadata {
            name: text(&row, 0),
            table_type: text(&row, 1),
            engine: Some("SQL Server".to_string()),
            rows_count: Some(integer(&row, 2).max(0)),
            data_length: None,
            collation: None,
            comment: optional_text(&row, 3),
        })
        .collect())
}

pub(super) fn format_column_type(
    base_type: &str,
    max_length: i64,
    precision: i64,
    scale: i64,
) -> String {
    let lower = base_type.to_ascii_lowercase();
    match lower.as_str() {
        "nvarchar" | "nchar" => {
            if max_length < 0 {
                format!("{lower}(max)")
            } else {
                format!("{lower}({})", max_length / 2)
            }
        }
        "varchar" | "char" | "varbinary" | "binary" => {
            if max_length < 0 {
                format!("{lower}(max)")
            } else {
                format!("{lower}({max_length})")
            }
        }
        "decimal" | "numeric" => format!("{lower}({precision},{scale})"),
        "datetime2" | "datetimeoffset" | "time" => format!("{lower}({scale})"),
        _ => lower,
    }
}

async fn table_columns(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<ColumnMetadata>, PyroError> {
    let sql = format!(
        "SELECT c.name, \
                c.column_id, \
                dc.definition AS default_def, \
                c.is_nullable, \
                t.name AS data_type, \
                c.max_length, \
                c.precision, \
                c.scale, \
                CASE WHEN EXISTS ( \
                    SELECT 1 FROM sys.indexes i \
                    JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
                    WHERE i.object_id = o.object_id AND i.is_primary_key = 1 AND ic.column_id = c.column_id \
                ) THEN 'PRI' \
                WHEN EXISTS ( \
                    SELECT 1 FROM sys.indexes i \
                    JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
                    WHERE i.object_id = o.object_id AND i.is_unique = 1 AND ic.column_id = c.column_id AND ic.key_ordinal = 1 \
                ) THEN 'UNI' \
                WHEN EXISTS ( \
                    SELECT 1 FROM sys.index_columns ic \
                    WHERE ic.object_id = o.object_id AND ic.column_id = c.column_id AND ic.key_ordinal = 1 \
                ) THEN 'MUL' ELSE '' END AS column_key, \
                c.is_identity, \
                c.is_computed, \
                CAST(ep.value AS nvarchar(4000)) AS comment_text, \
                c.collation_name \
         FROM sys.columns c \
         JOIN sys.objects o ON o.object_id = c.object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         JOIN sys.types t ON t.user_type_id = c.user_type_id \
         LEFT JOIN sys.default_constraints dc ON dc.object_id = c.default_object_id \
         LEFT JOIN sys.extended_properties ep \
           ON ep.major_id = o.object_id AND ep.minor_id = c.column_id AND ep.class = 1 AND ep.name = N'MS_Description' \
         WHERE s.name = {} AND o.name = {} AND o.type IN ('U', 'V') \
         ORDER BY c.column_id",
        schema_expr(database),
        literal(table)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .into_iter()
        .map(|row| {
            let data_type = text(&row, 4);
            let max_len = integer(&row, 5);
            let precision = integer(&row, 6);
            let scale = integer(&row, 7);
            let is_identity = flag(&row, 9);
            let is_computed = flag(&row, 10);
            let extra = if is_identity {
                "auto_increment IDENTITY".to_string()
            } else if is_computed {
                "COMPUTED".to_string()
            } else {
                String::new()
            };
            ColumnMetadata {
                name: text(&row, 0),
                ordinal_position: integer(&row, 1) as i32,
                column_default: optional_text(&row, 2),
                is_nullable: flag(&row, 3),
                column_type: format_column_type(&data_type, max_len, precision, scale),
                data_type,
                column_key: text(&row, 8),
                extra,
                comment: text(&row, 11),
                collation: optional_text(&row, 12),
                character_set: None,
            }
        })
        .collect())
}

async fn primary_key(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<PrimaryKey, PyroError> {
    let sql = format!(
        "SELECT c.name \
         FROM sys.indexes i \
         JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
         JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
         JOIN sys.objects o ON o.object_id = i.object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         WHERE s.name = {} AND o.name = {} AND i.is_primary_key = 1 AND ic.is_included_column = 0 \
         ORDER BY ic.key_ordinal",
        schema_expr(database),
        literal(table)
    );
    Ok(PrimaryKey {
        columns: fetch_rows(backend, &sql)
            .await?
            .into_iter()
            .map(|row| text(&row, 0))
            .collect(),
    })
}

async fn completion_schema(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, Vec<String>>, PyroError> {
    let sql = format!(
        "SELECT o.name, c.name \
         FROM sys.columns c \
         JOIN sys.objects o ON o.object_id = c.object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         WHERE s.name = {} AND o.type IN ('U', 'V') AND o.is_ms_shipped = 0 \
         ORDER BY o.name, c.column_id",
        schema_expr(database)
    );
    let mut schema: HashMap<String, Vec<String>> = HashMap::new();
    for row in fetch_rows(backend, &sql).await? {
        schema.entry(text(&row, 0)).or_default().push(text(&row, 1));
    }
    Ok(schema)
}

async fn list_indexes(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<IndexMetadata>, PyroError> {
    let sql = format!(
        "SELECT i.name, i.is_primary_key, i.is_unique, i.type_desc, ic.key_ordinal, c.name, ic.is_descending_key \
         FROM sys.indexes i \
         JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
         JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
         JOIN sys.objects o ON o.object_id = i.object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         WHERE s.name = {} AND o.name = {} AND i.name IS NOT NULL AND ic.is_included_column = 0 \
         ORDER BY i.is_primary_key DESC, i.name, ic.key_ordinal",
        schema_expr(database),
        literal(table)
    );
    let mut indexes: Vec<IndexMetadata> = Vec::new();
    for row in fetch_rows(backend, &sql).await? {
        let name = text(&row, 0);
        let column = IndexColumn {
            seq_in_index: integer(&row, 4).max(1) as u32,
            column_name: text(&row, 5),
            sub_part: None,
            collation: Some(if flag(&row, 6) { "D" } else { "A" }.to_string()),
        };
        match indexes.iter_mut().find(|idx| idx.key_name == name) {
            Some(idx) => idx.columns.push(column),
            None => indexes.push(IndexMetadata {
                key_name: name,
                is_primary: flag(&row, 1),
                is_unique: flag(&row, 2),
                index_type: text(&row, 3),
                columns: vec![column],
                comment: None,
            }),
        }
    }
    Ok(indexes)
}

async fn list_triggers(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: Option<&str>,
) -> Result<Vec<TriggerMetadata>, PyroError> {
    let table_filter = table
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| format!(" AND o.name = {}", literal(t)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT tr.name, o.name, \
                CASE WHEN tr.is_instead_of_trigger = 1 THEN 'INSTEAD OF' ELSE 'AFTER' END, \
                STUFF((SELECT ', ' + te.type_desc FROM sys.trigger_events te WHERE te.object_id = tr.object_id FOR XML PATH('')), 1, 2, '') \
         FROM sys.triggers tr \
         JOIN sys.objects o ON o.object_id = tr.parent_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         WHERE tr.parent_class = 1 AND s.name = {}{table_filter} \
         ORDER BY o.name, tr.name",
        schema_expr(database)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .into_iter()
        .map(|row| TriggerMetadata {
            name: text(&row, 0),
            table_name: text(&row, 1),
            timing: text(&row, 2),
            event: text(&row, 3),
            definer: None,
            created: None,
        })
        .collect())
}

async fn trigger_definition(
    backend: &dyn DatabaseBackend,
    database: &str,
    name: &str,
    table: Option<&str>,
) -> Result<TriggerDetail, PyroError> {
    let table_filter = table
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| format!(" AND o.name = {}", literal(t)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT tr.name, o.name, \
                CASE WHEN tr.is_instead_of_trigger = 1 THEN 'INSTEAD OF' ELSE 'AFTER' END, \
                STUFF((SELECT ', ' + te.type_desc FROM sys.trigger_events te WHERE te.object_id = tr.object_id FOR XML PATH('')), 1, 2, ''), \
                ISNULL(m.definition, '') \
         FROM sys.triggers tr \
         JOIN sys.objects o ON o.object_id = tr.parent_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN sys.sql_modules m ON m.object_id = tr.object_id \
         WHERE tr.parent_class = 1 AND s.name = {} AND tr.name = {}{table_filter}",
        schema_expr(database),
        literal(name)
    );
    let rows = fetch_rows(backend, &sql).await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!(
            "db.sqlserver.introspector._b1",
            name = name,
            database = database
        ))
    })?;
    Ok(TriggerDetail {
        name: text(row, 0),
        table_name: text(row, 1),
        timing: text(row, 2),
        event: text(row, 3),
        ddl: text(row, 4),
    })
}

async fn foreign_keys(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, Vec<ForeignKeyMetadata>>, PyroError> {
    let sql = format!(
        "SELECT fk.name, tp.name, cp.name, s_ref.name, tr.name, cr.name, \
                fk.update_referential_action_desc, fk.delete_referential_action_desc \
         FROM sys.foreign_keys fk \
         JOIN sys.foreign_key_columns fkc ON fkc.constraint_object_id = fk.object_id \
         JOIN sys.tables tp ON tp.object_id = fk.parent_object_id \
         JOIN sys.schemas sp ON sp.schema_id = tp.schema_id \
         JOIN sys.columns cp ON cp.object_id = fkc.parent_object_id AND cp.column_id = fkc.parent_column_id \
         JOIN sys.tables tr ON tr.object_id = fk.referenced_object_id \
         JOIN sys.schemas s_ref ON s_ref.schema_id = tr.schema_id \
         JOIN sys.columns cr ON cr.object_id = fkc.referenced_object_id AND cr.column_id = fkc.referenced_column_id \
         WHERE sp.name = {} \
         ORDER BY tp.name, fk.name, fkc.constraint_column_id",
        schema_expr(database)
    );
    let mut map: HashMap<String, Vec<ForeignKeyMetadata>> = HashMap::new();
    for row in fetch_rows(backend, &sql).await? {
        let table = text(&row, 1);
        let ref_schema = text(&row, 3);
        map.entry(table).or_default().push(ForeignKeyMetadata {
            name: text(&row, 0),
            column_name: text(&row, 2),
            referenced_schema: if ref_schema.is_empty() || ref_schema == database {
                None
            } else {
                Some(ref_schema)
            },
            referenced_table: text(&row, 4),
            referenced_column: text(&row, 5),
            update_rule: text(&row, 6).replace('_', " "),
            delete_rule: text(&row, 7).replace('_', " "),
        });
    }
    Ok(map)
}

async fn table_storage(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<TableStorage, PyroError> {
    let cols = table_columns(backend, database, table).await?;
    let pk = primary_key(backend, database, table).await?;
    let table_ref = SQLSERVER_DIALECT.qualify_table(Some(database), table)?;

    let mut lines: Vec<String> = cols
        .iter()
        .map(|c| {
            let mut def = format!(
                "  {} {}",
                SQLSERVER_DIALECT.quote_name(&c.name),
                c.column_type
            );
            if c.extra.contains("IDENTITY") {
                def.push_str(" IDENTITY(1,1)");
            }
            if !c.is_nullable {
                def.push_str(" NOT NULL");
            } else {
                def.push_str(" NULL");
            }
            if let Some(ref d) = c.column_default {
                def.push_str(&format!(" DEFAULT {d}"));
            }
            def
        })
        .collect();

    if !pk.columns.is_empty() {
        let pk_cols: Vec<String> = pk
            .columns
            .iter()
            .map(|c| SQLSERVER_DIALECT.quote_name(c))
            .collect();
        lines.push(format!("  PRIMARY KEY ({})", pk_cols.join(", ")));
    }

    let fks_map = foreign_keys(backend, database).await.unwrap_or_default();
    if let Some(table_fks) = fks_map.get(table) {
        let mut by_name: Vec<(String, Vec<&ForeignKeyMetadata>)> = Vec::new();
        for fk in table_fks {
            if let Some((_, list)) = by_name.iter_mut().find(|(n, _)| n == &fk.name) {
                list.push(fk);
            } else {
                by_name.push((fk.name.clone(), vec![fk]));
            }
        }
        for (fk_name, group) in by_name {
            let first = group[0];
            let local_cols: Vec<String> = group
                .iter()
                .map(|f| SQLSERVER_DIALECT.quote_name(&f.column_name))
                .collect();
            let ref_cols: Vec<String> = group
                .iter()
                .map(|f| SQLSERVER_DIALECT.quote_name(&f.referenced_column))
                .collect();
            let ref_schema = first.referenced_schema.as_deref().unwrap_or(database);
            let ref_table = SQLSERVER_DIALECT
                .qualify_table(Some(ref_schema), &first.referenced_table)
                .unwrap_or_else(|_| SQLSERVER_DIALECT.quote_name(&first.referenced_table));
            let mut fk_line = format!(
                "  CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {ref_table} ({})",
                SQLSERVER_DIALECT.quote_name(&fk_name),
                local_cols.join(", "),
                ref_cols.join(", ")
            );
            if first.delete_rule != "NO ACTION" && !first.delete_rule.is_empty() {
                fk_line.push_str(&format!(" ON DELETE {}", first.delete_rule));
            }
            if first.update_rule != "NO ACTION" && !first.update_rule.is_empty() {
                fk_line.push_str(&format!(" ON UPDATE {}", first.update_rule));
            }
            lines.push(fk_line);
        }
    }

    let mut ddl = format!("CREATE TABLE {table_ref} (\n{}\n);", lines.join(",\n"));

    if let Ok(indexes) = list_indexes(backend, database, table).await {
        for idx in indexes.into_iter().filter(|i| !i.is_primary) {
            let unique = if idx.is_unique { "UNIQUE " } else { "" };
            let idx_cols: Vec<String> = idx
                .columns
                .iter()
                .map(|c| {
                    let dir = if c.collation.as_deref() == Some("D") {
                        " DESC"
                    } else {
                        ""
                    };
                    format!("{}{dir}", SQLSERVER_DIALECT.quote_name(&c.column_name))
                })
                .collect();
            ddl.push_str(&format!(
                "\nCREATE {unique}{} INDEX {} ON {table_ref} ({});",
                idx.index_type,
                SQLSERVER_DIALECT.quote_name(&idx.key_name),
                idx_cols.join(", ")
            ));
        }
    }

    let stats_sql = format!(
        "SELECT ISNULL(SUM(CASE WHEN index_id IN (0, 1) THEN row_count ELSE 0 END), 0), \
                ISNULL(SUM(CASE WHEN index_id IN (0, 1) THEN used_page_count ELSE 0 END), 0) * 8192, \
                ISNULL(SUM(CASE WHEN index_id > 1 THEN used_page_count ELSE 0 END), 0) * 8192 \
         FROM sys.dm_db_partition_stats p \
         JOIN sys.objects o ON o.object_id = p.object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         WHERE s.name = {} AND o.name = {}",
        schema_expr(database),
        literal(table)
    );
    let (table_rows, data_length, index_length) = fetch_rows(backend, &stats_sql)
        .await
        .ok()
        .and_then(|rows| rows.into_iter().next())
        .map(|row| (integer(&row, 0), integer(&row, 1), integer(&row, 2)))
        .unwrap_or((0, 0, 0));

    let statistics = TableExtendedStats {
        table_name: table.to_string(),
        database_name: database.to_string(),
        engine: "SQL Server".to_string(),
        row_format: None,
        table_rows,
        avg_row_length: if table_rows > 0 {
            data_length / table_rows
        } else {
            0
        },
        data_length,
        index_length,
        data_free: 0,
        auto_increment: None,
        create_time: None,
        update_time: None,
        check_time: None,
        collation: None,
        comment: None,
    };
    Ok(TableStorage { statistics, ddl })
}

/// Converts CLR spatial/hierarchy columns (`hierarchyid`, `geography`, `geometry`)
/// via `.ToString()` when browsing a table so the grid displays readable text
/// instead of raw binary bytes (docs/SQLSERVER_PLAN.md, phase 2).
async fn browse_select_list(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<String, PyroError> {
    let cols = table_columns(backend, database, table).await?;
    let has_clr = cols.iter().any(|c| {
        matches!(
            c.data_type.to_ascii_lowercase().as_str(),
            "hierarchyid" | "geography" | "geometry"
        )
    });
    if !has_clr {
        return Ok("*".to_string());
    }
    let parts: Vec<String> = cols
        .iter()
        .map(|c| {
            let q = SQLSERVER_DIALECT.quote_name(&c.name);
            if matches!(
                c.data_type.to_ascii_lowercase().as_str(),
                "hierarchyid" | "geography" | "geometry"
            ) {
                format!("CASE WHEN {q} IS NULL THEN NULL ELSE {q}.ToString() END AS {q}")
            } else {
                q
            }
        })
        .collect();
    Ok(parts.join(", "))
}
