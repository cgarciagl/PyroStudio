//! PostgreSQL catalog queries (`pg_catalog`). PyroStudio's "database" level is
//! a PostgreSQL schema: the database itself is chosen in the connection
//! profile. Values are inlined as escaped literals instead of bound so the
//! same queries can also run through the PHP tunnel.

use futures_util::FutureExt;
use serde_json::Value;
use std::collections::HashMap;

use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, POSTGRES_DIALECT};
use crate::db::error::PyroError;
use crate::db::introspect::{IntrospectFuture, SchemaIntrospector, TableStorage};
use crate::db::models::{
    ColumnMetadata, DatabaseSchema, ForeignKeyMetadata, IndexColumn, IndexMetadata, PrimaryKey,
    TableExtendedStats, TableMetadata, TriggerDetail, TriggerMetadata,
};
use crate::db::query::value_to_i64;

pub struct PostgresIntrospector;

pub static POSTGRES_INTROSPECTOR: PostgresIntrospector = PostgresIntrospector;

/// Relation kinds listed as tables: tables, partitioned tables, views,
/// materialized views and foreign tables.
const LISTED_RELKINDS: &str = "('r', 'p', 'v', 'm', 'f')";

/// Schemas that belong to the server, hidden from the tree.
const SYSTEM_SCHEMA_FILTER: &str =
    "n.nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast') \
     AND n.nspname NOT LIKE 'pg\\_temp\\_%' AND n.nspname NOT LIKE 'pg\\_toast\\_temp\\_%'";

impl SchemaIntrospector for PostgresIntrospector {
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

    fn partition_parents<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
    ) -> IntrospectFuture<'a, HashMap<String, String>> {
        partition_parents(backend, database).boxed()
    }

    fn table_storage<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, TableStorage> {
        table_storage(backend, database, table).boxed()
    }
}

/// SQL expression for the schema: the given name, or the session's current
/// schema when it is blank.
fn schema_sql(database: &str) -> String {
    if database.trim().is_empty() {
        "current_schema()".to_string()
    } else {
        POSTGRES_DIALECT.string_literal(database.trim())
    }
}

pub(super) fn literal(text: &str) -> String {
    POSTGRES_DIALECT.string_literal(text)
}

/// `FROM pg_class c JOIN pg_namespace n` restricted to one relation.
pub(super) fn relation_filter(database: &str, table: &str) -> String {
    format!(
        "n.nspname = {} AND c.relname = {}",
        schema_sql(database),
        literal(table)
    )
}

async fn list_schemas(backend: &dyn DatabaseBackend) -> Result<Vec<DatabaseSchema>, PyroError> {
    let sql = format!(
        "SELECT n.nspname, \
            (SELECT count(*) FROM pg_class c \
              WHERE c.relnamespace = n.oid AND c.relkind IN {LISTED_RELKINDS} \
                AND NOT c.relispartition) \
         FROM pg_namespace n \
         WHERE {SYSTEM_SCHEMA_FILTER} \
         ORDER BY n.nspname"
    );
    Ok(fetch_rows(backend, &sql)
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
    let sql = format!(
        "SELECT c.relname, \
            CASE c.relkind WHEN 'v' THEN 'VIEW' WHEN 'm' THEN 'MATERIALIZED VIEW' \
                 WHEN 'f' THEN 'FOREIGN TABLE' ELSE 'BASE TABLE' END, \
            c.reltuples::bigint, \
            CASE WHEN c.relkind IN ('r', 'p', 'm') THEN pg_total_relation_size(c.oid) END, \
            obj_description(c.oid, 'pg_class') \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = {} AND c.relkind IN {LISTED_RELKINDS} AND NOT c.relispartition \
         ORDER BY c.relname",
        schema_sql(database)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| TableMetadata {
            name: text(row, 0),
            table_type: text(row, 1),
            engine: None,
            // -1 means the table was never analyzed.
            rows_count: optional_integer(row, 2).filter(|rows| *rows >= 0),
            data_length: optional_integer(row, 3),
            collation: None,
            comment: optional_text(row, 4).filter(|c| !c.is_empty()),
        })
        .collect())
}

