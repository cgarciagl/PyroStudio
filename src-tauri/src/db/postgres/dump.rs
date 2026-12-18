//! Logical `.sql` dump of a PostgreSQL schema (PyroStudio's "database").
//!
//! The script is plain SQL that PyroStudio's restore (and `psql`) can replay
//! into any schema: object names are written unqualified, and it runs in an
//! order where every statement only needs what came before it:
//!
//! 1. enum types and domains
//! 2. sequences (not the ones behind identity columns)
//! 3. functions and procedures (`check_function_bodies = off`)
//! 4. tables with their columns, primary keys and checks, but no foreign keys
//! 5. data as multi-row `INSERT`s (`OVERRIDING SYSTEM VALUE` for identities)
//! 6. sequence positions (`setval`) and `OWNED BY`
//! 7. indexes, foreign keys and comments
//! 8. views and materialized views
//! 9. triggers
//!
//! Foreign keys are added after the data, so the restore needs neither
//! superuser rights (`session_replication_role`) nor a table order.

use std::time::Instant;

use serde_json::Value;

use super::introspector::{fetch_rows, literal, optional_text, sql_oid, table_ddl_parts, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, POSTGRES_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{SqlDumpRequest, SqlDumpSummary};
use crate::db::sql_dump::{extract_key, DumpWriter};
use crate::db::table::get_table_primary_key;

const CHUNK_ROWS: usize = 2000;

fn quote(name: &str) -> String {
    POSTGRES_DIALECT.quote_name(name)
}

/// `DROP <kind> IF EXISTS <name> CASCADE` limited to the schema the file is
/// restored into. A bare name would fall through the search path to
/// `public` when the target schema lacks the object, and CASCADE would then
/// wipe the source tables of a fresh-schema restore.
fn drop_in_current_schema(kind: &str, name: &str) -> String {
    format!(
        "DO $pyro_drop$ BEGIN EXECUTE format('DROP {kind} IF EXISTS %I.%I CASCADE', current_schema(), {}); END $pyro_drop$;\n",
        literal(name)
    )
}

fn schema_of(database: &str) -> &str {
    if database.trim().is_empty() {
        "public"
    } else {
        database.trim()
    }
}

/// Literal for a value read through the simple protocol. Quoted text is typed
/// by the target column, so it covers every type (`bytea` as `\x..`, arrays,
/// `jsonb`, ranges...).
pub(crate) fn value_sql(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(true) => "TRUE".into(),
        Value::Bool(false) => "FALSE".into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => POSTGRES_DIALECT.string_literal(s),
        other => POSTGRES_DIALECT.string_literal(&other.to_string()),
    }
}

struct DumpColumn {
    name: String,
    column_type: String,
    identity_always: bool,
}

struct DumpTable {
    name: String,
    oid: String,
    kind: String,
}

