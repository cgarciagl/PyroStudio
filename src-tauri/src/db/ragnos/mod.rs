//! "Generate Ragnos dataset": builds a Ragnos dataset spec (JSON, format v1)
//! from a table, validates it against Ragnos' JSON Schema and, optionally,
//! runs `php spark ragnos:make --from-spec=...` in the user's Ragnos project.
//!
//! PyroStudio never writes PHP: Ragnos turns the spec into the controller, so
//! the generated code always follows the installed Ragnos version.
//!
//! Format guide: <https://github.com/cgarciagl/Ragnos/blob/main/docs/spec/dataset-spec.md>.
//! The column translation mirrors `Ragnos\Generators\ControllerGenerator`
//! (`mapDatasetField`, `detectPrimaryKey`, `foreignKeys`) so a spec drafted here
//! gives the same result as `ragnos:make` reading the table.
//!
//! The schema fixture `ragnos-dataset-spec-1.schema.json` and the example
//! `productos.example.json` are copied verbatim from Ragnos commit
//! 154bd5ae1149b80f14595c47d6181709f98e74a5 (docs/spec/); the schema is unchanged as
//! of Ragnos 24a4c0b (2026-12-22). `ragnos:make --from-spec` and `--dry-run` landed in a59a6ec.

pub mod make;
pub mod validate;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::backend::DatabaseBackend;
use super::error::PyroError;
use super::introspect::introspector;
use super::models::{ColumnMetadata, ForeignKeyMetadata, IndexMetadata};

pub use validate::{validate_spec, SpecIssue};

/// Version of the spec format this build writes and validates.
pub const SPEC_VERSION: u64 = 1;

/// Public URL of the schema, written as `$schema` so editors can validate the file.
pub const SCHEMA_URL: &str =
    "https://raw.githubusercontent.com/cgarciagl/Ragnos/main/docs/spec/ragnos-dataset-spec-1.schema.json";

/// Everything read from the database to draft a spec. Holds no connection data.
#[derive(Debug, Clone, Default)]
pub struct TableSource {
    pub table: String,
    pub columns: Vec<ColumnMetadata>,
    /// Foreign keys of this table only (one entry per column, like the introspectors).
    pub foreign_keys: Vec<ForeignKeyMetadata>,
    /// Column → allowed values, for `ENUM(...)` (MySQL/MariaDB) and enum types (PostgreSQL).
    pub enum_values: HashMap<String, Vec<String>>,
    pub indexes: Vec<IndexMetadata>,
}

/// Why a warning was raised, so the UI can translate it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DraftWarning {
    pub code: String,
    #[serde(default)]
    pub params: BTreeMap<String, String>,
}

/// One column of the table with the field PyroStudio suggests for it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftColumn {
    pub name: String,
    pub data_type: String,
    pub column_type: String,
    pub nullable: bool,
    /// The `fields[]` entry for this column (also given for an auto-increment key).
    pub field: Value,
    /// Whether the suggested spec includes the column in `fields`.
    pub included: bool,
    /// Referenced table when the column is a single-column foreign key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references: Option<String>,
    /// `field.options` as `[value, label]` pairs in declared order. JavaScript
    /// objects put integer-like keys ("2", "10") first and sorted, so the UI
    /// keeps this list and writes `options` back in this order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub option_list: Vec<[String; 2]>,
}

/// Result of `ragnos_draft_spec`: a ready-to-save spec plus what the dialog needs to edit it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetDraft {
    pub spec: Value,
    pub columns: Vec<DraftColumn>,
    /// Primary key columns as declared (several when the key is composite).
    pub primary_key_columns: Vec<String>,
    pub warnings: Vec<DraftWarning>,
}