async fn table_columns(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<ColumnMetadata>, PyroError> {
    let sql = format!(
        "SELECT a.attname, a.attnum, \
            CASE WHEN a.attgenerated = '' THEN pg_get_expr(d.adbin, d.adrelid) END, \
            NOT a.attnotnull, \
            format_type(a.atttypid, NULL), \
            format_type(a.atttypid, a.atttypmod), \
            CASE WHEN EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = c.oid \
                                AND k.contype = 'p' AND a.attnum = ANY (k.conkey)) THEN 'PRI' \
                 WHEN EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = c.oid \
                                AND k.contype = 'u' AND k.conkey = ARRAY[a.attnum]) THEN 'UNI' \
                 WHEN EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = c.oid \
                                AND a.attnum = ANY (i.indkey::int2[])) THEN 'MUL' \
                 ELSE '' END, \
            concat_ws(' ', \
              CASE WHEN a.attidentity <> '' \
                     OR pg_get_expr(d.adbin, d.adrelid) LIKE 'nextval(%' THEN 'auto_increment' END, \
              CASE a.attidentity WHEN 'a' THEN 'GENERATED ALWAYS AS IDENTITY' \
                                 WHEN 'd' THEN 'GENERATED BY DEFAULT AS IDENTITY' END, \
              CASE WHEN a.attgenerated = 's' \
                   THEN 'STORED GENERATED (' || pg_get_expr(d.adbin, d.adrelid) || ')' END), \
            col_description(c.oid, a.attnum), \
            CASE WHEN a.attcollation <> 0 AND a.attcollation <> t.typcollation \
                 THEN co.collname END \
         FROM pg_attribute a \
         JOIN pg_class c ON c.oid = a.attrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_type t ON t.oid = a.atttypid \
         LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         LEFT JOIN pg_collation co ON co.oid = a.attcollation \
         WHERE {} AND a.attnum > 0 AND NOT a.attisdropped \
         ORDER BY a.attnum",
        relation_filter(database, table)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| ColumnMetadata {
            name: text(row, 0),
            ordinal_position: integer(row, 1) as i32,
            column_default: optional_text(row, 2),
            is_nullable: flag(row, 3),
            data_type: text(row, 4),
            column_type: text(row, 5),
            column_key: text(row, 6),
            extra: text(row, 7),
            comment: text(row, 8),
            collation: optional_text(row, 9),
            character_set: None,
        })
        .collect())
}