pub async fn write_dump(
    backend: &dyn DatabaseBackend,
    req: SqlDumpRequest,
    consistent_snapshot: bool,
) -> Result<SqlDumpSummary, PyroError> {
    let start = Instant::now();
    let schema = schema_of(&req.database).to_string();
    let schema_lit = literal(&schema);
    let mode = req.export_mode.as_str();
    let structure = mode == "structure_and_data" || mode == "structure_only";
    let data = mode == "structure_and_data" || mode == "data_only";
    let batch_size = req.insert_batch_size.unwrap_or(250).clamp(10, 5000);
    let mut warnings = Vec::new();

    let mut writer = DumpWriter::open(req.output_file_path.as_deref()).await?;

    // The schema leads the search path, so the catalog prints names
    // unqualified (`nextval('t_id_seq'::regclass)`, `ON t USING btree`).
    let version = backend
        .execute_query("SELECT version()", Some(&schema))
        .await
        .ok()
        .and_then(|r| r.rows.first().and_then(|row| row.first().cloned()))
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "PostgreSQL".into());

    let schema_setup = if req.include_create_database.unwrap_or(false) {
        format!(
            "CREATE SCHEMA IF NOT EXISTS {q};\nSET search_path TO {q}, public;\n\n",
            q = quote(&schema)
        )
    } else {
        String::new()
    };
    writer
        .write_str(&format!(
            "-- ----------------------------------------------------------------------------\n\
             -- PyroStudio Database Backup & Export (PostgreSQL)\n\
             -- Server Version: {}\n\
             -- Schema: {}\n\
             -- Export Mode: {mode}\n\
             -- Consistent Snapshot: {}\n\
             -- ----------------------------------------------------------------------------\n\n\
             SET client_encoding = 'UTF8';\n\
             SET standard_conforming_strings = on;\n\
             SET check_function_bodies = false;\n\n\
             {schema_setup}",
            version.replace(['\n', '\r'], " "),
            schema.replace(['\n', '\r'], " "),
            if consistent_snapshot {
                "ACTIVE (REPEATABLE READ)"
            } else {
                "NOT AVAILABLE"
            },
        ))
        .await?;

    // Relations of the schema, in creation order.
    let relations: Vec<DumpTable> = fetch_rows(
        backend,
        &format!(
            "SELECT c.relname::text, c.oid::text, c.relkind::text FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = {schema_lit} AND c.relkind IN ('r', 'p', 'v', 'm') \
             AND NOT c.relispartition \
             AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass \
                             AND d.objid = c.oid AND d.deptype = 'e') \
             ORDER BY c.oid"
        ),
    )
    .await?
    .iter()
    .map(|row| DumpTable {
        name: text(row, 0),
        oid: text(row, 1),
        kind: text(row, 2),
    })
    .filter(|t| match &req.tables {
        Some(selected) if !selected.is_empty() => {
            selected.iter().any(|s| s.eq_ignore_ascii_case(&t.name))
        }
        _ => true,
    })
    .collect();
    let (tables, views): (Vec<&DumpTable>, Vec<&DumpTable>) = relations
        .iter()
        .partition(|t| t.kind == "r" || t.kind == "p");
    let whole_schema = req.tables.as_ref().is_none_or(|t| t.is_empty());

    if structure && req.include_drop_table {
        writer.write_str("-- Drop existing objects\n").await?;
        for v in views.iter().rev() {
            let kind = if v.kind == "m" {
                "MATERIALIZED VIEW"
            } else {
                "VIEW"
            };
            writer
                .write_str(&drop_in_current_schema(kind, &v.name))
                .await?;
        }
        for t in tables.iter().rev() {
            writer
                .write_str(&drop_in_current_schema("TABLE", &t.name))
                .await?;
        }
        writer.write_str("\n").await?;
    }

    // 1-2. Types and sequences (only for a whole-schema dump).
    if structure && whole_schema {
        write_types(backend, &schema_lit, req.include_drop_table, &mut writer).await?;
        write_sequences(backend, &schema_lit, &mut writer).await?;
    }

    // 3. Functions and procedures.
    let mut total_routines = 0;
    let mut rowtype_routines: Vec<String> = Vec::new();
    if structure && req.include_routines && whole_schema {
        for row in fetch_rows(
            backend,
            &format!(
                "SELECT p.proname::text, pg_get_functiondef(p.oid), \
                    EXISTS (SELECT 1 FROM unnest(p.proargtypes::oid[] || p.prorettype \
                                || COALESCE(p.proallargtypes, '{{}}'::oid[])) AS sig(oid) \
                            JOIN pg_type ty ON ty.oid = sig.oid \
                            JOIN pg_class rc ON rc.oid = ty.typrelid \
                            WHERE rc.relkind <> 'c') \
                 FROM pg_proc p \
                 JOIN pg_namespace n ON n.oid = p.pronamespace \
                 WHERE n.nspname = {schema_lit} AND p.prokind IN ('f', 'p') \
                 AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_proc'::regclass \
                                 AND d.objid = p.oid AND d.deptype = 'e') \
                 ORDER BY p.oid"
            ),
        )
        .await?
        {
            total_routines += 1;
            let ddl = format!(
                "-- Routine {}\n{};\n\n",
                text(&row, 0),
                unqualify(text(&row, 1).trim_end(), &schema)
            );
            // A routine that takes or returns a table's row type (`SETOF
            // customer`) can only be created once that table exists.
            if matches!(text(&row, 2).as_str(), "true" | "t") {
                rowtype_routines.push(ddl);
            } else {
                writer.write_str(&ddl).await?;
            }
        }
    }

    // 4. Tables (foreign keys come after the data).
    let mut deferred: Vec<String> = Vec::new();
    let mut comments: Vec<String> = Vec::new();
    if structure {
        for t in &tables {
            let table_ref = quote(&t.name);
            let parts =
                table_ddl_parts(backend, &schema, &t.name, &table_ref, &t.oid, false).await?;
            writer
                .write_str(&format!(
                    "-- Table {}\n{}\n\n",
                    t.name,
                    unqualify(&parts.create, &schema)
                ))
                .await?;
            deferred.extend(parts.indexes.iter().map(|s| unqualify(s, &schema)));
            deferred.extend(parts.foreign_keys.iter().map(|s| unqualify(s, &schema)));
            if let Some(comment) = table_comment(backend, &t.oid).await? {
                comments.push(format!(
                    "COMMENT ON TABLE {table_ref} IS {};",
                    literal(&comment)
                ));
            }
            comments.extend(parts.comments);
        }
        for ddl in &rowtype_routines {
            writer.write_str(ddl).await?;
        }
    }

    // 5. Data.
    let mut total_rows: u64 = 0;
    let mut masker = build_masker(backend, &req, &schema, &mut writer).await?;
    let mut masked_columns = 0usize;
    if data {
        for t in &tables {
            let (rows, masked) = write_table_data(
                backend,
                &schema,
                t,
                batch_size,
                masker.as_mut(),
                &mut writer,
            )
            .await?;
            total_rows += rows;
            masked_columns += masked;
        }
    }

    // 6. Sequence positions.
    if data || structure {
        write_sequence_positions(backend, &schema_lit, &tables, structure, &mut writer).await?;
    }

    // 7. Indexes, foreign keys and comments.
    if structure {
        if !deferred.is_empty() {
            writer.write_str("-- Indexes and foreign keys\n").await?;
            for statement in &deferred {
                writer.write_str(statement).await?;
                writer.write_str("\n").await?;
            }
            writer.write_str("\n").await?;
        }
        for statement in &comments {
            writer.write_str(statement).await?;
            writer.write_str("\n").await?;
        }
    }

    // 8. Views.
    let mut total_views = 0;
    if structure && req.include_views {
        for v in &views {
            total_views += 1;
            let definition = fetch_rows(
                backend,
                &format!("SELECT pg_get_viewdef({}, true)", sql_oid(&v.oid)?),
            )
            .await?
            .first()
            .map(|row| text(row, 0))
            .unwrap_or_default();
            let definition = unqualify(definition.trim().trim_end_matches(';'), &schema);
            let statement = if v.kind == "m" {
                format!(
                    "CREATE MATERIALIZED VIEW {} AS\n{definition};",
                    quote(&v.name)
                )
            } else {
                format!(
                    "CREATE OR REPLACE VIEW {} AS\n{definition};",
                    quote(&v.name)
                )
            };
            writer
                .write_str(&format!("\n-- View {}\n{statement}\n", v.name))
                .await?;
            if let Some(comment) = table_comment(backend, &v.oid).await? {
                let kind = if v.kind == "m" {
                    "MATERIALIZED VIEW"
                } else {
                    "VIEW"
                };
                writer
                    .write_str(&format!(
                        "COMMENT ON {kind} {} IS {};\n",
                        quote(&v.name),
                        literal(&comment)
                    ))
                    .await?;
            }
        }
    } else if structure && !views.is_empty() {
        warnings.push(crate::tr!(
            "common.db_postgres_dump__b1",
            views_len = views.len()
        ));
    }

    // 9. Triggers.
    let mut total_triggers = 0;
    if structure && req.include_triggers {
        for t in &tables {
            for row in fetch_rows(
                backend,
                &format!(
                    "SELECT pg_get_triggerdef(oid, true) FROM pg_trigger \
                     WHERE tgrelid = {} AND NOT tgisinternal ORDER BY tgname",
                    sql_oid(&t.oid)?
                ),
            )
            .await?
            {
                total_triggers += 1;
                writer
                    .write_str(&format!("\n{};\n", unqualify(&text(&row, 0), &schema)))
                    .await?;
            }
        }
    }

    writer.write_str("\n-- Dump completed\n").await?;
    writer.flush().await?;
    let (file_size_bytes, sql_preview) = writer.finish(req.output_file_path.as_deref()).await;

    let mut tables_exported: Vec<String> = tables.iter().map(|t| t.name.clone()).collect();
    if req.include_views && structure {
        tables_exported.extend(views.iter().map(|v| v.name.clone()));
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

/// Drops the schema prefix that functions and triggers carry (`CREATE
/// FUNCTION pyro.f()`), so the script can be restored into another schema.
pub(crate) fn unqualify(definition: &str, schema: &str) -> String {
    let quoted = format!("{}.", quote(schema));
    let bare = format!("{schema}.");
    let mut out = definition.replace(&quoted, "");
    let is_plain = schema
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if is_plain {
        // Only whole identifiers: `x.pyro.t` or `apyro.t` stay.
        let mut result = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(pos) = rest.find(&bare) {
            let before = rest[..pos].chars().last();
            let boundary =
                before.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '"'));
            result.push_str(&rest[..pos]);
            if !boundary {
                result.push_str(&bare);
            }
            rest = &rest[pos + bare.len()..];
        }
        result.push_str(rest);
        out = result;
    }
    out
}

