//! Logical `.sql` dump of a DuckDB schema (PyroStudio's "database").
//!
//! The names carry no schema, so the script can be restored into any other one, in
//! PyroStudio or in the `duckdb` program. The order of the types, sequences, macros,
//! tables and views is not deduced but tested: the statements are run, without rows,
//! in a database in memory. After them come the rows, the referenced ones first
//! because DuckDB cannot switch its foreign keys off; then the positions of the
//! sequences, the indexes, the comments and the triggers.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use ::duckdb::Connection;
use serde_json::Value;

use super::backend::schema_or_main;
use super::design::{advance_sequence_here, leading_name, unqualify};
use super::introspector::{fetch_rows, table_statements, text, TableStatements};
use super::references::{levels_query, referenced_first, self_references};
use super::value::{path_literal, quote_ident, quote_text};
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::introspect::introspector;
use crate::db::masking::Masker;
use crate::db::models::{ColumnMetadata, ForeignKeyMetadata, SqlDumpRequest, SqlDumpSummary};
use crate::db::query::value_to_i64;
use crate::db::restore::split_sql_statements_for_engine;
use crate::db::schema_design::{is_generated_extra, mentions_identifier};
use crate::db::sql_dump::DumpWriter;

/// Rows read per query.
const CHUNK_ROWS: i64 = 2000;
/// Temporary table with the order of the rows that reference each other.
const ORDER_TABLE: &str = "pyro order";

/// `CREATE` statement of an object, before knowing its place in the script.
struct Creation {
    /// `Table`, `View`… for the comment above it and the warnings.
    kind: &'static str,
    name: String,
    sql: String,
}