async fn primary_key(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<PrimaryKey, PyroError> {
    let sql = format!(
        "SELECT a.attname \
         FROM pg_constraint k \
         JOIN pg_class c ON c.oid = k.conrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         CROSS JOIN LATERAL unnest(k.conkey) WITH ORDINALITY AS key(attnum, ord) \
         JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = key.attnum \
         WHERE {} AND k.contype = 'p' \
         ORDER BY key.ord",
        relation_filter(database, table)
    );
    Ok(PrimaryKey {
        columns: fetch_rows(backend, &sql)
            .await?
            .iter()
            .map(|row| text(row, 0))
            .collect(),
    })
}

async fn completion_schema(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, Vec<String>>, PyroError> {
    let sql = format!(
        "SELECT c.relname, a.attname \
         FROM pg_class c \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
         WHERE n.nspname = {} AND c.relkind IN {LISTED_RELKINDS} \
         ORDER BY c.relname, a.attnum",
        schema_sql(database)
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
        "SELECT ic.relname, i.indisprimary, i.indisunique, upper(am.amname), key.ord, \
            coalesce(a.attname, pg_get_indexdef(i.indexrelid, key.ord::int, true)), \
            obj_description(ic.oid, 'pg_class') \
         FROM pg_index i \
         JOIN pg_class ic ON ic.oid = i.indexrelid \
         JOIN pg_class c ON c.oid = i.indrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_am am ON am.oid = ic.relam \
         CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS key(attnum, ord) \
         LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = key.attnum AND key.attnum > 0 \
         WHERE {} AND key.ord <= i.indnkeyatts \
         ORDER BY i.indisprimary DESC, ic.relname, key.ord",
        relation_filter(database, table)
    );
    let mut indexes: Vec<IndexMetadata> = Vec::new();
    for row in fetch_rows(backend, &sql).await? {
        let name = text(&row, 0);
        let column = IndexColumn {
            seq_in_index: integer(&row, 4) as u32,
            column_name: text(&row, 5),
            sub_part: None,
            collation: None,
        };
        match indexes.iter_mut().find(|index| index.key_name == name) {
            Some(index) => index.columns.push(column),
            None => indexes.push(IndexMetadata {
                key_name: name,
                is_primary: flag(&row, 1),
                is_unique: flag(&row, 2),
                index_type: text(&row, 3),
                columns: vec![column],
                comment: optional_text(&row, 6).filter(|c| !c.is_empty()),
            }),
        }
    }
    Ok(indexes)
}

const TRIGGER_TIMING_SQL: &str = "CASE WHEN t.tgtype::int & 2 = 2 THEN 'BEFORE' \
     WHEN t.tgtype::int & 64 = 64 THEN 'INSTEAD OF' ELSE 'AFTER' END";

const TRIGGER_EVENT_SQL: &str = "concat_ws(' OR ', \
     CASE WHEN t.tgtype::int & 4 = 4 THEN 'INSERT' END, \
     CASE WHEN t.tgtype::int & 16 = 16 THEN 'UPDATE' END, \
     CASE WHEN t.tgtype::int & 8 = 8 THEN 'DELETE' END, \
     CASE WHEN t.tgtype::int & 32 = 32 THEN 'TRUNCATE' END)";

async fn list_triggers(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: Option<&str>,
) -> Result<Vec<TriggerMetadata>, PyroError> {
    let table_filter = table
        .map(|table| format!(" AND c.relname = {}", literal(table)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT t.tgname, c.relname, {TRIGGER_TIMING_SQL}, {TRIGGER_EVENT_SQL}, \
            pg_get_userbyid(c.relowner) \
         FROM pg_trigger t \
         JOIN pg_class c ON c.oid = t.tgrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE NOT t.tgisinternal AND n.nspname = {}{table_filter} \
         ORDER BY c.relname, t.tgname",
        schema_sql(database)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| TriggerMetadata {
            name: text(row, 0),
            table_name: text(row, 1),
            timing: text(row, 2),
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
    table: Option<&str>,
) -> Result<TriggerDetail, PyroError> {
    // Trigger names are unique per table: several tables of pagila have a
    // `last_updated` trigger.
    let table_filter = table
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| format!(" AND c.relname = {}", literal(t)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT t.tgname, c.relname, {TRIGGER_TIMING_SQL}, {TRIGGER_EVENT_SQL}, \
            pg_get_triggerdef(t.oid, true) \
         FROM pg_trigger t \
         JOIN pg_class c ON c.oid = t.tgrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE NOT t.tgisinternal AND n.nspname = {} AND t.tgname = {}{table_filter} \
         ORDER BY c.relname",
        schema_sql(database),
        literal(name)
    );
    let rows = fetch_rows(backend, &sql).await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!("common.db_trigger___1", name = name))
    })?;
    Ok(TriggerDetail {
        name: text(row, 0),
        table_name: text(row, 1),
        timing: text(row, 2),
        event: text(row, 3),
        ddl: format!("{};", text(row, 4)),
    })
}

fn foreign_key_action(code: &str) -> String {
    match code {
        "r" => "RESTRICT",
        "c" => "CASCADE",
        "n" => "SET NULL",
        "d" => "SET DEFAULT",
        _ => "NO ACTION",
    }
    .to_string()
}

async fn foreign_keys(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, Vec<ForeignKeyMetadata>>, PyroError> {
    let sql = format!(
        "SELECT k.conname, c.relname, a.attname, rc.relname, ra.attname, \
            k.confupdtype, k.confdeltype, \
            CASE WHEN rn.oid <> n.oid THEN rn.nspname::text END \
         FROM pg_constraint k \
         JOIN pg_class c ON c.oid = k.conrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_class rc ON rc.oid = k.confrelid \
         JOIN pg_namespace rn ON rn.oid = rc.relnamespace \
         CROSS JOIN LATERAL unnest(k.conkey, k.confkey) WITH ORDINALITY AS key(attnum, refnum, ord) \
         JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = key.attnum \
         JOIN pg_attribute ra ON ra.attrelid = k.confrelid AND ra.attnum = key.refnum \
         WHERE k.contype = 'f' AND n.nspname = {} \
         ORDER BY c.relname, k.conname, key.ord",
        schema_sql(database)
    );
    let mut keys: HashMap<String, Vec<ForeignKeyMetadata>> = HashMap::new();
    for row in fetch_rows(backend, &sql).await? {
        let referenced_schema = optional_text(&row, 7);
        keys.entry(text(&row, 1))
            .or_default()
            .push(ForeignKeyMetadata {
                name: text(&row, 0),
                column_name: text(&row, 2),
                referenced_table: text(&row, 3),
                referenced_column: text(&row, 4),
                update_rule: foreign_key_action(&text(&row, 5)),
                delete_rule: foreign_key_action(&text(&row, 6)),
                referenced_schema,
            });
    }
    Ok(keys)
}

async fn partition_parents(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, String>, PyroError> {
    let sql = format!(
        "SELECT c.relname, r.relname \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_class r ON r.oid = pg_partition_root(c.oid) \
         WHERE n.nspname = {} AND c.relispartition",
        schema_sql(database)
    );
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| (text(row, 0), text(row, 1)))
        .collect())
}

/// Statistics plus a `CREATE` statement rebuilt from the catalog: PostgreSQL
/// has no `SHOW CREATE TABLE`.
async fn table_storage(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<TableStorage, PyroError> {
    let info_sql = format!(
        "SELECT n.nspname, c.relkind, c.reltuples::bigint, \
            CASE WHEN c.relkind IN ('r', 'p', 'm') THEN pg_relation_size(c.oid) END, \
            CASE WHEN c.relkind IN ('r', 'p', 'm') THEN pg_indexes_size(c.oid) END, \
            obj_description(c.oid, 'pg_class'), \
            CASE WHEN c.relkind IN ('v', 'm') THEN pg_get_viewdef(c.oid, true) END, \
            c.oid \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE {}",
        relation_filter(database, table)
    );
    let rows = fetch_rows(backend, &info_sql).await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!("common.db_table___2", table = table))
    })?;
    let schema = text(row, 0);
    let relkind = text(row, 1);
    let comment = optional_text(row, 5).filter(|c| !c.is_empty());
    let oid = text(row, 7);

    let mut statistics = TableExtendedStats::empty(&schema, table, "PostgreSQL");
    statistics.table_rows = optional_integer(row, 2).unwrap_or(0).max(0);
    statistics.data_length = optional_integer(row, 3).unwrap_or(0);
    statistics.index_length = optional_integer(row, 4).unwrap_or(0);
    statistics.comment = comment.clone();

    let table_ref = POSTGRES_DIALECT.qualify_table(Some(&schema), table)?;
    let mut ddl = match relkind.as_str() {
        "v" => format!("CREATE OR REPLACE VIEW {table_ref} AS\n{}", text(row, 6)),
        "m" => format!("CREATE MATERIALIZED VIEW {table_ref} AS\n{}", text(row, 6)),
        _ => {
            let parts = table_ddl_parts(backend, database, table, &table_ref, &oid, true).await?;
            let mut ddl = parts.create;
            for statement in parts.indexes.iter().chain(&parts.comments) {
                ddl.push('\n');
                ddl.push_str(statement);
            }
            ddl
        }
    };
    if let Some(comment) = comment {
        let kind = match relkind.as_str() {
            "v" => "VIEW",
            "m" => "MATERIALIZED VIEW",
            _ => "TABLE",
        };
        ddl.push_str(&format!(
            "\n\nCOMMENT ON {kind} {table_ref} IS {};",
            literal(&comment)
        ));
    }
    Ok(TableStorage { statistics, ddl })
}

