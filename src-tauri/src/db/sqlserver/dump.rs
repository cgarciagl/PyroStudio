//! Logical `.sql` dump of a SQL Server schema (PyroStudio's "database").
//!
//! The script is T-SQL split into `GO` batches, which PyroStudio's restore
//! (and `sqlcmd` / SSMS) replays in this order:
//!
//! 1. optional `CREATE SCHEMA` and `DROP ... IF EXISTS` of the dumped objects
//! 2. sequences and the functions that table expressions use
//! 3. tables with their columns, defaults and primary key
//! 4. data as multi-row `INSERT`s (at most 1 000 rows each, the limit of a
//!    `VALUES` list) with `SET IDENTITY_INSERT` for identity columns
//! 5. identity and sequence positions
//! 6. unique constraints, indexes, checks and foreign keys
//! 7. functions, views and procedures in dependency order, then triggers
//! 8. `MS_Description` comments
//!
//! Every object is written qualified with its schema (`[ventas].[cliente]`):
//! SQL Server has no per-session search path, so an unqualified name would
//! land in the restoring user's default schema. The header names the source
//! schema (`-- Source schema: [ventas]`), and the restore uses
//! [`remap_schema`] to move the objects when the target schema differs.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use serde_json::Value;

use super::introspector::{
    fetch_rows, flag, format_column_type, integer, literal, optional_text, text,
};
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::models::{SqlDumpRequest, SqlDumpSummary};
use crate::db::sql_dump::{extract_key, DumpWriter};

/// Rows read per query.
const CHUNK_ROWS: usize = 2000;

/// Prefix of the header line that records the source schema.
pub const SOURCE_SCHEMA_MARKER: &str = "-- Source schema: ";

fn bracket(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", bracket(schema), bracket(name))
}

/// How a column's values are written back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValueKind {
    Bit,
    Integer,
    /// decimal, numeric, money: read as exact text.
    Exact,
    Float,
    /// binary, varbinary, image and CLR types (read as `varbinary`).
    Binary,
    /// datetime and smalldatetime, whose `yyyy-mm-dd hh:mm:ss` text depends on
    /// `SET DATEFORMAT`; written with a `T` to be read the same everywhere.
    LegacyDateTime,
    Text,
}

pub(crate) fn value_kind(base_type: &str, clr: bool) -> ValueKind {
    if clr {
        return ValueKind::Binary;
    }
    match base_type.to_ascii_lowercase().as_str() {
        "bit" => ValueKind::Bit,
        "tinyint" | "smallint" | "int" | "bigint" => ValueKind::Integer,
        "decimal" | "numeric" | "money" | "smallmoney" => ValueKind::Exact,
        "float" | "real" => ValueKind::Float,
        "binary" | "varbinary" | "image" => ValueKind::Binary,
        "datetime" | "smalldatetime" => ValueKind::LegacyDateTime,
        _ => ValueKind::Text,
    }
}

fn is_number_text(text: &str) -> bool {
    let body = text.strip_prefix('-').unwrap_or(text);
    !body.is_empty()
        && body.chars().all(|c| c.is_ascii_digit() || c == '.')
        && body.chars().filter(|c| *c == '.').count() <= 1
        && body != "."
}

fn is_hex_literal(text: &str) -> bool {
    text.len() >= 2
        && text[..2].eq_ignore_ascii_case("0x")
        && text[2..].chars().all(|c| c.is_ascii_hexdigit())
        && text.len().is_multiple_of(2)
}

fn unicode_literal(text: &str) -> String {
    format!("N'{}'", text.replace('\'', "''"))
}