/// `backend` must be a single session, because the dump uses temporary objects.
/// `other` is any other connection to the same file: a snapshot cannot write, not
/// even in memory.
pub async fn write_dump(
    backend: &dyn DatabaseBackend,
    other: &dyn DatabaseBackend,
    req: SqlDumpRequest,
    consistent_snapshot: bool,
) -> Result<SqlDumpSummary, PyroError> {
    let start = Instant::now();
    let schema = schema_or_main(&req.database).to_string();
    let mode = req.export_mode.as_str();
    let structure = mode == "structure_and_data" || mode == "structure_only";
    let data = mode == "structure_and_data" || mode == "data_only";
    let batch_size = req.insert_batch_size.unwrap_or(250).clamp(10, 5000);
    let selected = req.tables.clone().unwrap_or_default();
    let whole_schema = selected.is_empty();
    let mut warnings = Vec::new();
    let mut writer = DumpWriter::open(req.output_file_path.as_deref()).await?;
    write_header(backend, &req, &schema, consistent_snapshot, &mut writer).await?;

    let catalog = introspector(backend);
    let (wanted, left_out): (Vec<_>, Vec<_>) = catalog
        .list_tables(backend, &schema)
        .await?
        .into_iter()
        .partition(|table| {
            whole_schema
                || selected
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&table.name))
        });
    let left_out: Vec<String> = left_out.into_iter().map(|table| table.name).collect();
    let (views, tables): (Vec<_>, Vec<_>) = wanted
        .into_iter()
        .partition(|table| table.table_type.contains("VIEW"));
    let names: Vec<String> = tables.into_iter().map(|table| table.name).collect();
    let foreign_keys = catalog.foreign_keys(backend, &schema).await?;
    let tables = referenced_first(&names, &foreign_keys);
    let views: Vec<String> = if structure && req.include_views {
        views.into_iter().map(|view| view.name).collect()
    } else {
        if structure && !views.is_empty() {
            warnings.push(crate::tr!(
                "common.db_postgres_dump__b1",
                views_len = views.len()
            ));
        }
        Vec::new()
    };

    // 1. Structure.
    let known = object_names(backend, &schema).await?;
    let here = |sql: &str| unqualify(sql, &schema, &known);
    let mut statements: HashMap<&String, TableStatements> = HashMap::new();
    let mut total_routines = 0;
    if structure {
        for name in tables.iter().chain(&views) {
            let found = table_statements(backend, &schema, name).await?;
            statements.insert(name, found);
        }
        if req.include_drop_table {
            write_drops(&tables, &mut writer).await?;
        }
        let mut creations = Vec::new();
        if whole_schema {
            creations.extend(types_and_macros(other, &schema).await?);
            creations.retain(|creation| creation.kind == "Type" || req.include_routines);
            total_routines = creations.iter().filter(|c| c.kind == "Macro").count();
            creations.extend(sequences(backend, &schema).await?);
        } else {
            creations.extend(sequences_of(&statements));
        }
        for (kind, names) in [("Table", &tables), ("View", &views)] {
            creations.extend(names.iter().map(|name| Creation {
                kind,
                name: name.clone(),
                sql: statements[name].table.clone(),
            }));
        }
        for creation in &mut creations {
            creation.sql = guard(&here(&creation.sql), creation.kind, &req, whole_schema);
        }
        let (creations, unplaced) = tested_order(creations).await?;
        for creation in &creations {
            writer
                .write_str(&format!(
                    "-- {} {}\n{}\n\n",
                    creation.kind,
                    one_line(&creation.name),
                    creation.sql
                ))
                .await?;
        }
        if !unplaced.is_empty() {
            warnings.push(crate::tr!(
                "db.duckdb.dumpUnplaced",
                names = unplaced.join(", ")
            ));
        }
    }

    // 2. Rows.
    let mut total_rows = 0;
    let mut masked_columns = 0;
    let mut masker = build_masker(backend, &req, &schema, &foreign_keys, &mut writer).await?;
    if data {
        for table in &tables {
            let source = RowsOf {
                schema: &schema,
                table,
                columns: catalog
                    .table_columns(backend, &schema, table)
                    .await?
                    .into_iter()
                    .filter(|column| !is_generated_extra(&column.extra))
                    .collect(),
                foreign_keys: foreign_keys.get(table).map_or(&[], Vec::as_slice),
            };
            let (rows, masked) =
                write_rows(backend, &source, batch_size, masker.as_mut(), &mut writer).await?;
            total_rows += rows;
            masked_columns += masked;
        }
        write_sequence_positions(backend, &schema, &tables, &mut writer).await?;
    }

    // 3. What would slow down or react to the rows.
    let mut total_triggers = 0;
    for name in tables.iter().chain(&views) {
        let Some(found) = statements.get(name) else {
            continue;
        };
        for sql in &found.dependents {
            writer.write_str(&format!("{}\n", here(sql))).await?;
        }
        for sql in found.triggers.iter().filter(|_| req.include_triggers) {
            let left_out = left_out
                .iter()
                .find(|table| mentions_identifier(sql, table));
            if let Some(table) = left_out {
                warnings.push(crate::tr!(
                    "db.duckdb.dumpTrigger",
                    name = name,
                    table = table
                ));
                continue;
            }
            writer.write_str(&format!("{}\n", here(sql))).await?;
            total_triggers += 1;
        }
    }

    writer.write_str("\n-- Dump completed\n").await?;
    writer.flush().await?;
    let (file_size_bytes, sql_preview) = writer.finish(req.output_file_path.as_deref()).await;
    Ok(SqlDumpSummary {
        database: req.database.clone(),
        total_tables: tables.len(),
        total_views: views.len(),
        tables_exported: tables.into_iter().chain(views).collect(),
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
        masking_notes: masker.map(|masker| masker.notes).unwrap_or_default(),
    })
}

fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

async fn write_header(
    backend: &dyn DatabaseBackend,
    req: &SqlDumpRequest,
    schema: &str,
    consistent_snapshot: bool,
    writer: &mut DumpWriter,
) -> Result<(), PyroError> {
    let version = fetch_rows(backend, "SELECT version()").await?;
    let setup = if req.include_create_database.unwrap_or(false) {
        let schema = quote_ident(schema);
        format!(
            "CREATE SCHEMA IF NOT EXISTS {schema};\nSET schema = {};\n\n",
            quote_text(&schema)
        )
    } else {
        String::new()
    };
    writer
        .write_str(&format!(
            "-- ----------------------------------------------------------------------------\n\
             -- PyroStudio Database Backup & Export (DuckDB)\n\
             -- DuckDB Version: {}\n\
             -- Schema: {}\n\
             -- Export Mode: {}\n\
             -- Consistent Snapshot: {}\n\
             -- ----------------------------------------------------------------------------\n\n\
             {setup}",
            version.first().map(|row| text(row, 0)).unwrap_or_default(),
            one_line(schema),
            req.export_mode,
            if consistent_snapshot {
                "ACTIVE"
            } else {
                "NOT AVAILABLE"
            },
        ))
        .await
}