async fn table_comment(
    backend: &dyn DatabaseBackend,
    oid: &str,
) -> Result<Option<String>, PyroError> {
    Ok(fetch_rows(
        backend,
        &format!("SELECT obj_description({}, 'pg_class')", sql_oid(oid)?),
    )
    .await?
    .first()
    .and_then(|row| optional_text(row, 0))
    .filter(|c| !c.is_empty()))
}

/// Enum or domain of a schema with the statement that creates it.
pub(crate) struct SchemaType {
    /// `TYPE` or `DOMAIN`, as `DROP` spells it.
    pub kind: &'static str,
    pub name: String,
    pub create: String,
}

/// Enums and domains of `schema_lit`, in creation order.
pub(crate) async fn schema_types(
    backend: &dyn DatabaseBackend,
    schema_lit: &str,
) -> Result<Vec<SchemaType>, PyroError> {
    let enums = fetch_rows(
        backend,
        &format!(
            "SELECT t.typname::text, string_agg(quote_literal(e.enumlabel), ', ' ORDER BY e.enumsortorder) \
             FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace \
             JOIN pg_enum e ON e.enumtypid = t.oid \
             WHERE n.nspname = {schema_lit} GROUP BY t.oid, t.typname ORDER BY t.oid"
        ),
    )
    .await?;
    let domains = fetch_rows(
        backend,
        &format!(
            "SELECT t.typname::text, format_type(t.typbasetype, t.typtypmod), t.typdefault, \
                t.typnotnull::text, \
                (SELECT string_agg(' CONSTRAINT ' || quote_ident(c.conname) || ' ' || pg_get_constraintdef(c.oid, true), '' ORDER BY c.conname) \
                 FROM pg_constraint c WHERE c.contypid = t.oid AND c.contype <> 'n') \
             FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace \
             WHERE n.nspname = {schema_lit} AND t.typtype = 'd' ORDER BY t.oid"
        ),
    )
    .await?;
    let mut types = Vec::with_capacity(enums.len() + domains.len());
    for row in &enums {
        let name = text(row, 0);
        types.push(SchemaType {
            kind: "TYPE",
            create: format!("CREATE TYPE {} AS ENUM ({});", quote(&name), text(row, 1)),
            name,
        });
    }
    for row in &domains {
        let name = text(row, 0);
        let default = optional_text(row, 2)
            .map(|d| format!(" DEFAULT {d}"))
            .unwrap_or_default();
        // PostgreSQL 17 also lists NOT NULL as a constraint (contype 'n'); it is
        // written once, from typnotnull.
        let not_null = if text(row, 3) == "t" || text(row, 3) == "true" {
            " NOT NULL"
        } else {
            ""
        };
        types.push(SchemaType {
            kind: "DOMAIN",
            create: format!(
                "CREATE DOMAIN {} AS {}{default}{not_null}{};",
                quote(&name),
                text(row, 1),
                text(row, 4)
            ),
            name,
        });
    }
    Ok(types)
}

