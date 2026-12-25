//! Visual schema designer backend.
//!
//! The designer edits a [`DesignedSchema`] (tables, columns, primary keys and
//! foreign keys). This module compares it with the physical schema and builds
//! a reversible migration for MariaDB/MySQL:
//!
//! * `UP` creates tables in topological (dependency) order, alters columns,
//!   keys and foreign keys, and drops what the design no longer has.
//! * `DOWN` is the same diff computed in the opposite direction, so it is
//!   symmetric by construction.
//! * Circular table dependencies are rejected, and every change that can lose
//!   or truncate data produces a warning.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use serde::{Deserialize, Serialize};

use super::backend::DatabaseBackend;
use super::dialect::{
    AlterStrategy, ColumnRename, DdlRules, Dialect, ModifyColumn, SQLITE_DIALECT,
};
use super::engine::DbEngine;
use super::error::PyroError;
use super::introspect::introspector;
use super::models::{ColumnMetadata, MigrationStatement, ScriptExecutionResult};
use super::safe_mode::DangerLevel;
use super::sql_utils::sql_string_literal;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DesignColumn {
    pub name: String,
    /// Name in the database when the design was loaded; differs from `name` on a rename.
    #[serde(default)]
    pub original_name: Option<String>,
    pub column_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub auto_increment: bool,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub comment: String,
    /// `default_value` is an SQL expression (`uuid()`, `(datetime('now'))`), not a literal.
    #[serde(default)]
    pub default_is_expression: bool,
    /// MySQL `ON UPDATE` expression (`current_timestamp()`), kept on MODIFY.
    #[serde(default)]
    pub on_update: Option<String>,
    /// MySQL column collation, kept on MODIFY.
    #[serde(default)]
    pub collation: Option<String>,
    /// MySQL character set chosen explicitly (column editor); the collation implies it otherwise.
    #[serde(default)]
    pub charset: Option<String>,
    /// Generated (virtual/stored) column: its expression is not modeled, so it cannot be altered here.
    #[serde(default)]
    pub generated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DesignForeignKey {
    /// Constraint name; generated when empty.
    pub name: String,
    pub columns: Vec<String>,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
    #[serde(default)]
    pub on_delete: String,
    #[serde(default)]
    pub on_update: String,
    /// Schema of the referenced table when it is not the edited one; that
    /// table is outside the design and is referenced qualified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referenced_schema: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DesignTable {
    pub name: String,
    /// Name in the database when the design was loaded; differs from `name` on a rename.
    #[serde(default)]
    pub original_name: Option<String>,
    pub columns: Vec<DesignColumn>,
    #[serde(default)]
    pub foreign_keys: Vec<DesignForeignKey>,
    /// SQLite: `CREATE INDEX` / `CREATE TRIGGER` statements re-created after a table rebuild.
    #[serde(default)]
    pub preserved_sql: Vec<String>,
    /// SQLite: why this table cannot be rebuilt without losing structure (CHECK, UNIQUE…).
    #[serde(default)]
    pub rebuild_blocker: Option<String>,
    /// SQLite: original `CREATE TABLE`, rewritten (not regenerated) when only columns change.
    #[serde(default)]
    pub create_sql: Option<String>,
    /// Name of the primary key constraint (PostgreSQL drops it by name).
    #[serde(default)]
    pub primary_key_name: Option<String>,
    /// DuckDB: indexes, constraints and sequences to keep when the table is
    /// created again.
    #[serde(skip)]
    pub duckdb: Option<super::duckdb::design::TableExtras>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DesignedSchema {
    pub tables: Vec<DesignTable>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SchemaMigration {
    pub up: Vec<MigrationStatement>,
    pub down: Vec<MigrationStatement>,
    pub up_sql: String,
    pub down_sql: String,
    pub warnings: Vec<String>,
    pub has_changes: bool,
}

const FK_ACTIONS: [&str; 5] = [
    "RESTRICT",
    "CASCADE",
    "SET NULL",
    "NO ACTION",
    "SET DEFAULT",
];

pub(crate) fn qi(engine: DbEngine, name: &str) -> String {
    engine.dialect().quote_name(name)
}

thread_local! {
    /// Schema the migration being built targets (SQL Server only: it has no
    /// session schema, so every table name is qualified with it).
    static TARGET_SCHEMA: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Sets the schema that [`qt`] qualifies tables with until it is dropped.
pub(crate) struct TargetSchemaGuard(Option<String>);

impl TargetSchemaGuard {
    pub(crate) fn set(engine: DbEngine, schema: &str) -> Self {
        let value = (engine == DbEngine::SqlServer && !schema.trim().is_empty())
            .then(|| schema.trim().to_string());
        TargetSchemaGuard(TARGET_SCHEMA.with(|cell| cell.replace(value)))
    }
}

impl Drop for TargetSchemaGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        TARGET_SCHEMA.with(|cell| *cell.borrow_mut() = previous);
    }
}

fn target_schema() -> Option<String> {
    TARGET_SCHEMA.with(|cell| cell.borrow().clone())
}

/// A table of the edited schema: qualified on SQL Server, bare elsewhere
/// (the session schema / search path resolves it).
pub(crate) fn qt(engine: DbEngine, table: &str) -> String {
    match target_schema() {
        Some(schema) if engine == DbEngine::SqlServer => {
            format!("{}.{}", qi(engine, &schema), qi(engine, table))
        }
        _ => qi(engine, table),
    }
}

/// `schema.table` as an `N'...'` literal for SQL Server catalog functions.
fn tsql_object_literal(table: &str) -> String {
    sql_string_literal(
        DbEngine::SqlServer.dialect(),
        &qt(DbEngine::SqlServer, table),
    )
}

/// SQL Server: drops the default constraint of `column`, whatever its name.
pub(crate) fn tsql_drop_default(table: &str, column: &str) -> String {
    let engine = DbEngine::SqlServer;
    let object = tsql_object_literal(table);
    let alter = sql_string_literal(
        engine.dialect(),
        &format!("ALTER TABLE {} DROP CONSTRAINT ", qt(engine, table)),
    );
    format!(
        "DECLARE @pyro_df nvarchar(300) = (SELECT QUOTENAME(d.name) FROM sys.default_constraints d \
         WHERE d.parent_object_id = OBJECT_ID({object}) \
         AND d.parent_column_id = COLUMNPROPERTY(OBJECT_ID({object}), {}, 'ColumnId'));\n\
         IF @pyro_df IS NOT NULL EXEC({alter} + @pyro_df);",
        sql_string_literal(engine.dialect(), column)
    )
}

/// SQL Server: replaces the `MS_Description` of a column (empty removes it).
fn tsql_column_comment(table: &str, column: &str, comment: &str) -> String {
    let engine = DbEngine::SqlServer;
    let lit = |text: &str| sql_string_literal(engine.dialect(), text);
    let schema = target_schema().unwrap_or_else(|| "dbo".to_string());
    let target = format!(
        "@level0type = N'SCHEMA', @level0name = {}, @level1type = N'TABLE', @level1name = {}, \
         @level2type = N'COLUMN', @level2name = {}",
        lit(&schema),
        lit(table),
        lit(column)
    );
    let object = tsql_object_literal(table);
    let mut sql = format!(
        "IF EXISTS (SELECT 1 FROM sys.extended_properties WHERE class = 1 AND name = N'MS_Description' \
         AND major_id = OBJECT_ID({object}) \
         AND minor_id = COLUMNPROPERTY(OBJECT_ID({object}), {}, 'ColumnId')) \
         EXEC sys.sp_dropextendedproperty @name = N'MS_Description', {target};",
        lit(column)
    );
    if !comment.is_empty() {
        sql.push_str(&format!(
            "\nEXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = {}, {target};",
            lit(comment)
        ));
    }
    sql
}

fn ddl(engine: DbEngine) -> &'static DdlRules {
    engine.dialect().ddl()
}

pub(crate) fn key(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

fn invalid(message: impl Into<String>) -> PyroError {
    PyroError::InvalidOperation(message.into())
}

// ---------------------------------------------------------------------------
// Loading the physical schema
// ---------------------------------------------------------------------------

fn is_timestamp_keyword(value: &str) -> bool {
    let upper = value.trim().to_ascii_uppercase();
    upper == "NOW()"
        || upper == "CURRENT_TIMESTAMP"
        || upper == "CURRENT_TIME"
        || upper == "CURRENT_DATE"
        || upper == "LOCALTIMESTAMP"
        || upper == "SYSDATE"
        || upper == "SYSTIMESTAMP"
        || upper
            .strip_prefix("CURRENT_TIMESTAMP(")
            .or_else(|| upper.strip_prefix("NOW("))
            .and_then(|rest| rest.strip_suffix(')'))
            .is_some_and(|digits| digits.chars().all(|c| c.is_ascii_digit()))
}

/// Splits a reported default into the plain value and whether it is an expression.
///
/// * MariaDB quotes string literals (`'abc'`) and leaves expressions bare (`uuid()`).
/// * MySQL 8 leaves literals bare and flags expressions with `DEFAULT_GENERATED`.
/// * SQLite reports the default exactly as written in `CREATE TABLE`.
pub(crate) fn parse_default(
    engine: DbEngine,
    raw: Option<String>,
    extra: &str,
) -> (Option<String>, bool) {
    let Some(value) = raw else {
        return (None, false);
    };
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("null") {
        return (None, false);
    }
    if engine == DbEngine::Postgres {
        return parse_postgres_default(trimmed);
    }
    if engine == DbEngine::SqlServer {
        return parse_sqlserver_default(trimmed);
    }
    if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        return (
            Some(trimmed[1..trimmed.len() - 1].replace("''", "'")),
            false,
        );
    }
    if trimmed.parse::<f64>().is_ok() {
        return (Some(trimmed.to_string()), false);
    }
    // Oracle reports the default as written: anything but a literal is an
    // expression (`SYSDATE`, `SYS_GUID()`, `TRUE`).
    let is_expression = ddl(engine).defaults_verbatim
        || matches!(engine, DbEngine::Oracle | DbEngine::Firebird)
        || extra.to_ascii_lowercase().contains("default_generated")
        || is_timestamp_keyword(trimmed)
        || trimmed.ends_with(')');
    (
        Some(if is_expression {
            trimmed.to_string()
        } else {
            value
        }),
        is_expression,
    )
}

/// PostgreSQL catalog defaults (`pg_get_expr`): literals carry a cast
/// (`'abc'::character varying`, `'-1'::integer`); anything else is an
/// expression kept verbatim (`now()`, `true`, `ARRAY[]::text[]`).
fn parse_postgres_default(trimmed: &str) -> (Option<String>, bool) {
    if trimmed.to_ascii_uppercase().starts_with("NULL::") {
        return (None, false);
    }
    if let Some(body) = trimmed.strip_prefix('\'') {
        // The literal ends at the last quote; only a `::type` cast may follow.
        if let Some(end) = body.rfind('\'') {
            let rest = body[end + 1..].trim();
            if rest.is_empty() || (rest.starts_with("::") && !rest.contains('\'')) {
                return (Some(body[..end].replace("''", "'")), false);
            }
        }
    }
    if trimmed.parse::<f64>().is_ok() {
        return (Some(trimmed.to_string()), false);
    }
    (Some(trimmed.to_string()), true)
}

/// SQL Server catalog defaults are wrapped in parentheses (`((0))`,
/// `(N'abc')`, `(getdate())`): literals lose them, expressions keep the rest.
fn parse_sqlserver_default(trimmed: &str) -> (Option<String>, bool) {
    let bare = bare_expression(trimmed);
    let quoted = bare
        .strip_prefix('N')
        .or_else(|| bare.strip_prefix('n'))
        .filter(|rest| rest.starts_with('\''))
        .unwrap_or(bare);
    if quoted.len() >= 2 && quoted.starts_with('\'') && quoted.ends_with('\'') {
        let body = &quoted[1..quoted.len() - 1];
        // One literal, not `'a' + 'b'`: every inner quote is doubled.
        if !body.replace("''", "").contains('\'') {
            return (Some(body.replace("''", "'")), false);
        }
    }
    if bare.parse::<f64>().is_ok() {
        return (Some(bare.to_string()), false);
    }
    if bare.eq_ignore_ascii_case("null") {
        return (None, false);
    }
    (Some(bare.to_string()), true)
}

/// `ON UPDATE current_timestamp()` from a MySQL `EXTRA` value.
fn parse_on_update(extra: &str) -> Option<String> {
    let lower = extra.to_ascii_lowercase();
    let start = lower.find("on update ")? + "on update ".len();
    let expression: String = extra[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '(' | ')'))
        .collect();
    (!expression.is_empty()).then_some(expression)
}

/// Generated (computed) column: MySQL/MariaDB `VIRTUAL`/`STORED`/`PERSISTENT`,
/// PostgreSQL `STORED`, SQL Server `COMPUTED` and Firebird `COMPUTED BY`.
/// Their values cannot be inserted or copied, only recomputed by the server.
pub(crate) fn is_generated_extra(extra: &str) -> bool {
    let lower = extra.to_ascii_lowercase();
    lower.contains("virtual")
        || lower.contains("stored")
        || lower.contains("persistent")
        || lower.contains("computed")
}

static SQLITE_REBUILD_BLOCKERS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"(?i)\bCHECK\b", "db.schema_design.blocker.check"),
        (r"(?i)\bUNIQUE\b", "db.schema_design.blocker.unique"),
        (r"(?i)\bCOLLATE\b", "db.schema_design.blocker.collate"),
        (r"(?i)\bGENERATED\b|\bAS\s*\(", "db.schema_design._b1"),
        (r"(?i)\bWITHOUT\s+ROWID\b", "WITHOUT ROWID"),
    ]
    .into_iter()
    .map(|(pattern, label)| (Regex::new(pattern).expect("valid regex"), label))
    .collect()
});

/// Why recreating a SQLite table from the design model would drop part of its definition.
fn sqlite_rebuild_blocker(table_sql: &str) -> Option<String> {
    // Labels are catalog keys; a label that is not one ("WITHOUT ROWID") is shown as is.
    let found: Vec<String> = SQLITE_REBUILD_BLOCKERS
        .iter()
        .filter(|(regex, _)| regex.is_match(table_sql))
        .map(|(_, label)| crate::i18n::translate(label, &[]))
        .collect();
    (!found.is_empty()).then(|| found.join(", "))
}

pub(crate) struct SqliteTableExtras {
    pub(crate) table_sql: String,
    preserved_sql: Vec<String>,
}