/// Lowercase names of everything in a schema, to know which prefixes to remove.
async fn object_names(
    backend: &dyn DatabaseBackend,
    schema: &str,
) -> Result<HashSet<String>, PyroError> {
    let sources = [
        ("table_name", "duckdb_tables()"),
        ("view_name", "duckdb_views()"),
        ("sequence_name", "duckdb_sequences()"),
        ("index_name", "duckdb_indexes()"),
        ("type_name", "duckdb_types()"),
        ("function_name", "duckdb_functions()"),
    ]
    .map(|(name, source)| {
        format!(
            "SELECT lower({name}) FROM {source} \
             WHERE database_name = current_database() AND schema_name = {}",
            quote_text(schema)
        )
    });
    let rows = fetch_rows(backend, &sources.join(" UNION ")).await?;
    Ok(rows.iter().map(|row| text(row, 0)).collect())
}

/// `DROP TABLE` finds a table of `main` when the current schema has none with that
/// name, and would delete it: each table is first created here if it is missing.
/// `CASCADE` takes the triggers of other tables that write to it.
async fn write_drops(tables: &[String], writer: &mut DumpWriter) -> Result<(), PyroError> {
    writer
        .write_str(
            "-- Drop existing tables. Each one is created first when it is missing, because\n\
             -- DuckDB would otherwise drop the one with the same name in schema main.\n",
        )
        .await?;
    for table in tables.iter().rev() {
        let table = quote_ident(table);
        writer
            .write_str(&format!(
                "CREATE TABLE IF NOT EXISTS {table} (missing INTEGER);\nDROP TABLE {table} CASCADE;\n"
            ))
            .await?;
    }
    writer.write_str("\n").await
}

/// `CREATE` of an object as the user asked: replacing what is there, or not.
fn guard(sql: &str, kind: &str, req: &SqlDumpRequest, whole_schema: bool) -> String {
    let guarded = match kind {
        // The tables were dropped, and a sequence may serve tables left out.
        "Sequence" if !(req.include_drop_table && whole_schema) => {
            sql.replacen("CREATE SEQUENCE ", "CREATE SEQUENCE IF NOT EXISTS ", 1)
        }
        "Table" => sql.to_string(),
        _ if req.include_drop_table || kind == "View" => {
            sql.replacen("CREATE ", "CREATE OR REPLACE ", 1)
        }
        _ => sql.to_string(),
    };
    format!("{};", guarded.trim().trim_end_matches(';'))
}

async fn sequences(
    backend: &dyn DatabaseBackend,
    schema: &str,
) -> Result<Vec<Creation>, PyroError> {
    let sql = format!(
        "SELECT sequence_name, sql FROM duckdb_sequences() \
         WHERE database_name = current_database() AND NOT temporary AND schema_name = {} \
         ORDER BY sequence_oid",
        quote_text(schema)
    );
    let rows = fetch_rows(backend, &sql).await?;
    Ok(rows
        .iter()
        .map(|row| Creation {
            kind: "Sequence",
            name: text(row, 0),
            sql: text(row, 1),
        })
        .collect())
}

/// Sequences that number the tables of a partial dump.
fn sequences_of(statements: &HashMap<&String, TableStatements>) -> Vec<Creation> {
    let mut sequences: Vec<&String> = statements
        .values()
        .flat_map(|found| &found.sequences)
        .collect();
    sequences.sort();
    sequences.dedup();
    sequences
        .into_iter()
        .map(|sql| Creation {
            kind: "Sequence",
            name: String::new(),
            sql: sql.replacen("IF NOT EXISTS ", "", 1),
        })
        .collect()
}