async fn write_types(
    backend: &dyn DatabaseBackend,
    schema_lit: &str,
    drop: bool,
    writer: &mut DumpWriter,
) -> Result<(), PyroError> {
    let types = schema_types(backend, schema_lit).await?;
    if types.is_empty() {
        return Ok(());
    }
    writer.write_str("-- Types\n").await?;
    for schema_type in &types {
        if drop {
            writer
                .write_str(&drop_in_current_schema(schema_type.kind, &schema_type.name))
                .await?;
        }
        writer.write_str(&schema_type.create).await?;
        writer.write_str("\n").await?;
    }
    writer.write_str("\n").await
}

/// Sequences created explicitly or by `serial`; identity sequences come
/// with their table.
async fn write_sequences(
    backend: &dyn DatabaseBackend,
    schema_lit: &str,
    writer: &mut DumpWriter,
) -> Result<(), PyroError> {
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT s.sequencename::text, format_type(q.seqtypid, NULL), s.start_value, s.increment_by, \
                s.min_value, s.max_value, s.cache_size, s.cycle::text \
             FROM pg_sequences s \
             JOIN pg_namespace n ON n.nspname = s.schemaname \
             JOIN pg_class c ON c.relname = s.sequencename AND c.relnamespace = n.oid \
             JOIN pg_sequence q ON q.seqrelid = c.oid \
             WHERE s.schemaname = {schema_lit} \
             AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.objid = c.oid AND d.deptype = 'i') \
             ORDER BY c.oid"
        ),
    )
    .await?;
    if rows.is_empty() {
        return Ok(());
    }
    writer.write_str("-- Sequences\n").await?;
    for row in &rows {
        let cycle = if text(row, 7) == "t" || text(row, 7) == "true" {
            " CYCLE"
        } else {
            ""
        };
        writer
            .write_str(&format!(
                "CREATE SEQUENCE IF NOT EXISTS {} AS {} START WITH {} INCREMENT BY {} MINVALUE {} MAXVALUE {} CACHE {}{cycle};\n",
                quote(&text(row, 0)),
                text(row, 1),
                text(row, 2),
                text(row, 3),
                text(row, 4),
                text(row, 5),
                text(row, 6),
            ))
            .await?;
    }
    writer.write_str("\n").await
}