/// `CREATE TABLE` text plus index and trigger definitions per table (lowercase key).
pub(crate) async fn sqlite_table_extras(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, SqliteTableExtras>, PyroError> {
    let schema = if database.trim().is_empty() {
        "main"
    } else {
        database.trim()
    };
    let catalog = SQLITE_DIALECT.qualify_table(Some(schema), "sqlite_master")?;
    let sql = format!(
        "SELECT type, tbl_name, sql FROM {catalog} WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY type DESC, name"
    );
    let text = |value: Option<&serde_json::Value>| match value {
        Some(serde_json::Value::String(text)) => text.clone(),
        _ => String::new(),
    };
    let mut extras: HashMap<String, SqliteTableExtras> = HashMap::new();
    for row in backend.execute_query(&sql, None).await?.rows {
        let kind = text(row.first());
        let table = key(&text(row.get(1)));
        let definition = text(row.get(2));
        let entry = extras.entry(table).or_insert_with(|| SqliteTableExtras {
            table_sql: String::new(),
            preserved_sql: Vec::new(),
        });
        match kind.as_str() {
            "table" => entry.table_sql = definition,
            "index" | "trigger" => entry.preserved_sql.push(definition),
            _ => {}
        }
    }
    Ok(extras)
}

/// Column metadata as a design column: plain default plus expression flag,
/// `ON UPDATE`, collation and generated flag. Shared by the designer, the
/// column editor and schema comparison so all of them read columns the same way.
pub(crate) fn design_column(
    engine: DbEngine,
    c: ColumnMetadata,
    has_autoincrement: bool,
) -> DesignColumn {
    let (mut default_value, mut default_is_expression) =
        parse_default(engine, c.column_default, &c.extra);
    let rules = ddl(engine);
    let auto_increment =
        c.extra.to_ascii_lowercase().contains("auto_increment") && has_autoincrement;
    // A serial column's `nextval(...)` default is its auto-increment.
    if auto_increment
        && default_value
            .as_deref()
            .is_some_and(|d| d.to_ascii_lowercase().starts_with("nextval("))
    {
        default_value = None;
        default_is_expression = false;
    }
    DesignColumn {
        primary_key: c.column_key.eq_ignore_ascii_case("PRI"),
        auto_increment,
        default_value,
        default_is_expression,
        on_update: if rules.on_update {
            parse_on_update(&c.extra)
        } else {
            None
        },
        collation: if rules.column_charset {
            c.collation.filter(|v| !v.is_empty())
        } else {
            None
        },
        charset: None,
        generated: rules.generated_columns && is_generated_extra(&c.extra),
        original_name: Some(c.name.clone()),
        name: c.name,
        column_type: c.column_type,
        nullable: c.is_nullable,
        comment: c.comment,
    }
}

/// Primary key constraint name of each table of a PostgreSQL schema.
async fn postgres_primary_key_names(
    backend: &dyn DatabaseBackend,
    schema: &str,
) -> Result<HashMap<String, String>, PyroError> {
    let schema = if schema.trim().is_empty() {
        "public"
    } else {
        schema
    };
    let sql = format!(
        "SELECT c.relname::text, k.conname::text FROM pg_constraint k \
         JOIN pg_class c ON c.oid = k.conrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE k.contype = 'p' AND n.nspname = {}",
        sql_string_literal(backend.engine().dialect(), schema)
    );
    Ok(backend
        .execute_query(&sql, None)
        .await?
        .rows
        .into_iter()
        .filter_map(|row| {
            let text = |i: usize| row.get(i).and_then(|v| v.as_str()).map(str::to_string);
            Some((text(0)?, text(1)?))
        })
        .collect())
}

/// Primary key constraint name of each table of a SQL Server schema.
async fn sqlserver_primary_key_names(
    backend: &dyn DatabaseBackend,
    schema: &str,
) -> Result<HashMap<String, String>, PyroError> {
    let schema = if schema.trim().is_empty() {
        "dbo"
    } else {
        schema
    };
    let sql = format!(
        "SELECT t.name, k.name FROM sys.key_constraints k \
         JOIN sys.tables t ON t.object_id = k.parent_object_id \
         WHERE k.type = 'PK' AND SCHEMA_NAME(t.schema_id) = {}",
        sql_string_literal(backend.engine().dialect(), schema)
    );
    Ok(backend
        .execute_query(&sql, None)
        .await?
        .rows
        .into_iter()
        .filter_map(|row| {
            let text = |i: usize| row.get(i).and_then(|v| v.as_str()).map(str::to_string);
            Some((text(0)?, text(1)?))
        })
        .collect())
}

/// Primary key constraint name of each table of a Firebird database.
async fn firebird_primary_key_names(
    backend: &dyn DatabaseBackend,
) -> Result<HashMap<String, String>, PyroError> {
    let sql = "SELECT TRIM(RDB$RELATION_NAME), TRIM(RDB$CONSTRAINT_NAME) \
               FROM RDB$RELATION_CONSTRAINTS \
               WHERE RDB$CONSTRAINT_TYPE = 'PRIMARY KEY'";
    Ok(backend
        .execute_query(sql, None)
        .await?
        .rows
        .into_iter()
        .filter_map(|row| {
            let text = |i: usize| row.get(i).and_then(|v| v.as_str()).map(str::to_string);
            Some((text(0)?, text(1)?))
        })
        .collect())
}

/// Reads the physical schema of `database` as a design model (views excluded).
pub async fn fetch_design_schema(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<DesignedSchema, PyroError> {
    let engine = backend.engine();
    let schema = introspector(backend);
    let mut sqlite_extras = if ddl(engine).alter_strategy == AlterStrategy::RebuildTable {
        sqlite_table_extras(backend, database).await?
    } else {
        HashMap::new()
    };
    let mut primary_key_names = match engine {
        DbEngine::Postgres => postgres_primary_key_names(backend, database).await?,
        DbEngine::Firebird => firebird_primary_key_names(backend).await?,
        DbEngine::SqlServer => sqlserver_primary_key_names(backend, database).await?,
        _ => HashMap::new(),
    };
    let mut duckdb_extras = if engine == DbEngine::DuckDb {
        super::duckdb::design::table_extras(backend, database).await?
    } else {
        HashMap::new()
    };
    let mut tables = Vec::new();
    for meta in schema.list_tables(backend, database).await? {
        if meta.table_type.to_ascii_uppercase().contains("VIEW") {
            continue;
        }
        let extras = sqlite_extras.remove(&key(&meta.name));
        // SQLite reports every rowid alias as auto-increment; only AUTOINCREMENT is.
        let has_autoincrement = extras
            .as_ref()
            .is_none_or(|e| e.table_sql.to_ascii_uppercase().contains("AUTOINCREMENT"));
        let columns = schema
            .table_columns(backend, database, &meta.name)
            .await?
            .into_iter()
            .map(|c| design_column(engine, c, has_autoincrement))
            .collect();
        let (preserved_sql, rebuild_blocker, create_sql) = match extras {
            Some(e) => {
                let blocker = sqlite_rebuild_blocker(&e.table_sql);
                (e.preserved_sql, blocker, Some(e.table_sql))
            }
            None => (Vec::new(), None, None),
        };
        tables.push(DesignTable {
            original_name: Some(meta.name.clone()),
            primary_key_name: primary_key_names.remove(&meta.name),
            duckdb: duckdb_extras.remove(&key(&meta.name)),
            name: meta.name,
            columns,
            foreign_keys: Vec::new(),
            preserved_sql,
            rebuild_blocker,
            create_sql,
        });
    }
    tables.sort_by(|a, b| a.name.cmp(&b.name));

    for (table, fks) in schema.foreign_keys(backend, database).await? {
        let Some(target) = tables.iter_mut().find(|t| t.name == table) else {
            continue;
        };
        for fk in fks {
            match target
                .foreign_keys
                .iter_mut()
                .find(|existing| existing.name == fk.name)
            {
                Some(existing) => {
                    existing.columns.push(fk.column_name);
                    existing.referenced_columns.push(fk.referenced_column);
                }
                None => target.foreign_keys.push(DesignForeignKey {
                    name: fk.name,
                    columns: vec![fk.column_name],
                    referenced_table: fk.referenced_table,
                    referenced_columns: vec![fk.referenced_column],
                    on_delete: fk.delete_rule,
                    on_update: fk.update_rule,
                    referenced_schema: fk.referenced_schema,
                }),
            }
        }
    }
    Ok(DesignedSchema { tables })
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// A column type as SQL text: letters, digits, `_`, spaces, commas and parentheses,
/// plus quoted values and names (`enum('sí','no')`, `STRUCT("a b" INTEGER)`) that may hold any character but a backslash.
pub(crate) fn is_safe_column_type(column_type: &str) -> bool {
    let t = column_type.trim();
    if t.is_empty() || t.len() > 2000 {
        return false;
    }
    let mut quote = None;
    for c in t.chars() {
        if let Some(open) = quote {
            match c {
                '\\' => return false,
                c if c == open => quote = None,
                _ => {}
            }
        } else {
            match c {
                '\'' | '"' => quote = Some(c),
                c if c.is_ascii_alphanumeric()
                    || matches!(c, ' ' | ',' | '(' | ')' | '_' | '[' | ']' | '.') => {}
                _ => return false,
            }
        }
    }
    quote.is_none()
}

/// Expressions are copied verbatim, so they must stay one SQL fragment.
pub(crate) fn is_safe_expression(expression: &str) -> bool {
    let e = expression.trim();
    !e.is_empty() && e.len() <= 500 && !e.contains(';') && !e.contains("--") && !e.contains("/*")
}

pub(crate) fn is_safe_word(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '(' | ')'))
}

/// MySQL identifiers are limited to 64 characters.
pub(crate) const MAX_IDENTIFIER: usize = 64;

/// `fk_<table>_<columns>`, shortened with a hash suffix and numbered until unused.
pub(crate) fn generated_fk_name(
    table: &str,
    columns: &[String],
    taken: &HashSet<String>,
) -> String {
    let base = format!("fk_{}_{}", table, columns.join("_"));
    let base = if base.chars().count() > MAX_IDENTIFIER {
        let hash = base
            .bytes()
            .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        let prefix: String = base.chars().take(MAX_IDENTIFIER - 9).collect();
        format!("{prefix}_{hash:08x}")
    } else {
        base
    };
    let mut candidate = base.clone();
    let mut n = 2;
    while taken.contains(&key(&candidate)) {
        let suffix = format!("_{n}");
        let prefix: String = base.chars().take(MAX_IDENTIFIER - suffix.len()).collect();
        candidate = format!("{prefix}{suffix}");
        n += 1;
    }
    candidate
}

fn normalize_action(action: &str) -> Result<String, PyroError> {
    let upper = action.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return Ok("RESTRICT".to_string());
    }
    if FK_ACTIONS.contains(&upper.as_str()) {
        Ok(upper)
    } else {
        Err(invalid(crate::tr!("db.schema_design.__1", action = action)))
    }
}

/// Validates the design and fills generated names, so statements are always valid DDL.
fn normalize_design(design: &DesignedSchema) -> Result<DesignedSchema, PyroError> {
    let mut schema = design.clone();
    let mut table_names = HashSet::new();
    for table in &schema.tables {
        if table.name.trim().is_empty() {
            return Err(invalid(&crate::tr!("db.schema_design.__2")));
        }
        if !table_names.insert(key(&table.name)) {
            return Err(invalid(crate::tr!(
                "db.schema_design._b2",
                name = table.name
            )));
        }
    }
    let snapshot = schema.clone();
    // Constraint names are unique per database in MySQL: keep the first use of a
    // name and rename later duplicates or empty names.
    let mut fk_names: HashSet<String> = HashSet::new();
    for table in &mut schema.tables {
        if table.columns.is_empty() {
            return Err(invalid(crate::tr!(
                "db.schema_design.__3",
                name = table.name
            )));
        }
        let mut column_names = HashSet::new();
        let mut auto_increment = 0;
        for column in &table.columns {
            if column.name.trim().is_empty() {
                return Err(invalid(crate::tr!(
                    "db.schema_design.__4",
                    name = table.name
                )));
            }
            if !column_names.insert(key(&column.name)) {
                return Err(invalid(crate::tr!(
                    "db.schema_design._b3",
                    name = column.name,
                    name2 = table.name
                )));
            }
            if !is_safe_column_type(&column.column_type) {
                return Err(invalid(crate::tr!(
                    "db.schema_design.__5",
                    name = table.name,
                    name2 = column.name
                )));
            }
            if column.default_is_expression
                && column
                    .default_value
                    .as_deref()
                    .is_some_and(|d| !is_safe_expression(d))
            {
                return Err(invalid(crate::tr!(
                    "db.schema_design.__6",
                    name = table.name,
                    name2 = column.name
                )));
            }
            if column
                .on_update
                .as_deref()
                .is_some_and(|v| !is_safe_word(v))
                || column
                    .collation
                    .as_deref()
                    .is_some_and(|v| !is_safe_word(v))
                || column.charset.as_deref().is_some_and(|v| !is_safe_word(v))
            {
                return Err(invalid(crate::tr!(
                    "db.schema_design.__7",
                    name = table.name,
                    name2 = column.name
                )));
            }
            if column.auto_increment {
                auto_increment += 1;
                if !column.primary_key {
                    return Err(invalid(crate::tr!(
                        "db.schema_design.__8",
                        name = table.name,
                        name2 = column.name
                    )));
                }
            }
        }
        if auto_increment > 1 {
            return Err(invalid(crate::tr!(
                "db.schema_design.__9",
                name = table.name
            )));
        }

        for fk in &mut table.foreign_keys {
            if fk.columns.is_empty() || fk.columns.len() != fk.referenced_columns.len() {
                return Err(invalid(crate::tr!(
                    "db.schema_design.__10",
                    name = table.name
                )));
            }
            for column in &fk.columns {
                if !column_names.contains(&key(column)) {
                    return Err(invalid(crate::tr!(
                        "db.schema_design.__11",
                        name = table.name,
                        column = column
                    )));
                }
            }
            if fk.referenced_schema.is_some() {
                // A table of another schema: the server checks it.
                continue;
            }
            let target = snapshot
                .tables
                .iter()
                .find(|t| key(&t.name) == key(&fk.referenced_table))
                .ok_or_else(|| {
                    invalid(crate::tr!(
                        "db.schema_design.__12",
                        name = table.name,
                        referenced_table = fk.referenced_table
                    ))
                })?;
            for column in &fk.referenced_columns {
                if !target.columns.iter().any(|c| key(&c.name) == key(column)) {
                    return Err(invalid(crate::tr!(
                        "db.schema_design.__13",
                        name = target.name,
                        column = column
                    )));
                }
            }
            let name = fk.name.trim();
            if name.is_empty()
                || name.chars().count() > MAX_IDENTIFIER
                || fk_names.contains(&key(name))
            {
                fk.name = generated_fk_name(&table.name, &fk.columns, &fk_names);
            }
            fk_names.insert(key(&fk.name));
            fk.on_delete = normalize_action(&fk.on_delete)?;
            fk.on_update = normalize_action(&fk.on_update)?;
        }
    }
    Ok(schema)
}

// ---------------------------------------------------------------------------
// SQL fragments
// ---------------------------------------------------------------------------

pub(crate) fn default_sql(engine: DbEngine, value: &str, is_expression: bool) -> String {
    let trimmed = value.trim();
    if is_expression {
        let bare = is_timestamp_keyword(trimmed)
            || trimmed.starts_with('(')
            || matches!(
                trimmed.to_ascii_uppercase().as_str(),
                "NULL" | "TRUE" | "FALSE"
            );
        return if bare {
            trimmed.to_string()
        } else {
            format!("({trimmed})")
        };
    }
    if trimmed.eq_ignore_ascii_case("NULL")
        || is_timestamp_keyword(trimmed)
        || trimmed.parse::<f64>().is_ok()
    {
        trimmed.to_string()
    } else {
        sql_string_literal(engine.dialect(), trimmed)
    }
}

pub(crate) fn column_sql(
    engine: DbEngine,
    column: &DesignColumn,
    with_auto_increment: bool,
) -> String {
    let rules = ddl(engine);
    let collation = match rules.column_charset {
        true => {
            let charset = column
                .charset
                .as_deref()
                .map(|c| format!(" CHARACTER SET {c}"))
                .unwrap_or_default();
            let collate = column
                .collation
                .as_deref()
                .map(|c| format!(" COLLATE {c}"))
                .unwrap_or_default();
            format!("{charset}{collate}")
        }
        false => String::new(),
    };
    let null_sql = if column.nullable {
        if engine == DbEngine::Firebird {
            ""
        } else {
            "NULL"
        }
    } else {
        "NOT NULL"
    };
    let mut sql = format!(
        "{} {}{}",
        qi(engine, &column.name),
        column.column_type.trim(),
        collation,
    );
    if !rules.null_after_default && !null_sql.is_empty() {
        sql.push(' ');
        sql.push_str(null_sql);
    }
    let identity = with_auto_increment && column.auto_increment;
    if identity {
        sql.push_str(rules.auto_increment);
    } else if let Some(default) = &column.default_value {
        sql.push_str(&format!(
            " DEFAULT {}",
            default_sql(engine, default, column.default_is_expression)
        ));
    }
    // An Oracle/Firebird identity is NOT NULL on its own; saying so makes
    // Oracle 21 refuse to add it to a table with rows (ORA-01758).
    if rules.null_after_default && !identity && !null_sql.is_empty() {
        sql.push(' ');
        sql.push_str(null_sql);
    }
    if rules.on_update {
        if let Some(on_update) = &column.on_update {
            sql.push_str(&format!(" ON UPDATE {on_update}"));
        }
    }
    if rules.inline_column_comments && !column.comment.is_empty() {
        sql.push_str(&format!(
            " COMMENT {}",
            sql_string_literal(engine.dialect(), &column.comment)
        ));
    }
    sql
}