/// Types and macros of a schema. The catalog does not have the fields of a type nor
/// the default values of the parameters of a macro: only `EXPORT DATABASE` writes
/// them, so a copy of the structure in memory is exported to a temporary folder.
async fn types_and_macros(
    backend: &dyn DatabaseBackend,
    schema: &str,
) -> Result<Vec<Creation>, PyroError> {
    let of_schema = format!(
        "database_name = current_database() AND NOT internal AND schema_name = {}",
        quote_text(schema)
    );
    let sql = format!(
        "SELECT 'Type', type_name FROM duckdb_types() WHERE {of_schema} \
         UNION SELECT 'Macro', function_name FROM duckdb_functions() WHERE {of_schema}"
    );
    let objects: HashSet<(String, String)> = fetch_rows(backend, &sql)
        .await?
        .iter()
        .map(|row| (text(row, 0), text(row, 1)))
        .collect();
    if objects.is_empty() {
        return Ok(Vec::new());
    }
    let exported = export_structure(backend).await?;
    Ok(split_sql_statements_for_engine(&exported, backend.engine())
        .into_iter()
        .filter_map(|sql| {
            let rest = sql.trim().strip_prefix("CREATE ")?;
            let (kind, rest) = [("Type", "TYPE "), ("Macro", "MACRO ")]
                .into_iter()
                .find_map(|(kind, word)| Some((kind, rest.strip_prefix(word)?)))?;
            let (owner, name) = leading_name(rest)?;
            let is_here = owner.as_deref().unwrap_or("main") == schema
                && objects.contains(&(kind.to_string(), name.clone()));
            is_here.then(|| Creation {
                kind,
                name,
                sql: sql.trim().to_string(),
            })
        })
        .collect())
}

async fn export_structure(backend: &dyn DatabaseBackend) -> Result<String, PyroError> {
    static COPIES: AtomicU64 = AtomicU64::new(0);
    let number = COPIES.fetch_add(1, Ordering::Relaxed);
    let copy = quote_ident(&format!("pyro structure {number}"));
    let folder = std::env::temp_dir().join(format!("pyro-duckdb-{}-{number}", std::process::id()));
    let here = fetch_rows(backend, "SELECT current_database()").await?;
    let source = quote_ident(&here.first().map(|row| text(row, 0)).unwrap_or_default());
    backend
        .execute_query(&format!("ATTACH ':memory:' AS {copy} (READ_WRITE)"), None)
        .await?;
    let exported = async {
        backend
            .execute_query(
                &format!("COPY FROM DATABASE {source} TO {copy} (SCHEMA)"),
                None,
            )
            .await?;
        // DuckDB refuses to export a table that references itself, and the tables
        // are not needed. Those that others reference go once the others are gone.
        let sql = format!(
            "SELECT schema_name, table_name FROM duckdb_tables() \
             WHERE database_name = {} ORDER BY table_oid DESC",
            quote_text(&format!("pyro structure {number}"))
        );
        let mut left = usize::MAX;
        loop {
            let tables = fetch_rows(backend, &sql).await?;
            if tables.is_empty() || tables.len() == left {
                break;
            }
            left = tables.len();
            for row in &tables {
                let (schema, table) = (quote_ident(&text(row, 0)), quote_ident(&text(row, 1)));
                let sql = format!("DROP TABLE {copy}.{schema}.{table}");
                let _ = backend.execute_query(&sql, None).await;
            }
        }
        backend
            .execute_query(
                &format!("EXPORT DATABASE {copy} TO {}", path_literal(&folder)),
                None,
            )
            .await?;
        tokio::fs::read_to_string(folder.join("schema.sql"))
            .await
            .map_err(|error| PyroError::Io(error.to_string()))
    }
    .await;
    let _ = backend.execute_query(&format!("DETACH {copy}"), None).await;
    let _ = tokio::fs::remove_dir_all(&folder).await;
    exported
}