/// Positions of every sequence of the dumped tables (and standalone ones),
/// and `OWNED BY` for `serial` sequences.
async fn write_sequence_positions(
    backend: &dyn DatabaseBackend,
    schema_lit: &str,
    tables: &[&DumpTable],
    structure: bool,
    writer: &mut DumpWriter,
) -> Result<(), PyroError> {
    // seq name, last value, owning table, owning column, identity?
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT c.relname::text, s.last_value, t.relname::text, a.attname::text, \
                COALESCE(d.deptype = 'i', false)::text \
             FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             JOIN pg_sequences s ON s.schemaname = n.nspname AND s.sequencename = c.relname \
             LEFT JOIN pg_depend d ON d.objid = c.oid AND d.classid = 'pg_class'::regclass \
                AND d.refclassid = 'pg_class'::regclass AND d.deptype IN ('a', 'i') \
             LEFT JOIN pg_class t ON t.oid = d.refobjid \
             LEFT JOIN pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid \
             WHERE n.nspname = {schema_lit} AND c.relkind = 'S' ORDER BY c.oid"
        ),
    )
    .await?;
    let dumped = |name: &str| tables.iter().any(|t| t.name == name);
    let mut out = String::new();
    for row in &rows {
        let owner = optional_text(row, 2);
        if owner.as_deref().is_some_and(|o| !dumped(o)) {
            continue;
        }
        let identity = text(row, 4) == "true" || text(row, 4) == "t";
        let sequence = if identity {
            // The identity sequence name is chosen by the server on restore.
            format!(
                "pg_get_serial_sequence({}, {})",
                literal(&quote(owner.as_deref().unwrap_or_default())),
                literal(&text(row, 3))
            )
        } else {
            literal(&quote(&text(row, 0)))
        };
        if structure && !identity {
            if let (Some(table), Some(column)) = (&owner, optional_text(row, 3)) {
                out.push_str(&format!(
                    "ALTER SEQUENCE {} OWNED BY {}.{};\n",
                    quote(&text(row, 0)),
                    quote(table),
                    quote(&column)
                ));
            }
        }
        if let Some(last) = optional_text(row, 1) {
            out.push_str(&format!("SELECT setval({sequence}, {last}, true);\n"));
        }
    }
    if !out.is_empty() {
        writer.write_str("-- Sequence positions\n").await?;
        writer.write_str(&out).await?;
        writer.write_str("\n").await?;
    }
    Ok(())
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