/// DDL of one table split by when a dump must run it: the table itself,
/// then (after the data) its indexes and foreign keys, and its comments.
pub(crate) struct TableDdlParts {
    /// `CREATE TABLE` with columns and every constraint except, when not
    /// inlined, foreign keys.
    pub create: String,
    /// `ALTER TABLE ... ADD CONSTRAINT ... FOREIGN KEY` (empty when inlined).
    pub foreign_keys: Vec<String>,
    /// `CREATE INDEX` for indexes that do not back a constraint.
    pub indexes: Vec<String>,
    /// `COMMENT ON COLUMN` statements.
    pub comments: Vec<String>,
}

/// Rebuilds a table's DDL from the catalog (PostgreSQL has no `SHOW CREATE
/// TABLE`). `table_ref` is how statements name the table; `oid` is its oid.
pub(crate) async fn table_ddl_parts(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
    table_ref: &str,
    oid: &str,
    inline_foreign_keys: bool,
) -> Result<TableDdlParts, PyroError> {
    let columns = table_columns(backend, database, table).await?;
    let mut lines: Vec<String> = Vec::new();
    for column in &columns {
        let mut line = format!(
            "  {} {}",
            POSTGRES_DIALECT.quote_name(&column.name),
            column.column_type
        );
        if let Some(collation) = &column.collation {
            line.push_str(&format!(
                " COLLATE {}",
                POSTGRES_DIALECT.quote_name(collation)
            ));
        }
        let extra = column.extra.as_str();
        if let Some(identity) = [
            "GENERATED ALWAYS AS IDENTITY",
            "GENERATED BY DEFAULT AS IDENTITY",
        ]
        .into_iter()
        .find(|clause| extra.contains(clause))
        {
            line.push_str(&format!(" {identity}"));
        } else if let Some(start) = extra.find("STORED GENERATED (") {
            let expression = extra[start + "STORED GENERATED (".len()..]
                .strip_suffix(')')
                .unwrap_or_default();
            line.push_str(&format!(" GENERATED ALWAYS AS ({expression}) STORED"));
        } else if let Some(default) = &column.column_default {
            line.push_str(&format!(" DEFAULT {default}"));
        }
        if !column.is_nullable {
            line.push_str(" NOT NULL");
        }
        lines.push(line);
    }

    let constraints_sql = format!(
        "SELECT conname, pg_get_constraintdef(oid, true), contype::text FROM pg_constraint \
         WHERE conrelid = {oid} AND contype IN ('p', 'u', 'f', 'c', 'x') \
         ORDER BY CASE contype WHEN 'p' THEN 0 WHEN 'u' THEN 1 WHEN 'c' THEN 2 ELSE 3 END, conname",
        oid = sql_oid(oid)?
    );
    let mut foreign_keys = Vec::new();
    for row in fetch_rows(backend, &constraints_sql).await? {
        let name = POSTGRES_DIALECT.quote_name(&text(&row, 0));
        let definition = text(&row, 1);
        if text(&row, 2) == "f" && !inline_foreign_keys {
            foreign_keys.push(format!(
                "ALTER TABLE {table_ref} ADD CONSTRAINT {name} {definition};"
            ));
        } else {
            lines.push(format!("  CONSTRAINT {name} {definition}"));
        }
    }
    let create = format!("CREATE TABLE {table_ref} (\n{}\n);", lines.join(",\n"));

    // Indexes that do not back a constraint.
    let indexes_sql = format!(
        "SELECT pg_get_indexdef(i.indexrelid) FROM pg_index i \
         WHERE i.indrelid = {oid} AND NOT EXISTS ( \
            SELECT 1 FROM pg_constraint k WHERE k.conindid = i.indexrelid) \
         ORDER BY i.indexrelid",
        oid = sql_oid(oid)?
    );
    let indexes = fetch_rows(backend, &indexes_sql)
        .await?
        .iter()
        .map(|row| format!("{};", text(row, 0)))
        .collect();
    let comments = columns
        .iter()
        .filter(|c| !c.comment.is_empty())
        .map(|column| {
            format!(
                "COMMENT ON COLUMN {table_ref}.{} IS {};",
                POSTGRES_DIALECT.quote_name(&column.name),
                literal(&column.comment)
            )
        })
        .collect();
    Ok(TableDdlParts {
        create,
        foreign_keys,
        indexes,
        comments,
    })
}