/// Runs the statements in a database in memory, again and again while some still
/// miss what others create, and returns them in the order that worked. The ones
/// that never ran, because they need something outside the dump, go last.
async fn tested_order(creations: Vec<Creation>) -> Result<(Vec<Creation>, Vec<String>), PyroError> {
    tokio::task::spawn_blocking(move || {
        let config = ::duckdb::Config::default().with("autoinstall_known_extensions", "false")?;
        let conn = Connection::open_in_memory_with_flags(config)?;
        let mut ordered = Vec::with_capacity(creations.len());
        let mut pending = creations;
        loop {
            let before = pending.len();
            let (done, failed): (Vec<_>, Vec<_>) = pending
                .into_iter()
                .partition(|creation| conn.execute_batch(&creation.sql).is_ok());
            ordered.extend(done);
            pending = failed;
            if pending.is_empty() || pending.len() == before {
                break;
            }
        }
        let unplaced = pending
            .iter()
            .map(|creation| creation.name.clone())
            .collect();
        ordered.extend(pending);
        Ok((ordered, unplaced))
    })
    .await
    .map_err(|error| PyroError::Database(error.to_string()))?
    .map_err(|error: ::duckdb::Error| PyroError::Database(super::error_text(error)))
}

async fn build_masker(
    backend: &dyn DatabaseBackend,
    req: &SqlDumpRequest,
    schema: &str,
    foreign_keys: &HashMap<String, Vec<ForeignKeyMetadata>>,
    writer: &mut DumpWriter,
) -> Result<Option<Masker>, PyroError> {
    let Some(masking) = req
        .masking
        .as_ref()
        .filter(|masking| !masking.rules.is_empty())
    else {
        return Ok(None);
    };
    let seed = crate::db::masking::resolve_seed(masking)?;
    let mut masker = Masker::new(masking, seed)?;
    if masker.is_empty() {
        return Ok(None);
    }
    masker.propagate_foreign_keys(foreign_keys);
    masker
        .align_fk_metadata(backend, schema, foreign_keys)
        .await;
    writer
        .write_str(&format!(
            "-- DATA MASKING: ACTIVE — {} column rule(s). Personal data in this file is synthetic.\n\n",
            masker.rule_count()
        ))
        .await?;
    Ok(Some(masker))
}

struct RowsOf<'a> {
    schema: &'a str,
    table: &'a str,
    columns: Vec<ColumnMetadata>,
    foreign_keys: &'a [ForeignKeyMetadata],
}

fn is_blob(column: &ColumnMetadata) -> bool {
    column.column_type.eq_ignore_ascii_case("BLOB")
}