/// Reads the table and drafts its spec.
pub async fn draft_from_database(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<DatasetDraft, PyroError> {
    let intro = introspector(backend);
    let firebird = backend.engine() == crate::db::engine::DbEngine::Firebird;
    // Both store unquoted names in uppercase.
    let uppercase_names = firebird || backend.engine() == crate::db::engine::DbEngine::Oracle;
    let sqlserver = backend.engine() == crate::db::engine::DbEngine::SqlServer;
    // A lowercase name is the unquoted (uppercase) table, as in Ragnos.
    let stored;
    let table = if uppercase_names {
        stored = uppercase_stored_name(table);
        stored.as_str()
    } else {
        table
    };
    let columns = intro.table_columns(backend, database, table).await?;
    if columns.is_empty() {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "db.ragnos.__1",
            table = table
        )));
    }
    let foreign_keys = intro
        .foreign_keys(backend, database)
        .await
        .ok()
        .and_then(|mut all| all.remove(table))
        .unwrap_or_default();
    let enum_values = super::table::get_column_enum_values(backend, database, table)
        .await
        .unwrap_or_default();
    let indexes = intro
        .list_indexes(backend, database, table)
        .await
        .unwrap_or_default();
    let mut source = TableSource {
        table: table.to_string(),
        columns,
        foreign_keys,
        enum_values,
        indexes,
    };
    if firebird {
        let checks = super::firebird::introspector::check_sources(backend, table)
            .await
            .unwrap_or_default();
        source = with_firebird_booleans(source, &checks);
    }
    if uppercase_names {
        source = with_ragnos_names(source);
    }
    if sqlserver {
        source = with_sqlserver_metadata(source, database);
    }
    let mut draft = draft_spec(&source, env!("CARGO_PKG_VERSION"));
    if sqlserver {
        // The controller and title keep the plain table name.
        draft.spec["table"] = json!(sqlserver_table_name(database, table));
    }
    Ok(draft)
}

/// Table name for `setTableName()` on SQL Server: Ragnos connects with the
/// `dbo` schema by default and takes `schema.table` for the others.
fn sqlserver_table_name(schema: &str, table: &str) -> String {
    if schema.is_empty() || schema.eq_ignore_ascii_case("dbo") {
        table.to_string()
    } else {
        format!("{schema}.{table}")
    }
}

/// A SQL Server table as the draft expects it: defaults without the
/// parentheses and `N` prefix SQL Server stores (`((0))`, `(N'x')`), and
/// foreign keys that name the schema of the referenced table when needed.
fn with_sqlserver_metadata(mut source: TableSource, schema: &str) -> TableSource {
    for column in &mut source.columns {
        column.column_default = column
            .column_default
            .as_deref()
            .map(sqlserver_default_literal);
        // `timestamp` is the old name of `rowversion`: a counter, not a date.
        if column.data_type.eq_ignore_ascii_case("timestamp") {
            column.data_type = "rowversion".into();
            column.column_type = "rowversion".into();
        }
    }
    for fk in &mut source.foreign_keys {
        // No referenced schema means the table's own.
        let referenced = fk.referenced_schema.as_deref().unwrap_or(schema);
        fk.referenced_table = sqlserver_table_name(referenced, &fk.referenced_table);
    }
    source
}

/// `((0))` → `0`, `(N'it''s')` → `'it''s'`, `(getdate())` → `getdate()`.
fn sqlserver_default_literal(definition: &str) -> String {
    let mut text = definition.trim();
    while let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        text = inner.trim();
    }
    text.strip_prefix('N')
        .filter(|rest| rest.starts_with('\''))
        .unwrap_or(text)
        .to_string()
}

/// Columns the database writes by itself on SQL Server and Firebird: a computed
/// column or a `rowversion` rejects any value, so they stay out of the form.
fn is_database_written(column: &ColumnMetadata) -> bool {
    column.extra == "COMPUTED"
        || column.extra.contains("COMPUTED BY ")
        || column.data_type == "rowversion"
}

/// Name as Ragnos sees an Oracle or Firebird identifier (`OracleNames::ragnos`): all in
/// uppercase (stored without quotes) → lowercase; mixed case stays.
pub fn ragnos_name(name: &str) -> String {
    let unquoted = name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, '_' | '$' | '#'));
    if unquoted {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    }
}