fn name_list(engine: DbEngine, names: &[String]) -> String {
    names
        .iter()
        .map(|n| qi(engine, n))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn foreign_key_clause(engine: DbEngine, fk: &DesignForeignKey) -> String {
    let constraint_prefix = if fk.name.trim().is_empty() {
        String::new()
    } else {
        format!("CONSTRAINT {} ", qi(engine, &fk.name))
    };
    let actions = if ddl(engine).foreign_key_on_update {
        format!(" ON DELETE {} ON UPDATE {}", fk.on_delete, fk.on_update)
    } else if matches!(fk.on_delete.as_str(), "CASCADE" | "SET NULL") {
        // Oracle: no action is the default and has no keyword.
        format!(" ON DELETE {}", fk.on_delete)
    } else {
        String::new()
    };
    format!(
        "{}FOREIGN KEY ({}) REFERENCES {} ({}){actions}",
        constraint_prefix,
        name_list(engine, &fk.columns),
        match &fk.referenced_schema {
            Some(schema) => format!(
                "{}.{}",
                qi(engine, schema),
                qi(engine, &fk.referenced_table)
            ),
            None => qt(engine, &fk.referenced_table),
        },
        name_list(engine, &fk.referenced_columns),
    )
}

pub(crate) fn primary_key_columns(table: &DesignTable) -> Vec<String> {
    table
        .columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.clone())
        .collect()
}

fn create_table_sql_named(engine: DbEngine, table_name: &str, table: &DesignTable) -> String {
    let has_inline_pk = ddl(engine).auto_increment_is_primary_key
        && table
            .columns
            .iter()
            .any(|c| c.primary_key && c.auto_increment);
    let mut lines: Vec<String> = table
        .columns
        .iter()
        .map(|c| format!("  {}", column_sql(engine, c, true)))
        .collect();
    let pk = primary_key_columns(table);
    if !pk.is_empty() && !has_inline_pk {
        lines.push(format!("  PRIMARY KEY ({})", name_list(engine, &pk)));
    }
    for fk in &table.foreign_keys {
        lines.push(format!("  {}", foreign_key_clause(engine, fk)));
    }
    format!(
        "CREATE TABLE {} (\n{}\n){};",
        qt(engine, table_name),
        lines.join(",\n"),
        ddl(engine).create_table_options
    )
}

fn create_table_sql(engine: DbEngine, table: &DesignTable) -> String {
    create_table_sql_named(engine, &table.name, table)
}

pub(crate) fn statement(
    sql: String,
    description: String,
    danger_level: DangerLevel,
    is_destructive: bool,
    target: &str,
) -> MigrationStatement {
    MigrationStatement {
        sql,
        description,
        is_destructive,
        danger_level,
        target_object: target.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Dependency ordering
// ---------------------------------------------------------------------------

/// Orders tables so each one comes after the tables its foreign keys reference.
/// Self references are ignored; a longer cycle is an error.
pub(crate) fn creation_order<'a>(
    tables: &[&'a DesignTable],
) -> Result<Vec<&'a DesignTable>, PyroError> {
    let names: HashSet<String> = tables.iter().map(|t| key(&t.name)).collect();
    let mut remaining: Vec<&DesignTable> = tables.to_vec();
    remaining.sort_by_key(|t| key(&t.name));
    let mut done: HashSet<String> = HashSet::new();
    let mut ordered = Vec::with_capacity(remaining.len());

    while !remaining.is_empty() {
        let ready = remaining.iter().position(|table| {
            table.foreign_keys.iter().all(|fk| {
                if fk.referenced_schema.is_some() {
                    return true;
                }
                let dependency = key(&fk.referenced_table);
                dependency == key(&table.name)
                    || !names.contains(&dependency)
                    || done.contains(&dependency)
            })
        });
        match ready {
            Some(index) => {
                let table = remaining.remove(index);
                done.insert(key(&table.name));
                ordered.push(table);
            }
            None => {
                let involved = remaining
                    .iter()
                    .map(|t| format!("`{}`", t.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(invalid(crate::tr!(
                    "db.schema_design.__14",
                    involved = involved
                )));
            }
        }
    }
    Ok(ordered)
}

// ---------------------------------------------------------------------------
// Data-loss analysis
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Clone, Copy)]
enum TypeFamily {
    Integer,
    Fractional,
    Text,
    Temporal,
    Binary,
    Json,
    Other,
}

/// PostgreSQL spells types in several ways (`character varying` / `varchar`,
/// `int4` / `integer`, `timestamp with time zone` / `timestamptz`); the
/// catalog uses the long forms and people type the short ones. Comparisons
/// use one spelling so retyping to an alias is not a change.
static TYPE_ALIASES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"^character varying\b", "varchar"),
        (r"^(character|bpchar)\b", "char"),
        (r"^double precision\b", "double"),
        (r"^float8\b", "double"),
        (r"^float4\b", "real"),
        (r"^int2\b", "smallint"),
        (r"^(int4|int)\b", "integer"),
        (r"^int8\b", "bigint"),
        (r"^bool\b", "boolean"),
        (r"^decimal\b", "numeric"),
        (r"^timestamp(\(\d+\))? with time zone$", "timestamptz$1"),
        (r"^timestamp(\(\d+\))? without time zone$", "timestamp$1"),
        (r"^time(\(\d+\))? with time zone$", "timetz$1"),
        (r"^time(\(\d+\))? without time zone$", "time$1"),
        // Oracle
        (r"^varchar2\b", "varchar"),
        (r"^number\((\d+), ?0\)$", "number($1)"),
    ]
    .into_iter()
    .map(|(pattern, canonical)| (Regex::new(pattern).expect("valid regex"), canonical))
    .collect()
});

fn canonical_type(column_type: &str) -> String {
    let mut lower = column_type
        .trim()
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for (pattern, canonical) in TYPE_ALIASES.iter() {
        if pattern.is_match(&lower) {
            lower = pattern.replace(&lower, *canonical).into_owned();
            break;
        }
    }
    lower
}

fn type_parts(column_type: &str) -> (String, Option<u32>) {
    let lower = canonical_type(column_type);
    let base = lower
        .split('(')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();
    let length = lower
        .split_once('(')
        .and_then(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|digits| digits.parse().ok());
    (base, length)
}

fn type_family(base: &str) -> TypeFamily {
    match base {
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" | "bit" | "bool"
        | "boolean" => TypeFamily::Integer,
        "decimal" | "numeric" | "float" | "double" | "real" | "number" | "binary_double"
        | "binary_float" => TypeFamily::Fractional,
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "enum" | "set"
        | "nvarchar2" | "nchar" | "clob" | "nclob" => TypeFamily::Text,
        "date" | "datetime" | "timestamp" | "timestamptz" | "time" | "timetz" | "year" => {
            TypeFamily::Temporal
        }
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "bytea"
        | "raw" => TypeFamily::Binary,
        "json" | "jsonb" => TypeFamily::Json,
        _ => TypeFamily::Other,
    }
}

fn integer_rank(base: &str) -> u8 {
    match base {
        "tinyint" | "bool" | "boolean" => 1,
        "smallint" => 2,
        "mediumint" => 3,
        "int" | "integer" => 4,
        "bigint" => 5,
        _ => 0,
    }
}

fn text_capacity(base: &str, length: Option<u32>) -> Option<u64> {
    match base {
        "char" | "varchar" => length.map(u64::from),
        "tinytext" => Some(255),
        "text" => Some(65_535),
        "mediumtext" => Some(16_777_215),
        "longtext" => Some(4_294_967_295),
        _ => None,
    }
}

/// Integer display widths (`int(11)`) carry no meaning, so they never count as a change.
pub(crate) fn normalized_type(column_type: &str) -> String {
    let (base, length) = type_parts(column_type);
    if type_family(&base) == TypeFamily::Integer && base != "bit" && base != "tinyint" {
        return base;
    }
    if base == "tinyint" && length != Some(1) {
        return base;
    }
    // SQL Server reports the default fractional precision (`datetime2(7)`);
    // no other engine accepts 7 digits, so the bare type means the same.
    if matches!(base.as_str(), "datetime2" | "datetimeoffset" | "time") && length == Some(7) {
        return base;
    }
    canonical_type(column_type)
}

/// Why changing `from` into `to` can lose, truncate or reject existing data.
/// Storage class of a Firebird type, for `ALTER COLUMN TYPE` checks.
#[derive(Debug, PartialEq)]
enum FirebirdTypeClass {
    Blob,
    Text(u32),
    /// Integer storage in bytes (NUMERIC/DECIMAL by precision).
    Integer(u8),
    Other,
}