/// An oid read back from the catalog, checked before it is inlined.
pub(super) fn sql_oid(oid: &str) -> Result<&str, PyroError> {
    if !oid.is_empty() && oid.chars().all(|c| c.is_ascii_digit()) {
        Ok(oid)
    } else {
        Err(PyroError::Database(crate::tr!(
            "db.postgres.introspector.__3",
            oid = oid
        )))
    }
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

fn optional_integer(row: &[Value], index: usize) -> Option<i64> {
    row.get(index).and_then(value_to_i64)
}

fn integer(row: &[Value], index: usize) -> i64 {
    optional_integer(row, index).unwrap_or(0)
}

/// Booleans arrive in their text form (`t` / `f`).
fn flag(row: &[Value], index: usize) -> bool {
    matches!(row.get(index), Some(Value::Bool(true)))
        || matches!(text(row, index).as_str(), "t" | "true" | "1")
}

/// Labels of each enum-typed column of a table, in the type's order.
pub async fn column_enum_values(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<(String, Vec<String>)>, PyroError> {
    let sql = format!(
        "SELECT a.attname, e.enumlabel \
         FROM pg_attribute a \
         JOIN pg_class c ON c.oid = a.attrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_enum e ON e.enumtypid = a.atttypid \
         WHERE {} AND a.attnum > 0 AND NOT a.attisdropped \
         ORDER BY a.attnum, e.enumsortorder",
        relation_filter(database, table)
    );
    let mut columns: Vec<(String, Vec<String>)> = Vec::new();
    for row in fetch_rows(backend, &sql).await? {
        let (column, label) = (text(&row, 0), text(&row, 1));
        match columns.last_mut() {
            Some((name, labels)) if *name == column => labels.push(label),
            _ => columns.push((column, vec![label])),
        }
    }
    Ok(columns)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_schema_means_the_current_schema() {
        assert_eq!(schema_sql(""), "current_schema()");
        assert_eq!(schema_sql("ventas"), "'ventas'");
        assert_eq!(schema_sql("o'neil"), "'o''neil'");
    }

    #[test]
    fn decodes_foreign_key_actions() {
        assert_eq!(foreign_key_action("c"), "CASCADE");
        assert_eq!(foreign_key_action("a"), "NO ACTION");
        assert_eq!(foreign_key_action("n"), "SET NULL");
    }

    #[test]
    fn only_numeric_oids_are_inlined() {
        assert!(sql_oid("16384").is_ok());
        assert!(sql_oid("1; DROP TABLE x").is_err());
        assert!(sql_oid("").is_err());
    }

    #[test]
    fn reads_text_booleans() {
        let row = vec![
            Value::String("t".into()),
            Value::String("f".into()),
            Value::Null,
        ];
        assert!(flag(&row, 0));
        assert!(!flag(&row, 1));
        assert!(!flag(&row, 2));
    }
}