/// Name as Oracle and Firebird store it (`OracleNames::stored`): all lowercase →
/// uppercase; anything else as written.
pub fn uppercase_stored_name(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '$' | '#'));
    if plain {
        name.to_ascii_uppercase()
    } else {
        name.to_string()
    }
}

/// Firebird's old way to declare a boolean, which Ragnos reads as a switch:
/// `SMALLINT CHECK (col IN (0, 1))`. `checks` are the table's CHECK clauses.
fn with_firebird_booleans(mut source: TableSource, checks: &[String]) -> TableSource {
    for column in &mut source.columns {
        if !column.data_type.eq_ignore_ascii_case("SMALLINT") {
            continue;
        }
        let name = regex::escape(&column.name);
        let pattern =
            format!(r#"(?i)(?:"{name}"|\b{name})\s+IN\s*\(\s*(?:0\s*,\s*1|1\s*,\s*0)\s*\)"#);
        let is_boolean = regex::Regex::new(&pattern)
            .is_ok_and(|re| checks.iter().any(|check| re.is_match(check)));
        if is_boolean {
            column.column_type = "BOOLEAN".into();
        }
    }
    source
}

/// An Oracle or Firebird table with the names Ragnos uses for it.
fn with_ragnos_names(mut source: TableSource) -> TableSource {
    source.table = ragnos_name(&source.table);
    for column in &mut source.columns {
        column.name = ragnos_name(&column.name);
    }
    for fk in &mut source.foreign_keys {
        fk.column_name = ragnos_name(&fk.column_name);
        fk.referenced_table = ragnos_name(&fk.referenced_table);
        fk.referenced_column = ragnos_name(&fk.referenced_column);
    }
    source.enum_values = source
        .enum_values
        .into_iter()
        .map(|(column, values)| (ragnos_name(&column), values))
        .collect();
    for index in &mut source.indexes {
        for column in &mut index.columns {
            column.column_name = ragnos_name(&column.column_name);
        }
    }
    source
}

/// Drafts the spec for `source` (pure: no I/O, used by the tests).
pub fn draft_spec(source: &TableSource, generator_version: &str) -> DatasetDraft {
    let mut warnings = Vec::new();
    let mut columns: Vec<&ColumnMetadata> = source.columns.iter().collect();
    columns.sort_by_key(|c| c.ordinal_position);

    let pk_columns: Vec<String> = columns
        .iter()
        .filter(|c| c.column_key.eq_ignore_ascii_case("PRI"))
        .map(|c| c.name.clone())
        .collect();
    let pk_name = match pk_columns.len() {
        0 => {
            // Same fallback as Ragnos ('id'). Never an arbitrary first column: if
            // there is no 'id', validation asks the user to pick the key.
            let name = columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case("id"))
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "id".into());
            warnings.push(warning("noPrimaryKey", &[("column", &name)]));
            name
        }
        1 => pk_columns[0].clone(),
        _ => {
            // Ragnos uses one column: a single-column unique key if there is one.
            let name =
                single_column_unique_key(&source.indexes).unwrap_or_else(|| pk_columns[0].clone());
            warnings.push(warning(
                "compositePrimaryKey",
                &[("columns", &pk_columns.join(", ")), ("column", &name)],
            ));
            name
        }
    };
    let auto_increment = columns
        .iter()
        .find(|c| c.name == pk_name)
        .map(|c| is_auto_increment(c))
        .unwrap_or(false);

    let references = single_column_foreign_keys(&source.foreign_keys);

    let mut draft_columns = Vec::new();
    let mut fields = Vec::new();
    for column in &columns {
        let referenced = references.get(&column.name).cloned();
        let enum_values = source.enum_values.get(&column.name);
        let field = map_column(column, enum_values, referenced.as_deref());
        let included = !(column.name == pk_name && auto_increment) && !is_database_written(column);
        if included {
            fields.push(field.clone());
        }
        let option_list = field
            .get("options")
            .and_then(Value::as_object)
            .map(|options| {
                options
                    .iter()
                    .map(|(k, v)| [k.clone(), v.as_str().unwrap_or_default().to_string()])
                    .collect()
            })
            .unwrap_or_default();
        draft_columns.push(DraftColumn {
            name: column.name.clone(),
            data_type: column.data_type.clone(),
            column_type: column.column_type.clone(),
            nullable: column.is_nullable,
            field,
            included,
            references: referenced,
            option_list,
        });
    }

    // Ragnos' default grid: the first five fields.
    let grid: Vec<Value> = fields
        .iter()
        .filter_map(|f| f.get("name").cloned())
        .take(5)
        .collect();

    let mut spec = Map::new();
    spec.insert("$schema".into(), json!(SCHEMA_URL));
    spec.insert("ragnosSpec".into(), json!(SPEC_VERSION));
    spec.insert(
        "generator".into(),
        json!({ "name": "PyroStudio", "version": generator_version }),
    );
    spec.insert(
        "controller".into(),
        json!(suggest_controller(&source.table)),
    );
    spec.insert("title".into(), json!(humanize(&source.table)));
    spec.insert("table".into(), json!(source.table));
    spec.insert(
        "primaryKey".into(),
        json!({ "name": pk_name, "autoIncrement": auto_increment }),
    );
    spec.insert("fields".into(), Value::Array(fields));
    if !grid.is_empty() {
        spec.insert("grid".into(), Value::Array(grid));
    }

    DatasetDraft {
        spec: Value::Object(spec),
        columns: draft_columns,
        primary_key_columns: pk_columns,
        warnings,
    }
}