/// Rows of a table as `INSERT`s of several rows. A row that references another of
/// the same table goes in a later `INSERT` than it.
async fn write_rows(
    backend: &dyn DatabaseBackend,
    source: &RowsOf<'_>,
    batch_size: usize,
    mut masker: Option<&mut Masker>,
    writer: &mut DumpWriter,
) -> Result<(u64, usize), PyroError> {
    let RowsOf { table, columns, .. } = source;
    if columns.is_empty() {
        return Ok((0, 0));
    }
    let table_ref = format!("{}.{}", quote_ident(source.schema), quote_ident(table));
    let selected: Vec<String> = columns
        .iter()
        .map(|column| {
            let name = format!("t.{}", quote_ident(&column.name));
            if is_blob(column) {
                format!("hex({name})")
            } else {
                name
            }
        })
        .collect();
    let selected = selected.join(", ");
    let names: Vec<String> = columns
        .iter()
        .map(|column| quote_ident(&column.name))
        .collect();
    let insert = format!(
        "INSERT INTO {} ({}) VALUES\n",
        quote_ident(table),
        names.join(", ")
    );

    let references = self_references(table, source.foreign_keys);
    let order = quote_ident(ORDER_TABLE);
    let (position, level, from) = if references.is_empty() {
        ("t.rowid", "0", format!("{table_ref} t"))
    } else {
        let levels = levels_query(&table_ref, &references);
        let sql = format!(
            "CREATE OR REPLACE TEMP TABLE {order} AS \
             SELECT id, level, row_number() OVER (ORDER BY level, id) - 1 AS position FROM ({levels})"
        );
        backend.execute_query(&sql, None).await?;
        (
            "o.position",
            "o.level",
            format!("{table_ref} t JOIN temp.{order} o ON o.id = t.rowid"),
        )
    };
    let last = fetch_rows(backend, &format!("SELECT max({position}) FROM {from}"))
        .await?
        .first()
        .and_then(|row| row.first().and_then(value_to_i64));

    let primary_key: Vec<String> = columns
        .iter()
        .filter(|column| column.column_key.eq_ignore_ascii_case("pri"))
        .map(|column| column.name.clone())
        .collect();
    let plan = masker
        .as_deref_mut()
        .filter(|masker| masker.has_rules_for(table))
        .map(|masker| {
            let typed: Vec<(String, String)> = columns
                .iter()
                .map(|column| (column.name.clone(), column.column_type.clone()))
                .collect();
            masker.column_plan(table, &typed, &primary_key)
        });
    let masked = plan
        .as_ref()
        .map_or(0, |plan| plan.iter().flatten().count());

    let mut total = 0u64;
    let mut in_batch = 0usize;
    let mut batch_level = Value::Null;
    let mut from_position = 0i64;
    while last.is_some_and(|last| from_position <= last) {
        let until = from_position + CHUNK_ROWS;
        let sql = format!(
            "SELECT {level}, {selected} FROM {from} \
             WHERE {position} >= {from_position} AND {position} < {until} ORDER BY {position}"
        );
        for row in fetch_rows(backend, &sql).await? {
            let (row_level, cells) = row.split_first().unwrap_or((&Value::Null, &[]));
            let values: Vec<String> = cells
                .iter()
                .zip(columns)
                .enumerate()
                .map(|(index, (cell, column))| {
                    let rule = plan
                        .as_ref()
                        .and_then(|plan| plan.get(index).copied().flatten());
                    match (rule, masker.as_deref()) {
                        (Some(rule), Some(masker)) => {
                            value_sql(&masker.mask_json(table, &column.name, rule, cell), false)
                        }
                        _ => value_sql(cell, is_blob(column)),
                    }
                })
                .collect();
            if total == 0 {
                writer
                    .write_str(&format!("-- Data for {}\n", one_line(table)))
                    .await?;
            }
            let opening = if in_batch == 0 {
                insert.clone()
            } else if in_batch == batch_size || batch_level != *row_level {
                in_batch = 0;
                format!(";\n{insert}")
            } else {
                ",\n".to_string()
            };
            writer
                .write_str(&format!("{opening}({})", values.join(", ")))
                .await?;
            batch_level = row_level.clone();
            in_batch += 1;
            total += 1;
        }
        from_position = until;
    }
    if total > 0 {
        writer.write_str(";\n\n").await?;
    }
    if !references.is_empty() {
        backend
            .execute_query(&format!("DROP TABLE temp.{order}"), None)
            .await?;
    }
    Ok((total, masked))
}

/// Literal that the column turns into its type; bytes come as hexadecimal digits.
fn value_sql(value: &Value, is_blob: bool) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(flag) => if *flag { "TRUE" } else { "FALSE" }.into(),
        Value::Number(number) => number.to_string(),
        Value::String(text) if is_blob => format!("from_hex('{text}')"),
        Value::String(text) => quote_text(text),
        other => quote_text(&other.to_string()),
    }
}

/// A sequence that already existed, or a dump without structure, must still
/// continue after the rows.
async fn write_sequence_positions(
    backend: &dyn DatabaseBackend,
    schema: &str,
    tables: &[String],
    writer: &mut DumpWriter,
) -> Result<(), PyroError> {
    let sql = format!(
        "SELECT table_name, column_name, column_default FROM duckdb_columns() \
         WHERE database_name = current_database() AND schema_name = {} \
             AND contains(lower(column_default), 'nextval(') \
         ORDER BY table_name, column_index",
        quote_text(schema)
    );
    for row in fetch_rows(backend, &sql).await? {
        let table = text(&row, 0);
        let advance = advance_sequence_here(schema, &text(&row, 2), &table, &text(&row, 1));
        if let (true, Some(sql)) = (tables.contains(&table), advance) {
            writer.write_str(&format!("{sql}\n")).await?;
        }
    }
    writer.write_str("\n").await
}