/// T-SQL literal for a value read from a column of `kind`.
pub(crate) fn value_literal(kind: ValueKind, value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(b) => if *b { "1" } else { "0" }.into(),
        Value::Number(n) => match kind {
            ValueKind::Text | ValueKind::LegacyDateTime => unicode_literal(&n.to_string()),
            _ => n.to_string(),
        },
        Value::String(s) => match kind {
            ValueKind::Binary if is_hex_literal(s) => format!("0x{}", &s[2..]),
            ValueKind::Integer | ValueKind::Exact | ValueKind::Bit if is_number_text(s) => {
                s.clone()
            }
            ValueKind::Float => match s.parse::<f64>() {
                Ok(f) if f.is_finite() => s.clone(),
                _ => "NULL".into(),
            },
            ValueKind::LegacyDateTime => unicode_literal(&s.replacen(' ', "T", 1)),
            _ => unicode_literal(s),
        },
        other => unicode_literal(&other.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Module headers
// ---------------------------------------------------------------------------

/// Skips whitespace and `--` / nested `/* */` comments from `i`.
fn skip_trivia(s: &[u8], mut i: usize) -> usize {
    loop {
        while i < s.len() && s[i].is_ascii_whitespace() {
            i += 1;
        }
        if s[i..].starts_with(b"--") {
            while i < s.len() && s[i] != b'\n' {
                i += 1;
            }
        } else if s[i..].starts_with(b"/*") {
            let mut depth = 0usize;
            while i < s.len() {
                if s[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if s[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else {
            return i;
        }
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'@' | b'#' | b'$') || b >= 0x80
}

/// End of `keyword` at `i` (case-insensitive, whole word).
fn keyword_end(s: &[u8], i: usize, keyword: &str) -> Option<usize> {
    let end = i + keyword.len();
    (end <= s.len()
        && s[i..end].eq_ignore_ascii_case(keyword.as_bytes())
        && s.get(end).is_none_or(|b| !is_ident_byte(*b)))
    .then_some(end)
}

/// End of one name part: `[a]]b]`, `"a""b"` or a plain identifier.
fn name_part_end(s: &[u8], i: usize) -> Option<usize> {
    let close = match s.get(i)? {
        b'[' => b']',
        b'"' => b'"',
        b if is_ident_byte(*b) => {
            let mut j = i;
            while j < s.len() && is_ident_byte(s[j]) {
                j += 1;
            }
            return Some(j);
        }
        _ => return None,
    };
    let mut j = i + 1;
    while j < s.len() {
        if s[j] == close {
            if s.get(j + 1) == Some(&close) {
                j += 2;
                continue;
            }
            return Some(j + 1);
        }
        j += 1;
    }
    None
}

/// End of a dotted name (`a`, `a.b`, `[a].[b]`).
fn multipart_name_end(s: &[u8], i: usize) -> Option<usize> {
    let mut end = name_part_end(s, i)?;
    while s.get(end) == Some(&b'.') {
        end = name_part_end(s, end + 1)?;
    }
    Some(end)
}

/// `definition` of a view, function, procedure or trigger with the object
/// (and a trigger's table) renamed to `name` / `trigger_table`, so it is
/// created in the dumped schema whatever the text says (`CREATE VIEW v`,
/// `CREATE PROC dbo.old_name`). `None` when the header cannot be read.
pub(crate) fn rewrite_module_header(
    definition: &str,
    name: &str,
    trigger_table: Option<&str>,
) -> Option<String> {
    let s = definition.as_bytes();
    let mut i = keyword_end(s, skip_trivia(s, 0), "CREATE")?;
    i = skip_trivia(s, i);
    if let Some(end) = keyword_end(s, i, "OR") {
        i = keyword_end(s, skip_trivia(s, end), "ALTER")?;
        i = skip_trivia(s, i);
    }
    i = ["VIEW", "PROCEDURE", "PROC", "FUNCTION", "TRIGGER"]
        .iter()
        .find_map(|kw| keyword_end(s, i, kw))?;
    let name_start = skip_trivia(s, i);
    let name_end = multipart_name_end(s, name_start)?;
    let mut out = String::with_capacity(definition.len() + 32);
    out.push_str(&definition[..name_start]);
    out.push_str(name);
    match trigger_table {
        Some(table) => {
            let on = skip_trivia(s, name_end);
            let after_on = keyword_end(s, on, "ON")?;
            let table_start = skip_trivia(s, after_on);
            let table_end = multipart_name_end(s, table_start)?;
            out.push_str(&definition[name_end..table_start]);
            out.push_str(table);
            out.push_str(&definition[table_end..]);
        }
        None => out.push_str(&definition[name_end..]),
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Restoring into another schema
// ---------------------------------------------------------------------------

/// Source schema recorded in a dump's header.
pub fn source_schema(script: &str) -> Option<String> {
    let line = script
        .lines()
        .take(40)
        .find_map(|l| l.strip_prefix(SOURCE_SCHEMA_MARKER))?;
    let inner = line.trim_end().strip_prefix('[')?.strip_suffix(']')?;
    Some(inner.replace("]]", "]"))
}

fn create_schema_statement(schema: &str) -> String {
    format!(
        "IF SCHEMA_ID({}) IS NULL EXEC({});",
        literal(schema),
        literal(&format!("CREATE SCHEMA {}", bracket(schema)))
    )
}

fn replace_schema_names(part: &str, from: &str, to: &str) -> String {
    let mut out = part.replace(&format!("{}.", bracket(from)), &format!("{}.", bracket(to)));
    // Inside N'...' literals (OBJECT_ID, DBCC CHECKIDENT) quotes are doubled.
    let (from_lit, to_lit) = (
        format!("{}.", bracket(from)).replace('\'', "''"),
        format!("{}.", bracket(to)).replace('\'', "''"),
    );
    if from_lit != format!("{}.", bracket(from)) {
        out = out.replace(&from_lit, &to_lit);
    }
    out = out.replace(
        &format!("@level0name = {}", literal(from)),
        &format!("@level0name = {}", literal(to)),
    );
    replace_plain_qualifier(&out, from, &format!("{}.", bracket(to)))
}

fn is_regular_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Replaces the qualifier `from.` / `"from".` that module bodies may write
/// without brackets (`INSERT INTO ventas.cliente`), matched as a whole word
/// and case-insensitively like SQL Server's default collations.
fn replace_plain_qualifier(text: &str, from: &str, replacement: &str) -> String {
    if !is_regular_identifier(from) {
        return text.to_string();
    }
    let s = text.as_bytes();
    let quoted = format!("\"{from}\".");
    let plain = format!("{from}.");
    let mut out = String::with_capacity(text.len());
    let (mut i, mut copied) = (0, 0);
    while i < s.len() {
        let boundary = i == 0 || {
            let b = s[i - 1];
            !is_ident_byte(b) && !matches!(b, b'.' | b']' | b'[' | b'"')
        };
        let matched = [&quoted, &plain].into_iter().find(|pattern| {
            boundary
                && s.len() >= i + pattern.len()
                && s[i..i + pattern.len()].eq_ignore_ascii_case(pattern.as_bytes())
                && s.get(i + pattern.len())
                    .is_some_and(|b| !b.is_ascii_whitespace())
        });
        match matched {
            Some(pattern) => {
                out.push_str(&text[copied..i]);
                out.push_str(replacement);
                i += pattern.len();
                copied = i;
            }
            None => i += 1,
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// Moves one batch of a dump from schema `from` to `to`: the names the dump
/// wrote (`[from].[t]`, the comments' `@level0name` and the `CREATE SCHEMA`
/// guard) and the `from.` qualifiers inside view, routine and trigger bodies.
/// The rows of an `INSERT` are left untouched.
pub fn remap_schema(statement: &str, from: &str, to: &str) -> String {
    if statement.trim() == create_schema_statement(from) {
        return create_schema_statement(to);
    }
    if let (Some(values), Some(tail)) = (statement.find("\nVALUES\n"), statement.rfind("\nEND TRY"))
    {
        if values < tail {
            return format!(
                "{}{}{}",
                replace_schema_names(&statement[..values], from, to),
                &statement[values..tail],
                replace_schema_names(&statement[tail..], from, to)
            );
        }
    }
    replace_schema_names(statement, from, to)
}

// ---------------------------------------------------------------------------
// Catalog
// ---------------------------------------------------------------------------

struct DumpTable {
    object_id: i64,
    name: String,
}

struct DumpColumn {
    name: String,
    type_sql: String,
    base_type: String,
    clr: bool,
    nullable: bool,
    identity: Option<(String, String)>,
    identity_last: Option<String>,
    computed: Option<(String, bool)>,
    default: Option<(String, String)>,
    collation: Option<String>,
    rowguid: bool,
    sparse: bool,
}

impl DumpColumn {
    fn is_rowversion(&self) -> bool {
        matches!(self.base_type.as_str(), "timestamp" | "rowversion")
    }

    /// Whether the column's value goes into the `INSERT`.
    fn is_copied(&self) -> bool {
        self.computed.is_none() && !self.is_rowversion()
    }

    fn is_comparable(&self) -> bool {
        !self.clr
            && !matches!(
                self.base_type.as_str(),
                "text" | "ntext" | "image" | "xml" | "sql_variant"
            )
    }

    fn kind(&self) -> ValueKind {
        value_kind(&self.base_type, self.clr)
    }

    fn select_expression(&self) -> String {
        let quoted = bracket(&self.name);
        if self.clr {
            format!("CAST({quoted} AS varbinary(max)) AS {quoted}")
        } else if self.base_type == "sql_variant" {
            format!("CAST({quoted} AS nvarchar(max)) AS {quoted}")
        } else {
            quoted
        }
    }

    fn definition(&self, db_collation: &str) -> String {
        let name = bracket(&self.name);
        if let Some((expression, persisted)) = &self.computed {
            let mut out = format!("{name} AS {expression}");
            if *persisted {
                out.push_str(" PERSISTED");
                if !self.nullable {
                    out.push_str(" NOT NULL");
                }
            }
            return out;
        }
        let mut out = format!("{name} {}", self.type_sql);
        if self.sparse {
            out.push_str(" SPARSE");
        }
        if let Some(collation) = &self.collation {
            if !collation.eq_ignore_ascii_case(db_collation) {
                out.push_str(&format!(" COLLATE {collation}"));
            }
        }
        if let Some((seed, increment)) = &self.identity {
            out.push_str(&format!(" IDENTITY({seed}, {increment})"));
        }
        if self.rowguid {
            out.push_str(" ROWGUIDCOL");
        }
        out.push_str(if self.nullable { " NULL" } else { " NOT NULL" });
        if let Some((constraint, expression)) = &self.default {
            out.push_str(&format!(
                " CONSTRAINT {} DEFAULT {expression}",
                bracket(constraint)
            ));
        }
        out
    }
}

struct DumpIndex {
    name: String,
    primary: bool,
    unique_constraint: bool,
    unique: bool,
    type_desc: String,
    filter: Option<String>,
    disabled: bool,
    keys: Vec<(String, bool)>,
    includes: Vec<String>,
}

impl DumpIndex {
    fn key_list(&self) -> String {
        self.keys
            .iter()
            .map(|(c, desc)| format!("{} {}", bracket(c), if *desc { "DESC" } else { "ASC" }))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn clustering(&self) -> &'static str {
        if self.type_desc.starts_with("CLUSTERED") {
            "CLUSTERED"
        } else {
            "NONCLUSTERED"
        }
    }
}

struct DumpModule {
    object_id: i64,
    name: String,
    kind: String,
    definition: Option<String>,
    ansi_nulls: bool,
    quoted_identifier: bool,
}

impl DumpModule {
    fn drop_kind(&self) -> &'static str {
        match self.kind.as_str() {
            "V" => "VIEW",
            "P" => "PROCEDURE",
            _ => "FUNCTION",
        }
    }
}

/// Everything about the dumped tables, read up front.
struct Catalog {
    columns: HashMap<i64, Vec<DumpColumn>>,
    indexes: HashMap<i64, Vec<DumpIndex>>,
    checks: HashMap<i64, Vec<String>>,
    foreign_keys: HashMap<i64, Vec<String>>,
    warnings: Vec<String>,
}

async fn read_columns(
    backend: &dyn DatabaseBackend,
    schema_lit: &str,
) -> Result<HashMap<i64, Vec<DumpColumn>>, PyroError> {
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT c.object_id, c.name, \
                CASE WHEN ty.is_assembly_type = 1 THEN ty.name ELSE TYPE_NAME(c.system_type_id) END, \
                c.max_length, c.precision, c.scale, c.is_nullable, c.is_identity, \
                CAST(ic.seed_value AS nvarchar(60)), CAST(ic.increment_value AS nvarchar(60)), \
                CAST(ic.last_value AS nvarchar(60)), \
                cc.definition, cc.is_persisted, dc.name, dc.definition, c.collation_name, \
                c.is_rowguidcol, c.is_sparse, ty.is_assembly_type \
             FROM sys.columns c \
             JOIN sys.tables t ON t.object_id = c.object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.types ty ON ty.user_type_id = c.user_type_id \
             LEFT JOIN sys.identity_columns ic ON ic.object_id = c.object_id AND ic.column_id = c.column_id \
             LEFT JOIN sys.computed_columns cc ON cc.object_id = c.object_id AND cc.column_id = c.column_id \
             LEFT JOIN sys.default_constraints dc ON dc.object_id = c.default_object_id \
             WHERE s.name = {schema_lit} AND t.is_ms_shipped = 0 \
             ORDER BY c.object_id, c.column_id"
        ),
    )
    .await?;
    let mut columns: HashMap<i64, Vec<DumpColumn>> = HashMap::new();
    for row in &rows {
        let base_type = text(row, 2).to_ascii_lowercase();
        let clr = flag(row, 18);
        let type_sql = if base_type == "timestamp" {
            "rowversion".to_string()
        } else if clr {
            base_type.clone()
        } else {
            format_column_type(
                &base_type,
                integer(row, 3),
                integer(row, 4),
                integer(row, 5),
            )
        };
        columns
            .entry(integer(row, 0))
            .or_default()
            .push(DumpColumn {
                name: text(row, 1),
                type_sql,
                base_type,
                clr,
                nullable: flag(row, 6),
                identity: flag(row, 7).then(|| {
                    (
                        optional_text(row, 8).unwrap_or_else(|| "1".into()),
                        optional_text(row, 9).unwrap_or_else(|| "1".into()),
                    )
                }),
                identity_last: optional_text(row, 10),
                computed: optional_text(row, 11).map(|d| (d, flag(row, 12))),
                default: optional_text(row, 13).zip(optional_text(row, 14)),
                collation: optional_text(row, 15),
                rowguid: flag(row, 16),
                sparse: flag(row, 17),
            });
    }
    Ok(columns)
}

async fn read_indexes(
    backend: &dyn DatabaseBackend,
    schema_lit: &str,
) -> Result<HashMap<i64, Vec<DumpIndex>>, PyroError> {
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT i.object_id, i.index_id, i.name, i.is_primary_key, i.is_unique_constraint, \
                i.is_unique, i.type_desc, i.filter_definition, i.is_disabled, \
                ic.key_ordinal, ic.is_included_column, ic.is_descending_key, c.name \
             FROM sys.indexes i \
             JOIN sys.tables t ON t.object_id = i.object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             WHERE s.name = {schema_lit} AND i.index_id > 0 AND i.is_hypothetical = 0 \
             ORDER BY i.object_id, i.index_id, ic.key_ordinal, ic.index_column_id"
        ),
    )
    .await?;
    let mut indexes: HashMap<i64, Vec<(i64, DumpIndex)>> = HashMap::new();
    for row in &rows {
        let table = indexes.entry(integer(row, 0)).or_default();
        let index_id = integer(row, 1);
        if table.last().is_none_or(|(id, _)| *id != index_id) {
            table.push((
                index_id,
                DumpIndex {
                    name: text(row, 2),
                    primary: flag(row, 3),
                    unique_constraint: flag(row, 4),
                    unique: flag(row, 5),
                    type_desc: text(row, 6),
                    filter: optional_text(row, 7),
                    disabled: flag(row, 8),
                    keys: Vec::new(),
                    includes: Vec::new(),
                },
            ));
        }
        let index = &mut table.last_mut().expect("pushed above").1;
        let column = text(row, 12);
        if flag(row, 10) || integer(row, 9) == 0 {
            index.includes.push(column);
        } else {
            index.keys.push((column, flag(row, 11)));
        }
    }
    Ok(indexes
        .into_iter()
        .map(|(table, list)| (table, list.into_iter().map(|(_, i)| i).collect()))
        .collect())
}

async fn read_checks(
    backend: &dyn DatabaseBackend,
    schema: &str,
    schema_lit: &str,
) -> Result<HashMap<i64, Vec<String>>, PyroError> {
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT cc.parent_object_id, t.name, cc.name, cc.definition, cc.is_disabled, cc.is_not_trusted \
             FROM sys.check_constraints cc \
             JOIN sys.tables t ON t.object_id = cc.parent_object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             WHERE s.name = {schema_lit} ORDER BY cc.parent_object_id, cc.name"
        ),
    )
    .await?;
    let mut checks: HashMap<i64, Vec<String>> = HashMap::new();
    for row in &rows {
        let table = qualified(schema, &text(row, 1));
        let name = bracket(&text(row, 2));
        let check = if flag(row, 5) { "NOCHECK" } else { "CHECK" };
        let mut statement = format!(
            "ALTER TABLE {table} WITH {check} ADD CONSTRAINT {name} CHECK {};",
            text(row, 3)
        );
        if flag(row, 4) {
            statement.push_str(&format!("\nALTER TABLE {table} NOCHECK CONSTRAINT {name};"));
        }
        checks.entry(integer(row, 0)).or_default().push(statement);
    }
    Ok(checks)
}

async fn read_foreign_keys(
    backend: &dyn DatabaseBackend,
    schema: &str,
    schema_lit: &str,
) -> Result<HashMap<i64, Vec<String>>, PyroError> {
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT fk.parent_object_id, t.name, fk.name, rs.name, rt.name, \
                fk.delete_referential_action_desc, fk.update_referential_action_desc, \
                fk.is_disabled, fk.is_not_trusted, pc.name, rc.name \
             FROM sys.foreign_keys fk \
             JOIN sys.tables t ON t.object_id = fk.parent_object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.tables rt ON rt.object_id = fk.referenced_object_id \
             JOIN sys.schemas rs ON rs.schema_id = rt.schema_id \
             JOIN sys.foreign_key_columns k ON k.constraint_object_id = fk.object_id \
             JOIN sys.columns pc ON pc.object_id = k.parent_object_id AND pc.column_id = k.parent_column_id \
             JOIN sys.columns rc ON rc.object_id = k.referenced_object_id AND rc.column_id = k.referenced_column_id \
             WHERE s.name = {schema_lit} \
             ORDER BY fk.parent_object_id, fk.name, k.constraint_column_id"
        ),
    )
    .await?;
    // (table id, fk name) -> statement parts
    struct Fk {
        table_id: i64,
        table: String,
        name: String,
        referenced: String,
        on_delete: String,
        on_update: String,
        disabled: bool,
        untrusted: bool,
        columns: Vec<String>,
        referenced_columns: Vec<String>,
    }
    let mut fks: Vec<Fk> = Vec::new();
    for row in &rows {
        let (table_id, name) = (integer(row, 0), text(row, 2));
        if fks
            .last()
            .is_none_or(|fk| fk.table_id != table_id || fk.name != name)
        {
            fks.push(Fk {
                table_id,
                table: qualified(schema, &text(row, 1)),
                name,
                referenced: qualified(&text(row, 3), &text(row, 4)),
                on_delete: text(row, 5).replace('_', " "),
                on_update: text(row, 6).replace('_', " "),
                disabled: flag(row, 7),
                untrusted: flag(row, 8),
                columns: Vec::new(),
                referenced_columns: Vec::new(),
            });
        }
        let fk = fks.last_mut().expect("pushed above");
        fk.columns.push(bracket(&text(row, 9)));
        fk.referenced_columns.push(bracket(&text(row, 10)));
    }
    let mut out: HashMap<i64, Vec<String>> = HashMap::new();
    for fk in fks {
        let mut statement = format!(
            "ALTER TABLE {} WITH {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}) ON DELETE {} ON UPDATE {};",
            fk.table,
            if fk.untrusted { "NOCHECK" } else { "CHECK" },
            bracket(&fk.name),
            fk.columns.join(", "),
            fk.referenced,
            fk.referenced_columns.join(", "),
            fk.on_delete,
            fk.on_update
        );
        if fk.disabled {
            statement.push_str(&format!(
                "\nALTER TABLE {} NOCHECK CONSTRAINT {};",
                fk.table,
                bracket(&fk.name)
            ));
        }
        out.entry(fk.table_id).or_default().push(statement);
    }
    Ok(out)
}

/// Orders modules so each comes after the modules it uses; ties keep the
/// creation order. Cycles (rare) keep their creation order too.
fn dependency_order(modules: &[DumpModule], deps: &[(i64, i64)]) -> Vec<usize> {
    let position: HashMap<i64, usize> = modules
        .iter()
        .enumerate()
        .map(|(i, m)| (m.object_id, i))
        .collect();
    let mut needs: Vec<HashSet<usize>> = vec![HashSet::new(); modules.len()];
    for (referencing, referenced) in deps {
        if let (Some(&a), Some(&b)) = (position.get(referencing), position.get(referenced)) {
            if a != b {
                needs[a].insert(b);
            }
        }
    }
    let mut done = vec![false; modules.len()];
    let mut order = Vec::with_capacity(modules.len());
    while order.len() < modules.len() {
        let next = (0..modules.len())
            .find(|&i| !done[i] && needs[i].iter().all(|&d| done[d]))
            .or_else(|| (0..modules.len()).find(|&i| !done[i]))
            .expect("a module is left");
        done[next] = true;
        order.push(next);
    }
    order
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

/// Writes `statement` as its own `GO` batch.
async fn batch(writer: &mut DumpWriter, statement: &str) -> Result<(), PyroError> {
    writer.write_str(statement.trim_end()).await?;
    writer.write_str("\nGO\n").await
}

fn session_options(module: &DumpModule) -> Option<String> {
    (!module.ansi_nulls || !module.quoted_identifier).then(|| {
        format!(
            "SET ANSI_NULLS {};\nSET QUOTED_IDENTIFIER {};",
            if module.ansi_nulls { "ON" } else { "OFF" },
            if module.quoted_identifier {
                "ON"
            } else {
                "OFF"
            }
        )
    })
}

async fn write_module(
    writer: &mut DumpWriter,
    module: &DumpModule,
    schema: &str,
    warnings: &mut Vec<String>,
) -> Result<bool, PyroError> {
    let Some(definition) = module.definition.as_deref() else {
        warnings.push(format!(
            "{} cifrado o sin definición: no se incluye en el respaldo.",
            module.name
        ));
        return Ok(false);
    };
    let name = qualified(schema, &module.name);
    let statement = rewrite_module_header(definition, &name, None).unwrap_or_else(|| {
        warnings.push(format!(
            "No se pudo leer el encabezado de {}: se copia tal cual.",
            module.name
        ));
        definition.to_string()
    });
    let options = session_options(module);
    writer
        .write_str(&format!(
            "-- {} {}\n",
            module.drop_kind().to_lowercase(),
            module.name
        ))
        .await?;
    if let Some(options) = &options {
        batch(writer, options).await?;
    }
    batch(writer, &statement).await?;
    if options.is_some() {
        batch(writer, "SET ANSI_NULLS ON;\nSET QUOTED_IDENTIFIER ON;").await?;
    }
    writer.write_str("\n").await?;
    Ok(true)
}

pub async fn write_dump(
    backend: &dyn DatabaseBackend,
    req: SqlDumpRequest,
    consistent_snapshot: bool,
) -> Result<SqlDumpSummary, PyroError> {
    let start = Instant::now();
    let schema = match req.database.trim() {
        "" => "dbo".to_string(),
        name => name.to_string(),
    };
    let schema_lit = literal(&schema);
    let mode = req.export_mode.as_str();
    let structure = mode == "structure_and_data" || mode == "structure_only";
    let data = mode == "structure_and_data" || mode == "data_only";
    let batch_size = req
        .insert_batch_size
        .unwrap_or(250)
        .clamp(10, super::sql::MAX_VALUES_ROWS);
    let mut warnings = Vec::new();
    let mut writer = DumpWriter::open(req.output_file_path.as_deref()).await?;

    let info = fetch_rows(
        backend,
        "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)), DB_NAME(), \
            CONVERT(nvarchar(128), DATABASEPROPERTYEX(DB_NAME(), 'Collation'))",
    )
    .await?;
    let info = info.first().cloned().unwrap_or_default();
    let db_collation = text(&info, 2);
    let one_line = |s: String| s.replace(['\n', '\r'], " ");

    writer
        .write_str(&format!(
            "-- ----------------------------------------------------------------------------\n\
             -- PyroStudio Database Backup & Export (SQL Server)\n\
             -- Server Version: {}\n\
             -- Database: {}\n\
             {SOURCE_SCHEMA_MARKER}{}\n\
             -- Export Mode: {mode}\n\
             -- Consistent Snapshot: {}\n\
             -- ----------------------------------------------------------------------------\n\n",
            one_line(text(&info, 0)),
            one_line(text(&info, 1)),
            one_line(bracket(&schema)),
            if consistent_snapshot {
                "ACTIVE (REPEATABLE READ)"
            } else {
                "NOT AVAILABLE"
            },
        ))
        .await?;
    batch(&mut writer, "SET ANSI_NULLS ON;\nSET QUOTED_IDENTIFIER ON;").await?;
    if req.include_create_database.unwrap_or(false) {
        batch(&mut writer, &create_schema_statement(&schema)).await?;
    }

    let tables: Vec<DumpTable> = fetch_rows(
        backend,
        &format!(
            "SELECT t.object_id, t.name, t.temporal_type, t.is_memory_optimized \
             FROM sys.tables t JOIN sys.schemas s ON s.schema_id = t.schema_id \
             WHERE s.name = {schema_lit} AND t.is_ms_shipped = 0 ORDER BY t.name"
        ),
    )
    .await?
    .iter()
    .filter(|row| match &req.tables {
        Some(selected) if !selected.is_empty() => {
            let name = text(row, 1);
            selected.iter().any(|s| s.eq_ignore_ascii_case(&name))
        }
        _ => true,
    })
    .map(|row| {
        if integer(row, 2) != 0 {
            warnings.push(format!(
                "{}: la versión de sistema (tabla temporal) no se incluye; se respalda como tabla normal.",
                text(row, 1)
            ));
        }
        if flag(row, 3) {
            warnings.push(format!(
                "{}: es una tabla optimizada para memoria; se respalda como tabla normal.",
                text(row, 1)
            ));
        }
        DumpTable {
            object_id: integer(row, 0),
            name: text(row, 1),
        }
    })
    .collect();
    let table_ids: HashSet<i64> = tables.iter().map(|t| t.object_id).collect();
    let whole_schema = req.tables.as_ref().is_none_or(|t| t.is_empty());

    let mut catalog = Catalog {
        columns: read_columns(backend, &schema_lit).await?,
        indexes: read_indexes(backend, &schema_lit).await?,
        checks: read_checks(backend, &schema, &schema_lit).await?,
        foreign_keys: read_foreign_keys(backend, &schema, &schema_lit).await?,
        warnings: Vec::new(),
    };

    // Modules of the schema and their dependencies.
    let modules: Vec<DumpModule> = fetch_rows(
        backend,
        &format!(
            "SELECT o.object_id, o.name, RTRIM(o.type), m.definition, \
                ISNULL(m.uses_ansi_nulls, 1), ISNULL(m.uses_quoted_identifier, 1) \
             FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
             LEFT JOIN sys.sql_modules m ON m.object_id = o.object_id \
             WHERE s.name = {schema_lit} AND o.type IN ('V', 'P', 'FN', 'IF', 'TF') \
             AND o.is_ms_shipped = 0 ORDER BY o.create_date, o.object_id"
        ),
    )
    .await?
    .iter()
    .map(|row| DumpModule {
        object_id: integer(row, 0),
        name: text(row, 1),
        kind: text(row, 2),
        definition: optional_text(row, 3),
        ansi_nulls: flag(row, 4),
        quoted_identifier: flag(row, 5),
    })
    .collect();
    let dependency_rows = fetch_rows(
        backend,
        &format!(
            "SELECT d.referencing_id, d.referenced_id, RTRIM(o.type), o.parent_object_id \
             FROM sys.sql_expression_dependencies d \
             JOIN sys.objects o ON o.object_id = d.referencing_id \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             WHERE s.name = {schema_lit} AND d.referenced_id IS NOT NULL"
        ),
    )
    .await?;
    let deps: Vec<(i64, i64)> = dependency_rows
        .iter()
        .map(|row| (integer(row, 0), integer(row, 1)))
        .collect();
    let order = dependency_order(&modules, &deps);

    // Functions used by computed columns, defaults or checks of the dumped
    // tables must exist before the tables (with what they use in turn).
    let mut early: HashSet<i64> = dependency_rows
        .iter()
        .filter(|row| {
            let kind = text(row, 2);
            let referencing = integer(row, 0);
            (kind == "U" && table_ids.contains(&referencing))
                || (matches!(kind.as_str(), "D" | "C") && table_ids.contains(&integer(row, 3)))
        })
        .map(|row| integer(row, 1))
        .filter(|id| modules.iter().any(|m| m.object_id == *id))
        .collect();
    loop {
        let more: Vec<i64> = deps
            .iter()
            .filter(|(a, b)| early.contains(a) && !early.contains(b))
            .map(|(_, b)| *b)
            .filter(|id| modules.iter().any(|m| m.object_id == *id))
            .collect();
        if more.is_empty() {
            break;
        }
        early.extend(more);
    }

    let sequences = if structure && whole_schema {
        fetch_rows(
            backend,
            &format!(
                "SELECT sq.name, TYPE_NAME(sq.system_type_id), sq.precision, \
                    CAST(sq.start_value AS nvarchar(60)), CAST(sq.increment AS nvarchar(60)), \
                    CAST(sq.minimum_value AS nvarchar(60)), CAST(sq.maximum_value AS nvarchar(60)), \
                    sq.is_cycling, sq.is_cached, sq.cache_size, CAST(sq.last_used_value AS nvarchar(60)) \
                 FROM sys.sequences sq JOIN sys.schemas s ON s.schema_id = sq.schema_id \
                 WHERE s.name = {schema_lit} ORDER BY sq.create_date, sq.object_id"
            ),
        )
        .await?
    } else {
        Vec::new()
    };

    let dumps_module = |m: &DumpModule| {
        early.contains(&m.object_id)
            || (whole_schema
                && if m.kind == "V" {
                    req.include_views
                } else {
                    req.include_routines
                })
    };

    // 1. Drops.
    if structure && req.include_drop_table {
        writer.write_str("-- Drop existing objects\n").await?;
        for &i in order.iter().rev() {
            let m = &modules[i];
            if dumps_module(m) && !early.contains(&m.object_id) {
                batch(
                    &mut writer,
                    &format!(
                        "DROP {} IF EXISTS {};",
                        m.drop_kind(),
                        qualified(&schema, &m.name)
                    ),
                )
                .await?;
            }
        }
        for t in tables.iter().rev() {
            let table = qualified(&schema, &t.name);
            batch(
                &mut writer,
                &format!(
                    "DECLARE @pyro_drop nvarchar(max) = N'';\n\
                     SELECT @pyro_drop += N'ALTER TABLE ' + QUOTENAME(SCHEMA_NAME(o.schema_id)) + N'.' + QUOTENAME(o.name) \
                     + N' DROP CONSTRAINT ' + QUOTENAME(f.name) + N'; ' \
                     FROM sys.foreign_keys f JOIN sys.objects o ON o.object_id = f.parent_object_id \
                     WHERE f.referenced_object_id = OBJECT_ID({});\n\
                     EXEC sys.sp_executesql @pyro_drop;\n\
                     DROP TABLE IF EXISTS {table};",
                    literal(&table)
                ),
            )
            .await?;
        }
        for &i in order.iter().rev() {
            let m = &modules[i];
            if early.contains(&m.object_id) {
                batch(
                    &mut writer,
                    &format!(
                        "DROP {} IF EXISTS {};",
                        m.drop_kind(),
                        qualified(&schema, &m.name)
                    ),
                )
                .await?;
            }
        }
        for row in &sequences {
            batch(
                &mut writer,
                &format!(
                    "DROP SEQUENCE IF EXISTS {};",
                    qualified(&schema, &text(row, 0))
                ),
            )
            .await?;
        }
        writer.write_str("\n").await?;
    }

    // 2. Sequences and early functions.
    if !sequences.is_empty() {
        writer.write_str("-- Sequences\n").await?;
        for row in &sequences {
            let type_name = text(row, 1);
            let type_sql = if matches!(type_name.as_str(), "decimal" | "numeric") {
                format!("{type_name}({}, 0)", integer(row, 2))
            } else {
                type_name
            };
            let cache = if !flag(row, 8) {
                " NO CACHE".to_string()
            } else {
                optional_text(row, 9)
                    .map(|c| format!(" CACHE {c}"))
                    .unwrap_or_else(|| " CACHE".into())
            };
            batch(
                &mut writer,
                &format!(
                    "CREATE SEQUENCE {} AS {type_sql} START WITH {} INCREMENT BY {} MINVALUE {} MAXVALUE {}{}{cache};",
                    qualified(&schema, &text(row, 0)),
                    text(row, 3),
                    text(row, 4),
                    text(row, 5),
                    text(row, 6),
                    if flag(row, 7) { " CYCLE" } else { " NO CYCLE" },
                ),
            )
            .await?;
        }
        writer.write_str("\n").await?;
    }
    let mut total_routines = 0;
    let mut total_views = 0;
    let mut written: HashSet<i64> = HashSet::new();
    if structure {
        for &i in &order {
            let m = &modules[i];
            if early.contains(&m.object_id)
                && write_module(&mut writer, m, &schema, &mut warnings).await?
            {
                written.insert(m.object_id);
                if m.kind == "V" {
                    total_views += 1;
                } else {
                    total_routines += 1;
                }
            }
        }
    }

    // 3. Tables.
    if structure {
        for t in &tables {
            let columns = catalog
                .columns
                .get(&t.object_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let mut lines: Vec<String> = columns
                .iter()
                .map(|c| format!("    {}", c.definition(&db_collation)))
                .collect();
            if let Some(pk) = catalog
                .indexes
                .get(&t.object_id)
                .and_then(|list| list.iter().find(|i| i.primary))
            {
                lines.push(format!(
                    "    CONSTRAINT {} PRIMARY KEY {} ({})",
                    bracket(&pk.name),
                    pk.clustering(),
                    pk.key_list()
                ));
            }
            writer.write_str(&format!("-- Table {}\n", t.name)).await?;
            batch(
                &mut writer,
                &format!(
                    "CREATE TABLE {} (\n{}\n);",
                    qualified(&schema, &t.name),
                    lines.join(",\n")
                ),
            )
            .await?;
            writer.write_str("\n").await?;
        }
    }

    // 4-5. Data and identity positions.
    let mut total_rows: u64 = 0;
    let mut masker = build_masker(backend, &req, &schema, &mut writer).await?;
    let mut masked_columns = 0usize;
    if data {
        for t in &tables {
            let columns = catalog
                .columns
                .get(&t.object_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let pk: Vec<String> = catalog
                .indexes
                .get(&t.object_id)
                .and_then(|list| list.iter().find(|i| i.primary))
                .map(|i| i.keys.iter().map(|(c, _)| c.clone()).collect())
                .unwrap_or_default();
            let (rows, masked) = write_table_data(
                backend,
                &schema,
                t,
                columns,
                &pk,
                batch_size,
                masker.as_mut(),
                &mut writer,
                &mut catalog.warnings,
            )
            .await?;
            total_rows += rows;
            masked_columns += masked;
            if let Some(last) = columns
                .iter()
                .find(|c| c.identity.is_some())
                .and_then(|c| c.identity_last.as_ref())
            {
                batch(
                    &mut writer,
                    &format!(
                        "DBCC CHECKIDENT ({}, RESEED, {last}) WITH NO_INFOMSGS;",
                        literal(&qualified(&schema, &t.name))
                    ),
                )
                .await?;
                writer.write_str("\n").await?;
            }
        }
        let mut restarts = String::new();
        for row in &sequences {
            if let Some(next) = next_sequence_value(row) {
                restarts.push_str(&format!(
                    "ALTER SEQUENCE {} RESTART WITH {next};\n",
                    qualified(&schema, &text(row, 0))
                ));
            }
        }
        if !restarts.is_empty() {
            writer.write_str("-- Sequence positions\n").await?;
            batch(&mut writer, &restarts).await?;
            writer.write_str("\n").await?;
        }
    }
    warnings.append(&mut catalog.warnings);

    // 6. Constraints and indexes.
    let mut total_triggers = 0;
    if structure {
        let mut statements: Vec<String> = Vec::new();
        for t in &tables {
            let table = qualified(&schema, &t.name);
            for index in catalog.indexes.get(&t.object_id).into_iter().flatten() {
                let name = bracket(&index.name);
                if index.primary {
                    if index.disabled {
                        statements.push(format!("ALTER INDEX {name} ON {table} DISABLE;"));
                    }
                    continue;
                }
                let statement = if index.unique_constraint {
                    format!(
                        "ALTER TABLE {table} ADD CONSTRAINT {name} UNIQUE {} ({});",
                        index.clustering(),
                        index.key_list()
                    )
                } else if index.type_desc == "CLUSTERED COLUMNSTORE" {
                    format!("CREATE CLUSTERED COLUMNSTORE INDEX {name} ON {table};")
                } else if index.type_desc == "NONCLUSTERED COLUMNSTORE" {
                    format!(
                        "CREATE NONCLUSTERED COLUMNSTORE INDEX {name} ON {table} ({}){};",
                        index
                            .includes
                            .iter()
                            .chain(index.keys.iter().map(|(c, _)| c))
                            .map(|c| bracket(c))
                            .collect::<Vec<_>>()
                            .join(", "),
                        index
                            .filter
                            .as_ref()
                            .map(|f| format!(" WHERE {f}"))
                            .unwrap_or_default()
                    )
                } else if matches!(index.type_desc.as_str(), "CLUSTERED" | "NONCLUSTERED") {
                    let include = if index.includes.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " INCLUDE ({})",
                            index
                                .includes
                                .iter()
                                .map(|c| bracket(c))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    format!(
                        "CREATE {}{} INDEX {name} ON {table} ({}){include}{};",
                        if index.unique { "UNIQUE " } else { "" },
                        index.clustering(),
                        index.key_list(),
                        index
                            .filter
                            .as_ref()
                            .map(|f| format!(" WHERE {f}"))
                            .unwrap_or_default()
                    )
                } else {
                    warnings.push(format!(
                        "{}: el índice {} ({}) no se incluye en el respaldo.",
                        t.name, index.name, index.type_desc
                    ));
                    continue;
                };
                statements.push(statement);
                if index.disabled {
                    statements.push(format!("ALTER INDEX {name} ON {table} DISABLE;"));
                }
            }
            statements.extend(
                catalog
                    .checks
                    .get(&t.object_id)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
        }
        for t in &tables {
            statements.extend(
                catalog
                    .foreign_keys
                    .get(&t.object_id)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
        }
        if !statements.is_empty() {
            writer
                .write_str("-- Indexes, constraints and foreign keys\n")
                .await?;
            for statement in &statements {
                batch(&mut writer, statement).await?;
            }
            writer.write_str("\n").await?;
        }

        // 7. Modules and triggers.
        let mut skipped_views = 0;
        for &i in &order {
            let m = &modules[i];
            if written.contains(&m.object_id) {
                continue;
            }
            if !dumps_module(m) {
                if m.kind == "V" && whole_schema {
                    skipped_views += 1;
                }
                continue;
            }
            if write_module(&mut writer, m, &schema, &mut warnings).await? {
                written.insert(m.object_id);
                if m.kind == "V" {
                    total_views += 1;
                } else {
                    total_routines += 1;
                }
            }
        }
        if skipped_views > 0 {
            warnings.push(format!(
                "{skipped_views} vista(s) no incluidas en el respaldo."
            ));
        }

        if req.include_triggers {
            for row in fetch_rows(
                backend,
                &format!(
                    "SELECT tr.parent_id, t.name, tr.name, m.definition, tr.is_disabled, \
                        ISNULL(m.uses_ansi_nulls, 1), ISNULL(m.uses_quoted_identifier, 1) \
                     FROM sys.triggers tr \
                     JOIN sys.tables t ON t.object_id = tr.parent_id \
                     JOIN sys.schemas s ON s.schema_id = t.schema_id \
                     LEFT JOIN sys.sql_modules m ON m.object_id = tr.object_id \
                     WHERE s.name = {schema_lit} AND tr.parent_class = 1 ORDER BY t.name, tr.name"
                ),
            )
            .await?
            {
                if !table_ids.contains(&integer(&row, 0)) {
                    continue;
                }
                let (table, name) = (qualified(&schema, &text(&row, 1)), text(&row, 2));
                let Some(definition) = optional_text(&row, 3) else {
                    warnings.push(format!(
                        "Trigger {name} cifrado o sin definición: no se incluye en el respaldo."
                    ));
                    continue;
                };
                let trigger = qualified(&schema, &name);
                let statement = rewrite_module_header(&definition, &trigger, Some(&table))
                    .unwrap_or_else(|| {
                        warnings.push(format!(
                            "No se pudo leer el encabezado del trigger {name}: se copia tal cual."
                        ));
                        definition.clone()
                    });
                let module = DumpModule {
                    object_id: 0,
                    name: name.clone(),
                    kind: "TR".into(),
                    definition: None,
                    ansi_nulls: flag(&row, 5),
                    quoted_identifier: flag(&row, 6),
                };
                writer.write_str(&format!("-- Trigger {name}\n")).await?;
                let options = session_options(&module);
                if let Some(options) = &options {
                    batch(&mut writer, options).await?;
                }
                batch(&mut writer, &statement).await?;
                if options.is_some() {
                    batch(&mut writer, "SET ANSI_NULLS ON;\nSET QUOTED_IDENTIFIER ON;").await?;
                }
                if flag(&row, 4) {
                    batch(
                        &mut writer,
                        &format!("DISABLE TRIGGER {trigger} ON {table};"),
                    )
                    .await?;
                }
                writer.write_str("\n").await?;
                total_triggers += 1;
            }
        }

        // 8. Comments.
        let mut comments = String::new();
        for row in fetch_rows(
            backend,
            &format!(
                "SELECT ep.major_id, o.name, RTRIM(o.type), c.name, CAST(ep.value AS nvarchar(max)) \
                 FROM sys.extended_properties ep \
                 JOIN sys.objects o ON o.object_id = ep.major_id \
                 JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 LEFT JOIN sys.columns c ON c.object_id = ep.major_id AND c.column_id = ep.minor_id \
                 WHERE ep.class = 1 AND ep.name = N'MS_Description' AND s.name = {schema_lit} \
                 AND o.type IN ('U', 'V', 'P', 'FN', 'IF', 'TF') ORDER BY o.name, ep.minor_id"
            ),
        )
        .await?
        {
            let object = integer(&row, 0);
            if !table_ids.contains(&object) && !written.contains(&object) {
                continue;
            }
            let level1 = match text(&row, 2).as_str() {
                "U" => "TABLE",
                "V" => "VIEW",
                "P" => "PROCEDURE",
                _ => "FUNCTION",
            };
            let mut statement = format!(
                "EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = {}, \
                 @level0type = N'SCHEMA', @level0name = {}, @level1type = N'{level1}', @level1name = {}",
                literal(&text(&row, 4)),
                literal(&schema),
                literal(&text(&row, 1))
            );
            if let Some(column) = optional_text(&row, 3) {
                statement.push_str(&format!(
                    ", @level2type = N'COLUMN', @level2name = {}",
                    literal(&column)
                ));
            }
            comments.push_str(&statement);
            comments.push_str(";\n");
        }
        if !comments.is_empty() {
            writer.write_str("-- Comments\n").await?;
            batch(&mut writer, &comments).await?;
        }
    }

    writer.write_str("\n-- Dump completed\n").await?;
    writer.flush().await?;
    let (file_size_bytes, sql_preview) = writer.finish(req.output_file_path.as_deref()).await;

    let mut tables_exported: Vec<String> = tables.iter().map(|t| t.name.clone()).collect();
    if structure && req.include_views {
        tables_exported.extend(
            modules
                .iter()
                .filter(|m| m.kind == "V" && written.contains(&m.object_id))
                .map(|m| m.name.clone()),
        );
    }
    Ok(SqlDumpSummary {
        database: req.database.clone(),
        tables_exported,
        total_tables: tables.len(),
        total_views,
        total_routines,
        total_triggers,
        total_rows_exported: total_rows,
        file_path: req.output_file_path,
        file_size_bytes,
        duration_ms: start.elapsed().as_millis() as u64,
        sql_preview,
        consistent_snapshot,
        binlog_coordinates: None,
        non_transactional_tables: Vec::new(),
        warnings,
        masked_columns,
        masking_notes: masker.map(|m| m.notes).unwrap_or_default(),
    })
}

/// `RESTART WITH` value for a sequence row that has been used.
fn next_sequence_value(row: &[Value]) -> Option<String> {
    let last: i128 = optional_text(row, 10)?.parse().ok()?;
    let increment: i128 = text(row, 4).parse().ok()?;
    let (min, max): (i128, i128) = (text(row, 5).parse().ok()?, text(row, 6).parse().ok()?);
    let next = last.checked_add(increment)?;
    if (min..=max).contains(&next) {
        Some(next.to_string())
    } else if flag(row, 7) {
        Some(if increment > 0 { min } else { max }.to_string())
    } else {
        None
    }
}

async fn build_masker(
    backend: &dyn DatabaseBackend,
    req: &SqlDumpRequest,
    schema: &str,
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
        .foreign_keys(backend, schema)
        .await
    {
        masker.propagate_foreign_keys(&fks);
        masker.align_fk_metadata(backend, schema, &fks).await;
    }
    writer
        .write_str(&format!(
            "-- DATA MASKING: ACTIVE — {} column rule(s). Personal data in this file is synthetic.\n\n",
            masker.rule_count()
        ))
        .await?;
    Ok(Some(masker))
}

/// `INSERT` batch of `rows` with `IDENTITY_INSERT` switched on and back off
/// even when the insert fails.
fn insert_batch(table: &str, column_list: &str, identity: bool, rows: &[String]) -> String {
    let values = rows.join(",\n");
    if identity {
        format!(
            "SET IDENTITY_INSERT {table} ON;\nBEGIN TRY\nINSERT INTO {table} ({column_list})\nVALUES\n{values};\n\
             END TRY\nBEGIN CATCH\nSET IDENTITY_INSERT {table} OFF;\nTHROW;\nEND CATCH;\n\
             SET IDENTITY_INSERT {table} OFF;"
        )
    } else {
        format!("INSERT INTO {table} ({column_list})\nVALUES\n{values};")
    }
}

/// Rows of one table as `INSERT` batches, read in key order (keyset paging),
/// or by every comparable column for tables without a primary key.
#[allow(clippy::too_many_arguments)]
async fn write_table_data(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &DumpTable,
    all_columns: &[DumpColumn],
    pk: &[String],
    batch_size: usize,
    mut masker: Option<&mut crate::db::masking::Masker>,
    writer: &mut DumpWriter,
    warnings: &mut Vec<String>,
) -> Result<(u64, usize), PyroError> {
    let columns: Vec<&DumpColumn> = all_columns.iter().filter(|c| c.is_copied()).collect();
    if columns.is_empty() {
        return Ok((0, 0));
    }
    if columns.iter().any(|c| c.base_type == "sql_variant") {
        warnings.push(format!(
            "{}: los valores sql_variant se respaldan como texto.",
            table.name
        ));
    }
    let table_ref = qualified(schema, &table.name);
    let column_names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    let column_list = columns
        .iter()
        .map(|c| bracket(&c.name))
        .collect::<Vec<_>>()
        .join(", ");
    let select_list = columns
        .iter()
        .map(|c| c.select_expression())
        .collect::<Vec<_>>()
        .join(", ");
    let identity = columns.iter().any(|c| c.identity.is_some());
    let kinds: Vec<ValueKind> = columns.iter().map(|c| c.kind()).collect();
    let keyset = !pk.is_empty()
        && pk
            .iter()
            .all(|k| columns.iter().any(|c| c.name == *k && c.is_comparable()));
    let pk_kinds: Vec<ValueKind> = pk
        .iter()
        .map(|k| {
            columns
                .iter()
                .find(|c| c.name == *k)
                .map_or(ValueKind::Text, |c| c.kind())
        })
        .collect();
    let order_by: Vec<String> = if keyset {
        pk.iter().map(|k| bracket(k)).collect()
    } else {
        columns
            .iter()
            .filter(|c| c.is_comparable())
            .map(|c| bracket(&c.name))
            .collect()
    };

    let mask_plan = masker
        .as_deref_mut()
        .filter(|m| m.has_rules_for(&table.name))
        .map(|m| {
            let cols: Vec<(String, String)> = columns
                .iter()
                .map(|c| (c.name.clone(), c.type_sql.clone()))
                .collect();
            m.column_plan(&table.name, &cols, pk)
        });
    let masked = mask_plan
        .as_ref()
        .map_or(0, |p| p.iter().filter(|r| r.is_some()).count());

    let mut total: u64 = 0;
    let mut pending: Vec<String> = Vec::with_capacity(batch_size);
    let mut offset = 0usize;
    let mut last_key: Option<Vec<Value>> = None;
    loop {
        let sql = if keyset {
            let filter = match &last_key {
                Some(values) => {
                    let branches = (0..pk.len())
                        .map(|last| {
                            let mut terms: Vec<String> = (0..last)
                                .map(|i| {
                                    format!(
                                        "{} = {}",
                                        bracket(&pk[i]),
                                        value_literal(pk_kinds[i], &values[i])
                                    )
                                })
                                .collect();
                            terms.push(format!(
                                "{} > {}",
                                bracket(&pk[last]),
                                value_literal(pk_kinds[last], &values[last])
                            ));
                            format!("({})", terms.join(" AND "))
                        })
                        .collect::<Vec<_>>();
                    format!(" WHERE {}", branches.join(" OR "))
                }
                None => String::new(),
            };
            format!(
                "SELECT TOP ({CHUNK_ROWS}) {select_list} FROM {table_ref}{filter} ORDER BY {}",
                order_by.join(", ")
            )
        } else if order_by.is_empty() {
            format!("SELECT {select_list} FROM {table_ref}")
        } else {
            format!(
                "SELECT {select_list} FROM {table_ref} ORDER BY {} OFFSET {offset} ROWS FETCH NEXT {CHUNK_ROWS} ROWS ONLY",
                order_by.join(", ")
            )
        };
        let chunk = backend.execute_query(&sql, None).await.map_err(|e| {
            PyroError::Database(format!(
                "Fallo al leer datos de {} (fila {offset}): {e}",
                table.name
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
        }
        if keyset {
            let last = chunk.rows.last().map(Vec::as_slice).unwrap_or(&[]);
            last_key = Some(extract_key(&column_names, last, pk)?);
        }
        for row in &chunk.rows {
            total += 1;
            let values = row
                .iter()
                .enumerate()
                .map(|(i, value)| {
                    let kind = kinds.get(i).copied().unwrap_or(ValueKind::Text);
                    let rule = mask_plan.as_ref().and_then(|p| p.get(i).copied().flatten());
                    match (rule, masker.as_deref(), columns.get(i)) {
                        (Some(rule), Some(m), Some(col)) => {
                            value_literal(kind, &m.mask_json(&table.name, &col.name, rule, value))
                        }
                        _ => value_literal(kind, value),
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            pending.push(format!("({values})"));
            if pending.len() >= batch_size {
                batch(
                    writer,
                    &insert_batch(&table_ref, &column_list, identity, &pending),
                )
                .await?;
                pending.clear();
            }
        }
        offset += count;
        if count < CHUNK_ROWS || (!keyset && order_by.is_empty()) {
            break;
        }
    }
    if !pending.is_empty() {
        batch(
            writer,
            &insert_batch(&table_ref, &column_list, identity, &pending),
        )
        .await?;
    }
    if total > 0 {
        writer.write_str("\n").await?;
    }
    Ok((total, masked))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_follow_their_column_kind() {
        assert_eq!(value_literal(ValueKind::Text, &json!(null)), "NULL");
        assert_eq!(value_literal(ValueKind::Bit, &json!(true)), "1");
        assert_eq!(value_literal(ValueKind::Integer, &json!(-42)), "-42");
        assert_eq!(
            value_literal(ValueKind::Exact, &json!("-12.3400")),
            "-12.3400"
        );
        assert_eq!(
            value_literal(ValueKind::Exact, &json!("1;DROP")),
            "N'1;DROP'"
        );
        assert_eq!(value_literal(ValueKind::Float, &json!(0.1)), "0.1");
        assert_eq!(value_literal(ValueKind::Float, &json!("inf")), "NULL");
        assert_eq!(
            value_literal(ValueKind::Binary, &json!("0xDEADBEEF")),
            "0xDEADBEEF"
        );
        assert_eq!(value_literal(ValueKind::Binary, &json!("0x")), "0x");
        assert_eq!(value_literal(ValueKind::Binary, &json!("0xZZ")), "N'0xZZ'");
        assert_eq!(
            value_literal(ValueKind::LegacyDateTime, &json!("2024-02-29 13:45:00.997")),
            "N'2024-02-29T13:45:00.997'"
        );
        assert_eq!(
            value_literal(ValueKind::Text, &json!("O'Neil ñ")),
            "N'O''Neil ñ'"
        );
        assert_eq!(value_literal(ValueKind::Text, &json!(5)), "N'5'");
    }

    #[test]
    fn module_headers_take_the_catalog_name_and_schema() {
        let view = "/* vista */\r\ncreate   view dbo.old_name\nAS SELECT 1 AS x -- dbo.old_name";
        assert_eq!(
            rewrite_module_header(view, "[ventas].[v]", None).unwrap(),
            "/* vista */\r\ncreate   view [ventas].[v]\nAS SELECT 1 AS x -- dbo.old_name"
        );
        assert_eq!(
            rewrite_module_header(
                "CREATE OR ALTER PROC [a]]b] @x int AS SELECT @x",
                "[s].[p]",
                None
            )
            .unwrap(),
            "CREATE OR ALTER PROC [s].[p] @x int AS SELECT @x"
        );
        assert_eq!(
            rewrite_module_header(
                "CREATE TRIGGER trg ON\n\"dbo\".\"t\" AFTER INSERT AS SELECT 1",
                "[s].[trg]",
                Some("[s].[t]")
            )
            .unwrap(),
            "CREATE TRIGGER [s].[trg] ON\n[s].[t] AFTER INSERT AS SELECT 1"
        );
        assert_eq!(
            rewrite_module_header(
                "CREATE FUNCTION f(@a int) RETURNS int AS BEGIN RETURN @a END",
                "[s].[f]",
                None
            )
            .unwrap(),
            "CREATE FUNCTION [s].[f](@a int) RETURNS int AS BEGIN RETURN @a END"
        );
        assert!(rewrite_module_header("SELECT 1", "[s].[v]", None).is_none());
    }

    #[test]
    fn remapping_moves_names_but_not_row_values() {
        let insert = insert_batch(
            "[src].[t]",
            "[id], [txt]",
            true,
            &["(1, N'[src].[t] stays')".to_string()],
        );
        let moved = remap_schema(&insert, "src", "dst");
        assert!(
            moved.starts_with("SET IDENTITY_INSERT [dst].[t] ON;"),
            "{moved}"
        );
        assert!(
            moved.contains("INSERT INTO [dst].[t] ([id], [txt])"),
            "{moved}"
        );
        assert!(moved.contains("N'[src].[t] stays'"), "{moved}");
        assert!(
            moved.ends_with("SET IDENTITY_INSERT [dst].[t] OFF;"),
            "{moved}"
        );
        assert_eq!(
            remap_schema(&create_schema_statement("src"), "src", "d'st"),
            create_schema_statement("d'st")
        );
        assert_eq!(
            remap_schema(
                "EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'x', @level0type = N'SCHEMA', @level0name = N'src', @level1type = N'TABLE', @level1name = N't';",
                "src",
                "dst"
            ),
            "EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'x', @level0type = N'SCHEMA', @level0name = N'dst', @level1type = N'TABLE', @level1name = N't';"
        );
        assert_eq!(
            remap_schema("DBCC CHECKIDENT (N'[o''k].[t]', RESEED, 5);", "o'k", "new"),
            "DBCC CHECKIDENT (N'[new].[t]', RESEED, 5);"
        );
    }

    #[test]
    fn remapping_moves_unbracketed_qualifiers_in_module_bodies() {
        assert_eq!(
            remap_schema(
                "CREATE PROCEDURE [src].[p] AS INSERT INTO SRC.people SELECT * FROM \"src\".t JOIN mysrc.x ON 1=1 JOIN [src2].y ON src_x.a = 1",
                "src",
                "dst"
            ),
            "CREATE PROCEDURE [dst].[p] AS INSERT INTO [dst].people SELECT * FROM [dst].t JOIN mysrc.x ON 1=1 JOIN [src2].y ON src_x.a = 1"
        );
        // Names that need brackets are only matched bracketed.
        assert_eq!(
            remap_schema("SELECT 1 FROM a b.t", "a b", "c"),
            "SELECT 1 FROM a b.t"
        );
    }

    #[test]
    fn source_schema_is_read_from_the_header() {
        let header = format!("-- PyroStudio\n{SOURCE_SCHEMA_MARKER}[a]]b]\n-- more\n");
        assert_eq!(source_schema(&header).as_deref(), Some("a]b"));
        assert_eq!(source_schema("-- nothing\nSELECT 1"), None);
    }

    #[test]
    fn modules_come_after_what_they_use() {
        let module = |id: i64| DumpModule {
            object_id: id,
            name: id.to_string(),
            kind: "V".into(),
            definition: None,
            ansi_nulls: true,
            quoted_identifier: true,
        };
        let modules = vec![module(1), module(2), module(3)];
        // 1 uses 3, 2 uses 1.
        assert_eq!(dependency_order(&modules, &[(1, 3), (2, 1)]), vec![2, 0, 1]);
        // A cycle keeps creation order.
        assert_eq!(dependency_order(&modules, &[(1, 2), (2, 1)]), vec![2, 0, 1]);
    }
}