fn warning(code: &str, params: &[(&str, &str)]) -> DraftWarning {
    DraftWarning {
        code: code.into(),
        params: params
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    }
}

fn is_auto_increment(column: &ColumnMetadata) -> bool {
    column.extra.to_ascii_lowercase().contains("auto_increment")
}

fn single_column_unique_key(indexes: &[IndexMetadata]) -> Option<String> {
    indexes
        .iter()
        .find(|i| (i.is_unique || i.is_primary) && i.columns.len() == 1)
        .map(|i| i.columns[0].column_name.clone())
}

/// Column → referenced table, for single-column foreign keys (composite ones are
/// skipped: `addSearch` relates one column).
fn single_column_foreign_keys(foreign_keys: &[ForeignKeyMetadata]) -> HashMap<String, String> {
    let mut by_constraint: BTreeMap<&str, Vec<&ForeignKeyMetadata>> = BTreeMap::new();
    for fk in foreign_keys {
        by_constraint.entry(fk.name.as_str()).or_default().push(fk);
    }
    let mut result = HashMap::new();
    for parts in by_constraint.values() {
        if parts.len() == 1 {
            result
                .entry(parts[0].column_name.clone())
                .or_insert_with(|| parts[0].referenced_table.clone());
        }
    }
    result
}

/// Type name with MySQL's vocabulary, like Ragnos' `normalizeType`, so the
/// mapping is the same for PostgreSQL ("character varying", "timestamp without
/// time zone", "integer"...) and SQLite ("VARCHAR(50)").
pub fn normalize_type(data_type: &str) -> String {
    let mut t = data_type.trim().to_ascii_lowercase();
    if let Some(open) = t.find('(') {
        if t.ends_with(')') || t[open..].contains(')') {
            t.truncate(open);
            t = t.trim().to_string();
        }
    }
    // "int unsigned", "decimal unsigned zerofill"...
    for suffix in [" unsigned", " signed", " zerofill"] {
        while let Some(stripped) = t.strip_suffix(suffix) {
            t = stripped.to_string();
        }
    }
    match t.as_str() {
        "int2" | "smallserial" => "smallint".into(),
        "int4" | "serial" => "int".into(),
        "int8" | "bigserial" => "bigint".into(),
        "character varying" => "varchar".into(),
        "character" | "bpchar" => "char".into(),
        "double precision" | "float8" | "float4" | "real" => "double".into(),
        "bool" | "boolean" => "boolean".into(),
        // Oracle (NUMBER depends on its precision: see `column_type_name`).
        "varchar2" | "nvarchar2" => "varchar".into(),
        "nchar" => "char".into(),
        "clob" | "nclob" => "text".into(),
        "binary_double" | "binary_float" => "double".into(),
        // SQL Server (`nvarchar(max)` is a long text: see `column_type_name`).
        "nvarchar" | "uniqueidentifier" => "varchar".into(),
        "ntext" => "text".into(),
        "datetime2" | "smalldatetime" | "datetimeoffset" => "datetime".into(),
        "money" | "smallmoney" => "decimal".into(),
        // Firebird.
        "decfloat" => "decimal".into(),
        "int128" => "bigint".into(),
        other if other.starts_with("blob sub_type") => "text".into(),
        other if other.starts_with("timestamp") => "timestamp".into(),
        other => other.into(),
    }
}