/// Rows of one table as multi-row `INSERT`s, read in key order (or `ctid`
/// order inside the snapshot for tables without a key).
async fn write_table_data(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &DumpTable,
    batch_size: usize,
    mut masker: Option<&mut crate::db::masking::Masker>,
    writer: &mut DumpWriter,
) -> Result<(u64, usize), PyroError> {
    let columns: Vec<DumpColumn> = fetch_rows(
        backend,
        &format!(
            "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod), (a.attidentity = 'a')::text \
             FROM pg_attribute a WHERE a.attrelid = {} AND a.attnum > 0 AND NOT a.attisdropped \
             AND a.attgenerated = '' ORDER BY a.attnum",
            sql_oid(&table.oid)?
        ),
    )
    .await?
    .iter()
    .map(|row| DumpColumn {
        name: text(row, 0),
        column_type: text(row, 1),
        identity_always: text(row, 2) == "true" || text(row, 2) == "t",
    })
    .collect();
    if columns.is_empty() {
        return Ok((0, 0));
    }
    let table_ref = quote(&table.name);
    let qualified = POSTGRES_DIALECT.qualify_table(Some(schema), &table.name)?;
    let column_list = columns
        .iter()
        .map(|c| quote(&c.name))
        .collect::<Vec<_>>()
        .join(", ");
    let overriding = if columns.iter().any(|c| c.identity_always) {
        " OVERRIDING SYSTEM VALUE"
    } else {
        ""
    };
    let pk = get_table_primary_key(backend, schema, &table.name)
        .await?
        .columns;
    let pk_quoted = pk.iter().map(|c| quote(c)).collect::<Vec<_>>();

    let mask_plan = masker
        .as_deref_mut()
        .filter(|m| m.has_rules_for(&table.name))
        .map(|m| {
            let cols: Vec<(String, String)> = columns
                .iter()
                .map(|c| (c.name.clone(), c.column_type.clone()))
                .collect();
            m.column_plan(&table.name, &cols, &pk)
        });
    let masked = mask_plan
        .as_ref()
        .map_or(0, |p| p.iter().filter(|r| r.is_some()).count());

    let mut total: u64 = 0;
    let mut in_batch = 0usize;
    let mut offset = 0usize;
    let mut last_key: Option<Vec<Value>> = None;
    loop {
        let sql = if pk.is_empty() {
            format!(
                "SELECT {column_list} FROM {qualified} ORDER BY ctid LIMIT {CHUNK_ROWS} OFFSET {offset}"
            )
        } else {
            let keys = pk_quoted.join(", ");
            let filter = match &last_key {
                Some(values) => {
                    let literals = values.iter().map(value_sql).collect::<Vec<_>>().join(", ");
                    format!(" WHERE ({keys}) > ({literals})")
                }
                None => String::new(),
            };
            format!(
                "SELECT {column_list} FROM {qualified}{filter} ORDER BY {keys} LIMIT {CHUNK_ROWS}"
            )
        };
        let chunk = backend
            .execute_query(&sql, Some(schema))
            .await
            .map_err(|e| {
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
        }
        if !pk.is_empty() {
            let last = chunk.rows.last().map(Vec::as_slice).unwrap_or(&[]);
            last_key = Some(extract_key(&chunk.columns, last, &pk)?);
        }
        for row in &chunk.rows {
            total += 1;
            let values = row
                .iter()
                .enumerate()
                .map(|(i, value)| {
                    let rule = mask_plan.as_ref().and_then(|p| p.get(i).copied().flatten());
                    match (rule, masker.as_deref(), columns.get(i)) {
                        (Some(rule), Some(m), Some(col)) => {
                            value_sql(&m.mask_json(&table.name, &col.name, rule, value))
                        }
                        _ => value_sql(value),
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            if in_batch == 0 {
                writer
                    .write_str(&format!(
                        "INSERT INTO {table_ref} ({column_list}){overriding} VALUES\n({values})"
                    ))
                    .await?;
                in_batch = 1;
            } else if in_batch < batch_size {
                writer.write_str(&format!(",\n({values})")).await?;
                in_batch += 1;
            } else {
                writer
                    .write_str(&format!(
                        ";\nINSERT INTO {table_ref} ({column_list}){overriding} VALUES\n({values})"
                    ))
                    .await?;
                in_batch = 1;
            }
        }
        offset += count;
        if count < CHUNK_ROWS {
            break;
        }
    }
    if in_batch > 0 {
        writer.write_str(";\n\n").await?;
    }
    Ok((total, masked))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_are_typed_by_their_column() {
        assert_eq!(value_sql(&json!(null)), "NULL");
        assert_eq!(value_sql(&json!(true)), "TRUE");
        assert_eq!(value_sql(&json!(42)), "42");
        assert_eq!(value_sql(&json!("it's \\x")), "'it''s \\x'");
    }

    #[test]
    fn schema_prefixes_are_removed_from_whole_identifiers_only() {
        assert_eq!(
            unqualify(
                "CREATE FUNCTION pyro.f() RETURNS int AS $$ SELECT 1 FROM pyro.t $$",
                "pyro"
            ),
            "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1 FROM t $$"
        );
        assert_eq!(
            unqualify("SELECT apyro.x, \"pyro\".y", "pyro"),
            "SELECT apyro.x, y"
        );
        assert_eq!(
            unqualify(
                "CREATE TRIGGER t BEFORE INSERT ON \"Mi Esquema\".t",
                "Mi Esquema"
            ),
            "CREATE TRIGGER t BEFORE INSERT ON t"
        );
    }
}