fn firebird_type_class(column_type: &str) -> FirebirdTypeClass {
    let upper = column_type.trim().to_ascii_uppercase();
    let base = upper.split('(').next().unwrap_or("").trim().to_string();
    let numbers = upper
        .split_once('(')
        .map(|(_, rest)| {
            rest.split(|c: char| c == ',' || c == ')')
                .filter_map(|part| part.trim().parse::<u32>().ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if base.contains("BLOB") || upper.contains('[') {
        return FirebirdTypeClass::Blob;
    }
    let base = base
        .split(" CHARACTER SET")
        .next()
        .unwrap_or(&base)
        .trim()
        .to_string();
    match base.as_str() {
        "CHAR"
        | "CHARACTER"
        | "VARCHAR"
        | "CHARACTER VARYING"
        | "CHAR VARYING"
        | "NCHAR"
        | "NATIONAL CHARACTER"
        | "NATIONAL CHAR"
        | "NATIONAL CHARACTER VARYING"
        | "NATIONAL CHAR VARYING"
        | "NCHAR VARYING" => FirebirdTypeClass::Text(numbers.first().copied().unwrap_or(1)),
        "SMALLINT" => FirebirdTypeClass::Integer(2),
        "INTEGER" | "INT" => FirebirdTypeClass::Integer(4),
        "BIGINT" => FirebirdTypeClass::Integer(8),
        "INT128" => FirebirdTypeClass::Integer(16),
        "NUMERIC" | "DECIMAL" | "DEC" => match numbers.first() {
            Some(p) if *p <= 4 && base == "NUMERIC" => FirebirdTypeClass::Integer(2),
            Some(p) if *p <= 9 => FirebirdTypeClass::Integer(4),
            Some(p) if *p <= 18 => FirebirdTypeClass::Integer(8),
            Some(_) => FirebirdTypeClass::Integer(16),
            None => FirebirdTypeClass::Other,
        },
        _ => FirebirdTypeClass::Other,
    }
}

/// Why Firebird 4/5 refuses `ALTER COLUMN … TYPE` from `from` to `to`, if it
/// does: BLOB columns, text to a non-text type, shorter text, and narrower
/// integer storage (verified on Firebird 4 and 5).
fn firebird_type_change_refusal(from: &str, to: &str) -> Option<String> {
    use FirebirdTypeClass::*;
    if from.trim().eq_ignore_ascii_case(to.trim()) {
        return None;
    }
    match (firebird_type_class(from), firebird_type_class(to)) {
        (Blob, _) | (_, Blob) => Some(crate::tr!("db.schema_design.__15")),
        (Text(_), Integer(_) | Other) => Some(crate::tr!("db.schema_design.textToNonText")),
        (Text(old), Text(new)) if new < old => Some(crate::tr!("db.schema_design.__16")),
        (Integer(old), Integer(new)) if new < old => Some(crate::tr!("db.schema_design.__17")),
        _ => None,
    }
}

pub(crate) fn data_loss_risks(from: &DesignColumn, to: &DesignColumn) -> Vec<String> {
    let mut risks = Vec::new();
    let (from_base, from_len) = type_parts(&from.column_type);
    let (to_base, to_len) = type_parts(&to.column_type);
    let from_family = type_family(&from_base);
    let to_family = type_family(&to_base);

    if normalized_type(&from.column_type) != normalized_type(&to.column_type) {
        if from_family == to_family {
            match from_family {
                TypeFamily::Integer if integer_rank(&to_base) < integer_rank(&from_base) => {
                    risks.push(crate::tr!(
                        "db.schema_design._b4",
                        name = from.name,
                        from_base = from_base,
                        to_base = to_base
                    ));
                }
                TypeFamily::Text => {
                    if let (Some(old), Some(new)) = (
                        text_capacity(&from_base, from_len),
                        text_capacity(&to_base, to_len),
                    ) {
                        if new < old {
                            risks.push(crate::tr!(
                                "db.schema_design.__18",
                                name = from.name,
                                column_type = from.column_type.trim(),
                                column_type2 = to.column_type.trim()
                            ));
                        }
                    }
                }
                TypeFamily::Fractional if from_base != to_base || to_len < from_len => {
                    risks.push(crate::tr!(
                        "db.schema_design.__19",
                        name = from.name,
                        column_type = from.column_type.trim(),
                        column_type2 = to.column_type.trim()
                    ));
                }
                _ => {}
            }
        } else {
            let widening = matches!(
                (from_family, to_family),
                (TypeFamily::Integer, TypeFamily::Fractional)
                    | (
                        TypeFamily::Integer | TypeFamily::Fractional | TypeFamily::Temporal,
                        TypeFamily::Text
                    )
            );
            if !widening {
                risks.push(crate::tr!(
                    "db.schema_design.__20",
                    name = from.name,
                    column_type = from.column_type.trim(),
                    column_type2 = to.column_type.trim()
                ));
            }
        }
    }
    if from.nullable && !to.nullable {
        risks.push(crate::tr!("db.schema_design.__21", name = from.name));
    }
    risks
}

// ---------------------------------------------------------------------------
// Diff
// ---------------------------------------------------------------------------

pub(crate) fn foreign_keys_equal(a: &DesignForeignKey, b: &DesignForeignKey) -> bool {
    let lower = |names: &[String]| names.iter().map(|n| key(n)).collect::<Vec<_>>();
    lower(&a.columns) == lower(&b.columns)
        && key(&a.referenced_table) == key(&b.referenced_table)
        && a.referenced_schema.as_deref().map(key) == b.referenced_schema.as_deref().map(key)
        && lower(&a.referenced_columns) == lower(&b.referenced_columns)
        && a.on_delete.trim().eq_ignore_ascii_case(b.on_delete.trim())
        && a.on_update.trim().eq_ignore_ascii_case(b.on_update.trim())
}

/// Expression without redundant outer parentheses: `(now())` and `now()`
/// are the same default.
fn bare_expression(expression: &str) -> &str {
    let mut e = expression.trim();
    while e.starts_with('(') && e.ends_with(')') {
        let inner = &e[1..e.len() - 1];
        // Only strip when the first `(` closes at the very end.
        let mut depth = 0i32;
        let balanced = inner.chars().all(|c| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            depth >= 0
        });
        if !balanced || depth != 0 {
            break;
        }
        e = inner.trim();
    }
    e
}

pub(crate) fn same_default(a: &DesignColumn, b: &DesignColumn) -> bool {
    a.default_is_expression == b.default_is_expression
        && match (&a.default_value, &b.default_value) {
            (Some(x), Some(y)) if a.default_is_expression => {
                bare_expression(x) == bare_expression(y)
            }
            (x, y) => x == y,
        }
}

fn columns_equal(a: &DesignColumn, b: &DesignColumn) -> bool {
    normalized_type(&a.column_type) == normalized_type(&b.column_type)
        && a.nullable == b.nullable
        && a.auto_increment == b.auto_increment
        && same_default(a, b)
        && a.comment == b.comment
        && a.on_update == b.on_update
        && a.collation.as_deref().map(key) == b.collation.as_deref().map(key)
}

pub(crate) fn key_set(names: &[String]) -> Vec<String> {
    let mut keys: Vec<String> = names.iter().map(|n| key(n)).collect();
    keys.sort();
    keys
}

/// `COMMENT ON COLUMN` for engines without inline column comments.
fn comment_on_column(engine: DbEngine, table: &str, column: &str, comment: &str) -> Option<String> {
    if engine == DbEngine::SqlServer {
        return Some(tsql_column_comment(table, column, comment));
    }
    let rules = ddl(engine);
    if rules.inline_column_comments || rules.alter_strategy != AlterStrategy::InPlace {
        return None;
    }
    let value = if comment.is_empty() {
        // Oracle has no `IS NULL`: the empty string removes the comment.
        if engine == DbEngine::Oracle {
            "''"
        } else {
            "NULL"
        }
        .to_string()
    } else {
        sql_string_literal(engine.dialect(), comment)
    };
    Some(format!(
        "COMMENT ON COLUMN {}.{} IS {value};",
        qi(engine, table),
        qi(engine, column)
    ))
}

/// Statements that turn column `old` into `new` (same name).
///
/// MariaDB/MySQL restate the whole definition with `MODIFY COLUMN`.
/// PostgreSQL changes each attribute on its own, in an order that keeps every
/// step valid: the old default and identity go first (the default may not
/// cast to the new type), then the type, nullability, the new default and the
/// identity, whose sequence continues after the largest existing value.
pub(crate) fn modify_column_sql(
    engine: DbEngine,
    table: &str,
    old: &DesignColumn,
    new: &DesignColumn,
) -> Vec<String> {
    let table_sql = qt(engine, table);
    match ddl(engine).modify_column {
        ModifyColumn::TSql => return modify_column_tsql(engine, table, old, new),
        ModifyColumn::Modify => {
            return vec![format!(
                "ALTER TABLE {table_sql} MODIFY COLUMN {};",
                column_sql(engine, new, true)
            )]
        }
        ModifyColumn::Parenthesized => return modify_column_parenthesized(engine, table, old, new),
        ModifyColumn::AlterParts => {}
    }
    let column = qi(engine, &new.name);
    let alter = |clause: String| format!("ALTER TABLE {table_sql} ALTER COLUMN {column} {clause};");
    let mut out = Vec::new();
    let default_changed = !same_default(old, new);
    let identity_changed = old.auto_increment != new.auto_increment;
    if old.auto_increment && !new.auto_increment {
        if engine == DbEngine::Firebird {
            out.push(alter("DROP IDENTITY".into()));
        } else {
            // Identity columns drop the identity; serial ones their nextval default.
            out.push(alter("DROP IDENTITY IF EXISTS".into()));
            out.push(alter("DROP DEFAULT".into()));
        }
    } else if (default_changed || identity_changed) && old.default_value.is_some() {
        out.push(alter("DROP DEFAULT".into()));
    }
    let new_type = new.column_type.trim();
    if normalized_type(&old.column_type) != normalized_type(&new.column_type) {
        if engine == DbEngine::Firebird {
            out.push(alter(format!("TYPE {new_type}")));
        } else {
            out.push(alter(format!("TYPE {new_type} USING {column}::{new_type}")));
        }
    }
    if old.nullable != new.nullable || (new.auto_increment && identity_changed) {
        out.push(alter(if new.nullable && !new.auto_increment {
            "DROP NOT NULL".into()
        } else {
            "SET NOT NULL".into()
        }));
    }
    if !new.auto_increment {
        if let Some(default) = &new.default_value {
            if default_changed || identity_changed {
                out.push(alter(format!(
                    "SET DEFAULT {}",
                    default_sql(engine, default, new.default_is_expression)
                )));
            }
        }
    } else if identity_changed && engine != DbEngine::Firebird {
        out.push(alter(format!("ADD{}", ddl(engine).auto_increment)));
        out.push(format!(
            "SELECT setval(pg_get_serial_sequence({}, {}), COALESCE(MAX({column}), 0) + 1, false) FROM {table_sql};",
            sql_string_literal(engine.dialect(), &table_sql),
            sql_string_literal(engine.dialect(), &new.name),
        ));
    }
    if old.comment != new.comment {
        out.extend(comment_on_column(engine, table, &new.name, &new.comment));
    }
    out
}

/// SQL Server: a default is a constraint that blocks `ALTER COLUMN`, so it
/// is dropped first and added back after the type and nullability change.
/// Identity cannot change on an existing column (`build_migration` refuses).
fn modify_column_tsql(
    engine: DbEngine,
    table: &str,
    old: &DesignColumn,
    new: &DesignColumn,
) -> Vec<String> {
    let table_sql = qt(engine, table);
    let column = qi(engine, &new.name);
    let mut out = Vec::new();
    let type_changed = normalized_type(&old.column_type) != normalized_type(&new.column_type);
    let alter_column = type_changed || old.nullable != new.nullable;
    let default_changed = !same_default(old, new);
    let readd_default = default_changed || alter_column;
    if old.default_value.is_some() && readd_default {
        out.push(tsql_drop_default(table, &new.name));
    }
    if alter_column {
        out.push(format!(
            "ALTER TABLE {table_sql} ALTER COLUMN {column} {} {};",
            new.column_type.trim(),
            if new.nullable { "NULL" } else { "NOT NULL" }
        ));
    }
    if readd_default && !new.auto_increment {
        if let Some(default) = &new.default_value {
            out.push(format!(
                "ALTER TABLE {table_sql} ADD DEFAULT {} FOR {column};",
                default_sql(engine, default, new.default_is_expression)
            ));
        }
    }
    if old.comment != new.comment {
        out.push(tsql_column_comment(table, &new.name, &new.comment));
    }
    out
}

/// Oracle: `MODIFY (col …)` naming only what changed. Restating the current
/// nullability fails (ORA-01442/ORA-01451), a default is removed with
/// `DEFAULT NULL`, and an identity can be dropped but not added to an
/// existing column (`build_migration` rejects that).
fn modify_column_parenthesized(
    engine: DbEngine,
    table: &str,
    old: &DesignColumn,
    new: &DesignColumn,
) -> Vec<String> {
    let table_sql = qi(engine, table);
    let column = qi(engine, &new.name);
    let mut out = Vec::new();
    if old.auto_increment && !new.auto_increment {
        out.push(format!(
            "ALTER TABLE {table_sql} MODIFY ({column} DROP IDENTITY);"
        ));
    }
    let mut parts = Vec::new();
    if normalized_type(&old.column_type) != normalized_type(&new.column_type) {
        parts.push(new.column_type.trim().to_string());
    }
    if !new.auto_increment && (!same_default(old, new) || old.auto_increment) {
        parts.push(format!(
            "DEFAULT {}",
            new.default_value
                .as_deref()
                .map(|d| default_sql(engine, d, new.default_is_expression))
                .unwrap_or_else(|| "NULL".to_string())
        ));
    }
    if old.nullable != new.nullable {
        parts.push(if new.nullable { "NULL" } else { "NOT NULL" }.to_string());
    }
    if !parts.is_empty() {
        out.push(format!(
            "ALTER TABLE {table_sql} MODIFY ({column} {});",
            parts.join(" ")
        ));
    }
    if old.comment != new.comment {
        out.extend(comment_on_column(engine, table, &new.name, &new.comment));
    }
    out
}

/// Column, primary key and foreign key changes of one table present on both sides.
fn table_column_ops(
    engine: DbEngine,
    from: &DesignTable,
    to: &DesignTable,
    out: &mut Vec<MigrationStatement>,
    warnings: &mut Vec<String>,
) -> Result<(), PyroError> {
    let table = qt(engine, &to.name);
    let from_columns: HashMap<String, &DesignColumn> =
        from.columns.iter().map(|c| (key(&c.name), c)).collect();
    let to_columns: HashSet<String> = to.columns.iter().map(|c| key(&c.name)).collect();
    let from_pk = primary_key_columns(from);
    let to_pk = primary_key_columns(to);
    let pk_changes = key_set(&from_pk) != key_set(&to_pk);

    // A new auto-increment key on a keyless table is added in one statement so
    // MariaDB numbers the existing rows instead of failing on duplicate zeros.
    // Oracle/Firebird add the identity column first and the key after it (they
    // cannot turn an existing column into an identity).
    let identity_on_add = matches!(
        ddl(engine).modify_column,
        ModifyColumn::Parenthesized | ModifyColumn::TSql
    ) || engine == DbEngine::Firebird;
    let inline_key = if from_pk.is_empty() && to_pk.len() == 1 && !identity_on_add {
        to.columns.iter().find(|c| {
            c.primary_key && c.auto_increment && !from_columns.contains_key(&key(&c.name))
        })
    } else {
        None
    };

    // Oracle numbers the existing rows of a new identity column itself, and
    // cannot turn an existing column into one: identity goes in the ADD.

    // 1. New columns (auto-increment is applied once the key exists).
    for (index, column) in to.columns.iter().enumerate() {
        if from_columns.contains_key(&key(&column.name)) {
            continue;
        }
        let position = if !ddl(engine).column_position {
            String::new()
        } else if index == 0 {
            " FIRST".to_string()
        } else {
            format!(" AFTER {}", qi(engine, &to.columns[index - 1].name))
        };
        let is_inline_key = inline_key.is_some_and(|k| key(&k.name) == key(&column.name));
        let definition = column_sql(engine, column, is_inline_key || identity_on_add);
        let suffix = if is_inline_key { " PRIMARY KEY" } else { "" };
        let add = ddl(engine).add_column;
        out.push(statement(
            format!("ALTER TABLE {table} {add} {definition}{suffix}{position};"),
            crate::tr!("db.schema_design._b5", name = column.name, name2 = to.name),
            DangerLevel::Safe,
            false,
            &to.name,
        ));
        if !column.comment.is_empty() {
            if let Some(sql) = comment_on_column(engine, &to.name, &column.name, &column.comment) {
                out.push(statement(
                    sql,
                    crate::tr!("db.schema_design._b6", name = column.name, name2 = to.name),
                    DangerLevel::Safe,
                    false,
                    &to.name,
                ));
            }
        }
    }

    // 2. Columns that lose auto-increment must do so before the key changes.
    let mut early: HashSet<String> = HashSet::new();
    let mut identity_dropped: HashSet<String> = HashSet::new();
    if pk_changes {
        for column in &to.columns {
            if let Some(old) = from_columns.get(&key(&column.name)) {
                if old.auto_increment && !column.auto_increment {
                    // PostgreSQL only drops the identity here: nullability
                    // cannot change while the column is still in the key.
                    let early_sql = if ddl(engine).modify_column == ModifyColumn::AlterParts {
                        identity_dropped.insert(key(&column.name));
                        let mut plain = (*old).clone();
                        plain.auto_increment = false;
                        plain.default_value = None;
                        let mut sql = modify_column_sql(engine, &to.name, old, &plain);
                        sql.truncate(2);
                        sql
                    } else {
                        early.insert(key(&column.name));
                        modify_column_sql(engine, &to.name, old, column)
                    };
                    for sql in early_sql {
                        out.push(statement(
                            sql,
                            crate::tr!("db.schema_design._b7", name = column.name, name2 = to.name),
                            DangerLevel::Medium,
                            false,
                            &to.name,
                        ));
                    }
                }
            }
        }
    }

    // 3. Primary key.
    if pk_changes && inline_key.is_none() {
        let (drop_pk, add_pk) = if matches!(
            ddl(engine).modify_column,
            ModifyColumn::AlterParts | ModifyColumn::TSql
        ) {
            // Constraints are named; new keys get PostgreSQL's default name
            // (or PK_ on Firebird and SQL Server).
            let default_pk = |name: &str| {
                if matches!(engine, DbEngine::Firebird | DbEngine::SqlServer) {
                    format!("PK_{name}")
                } else {
                    format!("{name}_pkey")
                }
            };
            let old_name = from
                .primary_key_name
                .clone()
                .unwrap_or_else(|| default_pk(&from.name));
            (
                format!("DROP CONSTRAINT {}", qi(engine, &old_name)),
                format!(
                    "ADD CONSTRAINT {} PRIMARY KEY ({})",
                    qi(engine, &default_pk(&to.name)),
                    name_list(engine, &to_pk)
                ),
            )
        } else {
            (
                "DROP PRIMARY KEY".to_string(),
                format!("ADD PRIMARY KEY ({})", name_list(engine, &to_pk)),
            )
        };
        let sqls = match (from_pk.is_empty(), to_pk.is_empty()) {
            (true, _) => vec![format!("ALTER TABLE {table} {add_pk};")],
            (false, true) => vec![format!("ALTER TABLE {table} {drop_pk};")],
            (false, false) if !ddl(engine).combined_alter_clauses => vec![
                format!("ALTER TABLE {table} {drop_pk};"),
                format!("ALTER TABLE {table} {add_pk};"),
            ],
            (false, false) => vec![format!("ALTER TABLE {table} {drop_pk}, {add_pk};")],
        };
        if from_pk.is_empty() {
            warnings.push(crate::tr!("db.schema_design.__22", name = to.name));
        }
        for sql in sqls {
            out.push(statement(
                sql,
                crate::tr!("db.schema_design._b8", name = to.name),
                DangerLevel::Medium,
                false,
                &to.name,
            ));
        }
    }

    // 4. Modified columns (and new ones that still need auto-increment).
    for column in &to.columns {
        let column_key = key(&column.name);
        if early.contains(&column_key) {
            continue;
        }
        let changed = match from_columns.get(&column_key) {
            Some(old) if old.generated && !columns_equal(old, column) => {
                return Err(invalid(crate::tr!(
                    "db.schema_design.__23",
                    name = to.name,
                    name2 = column.name
                )));
            }
            Some(old) => !columns_equal(old, column),
            None => {
                column.auto_increment
                    && !identity_on_add
                    && !inline_key.is_some_and(|k| key(&k.name) == column_key)
            }
        };
        if !changed {
            continue;
        }
        if engine == DbEngine::Firebird {
            if let Some(old) = from_columns.get(&column_key) {
                if let Some(reason) =
                    firebird_type_change_refusal(&old.column_type, &column.column_type)
                {
                    return Err(invalid(crate::tr!(
                        "db.schema_design.__24",
                        name = to.name,
                        name2 = column.name,
                        column_type = old.column_type,
                        column_type2 = column.column_type,
                        reason = reason,
                        v4 = qi(engine, &old.name),
                        v6 = qi(engine, &column.name)
                    )));
                }
            }
        }
        let risks = from_columns
            .get(&column_key)
            .map(|old| data_loss_risks(old, column))
            .unwrap_or_default();
        let risky = !risks.is_empty();
        for risk in risks {
            warnings.push(format!("{}: {}", to.name, risk));
        }
        let previous = from_columns.get(&column_key).copied();
        let statements = match previous {
            Some(old) if identity_dropped.contains(&column_key) => {
                let mut plain = old.clone();
                plain.auto_increment = false;
                plain.default_value = None;
                plain.default_is_expression = false;
                modify_column_sql(engine, &to.name, &plain, column)
            }
            Some(old) => modify_column_sql(engine, &to.name, old, column),
            // A new column that becomes auto-increment once the key exists.
            None => {
                let mut plain = column.clone();
                plain.auto_increment = false;
                modify_column_sql(engine, &to.name, &plain, column)
            }
        };
        for sql in statements {
            out.push(statement(
                sql,
                crate::tr!("db.schema_design._b9", name = column.name, name2 = to.name),
                if risky {
                    DangerLevel::Critical
                } else {
                    DangerLevel::Medium
                },
                risky,
                &to.name,
            ));
        }
    }

    // 5. Dropped columns.
    for column in &from.columns {
        if to_columns.contains(&key(&column.name)) {
            continue;
        }
        warnings.push(crate::tr!(
            "db.schema_design.__25",
            name = from.name,
            name2 = column.name
        ));
        if engine == DbEngine::SqlServer && column.default_value.is_some() {
            out.push(statement(
                tsql_drop_default(&from.name, &column.name),
                crate::tr!(
                    "db.schema_design._b10",
                    name = column.name,
                    name2 = from.name
                ),
                DangerLevel::Medium,
                false,
                &from.name,
            ));
        }
        out.push(statement(
            format!(
                "ALTER TABLE {table} DROP COLUMN {};",
                qi(engine, &column.name)
            ),
            crate::tr!(
                "db.schema_design.__26",
                name = column.name,
                name2 = from.name
            ),
            DangerLevel::Critical,
            true,
            &from.name,
        ));
    }
    Ok(())
}

/// Whether `sql` mentions identifier `name` as a whole word (quoted or bare).
pub(crate) fn mentions_identifier(sql: &str, name: &str) -> bool {
    let sql = sql.to_ascii_lowercase();
    let name = key(name);
    if name.is_empty() {
        return false;
    }
    let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    sql.match_indices(&name).any(|(start, _)| {
        let before = sql[..start].chars().next_back();
        let after = sql[start + name.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

pub(crate) fn source_name(original: &Option<String>, name: &str) -> String {
    key(original.as_deref().unwrap_or(name))
}

/// Emits RENAME statements for tables and columns renamed in the design and
/// returns `from` with those names applied, so the rest of the diff sees no
/// drop + create (which would lose the data) for a plain rename.
fn apply_renames(
    engine: DbEngine,
    from: &DesignedSchema,
    to: &DesignedSchema,
) -> Result<(DesignedSchema, Vec<MigrationStatement>), PyroError> {
    let mut renamed = from.clone();
    let mut statements = Vec::new();

    for target in &to.tables {
        let source = source_name(&target.original_name, &target.name);
        if source == key(&target.name) {
            continue;
        }
        let Some(index) = renamed.tables.iter().position(|t| key(&t.name) == source) else {
            continue;
        };
        if renamed
            .tables
            .iter()
            .any(|t| key(&t.name) == key(&target.name))
        {
            return Err(invalid(crate::tr!(
                "db.schema_design.__27",
                name = target.name
            )));
        }
        let old_name = renamed.tables[index].name.clone();
        let schema = if engine == DbEngine::SqlServer {
            target_schema()
        } else {
            None
        };
        let sql = engine
            .dialect()
            .rename_table(schema.as_deref(), &old_name, &target.name)?;
        statements.push(statement(
            sql,
            crate::tr!(
                "db.schemaDesign.renameTable",
                old_name = old_name,
                name = target.name
            ),
            DangerLevel::Medium,
            false,
            &target.name,
        ));
        renamed.tables[index].name = target.name.clone();
        if !renamed.tables[index].preserved_sql.is_empty() {
            renamed.tables[index]
                .rebuild_blocker
                .get_or_insert_with(|| crate::tr!("db.schema_design.__28"));
        }
        for table in &mut renamed.tables {
            for fk in &mut table.foreign_keys {
                if fk.referenced_schema.is_none() && key(&fk.referenced_table) == source {
                    fk.referenced_table = target.name.clone();
                }
            }
        }
    }

    for target in &to.tables {
        let Some(index) = renamed
            .tables
            .iter()
            .position(|t| key(&t.name) == key(&target.name))
        else {
            continue;
        };
        for column in &target.columns {
            let source = source_name(&column.original_name, &column.name);
            if source == key(&column.name) {
                continue;
            }
            let table = &renamed.tables[index];
            let Some(col_index) = table.columns.iter().position(|c| key(&c.name) == source) else {
                continue;
            };
            if table
                .columns
                .iter()
                .any(|c| key(&c.name) == key(&column.name))
            {
                return Err(invalid(crate::tr!(
                    "db.schema_design.__29",
                    name = target.name,
                    name2 = column.name
                )));
            }
            let old = table.columns[col_index].clone();
            if old.generated {
                return Err(invalid(crate::tr!(
                    "db.schema_design.__30",
                    name = target.name,
                    name2 = old.name
                )));
            }
            let table_sql = qt(engine, &table.name);
            let sql = match ddl(engine).column_rename {
                ColumnRename::SpRename => format!(
                    "EXEC sp_rename {}, {}, N'COLUMN';",
                    sql_string_literal(
                        engine.dialect(),
                        &format!("{table_sql}.{}", qi(engine, &old.name))
                    ),
                    sql_string_literal(engine.dialect(), &column.name)
                ),
                ColumnRename::RenameColumn => format!(
                    "ALTER TABLE {table_sql} RENAME COLUMN {} TO {};",
                    qi(engine, &old.name),
                    qi(engine, &column.name)
                ),
                ColumnRename::AlterColumnTo => format!(
                    "ALTER TABLE {table_sql} ALTER COLUMN {} TO {};",
                    qi(engine, &old.name),
                    qi(engine, &column.name)
                ),
                // CHANGE keeps the old definition and works on every MariaDB/MySQL version.
                ColumnRename::ChangeColumn => {
                    let mut definition = old.clone();
                    definition.name = column.name.clone();
                    format!(
                        "ALTER TABLE {table_sql} CHANGE COLUMN {} {};",
                        qi(engine, &old.name),
                        column_sql(engine, &definition, true)
                    )
                }
            };
            statements.push(statement(
                sql,
                crate::tr!(
                    "db.schemaDesign.renameColumn",
                    name = old.name,
                    name2 = column.name,
                    name3 = target.name
                ),
                DangerLevel::Medium,
                false,
                &target.name,
            ));
            let table_name = table.name.clone();
            let table = &mut renamed.tables[index];
            table.columns[col_index].name = column.name.clone();
            // The saved CREATE TABLE still has the old column name.
            table.create_sql = None;
            // SQLite updates its indexes and triggers on rename, but the saved
            // definitions still use the old name and cannot be replayed after a rebuild.
            if table
                .preserved_sql
                .iter()
                .any(|sql| mentions_identifier(sql, &old.name))
            {
                table
                    .rebuild_blocker
                    .get_or_insert_with(|| crate::tr!("db.schema_design.__31", name = old.name));
            }
            for fk in &mut table.foreign_keys {
                for c in &mut fk.columns {
                    if key(c) == source {
                        *c = column.name.clone();
                    }
                }
            }
            for other in &mut renamed.tables {
                for fk in &mut other.foreign_keys {
                    if fk.referenced_schema.is_none()
                        && key(&fk.referenced_table) == key(&table_name)
                    {
                        for c in &mut fk.referenced_columns {
                            if key(c) == source {
                                *c = column.name.clone();
                            }
                        }
                    }
                }
            }
        }
    }
    Ok((renamed, statements))
}

/// Statements that turn schema `from` into schema `to`.
fn diff_schemas(
    engine: DbEngine,
    from: &DesignedSchema,
    to: &DesignedSchema,
) -> Result<(Vec<MigrationStatement>, Vec<String>), PyroError> {
    let (renamed_from, mut statements) = apply_renames(engine, from, to)?;
    let from = &renamed_from;
    let mut warnings = Vec::new();

    let from_tables: BTreeMap<String, &DesignTable> =
        from.tables.iter().map(|t| (key(&t.name), t)).collect();
    let to_tables: BTreeMap<String, &DesignTable> =
        to.tables.iter().map(|t| (key(&t.name), t)).collect();

    let dropped: Vec<&DesignTable> = from_tables
        .iter()
        .filter(|(k, _)| !to_tables.contains_key(*k))
        .map(|(_, t)| *t)
        .collect();
    let created: Vec<&DesignTable> = to_tables
        .iter()
        .filter(|(k, _)| !from_tables.contains_key(*k))
        .map(|(_, t)| *t)
        .collect();
    let common: Vec<(&DesignTable, &DesignTable)> = to_tables
        .iter()
        .filter_map(|(k, t)| from_tables.get(k).map(|old| (*old, *t)))
        .collect();

    // -----------------------------------------------------------------------
    // SQLite Engine: Table Rebuild for modified tables
    // -----------------------------------------------------------------------
    if ddl(engine).alter_strategy == AlterStrategy::RebuildTable {
        let mut modified_tables: Vec<(&DesignTable, &DesignTable)> = Vec::new();
        for (old, new) in &common {
            let cols_changed = old.columns.len() != new.columns.len()
                || old
                    .columns
                    .iter()
                    .zip(&new.columns)
                    .any(|(a, b)| !columns_equal(a, b) || key(&a.name) != key(&b.name));
            let pk_changed =
                key_set(&primary_key_columns(old)) != key_set(&primary_key_columns(new));
            let fks_changed = old.foreign_keys.len() != new.foreign_keys.len()
                || old.foreign_keys.iter().any(|ofk| {
                    !new.foreign_keys
                        .iter()
                        .any(|nfk| foreign_keys_equal(ofk, nfk))
                });
            if cols_changed || pk_changed || fks_changed {
                modified_tables.push((*old, *new));
            }
        }

        let has_rebuilds = !modified_tables.is_empty();

        // Same protocol as the column editor: foreign keys off and legacy
        // rename (so views on the table are not re-validated) outside the
        // transaction, everything else inside it, and a guard that aborts
        // before COMMIT if any foreign key is left broken.
        if has_rebuilds {
            let head: Vec<MigrationStatement> = [
                (
                    "PRAGMA foreign_keys = OFF;",
                    &crate::tr!("db.schema_design.__32"),
                ),
                (
                    "PRAGMA legacy_alter_table = ON;",
                    &crate::tr!("db.schema_design.__33"),
                ),
                ("BEGIN;", &crate::tr!("db.schema_design.__34")),
            ]
            .into_iter()
            .map(|(sql, description)| {
                statement(
                    sql.to_string(),
                    description.to_string(),
                    DangerLevel::Safe,
                    false,
                    "database",
                )
            })
            .collect();
            // Before the renames too, so the whole script is one transaction.
            statements.splice(0..0, head);
        }

        // Dropped tables, dependents first.
        let mut drop_order = creation_order(&dropped)?;
        drop_order.reverse();
        for table in drop_order {
            warnings.push(crate::tr!("db.schema_design.__35", name = table.name));
            statements.push(statement(
                format!("DROP TABLE {};", qi(engine, &table.name)),
                crate::tr!("db.schema_design.__36", name = table.name),
                DangerLevel::Critical,
                true,
                &table.name,
            ));
        }

        // Created tables, dependencies first.
        for table in creation_order(&created)? {
            statements.push(statement(
                create_table_sql(engine, table),
                crate::tr!("db.schema_design._b11", name = table.name),
                DangerLevel::Safe,
                false,
                &table.name,
            ));
        }

        // Modified tables: Table Rebuild
        for (old, new) in modified_tables {
            let from_columns: HashMap<String, &DesignColumn> =
                old.columns.iter().map(|c| (key(&c.name), c)).collect();
            let to_columns: HashSet<String> = new.columns.iter().map(|c| key(&c.name)).collect();

            for col in &new.columns {
                if let Some(old_col) = from_columns.get(&key(&col.name)) {
                    for risk in data_loss_risks(old_col, col) {
                        warnings.push(format!("{}: {}", new.name, risk));
                    }
                }
            }
            for old_col in &old.columns {
                if !to_columns.contains(&key(&old_col.name)) {
                    warnings.push(crate::tr!(
                        "db.schema_design.__25",
                        name = old.name,
                        name2 = old_col.name
                    ));
                }
            }

            let temp_name = format!("pyro_rebuild_{}", new.name);
            // A previous run that stopped half-way may have left the copy behind.
            statements.push(statement(
                format!("DROP TABLE IF EXISTS {};", qi(engine, &temp_name)),
                crate::tr!("db.schema_design.__37", name = new.name),
                DangerLevel::Safe,
                false,
                &new.name,
            ));
            for column in &new.columns {
                let is_new = !from_columns.contains_key(&key(&column.name));
                if is_new
                    && !column.nullable
                    && column.default_value.is_none()
                    && !column.auto_increment
                {
                    warnings.push(crate::tr!(
                        "db.schema_design.__38",
                        name = new.name,
                        name2 = column.name
                    ));
                }
            }
            let keys_unchanged = key_set(&primary_key_columns(old))
                == key_set(&primary_key_columns(new))
                && old.foreign_keys.len() == new.foreign_keys.len()
                && old.foreign_keys.iter().all(|ofk| {
                    new.foreign_keys
                        .iter()
                        .any(|nfk| foreign_keys_equal(ofk, nfk))
                })
                && new.columns.iter().all(|c| {
                    from_columns
                        .get(&key(&c.name))
                        .is_none_or(|o| o.auto_increment == c.auto_increment)
                });
            let create_rebuilt = match (&old.create_sql, keys_unchanged) {
                (Some(original), true) => {
                    let edits: Vec<super::sqlite::alter::DesignColumnEdit> = new
                        .columns
                        .iter()
                        .filter(|c| from_columns.contains_key(&key(&c.name)))
                        .map(|c| super::sqlite::alter::DesignColumnEdit {
                            name: c.name.clone(),
                            new_type: c.column_type.trim().to_string(),
                            nullable: c.nullable,
                            default_sql: c
                                .default_value
                                .as_deref()
                                .map(|d| default_sql(engine, d, c.default_is_expression)),
                        })
                        .collect();
                    let dropped: Vec<String> = old
                        .columns
                        .iter()
                        .filter(|c| !to_columns.contains(&key(&c.name)))
                        .map(|c| c.name.clone())
                        .collect();
                    let added: Vec<String> = new
                        .columns
                        .iter()
                        .filter(|c| !from_columns.contains_key(&key(&c.name)))
                        .map(|c| column_sql(engine, c, true))
                        .collect();
                    super::sqlite::alter::rewrite_for_design(
                        original,
                        &qi(engine, &temp_name),
                        &edits,
                        &dropped,
                        &added,
                    )?
                    .trim_end_matches(';')
                    .to_string()
                        + ";"
                }
                _ => {
                    if let Some(blocker) = &old.rebuild_blocker {
                        return Err(invalid(crate::tr!(
                            "db.schema_design.__39",
                            name = old.name,
                            blocker = blocker
                        )));
                    }
                    create_table_sql_named(engine, &temp_name, new)
                }
            };
            statements.push(statement(
                create_rebuilt,
                crate::tr!("db.schema_design.__40", temp_name = temp_name),
                DangerLevel::Safe,
                false,
                &new.name,
            ));

            let common_cols: Vec<String> = new
                .columns
                .iter()
                .filter(|c| from_columns.contains_key(&key(&c.name)))
                .map(|c| c.name.clone())
                .collect();

            if !common_cols.is_empty() {
                let cols_list = name_list(engine, &common_cols);
                statements.push(statement(
                    format!(
                        "INSERT INTO {} ({}) SELECT {} FROM {};",
                        qi(engine, &temp_name),
                        cols_list,
                        cols_list,
                        qi(engine, &old.name)
                    ),
                    crate::tr!(
                        "db.schema_design._b12",
                        name = old.name,
                        temp_name = temp_name
                    ),
                    DangerLevel::Safe,
                    false,
                    &new.name,
                ));
            }

            statements.push(statement(
                format!("DROP TABLE {};", qi(engine, &old.name)),
                crate::tr!("db.schema_design._b13", name = old.name),
                DangerLevel::Critical,
                true,
                &old.name,
            ));

            statements.push(statement(
                format!(
                    "ALTER TABLE {} RENAME TO {};",
                    qi(engine, &temp_name),
                    qi(engine, &new.name)
                ),
                crate::tr!(
                    "db.schemaDesign.renameTemp",
                    temp_name = temp_name,
                    name = new.name
                ),
                DangerLevel::Safe,
                false,
                &new.name,
            ));

            // DROP TABLE removed the old indexes and triggers: re-create them.
            let dropped_columns: Vec<&String> = old
                .columns
                .iter()
                .map(|c| &c.name)
                .filter(|name| !to_columns.contains(&key(name)))
                .collect();
            for sql in &old.preserved_sql {
                if let Some(column) = dropped_columns.iter().find(|c| mentions_identifier(sql, c)) {
                    warnings.push(crate::tr!(
                        "db.schema_design.__41",
                        name = new.name,
                        column = column
                    ));
                    continue;
                }
                let sql = sql.trim().trim_end_matches(';');
                statements.push(statement(
                    format!("{sql};"),
                    crate::tr!("db.schema_design.__42", name = new.name),
                    DangerLevel::Safe,
                    false,
                    &new.name,
                ));
            }
        }

        if has_rebuilds {
            for (sql, description) in [
                (
                    "CREATE TABLE temp.pyro_fk_guard (violations INTEGER CONSTRAINT \"foreign_key_check sin violaciones\" CHECK (violations = 0));",
                    &crate::tr!("db.schema_design.__43"),
                ),
                (
                    "INSERT INTO temp.pyro_fk_guard SELECT count(*) FROM pragma_foreign_key_check;",
                    &crate::tr!("db.schema_design.__44"),
                ),
                ("DROP TABLE temp.pyro_fk_guard;", &crate::tr!("db.schema_design.__45")),
                ("COMMIT;", &crate::tr!("db.schema_design.__46")),
                ("PRAGMA legacy_alter_table = OFF;", &crate::tr!("db.schema_design.__47")),
                ("PRAGMA foreign_keys = ON;", &crate::tr!("db.schema_design.__48")),
            ] {
                statements.push(statement(
                    sql.to_string(),
                    description.to_string(),
                    DangerLevel::Safe,
                    false,
                    "database",
                ));
            }
        }

        return Ok((statements, warnings));
    }

    // -----------------------------------------------------------------------
    // MySQL / MariaDB Engine: Direct ALTER statements
    // -----------------------------------------------------------------------

    // Columns whose type or collation changes. MySQL refuses to alter a column
    // that a foreign key uses (on either side), so those keys are dropped first
    // and added back afterwards.
    let mut retyped: HashSet<(String, String)> = HashSet::new();
    for (old, new) in &common {
        for column in &new.columns {
            if let Some(previous) = old
                .columns
                .iter()
                .find(|c| key(&c.name) == key(&column.name))
            {
                let collation_changed =
                    previous.collation.as_deref().map(key) != column.collation.as_deref().map(key);
                if normalized_type(&previous.column_type) != normalized_type(&column.column_type)
                    || collation_changed
                {
                    retyped.insert((key(&new.name), key(&column.name)));
                }
            }
        }
    }
    let uses_retyped = |table: &str, fk: &DesignForeignKey| {
        fk.columns
            .iter()
            .any(|c| retyped.contains(&(key(table), key(c))))
            || fk.referenced_columns.iter().any(|c| {
                fk.referenced_schema.is_none()
                    && retyped.contains(&(key(&fk.referenced_table), key(c)))
            })
    };

    // A. Foreign keys that disappear or change on tables that stay.
    for (old, new) in &common {
        for fk in &old.foreign_keys {
            let kept = !uses_retyped(&old.name, fk)
                && new
                    .foreign_keys
                    .iter()
                    .any(|n| key(&n.name) == key(&fk.name) && foreign_keys_equal(n, fk));
            if !kept {
                statements.push(statement(
                    format!(
                        "ALTER TABLE {} {} {};",
                        qt(engine, &old.name),
                        ddl(engine).drop_foreign_key,
                        qi(engine, &fk.name)
                    ),
                    crate::tr!("db.schema_design.__49", name = fk.name, name2 = old.name),
                    DangerLevel::Medium,
                    false,
                    &old.name,
                ));
            }
        }
    }

    // B. Dropped tables, dependents first.
    let mut drop_order = creation_order(&dropped)?;
    drop_order.reverse();
    for table in drop_order {
        warnings.push(crate::tr!("db.schema_design.__35", name = table.name));
        statements.push(statement(
            format!("DROP TABLE {};", qt(engine, &table.name)),
            crate::tr!("db.schema_design.__36", name = table.name),
            DangerLevel::Critical,
            true,
            &table.name,
        ));
    }

    // C. Columns and keys of tables that stay (before new tables, whose
    //    foreign keys may point at columns added here).
    for (old, new) in &common {
        table_column_ops(engine, old, new, &mut statements, &mut warnings)?;
    }

    // D. New tables, dependencies first.
    for table in creation_order(&created)? {
        statements.push(statement(
            create_table_sql(engine, table),
            crate::tr!("db.schema_design._b11", name = table.name),
            DangerLevel::Safe,
            false,
            &table.name,
        ));
        for column in table.columns.iter().filter(|c| !c.comment.is_empty()) {
            if let Some(sql) = comment_on_column(engine, &table.name, &column.name, &column.comment)
            {
                statements.push(statement(
                    sql,
                    crate::tr!(
                        "db.schema_design._b6",
                        name = column.name,
                        name2 = table.name
                    ),
                    DangerLevel::Safe,
                    false,
                    &table.name,
                ));
            }
        }
    }

    // E. Foreign keys that appear or change on tables that stay.
    for (old, new) in &common {
        for fk in &new.foreign_keys {
            let existing = !uses_retyped(&new.name, fk)
                && old
                    .foreign_keys
                    .iter()
                    .any(|o| key(&o.name) == key(&fk.name) && foreign_keys_equal(o, fk));
            if !existing {
                statements.push(statement(
                    format!(
                        "ALTER TABLE {} ADD {};",
                        qt(engine, &new.name),
                        foreign_key_clause(engine, fk)
                    ),
                    crate::tr!("db.schema_design.__50", name = fk.name, name2 = new.name),
                    DangerLevel::Safe,
                    false,
                    &new.name,
                ));
            }
        }
    }

    Ok((statements, warnings))
}

fn render_script(
    engine: DbEngine,
    title: &str,
    database: &str,
    statements: &[MigrationStatement],
) -> String {
    // SQL Server runs a script tab as `GO` batches: one per statement keeps
    // each `DECLARE` in its own batch and lets later ones see new columns.
    let batch_end = if engine == DbEngine::SqlServer {
        "\nGO"
    } else {
        ""
    };
    let mut sql = crate::tr!("db.schema_design.__51", title = title, database = database);
    for stmt in statements {
        sql.push_str(&format!(
            "-- {}\n{}{batch_end}\n\n",
            stmt.description, stmt.sql
        ));
    }
    sql
}

/// SQLite only autoincrements a single-column `INTEGER PRIMARY KEY`.
fn validate_sqlite_autoincrement(design: &DesignedSchema) -> Result<(), PyroError> {
    for table in &design.tables {
        let Some(column) = table.columns.iter().find(|c| c.auto_increment) else {
            continue;
        };
        if !column.column_type.trim().eq_ignore_ascii_case("INTEGER") {
            return Err(invalid(crate::tr!(
                "db.schema_design.__52",
                name = table.name,
                name2 = column.name
            )));
        }
        if primary_key_columns(table).len() != 1 {
            return Err(invalid(crate::tr!(
                "db.schema_design.__53",
                name = table.name,
                name2 = column.name
            )));
        }
    }
    Ok(())
}

/// Schemas for the DOWN diff: `desired` keeps the SQLite extras of the tables it
/// came from, and `current` points back at the names `desired` gave them, so a
/// rename is undone by another rename instead of drop + create.
fn reverse_for_down(
    current: &DesignedSchema,
    desired: &DesignedSchema,
) -> (DesignedSchema, DesignedSchema) {
    let mut from = desired.clone();
    let mut to = current.clone();
    for table in &mut to.tables {
        table.original_name = None;
        for column in &mut table.columns {
            column.original_name = None;
        }
    }
    for designed in &mut from.tables {
        let source = source_name(&designed.original_name, &designed.name);
        let Some(original) = to.tables.iter_mut().find(|t| key(&t.name) == source) else {
            continue;
        };
        designed.preserved_sql = original.preserved_sql.clone();
        // After UP the key keeps its name unless UP replaces it, which uses
        // the default name (the fallback when this is None).
        designed.primary_key_name = (key_set(&primary_key_columns(designed))
            == key_set(&primary_key_columns(original)))
        .then(|| original.primary_key_name.clone())
        .flatten();
        designed.rebuild_blocker = original.rebuild_blocker.clone();
        designed.create_sql = None;
        designed.duckdb = original
            .duckdb
            .is_some()
            .then(|| super::duckdb::design::extras_after(original, designed));
        if source != key(&designed.name) {
            original.original_name = Some(designed.name.clone());
        }
        for column in &designed.columns {
            let column_source = source_name(&column.original_name, &column.name);
            if column_source == key(&column.name) {
                continue;
            }
            if let Some(original_column) = original
                .columns
                .iter_mut()
                .find(|c| key(&c.name) == column_source)
            {
                original_column.original_name = Some(column.name.clone());
            }
        }
    }
    (from, to)
}

/// Runs the UP statements of `migration`, inside one transaction where DDL
/// is transactional (PostgreSQL).
pub async fn run_migration(
    backend: &dyn DatabaseBackend,
    database: &str,
    migration: &SchemaMigration,
) -> Result<ScriptExecutionResult, PyroError> {
    let statements: Vec<String> = migration.up.iter().map(|s| s.sql.clone()).collect();
    // Engines with transactional DDL (PostgreSQL) apply all or nothing: a
    // failed statement leaves the transaction aborted, and the script runner
    // closes that connection, which rolls it back.
    let transactional = backend.engine().dialect().ddl().transactional_ddl;
    let (begin, commit) = if backend.engine() == DbEngine::SqlServer {
        ("BEGIN TRANSACTION", "COMMIT TRANSACTION")
    } else {
        ("BEGIN", "COMMIT")
    };
    let script: Vec<String> = if transactional {
        std::iter::once(begin.to_string())
            .chain(statements.iter().cloned())
            .chain(std::iter::once(commit.to_string()))
            .collect()
    } else {
        statements.clone()
    };
    let offset = usize::from(transactional);
    let result = backend
        .execute_script(&script, Some(database), None, true)
        .await?;
    if !result.success {
        let rolled_back = if transactional {
            crate::tr!("db.schema_design.__54")
        } else {
            // Each DDL statement commits on its own: say how far it got.
            match result.failed_statement_index {
                Some(0) => crate::tr!("db.schema_design.__55"),
                Some(applied) => crate::tr!(
                    "db.schema_design.__56",
                    applied = applied,
                    statements_len = statements.len()
                ),
                None => String::new(),
            }
        };
        let failed = result
            .failed_statement_index
            .and_then(|i| i.checked_sub(offset))
            .and_then(|i| statements.get(i))
            .map(|sql| crate::tr!("db.schema_design._b14", sql = sql))
            .unwrap_or_default();
        return Err(PyroError::InvalidOperation(crate::tr!(
            "db.schema_design.__57",
            v0 = result
                .error
                .as_deref()
                .unwrap_or(&crate::tr!("db.common.unknownError")),
            failed = failed,
            rolled_back = rolled_back
        )));
    }
    Ok(result)
}

/// Columns that exist in `from` without identity and get one in `to`
/// (`table.column`).
fn identity_additions(from: &DesignedSchema, to: &DesignedSchema) -> Vec<String> {
    let mut found = Vec::new();
    for table in &to.tables {
        let source = source_name(&table.original_name, &table.name);
        let Some(old_table) = from.tables.iter().find(|t| key(&t.name) == source) else {
            continue;
        };
        for column in table.columns.iter().filter(|c| c.auto_increment) {
            let source = source_name(&column.original_name, &column.name);
            if old_table
                .columns
                .iter()
                .any(|c| key(&c.name) == source && !c.auto_increment)
            {
                found.push(format!("{}.{}", table.name, column.name));
            }
        }
    }
    found
}

/// SQL Server rules on a design: an existing column cannot gain or lose
/// IDENTITY, and `RESTRICT` is spelled `NO ACTION`.
fn prepare_sqlserver_design(
    current: &DesignedSchema,
    desired: &mut DesignedSchema,
) -> Result<(), PyroError> {
    let added = identity_additions(current, desired);
    if !added.is_empty() {
        return Err(invalid(crate::tr!(
            "db.schema_design.__58",
            v0 = added.join(", ")
        )));
    }
    let (down_from, down_to) = reverse_for_down(current, desired);
    let removed = identity_additions(&down_from, &down_to);
    if !removed.is_empty() {
        return Err(invalid(crate::tr!(
            "db.schema_design.__59",
            v0 = removed.join(", ")
        )));
    }
    for fk in desired
        .tables
        .iter_mut()
        .flat_map(|t| t.foreign_keys.iter_mut())
    {
        for action in [&mut fk.on_delete, &mut fk.on_update] {
            if action == "RESTRICT" {
                *action = "NO ACTION".to_string();
            }
        }
    }
    Ok(())
}

/// Oracle / Firebird rules on a design: no identity for an existing column,
/// engine-supported foreign key actions, and new lowercase names in uppercase
/// so they can be used without quotes (D4). Returns the warnings to show.
fn prepare_uppercase_design(
    engine: DbEngine,
    current: &DesignedSchema,
    desired: &mut DesignedSchema,
) -> Result<Vec<String>, PyroError> {
    let engine_name = match engine {
        DbEngine::Oracle => "Oracle",
        DbEngine::Firebird => "Firebird",
        _ => return Ok(Vec::new()),
    };
    let blocked = identity_additions(current, desired);
    if !blocked.is_empty() {
        return Err(invalid(crate::tr!(
            "db.schema_design.__60",
            engine_name = engine_name,
            v0 = blocked.join(", ")
        )));
    }
    let plain_lowercase = |name: &str| {
        name.starts_with(|c: char| c.is_ascii_lowercase())
            && name.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '$' | '#')
            })
    };
    let mut renamed = Vec::new();
    for table in &mut desired.tables {
        for fk in &mut table.foreign_keys {
            if engine == DbEngine::Oracle {
                fk.on_update = "NO ACTION".to_string();
                fk.on_delete = match fk.on_delete.as_str() {
                    "CASCADE" | "SET NULL" => fk.on_delete.clone(),
                    "SET DEFAULT" => {
                        return Err(invalid(format!(
                            "Oracle no admite ON DELETE SET DEFAULT (`{}`).",
                            fk.name
                        )))
                    }
                    _ => "NO ACTION".to_string(),
                };
            } else if engine == DbEngine::Firebird {
                if fk.on_delete == "RESTRICT" {
                    fk.on_delete = "NO ACTION".to_string();
                }
                if fk.on_update == "RESTRICT" {
                    fk.on_update = "NO ACTION".to_string();
                }
            }
        }
        let source = source_name(&table.original_name, &table.name);
        let existing = current.tables.iter().find(|t| key(&t.name) == source);
        let is_new_table = existing.is_none();
        if is_new_table && plain_lowercase(&table.name) {
            let upper = table.name.to_ascii_uppercase();
            renamed.push(format!("{} → {upper}", table.name));
            table.name = upper;
        }
        for column in &mut table.columns {
            let column_source = source_name(&column.original_name, &column.name);
            let is_new_column =
                existing.is_none_or(|t| !t.columns.iter().any(|c| key(&c.name) == column_source));
            if is_new_column && plain_lowercase(&column.name) {
                let upper = column.name.to_ascii_uppercase();
                renamed.push(format!("{}.{} → {upper}", table.name, column.name));
                // Keys and foreign keys of this table name it too.
                for fk in &mut table.foreign_keys {
                    for name in &mut fk.columns {
                        if *name == column.name {
                            *name = upper.clone();
                        }
                    }
                }
                column.name = upper;
            }
        }
    }
    // Foreign keys that point at renamed tables or columns.
    let names: Vec<(String, Vec<String>)> = desired
        .tables
        .iter()
        .map(|t| {
            (
                t.name.clone(),
                t.columns.iter().map(|c| c.name.clone()).collect(),
            )
        })
        .collect();
    for table in &mut desired.tables {
        for fk in &mut table.foreign_keys {
            if fk.referenced_schema.is_some() {
                continue;
            }
            if let Some((name, columns)) = names
                .iter()
                .find(|(name, _)| key(name) == key(&fk.referenced_table))
            {
                fk.referenced_table = name.clone();
                for referenced in &mut fk.referenced_columns {
                    if let Some(column) = columns.iter().find(|c| key(c) == key(referenced)) {
                        *referenced = column.clone();
                    }
                }
            }
        }
    }
    Ok(if renamed.is_empty() {
        Vec::new()
    } else {
        vec![crate::tr!(
            "db.schema_design.__61",
            engine_name = engine_name,
            v0 = renamed.join(", ")
        )]
    })
}

/// DuckDB foreign keys only refuse the change: any other action is dropped,
/// with a warning.
fn prepare_duckdb_design(desired: &mut DesignedSchema) -> Vec<String> {
    let mut changed = Vec::new();
    for table in &mut desired.tables {
        for fk in &mut table.foreign_keys {
            let acts = |action: &str| !matches!(action, "RESTRICT" | "NO ACTION");
            if acts(&fk.on_delete) || acts(&fk.on_update) {
                changed.push(format!("{}.{}", table.name, fk.columns.join(", ")));
            }
            fk.on_delete = "NO ACTION".into();
            fk.on_update = "NO ACTION".into();
        }
    }
    if changed.is_empty() {
        return Vec::new();
    }
    vec![crate::tr!(
        "db.duckdb.design.foreignKeyActions",
        v0 = changed.join(", ")
    )]
}

/// Migration from the schema as it is now to `desired`.
pub async fn plan_migration(
    backend: &dyn DatabaseBackend,
    database: &str,
    desired: &DesignedSchema,
) -> Result<SchemaMigration, PyroError> {
    let mut current = fetch_design_schema(backend, database).await?;
    if backend.engine() == DbEngine::DuckDb {
        super::duckdb::design::measure_references(backend, database, &mut current, desired).await?;
    }
    build_migration(database, backend.engine(), &current, desired)
}

/// Builds the reversible migration that turns `current` into `desired`.
pub fn build_migration(
    database: &str,
    engine: DbEngine,
    current: &DesignedSchema,
    desired: &DesignedSchema,
) -> Result<SchemaMigration, PyroError> {
    let _schema = TargetSchemaGuard::set(engine, database);
    let mut desired = if engine == DbEngine::DuckDb {
        normalize_design(&super::duckdb::design::follow_renames(desired))?
    } else {
        normalize_design(desired)?
    };
    if engine == DbEngine::SqlServer {
        prepare_sqlserver_design(current, &mut desired)?;
    }
    if ddl(engine).auto_increment_is_primary_key {
        validate_sqlite_autoincrement(&desired)?;
    }
    let mut engine_warnings = Vec::new();
    if matches!(engine, DbEngine::Oracle | DbEngine::Firebird) {
        engine_warnings = prepare_uppercase_design(engine, current, &mut desired)?;
    }
    if engine == DbEngine::DuckDb {
        engine_warnings = prepare_duckdb_design(&mut desired);
    }
    let diff = |from: &DesignedSchema, to: &DesignedSchema| {
        if engine == DbEngine::DuckDb {
            super::duckdb::design::diff(database, from, to)
        } else {
            diff_schemas(engine, from, to)
        }
    };
    let (up, mut warnings) = diff(current, &desired)?;
    warnings.extend(engine_warnings);
    if matches!(engine, DbEngine::Oracle | DbEngine::Firebird)
        && !identity_additions(&desired, current).is_empty()
    {
        let engine_name = if engine == DbEngine::Oracle {
            "Oracle"
        } else {
            "Firebird"
        };
        warnings.push(crate::tr!(
            "db.schema_design.__62",
            engine_name = engine_name
        ));
    }
    let (down_from, down_to) = reverse_for_down(current, &desired);
    let (down, down_dropped) = match diff(&down_from, &down_to) {
        Ok((statements, down_warnings)) => (
            statements,
            down_warnings.iter().any(|w| {
                crate::i18n::is_message(w, "db.schema_design.__25")
                    || crate::i18n::is_message(w, "db.schema_design.__35")
            }),
        ),
        Err(error) => {
            warnings.push(crate::tr!("db.schema_design.__63", error = error));
            (Vec::new(), false)
        }
    };
    if down_dropped || up.iter().any(|s| s.is_destructive) {
        warnings.push(crate::tr!("db.schema_design.__64"));
    }
    let up_sql = render_script(engine, "Script UP", database, &up);
    let down_sql = render_script(engine, "Script DOWN", database, &down);
    Ok(SchemaMigration {
        has_changes: !up.is_empty(),
        up,
        down,
        up_sql,
        down_sql,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firebird_refused_type_changes_are_caught_before_running() {
        let refused = |from: &str, to: &str| firebird_type_change_refusal(from, to).is_some();
        assert!(refused("VARCHAR(10)", "VARCHAR(5)"));
        assert!(refused("BIGINT", "INTEGER"));
        assert!(refused("NUMERIC(10,2)", "NUMERIC(8,2)"));
        assert!(refused("VARCHAR(10)", "INTEGER"));
        assert!(refused("BLOB SUB_TYPE TEXT", "VARCHAR(100)"));
        assert!(refused("VARCHAR(10)", "BLOB SUB_TYPE TEXT"));
        assert!(!refused("VARCHAR(10)", "VARCHAR(20)"));
        assert!(!refused("INTEGER", "BIGINT"));
        assert!(!refused("NUMERIC(10,2)", "NUMERIC(18,4)"));
        assert!(!refused("INTEGER", "VARCHAR(20)"));
        assert!(!refused("CHAR(5)", "VARCHAR(10)"));
        assert!(!refused("SMALLINT", "INTEGER"));
        assert!(!refused("TIMESTAMP", "DATE"));
        assert!(!refused("INTEGER", "NUMERIC(18,2)"));
    }

    fn col(name: &str, column_type: &str) -> DesignColumn {
        DesignColumn {
            name: name.into(),
            column_type: column_type.into(),
            nullable: true,
            primary_key: false,
            auto_increment: false,
            ..Default::default()
        }
    }

    fn id_col() -> DesignColumn {
        DesignColumn {
            nullable: false,
            primary_key: true,
            auto_increment: true,
            ..col("id", "bigint")
        }
    }

    fn fk(name: &str, column: &str, table: &str) -> DesignForeignKey {
        DesignForeignKey {
            name: name.into(),
            columns: vec![column.into()],
            referenced_table: table.into(),
            referenced_columns: vec!["id".into()],
            on_delete: "CASCADE".into(),
            on_update: "RESTRICT".into(),
            referenced_schema: None,
        }
    }

    fn table(name: &str, columns: Vec<DesignColumn>, fks: Vec<DesignForeignKey>) -> DesignTable {
        DesignTable {
            name: name.into(),
            columns,
            foreign_keys: fks,
            ..Default::default()
        }
    }

    fn schema(tables: Vec<DesignTable>) -> DesignedSchema {
        DesignedSchema { tables }
    }

    /// SQLite only autoincrements INTEGER keys.
    fn for_sqlite(mut design: DesignedSchema) -> DesignedSchema {
        for table in &mut design.tables {
            for column in &mut table.columns {
                if column.auto_increment {
                    column.column_type = "INTEGER".into();
                }
            }
        }
        design
    }

    fn shop() -> DesignedSchema {
        // Declared in reverse dependency order on purpose.
        schema(vec![
            table(
                "items",
                vec![id_col(), col("order_id", "bigint")],
                vec![fk("fk_items_order", "order_id", "orders")],
            ),
            table(
                "orders",
                vec![id_col(), col("customer_id", "bigint")],
                vec![fk("fk_orders_customer", "customer_id", "customers")],
            ),
            table(
                "customers",
                vec![id_col(), col("name", "varchar(100)")],
                vec![],
            ),
        ])
    }

    fn position(statements: &[MigrationStatement], needle: &str) -> usize {
        statements
            .iter()
            .position(|s| s.sql.contains(needle))
            .unwrap_or_else(|| panic!("no statement contains {needle}"))
    }

    #[test]
    fn postgres_aliases_and_defaults_read_like_the_catalog() {
        assert_eq!(
            normalized_type("character varying(80)"),
            normalized_type("VARCHAR(80)")
        );
        assert_eq!(
            normalized_type("timestamp with time zone"),
            normalized_type("timestamptz")
        );
        assert_eq!(normalized_type("int4"), normalized_type("integer"));
        assert_ne!(normalized_type("timestamp"), normalized_type("timestamptz"));
        assert_eq!(
            parse_default(DbEngine::Postgres, Some("'it''s'::text".into()), ""),
            (Some("it's".into()), false)
        );
        assert_eq!(
            parse_default(DbEngine::Postgres, Some("'-1'::integer".into()), ""),
            (Some("-1".into()), false)
        );
        assert_eq!(
            parse_default(DbEngine::Postgres, Some("ARRAY[]::text[]".into()), ""),
            (Some("ARRAY[]::text[]".into()), true)
        );
        assert_eq!(
            parse_default(
                DbEngine::Postgres,
                Some("NULL::character varying".into()),
                ""
            ),
            (None, false)
        );
        let mut a = col("a", "integer");
        a.default_value = Some("(now())".into());
        a.default_is_expression = true;
        let mut b = a.clone();
        b.default_value = Some("now()".into());
        assert!(columns_equal(&a, &b));
    }

    #[test]
    fn postgres_changes_columns_attribute_by_attribute() {
        let old = DesignColumn {
            name: "code".into(),
            column_type: "integer".into(),
            nullable: true,
            default_value: Some("0".into()),
            ..Default::default()
        };
        let mut new = old.clone();
        new.column_type = "bigint".into();
        new.nullable = false;
        new.default_value = None;
        new.auto_increment = true;
        new.comment = "Código".into();
        assert_eq!(
            modify_column_sql(DbEngine::Postgres, "t", &old, &new),
            vec![
                r#"ALTER TABLE "t" ALTER COLUMN "code" DROP DEFAULT;"#.to_string(),
                r#"ALTER TABLE "t" ALTER COLUMN "code" TYPE bigint USING "code"::bigint;"#.into(),
                r#"ALTER TABLE "t" ALTER COLUMN "code" SET NOT NULL;"#.into(),
                r#"ALTER TABLE "t" ALTER COLUMN "code" ADD GENERATED BY DEFAULT AS IDENTITY;"#.into(),
                r#"SELECT setval(pg_get_serial_sequence('"t"', 'code'), COALESCE(MAX("code"), 0) + 1, false) FROM "t";"#.into(),
                r#"COMMENT ON COLUMN "t"."code" IS 'Código';"#.into(),
            ]
        );
        // Only the comment changed: nothing else is touched.
        let mut commented = old.clone();
        commented.comment = "x".into();
        assert_eq!(
            modify_column_sql(DbEngine::Postgres, "t", &old, &commented),
            vec![r#"COMMENT ON COLUMN "t"."code" IS 'x';"#.to_string()]
        );
    }

    #[test]
    fn creates_tables_in_dependency_order_and_drops_them_in_reverse() {
        let migration =
            build_migration("shop", DbEngine::MySql, &DesignedSchema::default(), &shop()).unwrap();

        let customers = position(&migration.up, "CREATE TABLE `customers`");
        let orders = position(&migration.up, "CREATE TABLE `orders`");
        let items = position(&migration.up, "CREATE TABLE `items`");
        assert!(customers < orders && orders < items);
        assert!(migration.up[orders]
            .sql
            .contains("CONSTRAINT `fk_orders_customer` FOREIGN KEY (`customer_id`) REFERENCES `customers` (`id`) ON DELETE CASCADE ON UPDATE RESTRICT"));
        assert!(migration.up[customers].sql.contains("PRIMARY KEY (`id`)"));
        assert!(migration.up[customers]
            .sql
            .contains("`id` bigint NOT NULL AUTO_INCREMENT"));

        // DOWN is symmetric: dependents are dropped before what they reference.
        let drop_items = position(&migration.down, "DROP TABLE `items`");
        let drop_orders = position(&migration.down, "DROP TABLE `orders`");
        let drop_customers = position(&migration.down, "DROP TABLE `customers`");
        assert!(drop_items < drop_orders && drop_orders < drop_customers);
        assert!(migration.down.iter().all(|s| s.is_destructive));
    }

    #[test]
    fn rejects_circular_dependencies() {
        let circular = schema(vec![
            table(
                "a",
                vec![id_col(), col("b_id", "bigint")],
                vec![fk("fk_a_b", "b_id", "b")],
            ),
            table(
                "b",
                vec![id_col(), col("a_id", "bigint")],
                vec![fk("fk_b_a", "a_id", "a")],
            ),
        ]);
        let error = build_migration("db", DbEngine::MySql, &DesignedSchema::default(), &circular)
            .unwrap_err();
        assert!(error.to_string().contains("circular"), "{error}");
    }

    #[test]
    fn self_references_are_allowed() {
        let tree = schema(vec![table(
            "category",
            vec![id_col(), col("parent_id", "bigint")],
            vec![fk("fk_category_parent", "parent_id", "category")],
        )]);
        let migration =
            build_migration("db", DbEngine::MySql, &DesignedSchema::default(), &tree).unwrap();
        assert_eq!(migration.up.len(), 1);
    }

    #[test]
    fn no_changes_produce_no_statements() {
        let migration = build_migration("shop", DbEngine::MySql, &shop(), &shop()).unwrap();
        assert!(!migration.has_changes);
        assert!(migration.up.is_empty() && migration.down.is_empty());
    }

    #[test]
    fn down_reverts_a_column_change() {
        let before = schema(vec![table(
            "t",
            vec![id_col(), col("name", "varchar(50)")],
            vec![],
        )]);
        let after = schema(vec![table(
            "t",
            vec![id_col(), col("name", "varchar(50)"), col("note", "text")],
            vec![],
        )]);
        let migration = build_migration("db", DbEngine::MySql, &before, &after).unwrap();
        assert!(migration.up[0]
            .sql
            .contains("ADD COLUMN `note` text NULL AFTER `name`"));
        assert!(migration.down[0].sql.contains("DROP COLUMN `note`"));
        assert!(migration.down[0].is_destructive);
    }

    #[test]
    fn adding_an_auto_increment_key_to_a_keyless_table_is_one_statement() {
        let before = schema(vec![table("t", vec![col("name", "varchar(50)")], vec![])]);
        let after = schema(vec![table(
            "t",
            vec![id_col(), col("name", "varchar(50)")],
            vec![],
        )]);
        let migration = build_migration("db", DbEngine::MySql, &before, &after).unwrap();
        assert_eq!(migration.up.len(), 1);
        assert_eq!(
            migration.up[0].sql,
            "ALTER TABLE `t` ADD COLUMN `id` bigint NOT NULL AUTO_INCREMENT PRIMARY KEY FIRST;"
        );
    }

    #[test]
    fn changing_the_primary_key_drops_auto_increment_first() {
        let before = schema(vec![table(
            "t",
            vec![id_col(), col("code", "varchar(20)")],
            vec![],
        )]);
        let mut plain_id = id_col();
        plain_id.auto_increment = false;
        plain_id.primary_key = false;
        let mut code = col("code", "varchar(20)");
        code.nullable = false;
        code.primary_key = true;
        let after = schema(vec![table("t", vec![plain_id, code], vec![])]);

        let migration = build_migration("db", DbEngine::MySql, &before, &after).unwrap();
        let lose_ai = position(&migration.up, "MODIFY COLUMN `id` bigint NOT NULL");
        let change_pk = position(&migration.up, "DROP PRIMARY KEY, ADD PRIMARY KEY (`code`)");
        assert!(lose_ai < change_pk);
    }

    #[test]
    fn warns_about_data_loss() {
        let before = schema(vec![
            table(
                "t",
                vec![
                    id_col(),
                    col("name", "varchar(100)"),
                    col("qty", "bigint"),
                    col("txt", "varchar(10)"),
                ],
                vec![],
            ),
            table("gone", vec![id_col()], vec![]),
        ]);
        let mut required = col("name", "varchar(50)");
        required.nullable = false;
        let after = schema(vec![table(
            "t",
            vec![id_col(), required, col("qty", "int"), col("txt", "int")],
            vec![],
        )]);

        let migration = build_migration("db", DbEngine::MySql, &before, &after).unwrap();
        let all = migration.warnings.join("\n");
        assert!(all.contains("truncar"), "{all}");
        assert!(all.contains("NOT NULL"), "{all}");
        assert!(all.contains("desbordar"), "{all}");
        assert!(all.contains("incompatible"), "{all}");
        assert!(all.contains("tabla `gone`"), "{all}");
        let drop = &migration.up[position(&migration.up, "DROP TABLE `gone`")];
        assert!(drop.is_destructive);
        assert_eq!(drop.danger_level, DangerLevel::Critical);
    }

    #[test]
    fn widening_a_type_is_not_flagged() {
        let before = schema(vec![table(
            "t",
            vec![id_col(), col("name", "varchar(50)"), col("n", "int")],
            vec![],
        )]);
        let after = schema(vec![table(
            "t",
            vec![id_col(), col("name", "varchar(200)"), col("n", "bigint")],
            vec![],
        )]);
        let migration = build_migration("db", DbEngine::MySql, &before, &after).unwrap();
        assert!(migration.warnings.is_empty(), "{:?}", migration.warnings);
        assert!(migration.up.iter().all(|s| !s.is_destructive));
    }

    #[test]
    fn integer_display_width_is_not_a_change() {
        let before = schema(vec![table("t", vec![col("n", "int(11)")], vec![])]);
        let after = schema(vec![table("t", vec![col("n", "int")], vec![])]);
        assert!(
            !build_migration("db", DbEngine::MySql, &before, &after)
                .unwrap()
                .has_changes
        );
    }

    #[test]
    fn foreign_key_changes_drop_then_add() {
        let before = schema(vec![
            table("p", vec![id_col()], vec![]),
            table(
                "c",
                vec![id_col(), col("p_id", "bigint")],
                vec![fk("fk_c_p", "p_id", "p")],
            ),
        ]);
        let mut changed = fk("fk_c_p", "p_id", "p");
        changed.on_delete = "set null".into();
        let after = schema(vec![
            table("p", vec![id_col()], vec![]),
            table("c", vec![id_col(), col("p_id", "bigint")], vec![changed]),
        ]);
        let migration = build_migration("db", DbEngine::MySql, &before, &after).unwrap();
        let drop = position(&migration.up, "DROP FOREIGN KEY `fk_c_p`");
        let add = position(&migration.up, "ADD CONSTRAINT `fk_c_p`");
        assert!(drop < add);
        assert!(migration.up[add].sql.contains("ON DELETE SET NULL"));
    }

    #[test]
    fn rejects_invalid_designs() {
        let go = |tables: Vec<DesignTable>| {
            build_migration(
                "db",
                DbEngine::MySql,
                &DesignedSchema::default(),
                &schema(tables),
            )
            .unwrap_err()
            .to_string()
        };
        assert!(go(vec![table(
            "t",
            vec![col("a", "int); DROP TABLE x; --")],
            vec![]
        )])
        .contains("Tipo de dato no válido"));
        let mut ai = col("a", "int");
        ai.auto_increment = true;
        assert!(go(vec![table("t", vec![ai], vec![])]).contains("clave primaria"));
        assert!(go(vec![table(
            "t",
            vec![id_col(), col("x", "int")],
            vec![fk("fk", "x", "missing")]
        )])
        .contains("inexistente"));
        assert!(go(vec![table("t", vec![id_col(), id_col()], vec![])]).contains("duplicada"));
        let mut bad_action = fk("fk", "x", "t");
        bad_action.on_delete = "DROP EVERYTHING".into();
        assert!(go(vec![table(
            "t",
            vec![id_col(), col("x", "bigint")],
            vec![bad_action]
        )])
        .contains("no válida"));
    }

    #[test]
    fn defaults_are_quoted_unless_they_are_expressions() {
        assert_eq!(default_sql(DbEngine::MySql, "42", false), "42");
        assert_eq!(
            default_sql(DbEngine::MySql, "current_timestamp", false),
            "current_timestamp"
        );
        assert_eq!(
            default_sql(DbEngine::MySql, "CURRENT_TIMESTAMP(6)", false),
            "CURRENT_TIMESTAMP(6)"
        );
        assert_eq!(default_sql(DbEngine::MySql, "abc", false), "'abc'");
        assert_eq!(
            default_sql(DbEngine::MySql, "CURRENT_TIMESTAMP; DROP", false),
            "'CURRENT_TIMESTAMP; DROP'"
        );
        assert_eq!(default_sql(DbEngine::MySql, "uuid()", true), "(uuid())");
        assert_eq!(
            default_sql(DbEngine::Sqlite, "(datetime('now'))", true),
            "(datetime('now'))"
        );
        assert_eq!(
            parse_default(DbEngine::MySql, Some("'it''s'".into()), ""),
            (Some("it's".into()), false)
        );
        assert_eq!(
            parse_default(DbEngine::MySql, Some("NULL".into()), ""),
            (None, false)
        );
    }

    #[test]
    fn expression_defaults_are_recognized_per_engine() {
        // MariaDB: bare function call is an expression.
        assert_eq!(
            parse_default(DbEngine::MySql, Some("uuid()".into()), ""),
            (Some("uuid()".into()), true)
        );
        // MySQL 8: bare literal stays a literal unless DEFAULT_GENERATED.
        assert_eq!(
            parse_default(DbEngine::MySql, Some("activo".into()), ""),
            (Some("activo".into()), false)
        );
        assert_eq!(
            parse_default(
                DbEngine::MySql,
                Some("(now() + interval 1 day)".into()),
                "DEFAULT_GENERATED"
            ),
            (Some("(now() + interval 1 day)".into()), true)
        );
        // SQLite: anything unquoted and non-numeric is SQL.
        assert_eq!(
            parse_default(DbEngine::Sqlite, Some("(datetime('now'))".into()), ""),
            (Some("(datetime('now'))".into()), true)
        );
    }

    #[test]
    fn modify_keeps_on_update_and_collation() {
        let mut before_col = col("updated", "timestamp");
        before_col.on_update = Some("current_timestamp()".into());
        before_col.default_value = Some("current_timestamp()".into());
        before_col.default_is_expression = true;
        let mut name = col("nombre", "varchar(50)");
        name.collation = Some("utf8mb4_spanish_ci".into());
        let before = schema(vec![table(
            "t",
            vec![id_col(), before_col.clone(), name.clone()],
            vec![],
        )]);
        let mut after_col = before_col;
        after_col.comment = "última edición".into();
        let mut wider = name;
        wider.column_type = "varchar(80)".into();
        let after = schema(vec![table("t", vec![id_col(), after_col, wider], vec![])]);
        let up = build_migration("db", DbEngine::MySql, &before, &after)
            .unwrap()
            .up_sql;
        assert!(
            up.contains("DEFAULT current_timestamp() ON UPDATE current_timestamp()"),
            "{up}"
        );
        assert!(
            up.contains("varchar(80) COLLATE utf8mb4_spanish_ci"),
            "{up}"
        );
    }

    #[test]
    fn renaming_a_table_or_column_keeps_its_data() {
        let mut before_col = col("nombre", "varchar(50)");
        before_col.original_name = Some("nombre".into());
        let mut before_table = table("clientes", vec![id_col(), before_col.clone()], vec![]);
        before_table.original_name = Some("clientes".into());
        let before = schema(vec![before_table.clone()]);

        let mut renamed_col = before_col;
        renamed_col.name = "nombre_completo".into();
        let mut renamed = before_table;
        renamed.name = "personas".into();
        renamed.columns = vec![id_col(), renamed_col];
        let after = schema(vec![renamed]);

        let migration = build_migration("db", DbEngine::MySql, &before, &after).unwrap();
        assert!(migration
            .up_sql
            .contains("RENAME TABLE `clientes` TO `personas`;"));
        assert!(migration.up_sql.contains(
            "ALTER TABLE `personas` CHANGE COLUMN `nombre` `nombre_completo` varchar(50) NULL;"
        ));
        assert!(
            !migration.up.iter().any(|s| s.is_destructive),
            "{}",
            migration.up_sql
        );
        assert!(migration
            .down_sql
            .contains("RENAME TABLE `personas` TO `clientes`;"));
        assert!(migration
            .down_sql
            .contains("CHANGE COLUMN `nombre_completo` `nombre`"));

        let sqlite = build_migration(
            "db",
            DbEngine::Sqlite,
            &for_sqlite(before.clone()),
            &for_sqlite(after.clone()),
        )
        .unwrap();
        assert!(sqlite
            .up_sql
            .contains("ALTER TABLE \"clientes\" RENAME TO \"personas\";"));
        assert!(sqlite
            .up_sql
            .contains("ALTER TABLE \"personas\" RENAME COLUMN \"nombre\" TO \"nombre_completo\";"));
        assert!(!sqlite.up_sql.contains("DROP TABLE"), "{}", sqlite.up_sql);
    }

    #[test]
    fn retyping_a_referenced_column_drops_and_restores_its_foreign_keys() {
        let mut child_ref = col("cliente_id", "int(11)");
        child_ref.nullable = false;
        let before = schema(vec![
            table(
                "clientes",
                vec![DesignColumn {
                    column_type: "int(11)".into(),
                    ..id_col()
                }],
                vec![],
            ),
            table(
                "pedidos",
                vec![id_col(), child_ref.clone()],
                vec![fk("fk_ped_cli", "cliente_id", "clientes")],
            ),
        ]);
        let mut wide_ref = child_ref;
        wide_ref.column_type = "bigint(20)".into();
        let after = schema(vec![
            table("clientes", vec![id_col()], vec![]),
            table(
                "pedidos",
                vec![id_col(), wide_ref],
                vec![fk("fk_ped_cli", "cliente_id", "clientes")],
            ),
        ]);
        let up = build_migration("db", DbEngine::MySql, &before, &after)
            .unwrap()
            .up;
        let drop = position(&up, "DROP FOREIGN KEY `fk_ped_cli`");
        let modify = position(&up, "MODIFY COLUMN `id`");
        let add = position(&up, "ADD CONSTRAINT `fk_ped_cli`");
        assert!(drop < modify && modify < add);
    }

    #[test]
    fn new_tables_are_created_after_new_columns_they_reference() {
        let before = schema(vec![table("paises", vec![id_col()], vec![])]);
        let mut code = col("codigo", "char(2)");
        code.nullable = false;
        let mut city_country = col("pais_codigo", "char(2)");
        city_country.nullable = false;
        let mut city_fk = fk("", "pais_codigo", "paises");
        city_fk.referenced_columns = vec!["codigo".into()];
        let after = schema(vec![
            table("paises", vec![id_col(), code], vec![]),
            table("ciudades", vec![id_col(), city_country], vec![city_fk]),
        ]);
        let up = build_migration("db", DbEngine::MySql, &before, &after)
            .unwrap()
            .up;
        assert!(position(&up, "ADD COLUMN `codigo`") < position(&up, "CREATE TABLE `ciudades`"));
    }

    #[test]
    fn foreign_key_names_are_unique_and_short() {
        let long = "una_tabla_con_un_nombre_extremadamente_largo_para_mysql";
        let mut a = col("cliente_id_de_referencia_principal", "bigint");
        a.nullable = false;
        let fks = vec![
            fk("", "cliente_id_de_referencia_principal", "clientes"),
            fk("", "cliente_id_de_referencia_principal", "clientes"),
        ];
        let design = schema(vec![
            table("clientes", vec![id_col()], vec![]),
            table(long, vec![id_col(), a], fks),
        ]);
        let normalized = normalize_design(&design).unwrap();
        let names: Vec<&String> = normalized.tables[1]
            .foreign_keys
            .iter()
            .map(|f| &f.name)
            .collect();
        assert_ne!(names[0], names[1]);
        assert!(names.iter().all(|n| n.chars().count() <= MAX_IDENTIFIER));
    }

    #[test]
    fn column_types_accept_any_quoted_enum_value() {
        assert!(is_safe_column_type("enum('sí','no','a-b','c.d')"));
        assert!(is_safe_column_type("set('x y','ñ')"));
        assert!(!is_safe_column_type("enum('a\\'); DROP')"));
        assert!(!is_safe_column_type("int; DROP TABLE x"));
        assert!(!is_safe_column_type("enum('abierta"));
    }

    #[test]
    fn computed_columns_of_every_engine_are_generated() {
        assert!(is_generated_extra("VIRTUAL GENERATED"));
        assert!(is_generated_extra("STORED GENERATED"));
        assert!(is_generated_extra("COMPUTED"));
        assert!(is_generated_extra("COMPUTED BY (a + b)"));
        assert!(!is_generated_extra("auto_increment IDENTITY"));
        assert!(!is_generated_extra(""));
    }

    #[test]
    fn generated_columns_cannot_be_modified() {
        let mut total = col("total", "decimal(10,2)");
        total.generated = true;
        let before = schema(vec![table("t", vec![id_col(), total.clone()], vec![])]);
        let mut changed = total;
        changed.column_type = "decimal(12,2)".into();
        let after = schema(vec![table("t", vec![id_col(), changed], vec![])]);
        let error = build_migration("db", DbEngine::MySql, &before, &after).unwrap_err();
        assert!(error.to_string().contains("columna generada"));
    }

    #[test]
    fn sqlite_rebuild_recreates_indexes_and_triggers() {
        let mut before_table = table(
            "t",
            vec![id_col(), col("a", "TEXT"), col("b", "TEXT")],
            vec![],
        );
        before_table.preserved_sql = vec![
            "CREATE INDEX idx_a ON t(a)".into(),
            "CREATE INDEX idx_b ON t(b)".into(),
            "CREATE TRIGGER trg AFTER INSERT ON t BEGIN SELECT 1; END".into(),
        ];
        let before = schema(vec![before_table]);
        let after = schema(vec![table("t", vec![id_col(), col("a", "TEXT")], vec![])]);
        let migration = build_migration(
            "db",
            DbEngine::Sqlite,
            &for_sqlite(before.clone()),
            &for_sqlite(after.clone()),
        )
        .unwrap();
        let up = &migration.up_sql;
        assert!(up.contains("DROP TABLE IF EXISTS \"pyro_rebuild_t\";"));
        assert!(up.contains("CREATE INDEX idx_a ON t(a);"));
        assert!(up.contains("CREATE TRIGGER trg AFTER INSERT ON t BEGIN SELECT 1; END;"));
        assert!(!up.contains("idx_b"), "{up}");
        assert!(
            position(&migration.up, "RENAME TO \"t\"")
                < position(&migration.up, "CREATE INDEX idx_a")
        );
    }

    #[test]
    fn sqlite_rebuild_is_refused_when_it_would_drop_constraints() {
        assert_eq!(
            sqlite_rebuild_blocker("CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT)"),
            None
        );
        assert!(sqlite_rebuild_blocker("CREATE TABLE t (a TEXT UNIQUE)").is_some());
        assert!(sqlite_rebuild_blocker("CREATE TABLE t (a INT CHECK (a > 0))").is_some());

        let mut blocked = table("t", vec![id_col(), col("a", "TEXT")], vec![]);
        blocked.rebuild_blocker = Some("restricciones UNIQUE".into());
        let before = schema(vec![blocked]);
        let after = schema(vec![table(
            "t",
            vec![id_col(), col("a", "INTEGER")],
            vec![],
        )]);
        let error = build_migration(
            "db",
            DbEngine::Sqlite,
            &for_sqlite(before.clone()),
            &for_sqlite(after.clone()),
        )
        .unwrap_err();
        assert!(error.to_string().contains("UNIQUE"));
    }

    #[test]
    fn sqlite_creates_tables_with_inline_fks_and_drops_in_reverse() {
        let migration = build_migration(
            "shop",
            DbEngine::Sqlite,
            &for_sqlite(DesignedSchema::default()),
            &for_sqlite(shop()),
        )
        .unwrap();
        let customers = position(&migration.up, "CREATE TABLE \"customers\"");
        let orders = position(&migration.up, "CREATE TABLE \"orders\"");
        assert!(customers < orders);
        assert!(migration.up[customers]
            .sql
            .contains("\"id\" INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT"));
        assert!(migration.up[orders].sql.contains("CONSTRAINT \"fk_orders_customer\" FOREIGN KEY (\"customer_id\") REFERENCES \"customers\" (\"id\") ON DELETE CASCADE ON UPDATE RESTRICT"));
        assert!(!migration.up[customers].sql.contains("ENGINE="));

        // DOWN is symmetric drop
        let drop_orders = position(&migration.down, "DROP TABLE \"orders\"");
        let drop_customers = position(&migration.down, "DROP TABLE \"customers\"");
        assert!(drop_orders < drop_customers);
    }

    #[test]
    fn sqlite_table_rebuild_on_column_or_fk_change() {
        let before = schema(vec![table(
            "users",
            vec![id_col(), col("name", "text")],
            vec![],
        )]);
        let after = schema(vec![table(
            "users",
            vec![id_col(), col("name", "text"), col("email", "text")],
            vec![],
        )]);

        let migration = build_migration(
            "db",
            DbEngine::Sqlite,
            &for_sqlite(before.clone()),
            &for_sqlite(after.clone()),
        )
        .unwrap();
        assert!(migration.has_changes);
        let pragma_off = position(&migration.up, "PRAGMA foreign_keys = OFF;");
        let create_temp = position(&migration.up, "CREATE TABLE \"pyro_rebuild_users\"");
        let copy_data = position(
            &migration.up,
            "INSERT INTO \"pyro_rebuild_users\" (\"id\", \"name\") SELECT \"id\", \"name\" FROM \"users\";",
        );
        let drop_old = position(&migration.up, "DROP TABLE \"users\";");
        let rename_new = position(
            &migration.up,
            "ALTER TABLE \"pyro_rebuild_users\" RENAME TO \"users\";",
        );
        let pragma_check = position(&migration.up, "pragma_foreign_key_check");
        let pragma_on = position(&migration.up, "PRAGMA foreign_keys = ON;");

        assert!(pragma_off < create_temp);
        assert!(create_temp < copy_data);
        assert!(copy_data < drop_old);
        assert!(drop_old < rename_new);
        assert!(rename_new < pragma_check);
        assert!(pragma_check < pragma_on);

        // DOWN reverts the added column using symmetric rebuild
        let down_copy = position(
            &migration.down,
            "INSERT INTO \"pyro_rebuild_users\" (\"id\", \"name\") SELECT \"id\", \"name\" FROM \"users\";",
        );
        assert!(down_copy > 0);
    }
}