/// Declared length of `varchar(15)` / `character varying(15)` /
/// `VARCHAR2(15 CHAR)`, or 0.
fn declared_length(column_type: &str) -> u64 {
    let Some(open) = column_type.find('(') else {
        return 0;
    };
    let rest = &column_type[open + 1..];
    let Some(close) = rest.find(')') else {
        return 0;
    };
    let inner = rest[..close].trim();
    let inner = inner
        .strip_suffix(" CHAR")
        .or_else(|| inner.strip_suffix(" BYTE"))
        .unwrap_or(inner);
    inner.trim().parse().unwrap_or(0)
}

/// Type name of a column for the mapping. Oracle's NUMBER is read like
/// Ragnos' `normalizeType`: `NUMBER(1)` is a switch (`tinyint` of length 1),
/// `NUMBER(p)` / `NUMBER(p,0)` / `INTEGER` an integer, and `NUMBER(p,s)` or a
/// bare `NUMBER` a decimal.
fn column_type_name(column: &ColumnMetadata) -> String {
    if !column.data_type.eq_ignore_ascii_case("NUMBER") {
        let name = normalize_type(&column.data_type);
        let declared = column.column_type.trim().to_ascii_lowercase();
        return match name.as_str() {
            // Firebird: see `with_firebird_booleans`.
            "smallint" if declared == "boolean" => "boolean".into(),
            // SQL Server: nvarchar(max) / varchar(max).
            "varchar" if declared.ends_with("(max)") => "text".into(),
            // SQL Server's boolean. MySQL's bit(n) and PostgreSQL's bit strings
            // always report a width.
            "bit" if declared == "bit" => "boolean".into(),
            _ => name,
        };
    }
    let declared = column.column_type.trim().to_ascii_uppercase();
    if declared == "INTEGER" {
        return "int".into();
    }
    match declared
        .strip_prefix("NUMBER(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        Some(inner) => {
            let mut parts = inner.split(',').map(str::trim);
            let precision = parts.next().unwrap_or("");
            match parts.next() {
                Some(scale) if scale != "0" => "decimal".into(),
                _ if precision == "1" => "tinyint".into(),
                _ => "int".into(),
            }
        }
        None => "decimal".into(),
    }
}

/// `tinyint(1)` (MySQL/MariaDB boolean). MySQL 8 keeps the width only for (1).
fn is_tinyint_one(column: &ColumnMetadata) -> bool {
    column_type_name(column) == "tinyint" && declared_length(&column.column_type) == 1
}

/// Visible label: the column comment, or the name with `_` → space and a capital first letter.
pub fn label_for(column: &ColumnMetadata) -> String {
    let comment = column.comment.trim();
    if !comment.is_empty() {
        return comment.to_string();
    }
    humanize(&column.name)
}

/// `product_line` → `Product line` (Ragnos: `ucfirst(str_replace('_', ' ', $name))`).
pub fn humanize(name: &str) -> String {
    ucfirst(&name.replace('_', " "))
}

fn ucfirst(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Controller path suggested for a table: `product_lines` → `Productlines`, with
/// one capital because a second one gives a 404 on Linux: the URL is lowercase
/// (Ragnos' `suggestDatasetName`). Always matches the schema's pattern.
pub fn suggest_controller(table: &str) -> String {
    let class: String = table
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match class.chars().next() {
        None => "Catalogo".into(),
        // A PHP class cannot start with a digit.
        Some(c) if c.is_ascii_digit() => format!("T{class}"),
        Some(_) => ucfirst(&class),
    }
}

/// The `fields[]` entry for a column, following the guide's
/// "Cómo traducir una columna" table (Ragnos' `mapDatasetField`).
pub fn map_column(
    column: &ColumnMetadata,
    enum_values: Option<&Vec<String>>,
    references: Option<&str>,
) -> Value {
    let raw = column_type_name(column);
    let mut rules = if column.is_nullable {
        "permit_empty".to_string()
    } else {
        "required".to_string()
    };
    let mut field_type = "text";
    let mut options: Option<Map<String, Value>> = None;

    if let Some(values) = enum_values.filter(|v| !v.is_empty()) {
        field_type = "dropdown";
        options = Some(
            values
                .iter()
                .map(|v| (v.clone(), Value::String(ucfirst(v))))
                .collect(),
        );
        rules.push_str(&format!("|in_list[{}]", values.join(",")));
    } else if raw == "boolean" || is_tinyint_one(column) {
        field_type = "switch";
        rules = "permit_empty".into();
    } else if matches!(
        raw.as_str(),
        "int" | "smallint" | "mediumint" | "bigint" | "integer"
    ) {
        field_type = "number";
        rules.push_str("|integer");
    } else if matches!(raw.as_str(), "decimal" | "float" | "double" | "numeric") {
        field_type = "money";
        rules.push_str("|decimal");
    } else if raw == "date" {
        field_type = "date";
    } else if matches!(raw.as_str(), "datetime" | "timestamp") {
        field_type = "datetime";
    } else if matches!(raw.as_str(), "text" | "mediumtext" | "longtext") {
        field_type = "textarea";
    }

    if matches!(raw.as_str(), "varchar" | "char") {
        let length = declared_length(&column.column_type);
        if length > 0 {
            rules.push_str(&format!("|max_length[{length}]"));
        }
    }

    let lower = column.name.to_lowercase();
    if lower.contains("image") || lower.contains("foto") {
        field_type = "imageupload";
        rules = "permit_empty".into();
    }

    let mut field = Map::new();
    field.insert("name".into(), json!(column.name));
    field.insert("label".into(), json!(label_for(column)));

    if let Some(table) = references {
        // A related field shows the other dataset's description: no type, and
        // the guide says its rules are just the nullability ("la de su
        // nulabilidad, sin integer"), so no max_length either.
        rules = if column.is_nullable {
            "permit_empty".into()
        } else {
            "required".into()
        };
        field.insert("rules".into(), json!(rules));
        field.insert("search".into(), json!({ "table": table }));
        return Value::Object(field);
    }

    if field_type != "text" {
        field.insert("type".into(), json!(field_type));
    }
    field.insert("rules".into(), json!(rules));
    if let Some(options) = options {
        field.insert("options".into(), Value::Object(options));
    }
    if let Some(default) = literal_default(column, field_type) {
        field.insert("default".into(), default);
    }
    Value::Object(field)
}

/// The column default when it is a plain literal (numbers, quoted strings,
/// booleans). Expressions such as `CURRENT_TIMESTAMP`, `nextval(...)` or
/// `now()` are left out: the database fills them in.
pub fn literal_default(column: &ColumnMetadata, field_type: &str) -> Option<Value> {
    if is_auto_increment(column) || field_type == "imageupload" {
        return None;
    }
    let raw = column.column_default.as_deref()?.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
        return None;
    }
    // PostgreSQL: 'abc'::character varying, 0::numeric, true.
    let unwrapped = strip_pg_cast(raw);

    if field_type == "switch" {
        return match unwrapped.trim_matches('\'').to_ascii_lowercase().as_str() {
            "1" | "true" | "b'1'" => Some(json!(1)),
            "0" | "false" | "b'0'" => Some(json!(0)),
            _ => None,
        };
    }

    if let Some(text) = quoted_literal(unwrapped) {
        return match field_type {
            "number" => text.parse::<i64>().ok().map(Value::from),
            "money" => number_value(&text),
            _ => Some(Value::String(text)),
        };
    }

    if let Some(number) = number_value(unwrapped) {
        return match field_type {
            "number" | "money" => Some(number),
            // MySQL reports an unquoted default for text columns ("0", "abc").
            _ => Some(Value::String(unwrapped.to_string())),
        };
    }

    // MySQL (not MariaDB) gives string defaults without quotes; anything that looks
    // like a function call or a keyword is an expression, not a literal.
    let is_expression = unwrapped.contains('(')
        || unwrapped.eq_ignore_ascii_case("current_timestamp")
        || unwrapped.eq_ignore_ascii_case("current_date")
        || unwrapped.eq_ignore_ascii_case("current_time")
        || unwrapped.eq_ignore_ascii_case("localtimestamp")
        // Oracle
        || unwrapped.eq_ignore_ascii_case("sysdate")
        || unwrapped.eq_ignore_ascii_case("systimestamp")
        || unwrapped.eq_ignore_ascii_case("user")
        || unwrapped.eq_ignore_ascii_case("true")
        || unwrapped.eq_ignore_ascii_case("false");
    if is_expression || raw.contains("::") {
        return None;
    }
    match field_type {
        "text" | "textarea" | "dropdown" | "htmltextarea" => {
            Some(Value::String(unwrapped.to_string()))
        }
        _ => None,
    }
}

fn strip_pg_cast(raw: &str) -> &str {
    // Only a cast after a complete literal: 'a''b'::text, 10::bigint.
    if let Some(pos) = raw.rfind("::") {
        let head = raw[..pos].trim();
        let head = head
            .strip_prefix('(')
            .and_then(|h| h.strip_suffix(')'))
            .unwrap_or(head);
        if quoted_literal(head).is_some() || number_value(head).is_some() {
            return head;
        }
    }
    raw
}

/// `'it''s'` → `it's`; None if `raw` is not one single-quoted literal.
fn quoted_literal(raw: &str) -> Option<String> {
    let inner = raw.strip_prefix('\'')?.strip_suffix('\'')?;
    let mut out = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    out.push('\'');
                } else {
                    return None;
                }
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            other => out.push(other),
        }
    }
    Some(out)
}

fn number_value(raw: &str) -> Option<Value> {
    let raw = raw.trim();
    if let Ok(i) = raw.parse::<i64>() {
        return Some(Value::from(i));
    }
    let f = raw.parse::<f64>().ok().filter(|f| f.is_finite())?;
    // "0.00" (MariaDB's decimal default) → 0.
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        return Some(Value::from(f as i64));
    }
    serde_json::Number::from_f64(f).map(Value::Number)
}

/// Parses the spec text the dialog shows (it keeps the user's key order, which
/// `serde_json::Value` would sort).
pub fn parse_spec_text(text: &str) -> Result<Value, PyroError> {
    serde_json::from_str(text)
        .map_err(|e| PyroError::InvalidOperation(crate::tr!("db.ragnos.__2", e = e)))
}

/// Spec text as written to disk: as given, with exactly one final newline.
pub fn normalize_file_text(text: &str) -> String {
    format!("{}\n", text.trim_end())
}

/// Pretty JSON exactly as it is saved to disk (UTF-8, two-space indent, final newline).
pub fn spec_to_file_text(spec: &Value) -> String {
    let mut text = serde_json::to_string_pretty(spec).unwrap_or_else(|_| "{}".into());
    text.push('\n');
    text
}

/// Suggested file name for a spec: the controller's last segment in lower case.
pub fn suggested_file_name(spec: &Value) -> String {
    let base = spec
        .get("controller")
        .and_then(Value::as_str)
        .and_then(|c| c.rsplit('/').next())
        .filter(|s| !s.is_empty())
        .or_else(|| spec.get("table").and_then(Value::as_str))
        .unwrap_or("dataset");
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("{}.json", if clean.is_empty() { "dataset" } else { &clean })
}
