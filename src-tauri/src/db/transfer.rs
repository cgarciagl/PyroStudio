//! Cross-connection and cross-engine object & data migration (Data Transfer).
//!
//! Supports migrating tables (structure, data, or both), views, routines,
//! triggers, and events between any two connections (active or saved),
//! including across different engines (`MySql` <-> `Sqlite`).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Instant;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Emitter;

use super::backend::{AppendRows, DatabaseBackend};
use super::connection::create_standalone_session;
use super::dialect::{Dialect, POSTGRES_DIALECT, SQLITE_DIALECT};
use super::diff::fetch_schema_views;
use super::duckdb::transfer::{continue_numbering, Staging};
use super::engine::DbEngine;
use super::error::PyroError;
use super::event::{get_event_definition, list_events};
use super::features::EngineFeature;
use super::introspect::introspector;
use super::models::{
    ColumnMetadata, ConnectionConfig, DatabaseSchema, EventMetadata, ForeignKeyMetadata,
    IndexColumn, IndexMetadata, RoutineMetadata, TableMetadata, TriggerMetadata,
};
use super::param_query::{ParamQuery, SqlParam};
use super::read_only::read_only_error;
use super::routine::{get_routine_definition, list_routines};
use super::row_filter::target_database;
use super::schema_design::is_safe_expression;
use super::schema_design::{
    column_sql, design_column, foreign_key_clause, is_generated_extra, DesignColumn,
    DesignForeignKey,
};
use super::sql_dump::{format_sql_value_typed_with_dialect, is_binary_column_type};
use super::state::DbState;
use super::table::truncate_table;
use super::trigger::{get_trigger_definition, list_triggers};
pub use super::type_mapping::map_column_type;
use super::type_mapping::{parse_type, translate_default, LogicalType};

pub const PROGRESS_EVENT: &str = "transfer-progress";
const DEFAULT_BATCH_SIZE: usize = 250;
const MAX_BATCH_SIZE: usize = 2000;
/// Approximate in-memory JSON payload per Firebird transfer batch.
const MAX_TRANSFER_BATCH_BYTES: usize = 16 * 1024 * 1024;

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

pub fn init_progress(app: tauri::AppHandle) {
    let _ = APP.set(app);
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferProgressEvent {
    pub transfer_id: String,
    pub phase: String,
    pub current_object: String,
    pub completed_objects: usize,
    pub total_objects: usize,
    pub current_rows: u64,
    pub total_rows_transferred: u64,
    pub status: String,
    pub message: String,
}

fn emit_progress(event: TransferProgressEvent) {
    if let Some(app) = APP.get() {
        let _ = app.emit(PROGRESS_EVENT, event);
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferDatabaseCatalog {
    pub engine: DbEngine,
    pub databases: Vec<DatabaseSchema>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferObjectsCatalog {
    pub engine: DbEngine,
    pub tables: Vec<TableMetadata>,
    pub views: Vec<String>,
    pub routines: Vec<RoutineMetadata>,
    pub triggers: Vec<TriggerMetadata>,
    pub events: Vec<EventMetadata>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TableTransferMode {
    StructureAndData,
    StructureOnly,
    DataOnly,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TableTransferItem {
    pub name: String,
    pub mode: TableTransferMode,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RoutineTransferItem {
    pub name: String,
    pub routine_type: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct TransferOptions {
    pub drop_existing: bool,
    pub create_if_not_exists: bool,
    pub truncate_before_insert: bool,
    pub disable_foreign_keys: bool,
    pub continue_on_error: bool,
    pub batch_size: usize,
    #[serde(default = "default_true")]
    pub verify_after_transfer: bool,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self {
            drop_existing: false,
            create_if_not_exists: true,
            truncate_before_insert: false,
            disable_foreign_keys: true,
            continue_on_error: true,
            batch_size: DEFAULT_BATCH_SIZE,
            verify_after_transfer: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransferRequest {
    pub transfer_id: String,
    #[serde(default)]
    pub source_connection: Option<ConnectionConfig>,
    pub source_database: String,
    #[serde(default)]
    pub target_connection: Option<ConnectionConfig>,
    pub target_database: String,
    #[serde(default)]
    pub tables: Vec<TableTransferItem>,
    #[serde(default)]
    pub views: Vec<String>,
    #[serde(default)]
    pub routines: Vec<RoutineTransferItem>,
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub options: TransferOptions,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferPreview {
    pub source_engine: DbEngine,
    pub target_engine: DbEngine,
    pub cross_engine: bool,
    pub warnings: Vec<String>,
    pub statements: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferItemResult {
    pub object_type: String,
    pub name: String,
    pub status: String,
    pub rows_transferred: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ColumnDiscrepancy {
    pub column: String,
    pub row_index: usize,
    pub source_value: String,
    pub target_value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableVerificationResult {
    pub table: String,
    pub verified: bool,
    pub source_rows: u64,
    pub target_rows: u64,
    pub sampled_rows: usize,
    pub column_discrepancies: Vec<ColumnDiscrepancy>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferResult {
    pub source_engine: DbEngine,
    pub target_engine: DbEngine,
    pub total_objects: usize,
    pub succeeded: usize,
    pub warnings: usize,
    pub failed: usize,
    pub total_rows_transferred: u64,
    pub elapsed_ms: u64,
    pub items: Vec<TransferItemResult>,
    /// `"verified"`, `"discrepancy"`, or `"skipped"`.
    pub verification_status: String,
    pub verifications: Vec<TableVerificationResult>,
}

struct OpenedEndpoints {
    source_standalone: Option<super::state::ActiveSession>,
    target_standalone: Option<super::state::ActiveSession>,
    active: Option<super::state::ActiveSession>,
}

impl OpenedEndpoints {
    async fn open(
        source_cfg: Option<ConnectionConfig>,
        target_cfg: Option<ConnectionConfig>,
        state: &DbState,
    ) -> Result<Self, PyroError> {
        let source_standalone = match source_cfg {
            Some(cfg) => Some(create_standalone_session(cfg).await?),
            None => None,
        };
        let target_standalone = match target_cfg {
            Some(cfg) => match create_standalone_session(cfg).await {
                Ok(sess) => Some(sess),
                Err(err) => {
                    if let Some(s) = source_standalone {
                        s.backend.close().await;
                    }
                    return Err(err);
                }
            },
            None => None,
        };
        let active = if source_standalone.is_none() || target_standalone.is_none() {
            match super::service::get_session(state).await {
                Ok(sess) => Some(sess),
                Err(err) => {
                    if let Some(s) = source_standalone {
                        s.backend.close().await;
                    }
                    if let Some(t) = target_standalone {
                        t.backend.close().await;
                    }
                    return Err(err);
                }
            }
        } else {
            None
        };
        Ok(Self {
            source_standalone,
            target_standalone,
            active,
        })
    }

    fn source(&self) -> &dyn DatabaseBackend {
        self.source_standalone
            .as_ref()
            .map(|s| &s.backend)
            .or(self.active.as_ref().map(|s| &s.backend))
            .expect("source backend must exist")
    }

    fn target(&self) -> &dyn DatabaseBackend {
        self.target_standalone
            .as_ref()
            .map(|s| &s.backend)
            .or(self.active.as_ref().map(|s| &s.backend))
            .expect("target backend must exist")
    }

    fn target_config(&self) -> &ConnectionConfig {
        self.target_standalone
            .as_ref()
            .map(|s| &s.config)
            .or(self.active.as_ref().map(|s| &s.config))
            .expect("target config must exist")
    }

    async fn close(self) {
        if let Some(s) = self.source_standalone {
            s.backend.close().await;
        }
        if let Some(t) = self.target_standalone {
            t.backend.close().await;
        }
    }
}

pub async fn inspect_transfer_databases(
    connection: Option<ConnectionConfig>,
    state: &DbState,
) -> Result<TransferDatabaseCatalog, PyroError> {
    if let Some(cfg) = connection {
        let session = create_standalone_session(cfg).await?;
        let engine = session.backend.engine();
        let res = introspector(&session.backend)
            .list_databases(&session.backend)
            .await;
        session.backend.close().await;
        Ok(TransferDatabaseCatalog {
            engine,
            databases: res?,
        })
    } else {
        let session = super::service::get_session(state).await?;
        let engine = session.backend.engine();
        let databases = introspector(&session.backend)
            .list_databases(&session.backend)
            .await?;
        Ok(TransferDatabaseCatalog { engine, databases })
    }
}

pub async fn inspect_transfer_objects(
    connection: Option<ConnectionConfig>,
    database: String,
    state: &DbState,
) -> Result<TransferObjectsCatalog, PyroError> {
    if let Some(cfg) = connection {
        let session = create_standalone_session(cfg).await?;
        let res = read_objects_catalog(&session.backend, &database).await;
        session.backend.close().await;
        res
    } else {
        let session = super::service::get_session(state).await?;
        read_objects_catalog(&session.backend, &database).await
    }
}

async fn read_objects_catalog(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<TransferObjectsCatalog, PyroError> {
    let engine = backend.engine();
    let schema = introspector(backend);
    let all_tables = schema.list_tables(backend, database).await?;

    let mut tables = Vec::new();
    let mut views = Vec::new();
    for t in all_tables {
        if t.table_type.to_ascii_uppercase().contains("VIEW") {
            views.push(t.name);
        } else {
            tables.push(t);
        }
    }

    let features = EngineFeature::supported_by(engine);
    let routines = if features.contains(&EngineFeature::Routines) {
        list_routines(backend, database, None)
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    // PostgreSQL triggers call a function, so they are only offered where
    // functions can be copied too.
    let triggers = if engine == DbEngine::Postgres && !features.contains(&EngineFeature::Routines) {
        Vec::new()
    } else {
        list_triggers(backend, database, None)
            .await
            .unwrap_or_default()
    };

    let events = if features.contains(&EngineFeature::Events) {
        list_events(backend, database).await.unwrap_or_default()
    } else {
        Vec::new()
    };

    Ok(TransferObjectsCatalog {
        engine,
        tables,
        views,
        routines,
        triggers,
        events,
    })
}

// ─── Cross-Engine Type & DDL Translation ─────────────────────────────────────

/// Name of an object or column in the target. Oracle and Firebird fold
/// unquoted identifiers to UPPERCASE; the other engines fold them to lowercase.
/// Preserve explicitly mixed-case names, but translate names that clearly came
/// from an engine's default folding convention.
pub(crate) fn target_case(source: DbEngine, target: DbEngine, name: &str) -> String {
    use DbEngine::{Firebird, Oracle};
    let source_folds_upper = matches!(source, Oracle | Firebird);
    let target_folds_upper = matches!(target, Oracle | Firebird);
    let has_letters = name.chars().any(char::is_alphabetic);

    if source_folds_upper
        && !target_folds_upper
        && has_letters
        && !name.chars().any(char::is_lowercase)
    {
        name.to_lowercase()
    } else if target_folds_upper
        && !source_folds_upper
        && has_letters
        && !name.chars().any(char::is_uppercase)
    {
        name.to_uppercase()
    } else {
        name.to_string()
    }
}

fn qi(engine: DbEngine, name: &str) -> Result<String, PyroError> {
    engine.dialect().quote_identifier(name)
}

fn qualify(engine: DbEngine, database: &str, object: &str) -> Result<String, PyroError> {
    let db_arg = target_database(database);
    engine.dialect().qualify_table(db_arg, object)
}

/// Builds the DDL statements (DROP optional + CREATE TABLE + CREATE INDEX) for a table
/// in `target_engine`, translating types and constraints when `source_engine != target_engine`.
pub fn build_table_ddl(
    source_engine: DbEngine,
    target_engine: DbEngine,
    target_db: &str,
    table_name: &str,
    columns: &[ColumnMetadata],
    indexes: &[IndexMetadata],
    fks: &[ForeignKeyMetadata],
    options: &TransferOptions,
) -> Result<(Vec<String>, Vec<String>), PyroError> {
    let (mut stmts, deferred, warnings) = build_table_ddl_parts(
        source_engine,
        target_engine,
        target_db,
        table_name,
        columns,
        indexes,
        fks,
        options,
    )?;
    stmts.extend(deferred);
    Ok((stmts, warnings))
}

/// Like [`build_table_ddl`], but the foreign keys that must wait until every
/// table exists come apart: PostgreSQL checks that the referenced table
/// exists when the constraint is created and cannot turn that check off.
#[allow(clippy::too_many_arguments)]
fn build_table_ddl_parts(
    source_engine: DbEngine,
    target_engine: DbEngine,
    target_db: &str,
    table_name: &str,
    columns: &[ColumnMetadata],
    indexes: &[IndexMetadata],
    fks: &[ForeignKeyMetadata],
    options: &TransferOptions,
) -> Result<(Vec<String>, Vec<String>, Vec<String>), PyroError> {
    let mut warnings = Vec::new();
    let mut stmts = Vec::new();
    let mut deferred = Vec::new();
    let cross_engine = source_engine != target_engine;

    // Names in the target's case (see `target_case`).
    let rename = |name: &str| target_case(source_engine, target_engine, name);
    let table_name = &rename(table_name);
    let columns: &[ColumnMetadata] = &columns
        .iter()
        .map(|c| ColumnMetadata {
            name: rename(&c.name),
            ..c.clone()
        })
        .collect::<Vec<_>>();
    let indexes: &[IndexMetadata] = &indexes
        .iter()
        .map(|i| IndexMetadata {
            key_name: rename(&i.key_name),
            columns: i
                .columns
                .iter()
                .map(|c| IndexColumn {
                    column_name: if c.column_name.contains('(') {
                        c.column_name.clone()
                    } else {
                        rename(&c.column_name)
                    },
                    ..c.clone()
                })
                .collect(),
            ..i.clone()
        })
        .collect::<Vec<_>>();
    let fks: &[ForeignKeyMetadata] = &fks
        .iter()
        .map(|f| ForeignKeyMetadata {
            name: rename(&f.name),
            column_name: rename(&f.column_name),
            referenced_table: rename(&f.referenced_table),
            referenced_column: rename(&f.referenced_column),
            ..f.clone()
        })
        .collect::<Vec<_>>();

    let table_ref = qualify(target_engine, target_db, table_name)?;
    if options.drop_existing {
        stmts.push(format!("DROP TABLE IF EXISTS {table_ref};"));
    }

    // Determine columns referenced by PK or indexes so SQLite->MySQL TEXT columns become VARCHAR(255)
    let mut indexed_cols: HashSet<String> = HashSet::new();
    for col in columns {
        if col.column_key.eq_ignore_ascii_case("pri") {
            indexed_cols.insert(col.name.to_ascii_lowercase());
        }
    }
    for idx in indexes {
        for c in &idx.columns {
            indexed_cols.insert(c.column_name.to_ascii_lowercase());
        }
    }
    for fk in fks {
        indexed_cols.insert(fk.column_name.to_ascii_lowercase());
    }

    let mut design_cols: Vec<DesignColumn> = Vec::new();
    let mut generated_cols: Vec<String> = Vec::new();

    for col in columns {
        if is_generated_extra(&col.extra) {
            generated_cols.push(col.name.clone());
            continue;
        }
        let mut dc = design_column(source_engine, col.clone(), true);
        if cross_engine {
            let is_idx = indexed_cols.contains(&col.name.to_ascii_lowercase());
            dc.column_type = map_column_type(source_engine, target_engine, &dc.column_type, is_idx);
            let (def_val, def_expr) = translate_default(
                source_engine,
                target_engine,
                dc.default_value,
                dc.default_is_expression,
            );
            dc.default_value = def_val;
            dc.default_is_expression = def_expr;
            if let Some(dropped) = adapt_cross_engine_default(target_engine, &mut dc) {
                warnings.push(crate::tr!(
                    "db.transfer.__1",
                    table_name = table_name,
                    dropped = dropped,
                    name = dc.name,
                    v1 = target_engine.display_name()
                ));
            }
            if target_engine == DbEngine::MySql
                && (dc.column_type.eq_ignore_ascii_case("TEXT")
                    || dc.column_type.eq_ignore_ascii_case("LONGTEXT"))
                && dc.default_value.is_some()
                && !dc.default_is_expression
            {
                dc.column_type = "VARCHAR(255)".to_string();
            }
            let rules = target_engine.dialect().ddl();
            if !rules.on_update {
                dc.on_update = None;
            }
            if !rules.column_charset {
                dc.collation = None;
                dc.charset = None;
            }
            if !rules.inline_column_comments {
                dc.comment.clear();
            }
        }
        design_cols.push(dc);
    }

    if !generated_cols.is_empty() {
        warnings.push(crate::tr!(
            "db.transfer._b1",
            table_name = table_name,
            v0 = generated_cols.join(", ")
        ));
    }

    let pk_cols: Vec<String> = design_cols
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.clone())
        .collect();

    // SQLite only supports AUTOINCREMENT on a single INTEGER PRIMARY KEY column.
    let single_pk = pk_cols.len() == 1;
    for dc in &mut design_cols {
        if target_engine.dialect().ddl().auto_increment_is_primary_key && dc.auto_increment {
            if !single_pk || !dc.primary_key {
                dc.auto_increment = false;
                warnings.push(crate::tr!(
                    "db.transfer._b2",
                    table_name = table_name,
                    name = dc.name
                ));
            } else {
                dc.column_type = "INTEGER".to_string();
            }
        }
    }

    let has_inline_sqlite_pk = target_engine.dialect().ddl().auto_increment_is_primary_key
        && design_cols
            .iter()
            .any(|c| c.primary_key && c.auto_increment);

    if target_engine == DbEngine::DuckDb {
        // DuckDB numbers rows with a sequence that has to exist before the table.
        for dc in &mut design_cols {
            let takes_numbers = dc.auto_increment
                || dc
                    .default_value
                    .as_deref()
                    .is_some_and(super::duckdb::introspector::is_sequence_default);
            if takes_numbers {
                let (create, default) =
                    super::duckdb::design::new_sequence(target_db, table_name, &dc.name);
                stmts.push(create);
                dc.auto_increment = false;
                dc.default_value = Some(default);
                dc.default_is_expression = true;
            }
        }
    }

    let mut lines: Vec<String> = design_cols
        .iter()
        .map(|c| format!("  {}", column_sql(target_engine, c, true)))
        .collect();

    if !pk_cols.is_empty() && !has_inline_sqlite_pk {
        let pk_list = pk_cols
            .iter()
            .map(|c| qi(target_engine, c))
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        lines.push(format!("  PRIMARY KEY ({pk_list})"));
    }

    // A foreign key of DuckDB needs a constraint: a unique index is not enough.
    let constraints_only = target_engine == DbEngine::DuckDb;
    for idx in indexes
        .iter()
        .filter(|i| constraints_only && is_plain_unique(i))
    {
        let columns = idx
            .columns
            .iter()
            .map(|c| qi(target_engine, &c.column_name))
            .collect::<Result<Vec<_>, _>>()?;
        lines.push(format!("  UNIQUE ({})", columns.join(", ")));
    }

    // Foreign keys (group multi-column FKs by constraint name preserving order)
    let mut grouped_fks: Vec<DesignForeignKey> = Vec::new();
    for fk in fks {
        if let Some(existing) = grouped_fks.iter_mut().find(|g| g.name == fk.name) {
            existing.columns.push(fk.column_name.clone());
            existing
                .referenced_columns
                .push(fk.referenced_column.clone());
        } else {
            grouped_fks.push(DesignForeignKey {
                name: fk.name.clone(),
                columns: vec![fk.column_name.clone()],
                referenced_table: fk.referenced_table.clone(),
                referenced_columns: vec![fk.referenced_column.clone()],
                on_delete: fk.delete_rule.clone(),
                on_update: fk.update_rule.clone(),
                // The copy lands elsewhere: keys stay inside the copied schema.
                referenced_schema: None,
            });
        }
    }
    // These engines have no switch to stop checking foreign keys.
    let defer_fks = matches!(
        target_engine,
        DbEngine::Postgres | DbEngine::SqlServer | DbEngine::Oracle | DbEngine::Firebird
    );
    for dfk in &grouped_fks {
        let clause = foreign_key_clause(target_engine, dfk);
        if defer_fks {
            deferred.push(format!("ALTER TABLE {table_ref} ADD {clause};"));
        } else {
            lines.push(format!("  {clause}"));
        }
    }

    let if_not_exists = if !options.drop_existing && options.create_if_not_exists {
        "IF NOT EXISTS "
    } else {
        ""
    };

    let create_sql = format!(
        "CREATE TABLE {if_not_exists}{table_ref} (\n{}\n){};",
        lines.join(",\n"),
        target_engine.dialect().ddl().create_table_options
    );
    stmts.push(create_sql);

    // Secondary indexes
    for idx in indexes {
        if idx.is_primary || (constraints_only && is_plain_unique(idx)) {
            continue;
        }
        // Expression entries (Oracle function-based indexes) only travel
        // to Oracle.
        if idx.columns.iter().any(|c| c.column_name.contains('(')) {
            let expressions_fit = source_engine == DbEngine::Oracle
                && target_engine == DbEngine::Oracle
                && idx
                    .columns
                    .iter()
                    .all(|c| !c.column_name.contains('(') || is_safe_expression(&c.column_name));
            if !expressions_fit {
                warnings.push(crate::tr!(
                    "db.transfer.__2",
                    table_name = table_name,
                    key_name = idx.key_name
                ));
                continue;
            }
        }
        let col_list = idx
            .columns
            .iter()
            .map(|c| {
                if c.column_name.contains('(') {
                    // `"SOURCE"."F"(...)`: the function of the target schema.
                    Ok(super::oracle::sql::strip_function_owner(&c.column_name))
                } else {
                    qi(target_engine, &c.column_name)
                }
            })
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        if col_list.is_empty() {
            continue;
        }
        let index_kind = idx.index_type.to_ascii_uppercase();
        let unique = if idx.is_unique {
            "UNIQUE "
        } else if target_engine == DbEngine::MySql
            && source_engine == DbEngine::MySql
            && (index_kind == "FULLTEXT" || index_kind == "SPATIAL")
        {
            // A plain index over TEXT columns exceeds InnoDB's key length.
            if index_kind == "FULLTEXT" {
                "FULLTEXT "
            } else {
                "SPATIAL "
            }
        } else {
            ""
        };
        if target_engine.dialect().ddl().index_names_per_schema {
            // Index names are schema-wide; prefix with table name if generic
            // Same engine: the names were already unique in the schema.
            let idx_name = if !cross_engine || idx.key_name.starts_with(&format!("{table_name}_")) {
                idx.key_name.clone()
            } else {
                format!("{table_name}_{}", idx.key_name)
            };
            // SQLite qualifies the index name and leaves the table bare;
            // PostgreSQL and DuckDB create the index in the table's schema and
            // reject a qualified index name.
            let (q_idx, q_tbl) = if matches!(target_engine, DbEngine::Postgres | DbEngine::DuckDb) {
                (qi(target_engine, &idx_name)?, table_ref.clone())
            } else {
                (
                    qualify(target_engine, target_db, &idx_name)?,
                    qi(target_engine, table_name)?,
                )
            };
            stmts.push(format!(
                "CREATE {unique}INDEX IF NOT EXISTS {q_idx} ON {q_tbl} ({col_list});"
            ));
        } else {
            let q_idx = qi(target_engine, &idx.key_name)?;
            stmts.push(format!(
                "CREATE {unique}INDEX {q_idx} ON {table_ref} ({col_list});"
            ));
        }
    }

    let portable: Option<fn(&str) -> String> = match target_engine {
        DbEngine::Oracle => Some(super::oracle::sql::portable_ddl),
        DbEngine::Firebird => Some(super::firebird::sql::portable_ddl),
        _ => None,
    };
    if let Some(portable) = portable {
        stmts = stmts.iter().map(|s| portable(s)).collect();
        deferred = deferred.iter().map(|s| portable(s)).collect();
    }
    Ok((stmts, deferred, warnings))
}

/// Unique index over whole columns, which is the same as a `UNIQUE` constraint.
fn is_plain_unique(index: &IndexMetadata) -> bool {
    index.is_unique
        && !index.is_primary
        && !index.columns.is_empty()
        && !index.columns.iter().any(|c| c.column_name.contains('('))
}

/// Engines whose trigger names belong to the table, not to the schema.
fn triggers_belong_to_tables(engine: DbEngine) -> bool {
    matches!(engine, DbEngine::Postgres | DbEngine::DuckDb)
}

/// Enums and domains to create first when copying PostgreSQL tables to
/// PostgreSQL; empty for any other pair or a data-only copy.
async fn postgres_type_statements(
    source: &dyn DatabaseBackend,
    target_engine: DbEngine,
    request: &TransferRequest,
) -> Vec<super::postgres::dump::SchemaType> {
    let needs_structure = request
        .tables
        .iter()
        .any(|t| t.mode != TableTransferMode::DataOnly);
    if source.engine() != DbEngine::Postgres
        || target_engine != DbEngine::Postgres
        || !needs_structure
    {
        return Vec::new();
    }
    let schema_lit = POSTGRES_DIALECT.string_literal(request.source_database.trim());
    super::postgres::dump::schema_types(source, &schema_lit)
        .await
        .unwrap_or_default()
}

/// Fixes a translated default that the target engine would reject: `0`/`1`
/// on a BOOLEAN become `false`/`true`, UUID generators are renamed, and any
/// other function call is dropped (returned so the caller can warn).
fn adapt_cross_engine_default(target_engine: DbEngine, dc: &mut DesignColumn) -> Option<String> {
    let value = dc.default_value.clone()?;
    let trimmed = value.trim();
    if dc.column_type.eq_ignore_ascii_case("BOOLEAN") {
        let bare = trimmed.trim_matches('\'');
        if bare == "0" || bare == "1" {
            dc.default_value = Some(if bare == "1" { "true" } else { "false" }.into());
            dc.default_is_expression = true;
            return None;
        }
    }
    if !dc.default_is_expression {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let known = [
        "current_timestamp",
        "current_date",
        "(curdate())",
        "(datetime('now'))",
        "(date('now'))",
        "true",
        "false",
        "b'0'",
        "b'1'",
        "null",
    ];
    if known.contains(&lower.as_str()) {
        return None;
    }
    // Numbers, also PostgreSQL's `(0)::numeric` or `'-1'::integer`.
    let number = lower
        .split("::")
        .next()
        .unwrap_or("")
        .trim_matches(|c| c == '(' || c == ')' || c == '\'');
    if !number.is_empty() && number.parse::<f64>().is_ok() {
        dc.default_value = Some(number.to_string());
        dc.default_is_expression = false;
        return None;
    }
    if matches!(
        lower.as_str(),
        "gen_random_uuid()" | "uuid_generate_v4()" | "uuid()" | "(uuid())"
    ) {
        match target_engine {
            DbEngine::Postgres => {
                dc.default_value = Some("gen_random_uuid()".into());
                return None;
            }
            DbEngine::MySql => {
                dc.default_value = Some("(UUID())".into());
                return None;
            }
            DbEngine::Oracle => {
                dc.default_value = Some("SYS_GUID()".into());
                return None;
            }
            DbEngine::Firebird => {
                dc.default_value = Some("UUID_TO_CHAR(GEN_UUID())".into());
                return None;
            }
            DbEngine::SqlServer => {
                dc.default_value = Some("NEWID()".into());
                return None;
            }
            DbEngine::DuckDb => {
                dc.default_value = Some("uuid()".into());
                return None;
            }
            DbEngine::Sqlite => {}
        }
    }
    dc.default_value = None;
    dc.default_is_expression = false;
    Some(value)
}

fn adapt_view_sql(
    source_engine: DbEngine,
    target_engine: DbEngine,
    source_db: &str,
    target_db: &str,
    view_name: &str,
    definition: &str,
    materialized: bool,
    options: &TransferOptions,
) -> Result<(Vec<String>, Vec<String>), PyroError> {
    let mut warnings = Vec::new();
    let mut stmts = Vec::new();
    let view_ref = qualify(
        target_engine,
        target_db,
        &target_case(source_engine, target_engine, view_name),
    )?;
    // Only PostgreSQL has materialized views; elsewhere they become plain views.
    let keep_materialized = materialized && target_engine == DbEngine::Postgres;
    if materialized && !keep_materialized {
        warnings.push(crate::tr!(
            "db.transfer.__3",
            view_name = view_name,
            v0 = target_engine.display_name()
        ));
    }

    if options.drop_existing {
        let kind = if keep_materialized {
            "MATERIALIZED VIEW"
        } else {
            "VIEW"
        };
        stmts.push(format!("DROP {kind} IF EXISTS {view_ref};"));
    }

    let mut body = definition.trim().to_string();
    // SQLite and DuckDB keep the full `CREATE VIEW ... AS SELECT ...`
    if matches!(source_engine, DbEngine::Sqlite | DbEngine::DuckDb) {
        if let Some(pos) = body.to_ascii_uppercase().find(" AS ") {
            body = body[pos + 4..].trim().to_string();
        }
    }

    if source_engine != target_engine {
        warnings.push(crate::tr!(
            "db.transfer.__4",
            view_name = view_name,
            v0 = source_engine.display_name(),
            v1 = target_engine.display_name()
        ));
        let source_quote = source_engine.dialect().identifier_quote();
        let target_quote = target_engine.dialect().identifier_quote();
        if target_quote == '"' {
            // Strip `source_db`. qualifiers before converting the quotes
            let prefix = format!("`{source_db}`.");
            body = body.replace(&prefix, "");
        }
        if source_quote != target_quote {
            body = body.replace(source_quote, &target_quote.to_string());
        }
    } else if source_engine == DbEngine::MySql && !source_db.is_empty() && !target_db.is_empty() {
        let src_prefix = format!("`{source_db}`.");
        let tgt_prefix = format!("`{target_db}`.");
        body = body.replace(&src_prefix, &tgt_prefix);
    }

    let body = body.trim_end().trim_end_matches(';').trim_end().to_string();
    if keep_materialized {
        let if_not_exists = if !options.drop_existing && options.create_if_not_exists {
            "IF NOT EXISTS "
        } else {
            ""
        };
        stmts.push(format!(
            "CREATE MATERIALIZED VIEW {if_not_exists}{view_ref} AS {body};"
        ));
        return Ok((stmts, warnings));
    }
    if target_engine == DbEngine::Oracle {
        stmts = stmts
            .iter()
            .map(|s| super::oracle::sql::portable_ddl(s))
            .collect();
    } else if target_engine == DbEngine::Firebird {
        stmts = stmts
            .iter()
            .map(|s| super::firebird::sql::portable_ddl(s))
            .collect();
    }

    let view_rules = target_engine.dialect().ddl();
    let create_kw = if view_rules.create_or_replace_view && !options.drop_existing {
        "CREATE OR REPLACE VIEW"
    } else if !view_rules.create_or_replace_view
        && !options.drop_existing
        && options.create_if_not_exists
    {
        "CREATE VIEW IF NOT EXISTS"
    } else {
        "CREATE VIEW"
    };

    let create_view = format!("{create_kw} {view_ref} AS {body};");
    stmts.push(if target_engine == DbEngine::Firebird {
        super::firebird::sql::portable_ddl(&create_view)
    } else {
        create_view
    });
    Ok((stmts, warnings))
}

/// Routine and trigger DDL ready for the target of a same-engine copy:
/// MariaDB drops its `DEFINER`, PostgreSQL and DuckDB drop the source schema prefix
/// so the object lands in the target schema of the search path.
fn retarget_ddl(target_engine: DbEngine, ddl: &str, source_db: &str) -> String {
    match target_engine {
        DbEngine::MySql => strip_mysql_definer(ddl),
        DbEngine::Postgres | DbEngine::DuckDb if !source_db.trim().is_empty() => {
            super::postgres::dump::unqualify(ddl, source_db.trim())
        }
        _ => ddl.to_string(),
    }
}

fn strip_mysql_definer(ddl: &str) -> String {
    // Remove `DEFINER=`...`@`...`` clause so target users without SUPER privilege can create objects
    let upper = ddl.to_ascii_uppercase();
    if let Some(start) = upper.find("DEFINER=") {
        let rest = &ddl[start + 8..];
        let mut in_tick = false;
        let mut end_rel = 0;
        for (i, ch) in rest.char_indices() {
            if ch == '`' {
                in_tick = !in_tick;
            } else if ch.is_whitespace() && !in_tick {
                end_rel = i;
                break;
            }
        }
        if end_rel > 0 {
            let mut out = String::with_capacity(ddl.len());
            out.push_str(&ddl[..start]);
            out.push_str(rest[end_rel..].trim_start());
            return out;
        }
    }
    ddl.to_string()
}

pub async fn preview_transfer_plan(
    request: TransferRequest,
    state: &DbState,
) -> Result<TransferPreview, PyroError> {
    let endpoints = OpenedEndpoints::open(
        request.source_connection.clone(),
        request.target_connection.clone(),
        state,
    )
    .await?;

    let res = build_transfer_preview(endpoints.source(), endpoints.target(), &request).await;
    endpoints.close().await;
    res
}

async fn build_transfer_preview(
    source: &dyn DatabaseBackend,
    target: &dyn DatabaseBackend,
    request: &TransferRequest,
) -> Result<TransferPreview, PyroError> {
    let source_engine = source.engine();
    let target_engine = target.engine();
    let cross_engine = source_engine != target_engine;
    let mut warnings = Vec::new();
    let mut statements = Vec::new();

    let src_schema = introspector(source);
    let mut all_fks = src_schema
        .foreign_keys(source, &request.source_database)
        .await
        .unwrap_or_default();
    let mut deferred_fks: Vec<String> = Vec::new();
    statements.extend(
        postgres_type_statements(source, target_engine, request)
            .await
            .into_iter()
            .map(|t| t.create),
    );

    let mut tables = request.tables.clone();
    if target_engine == DbEngine::DuckDb {
        let plan = super::duckdb::transfer::LoadPlan::new(target, request, &all_fks).await?;
        warnings.extend(
            plan.tables
                .iter()
                .flat_map(|item| plan.warnings.get(&item.name).cloned().unwrap_or_default()),
        );
        tables = plan.tables;
        all_fks = plan.foreign_keys;
    }

    for item in &tables {
        if item.mode == TableTransferMode::DataOnly {
            if request.options.truncate_before_insert {
                let tref = qualify(
                    target_engine,
                    &request.target_database,
                    &target_case(source_engine, target_engine, &item.name),
                )?;
                statements.push(target_engine.dialect().truncate_table(&tref));
            }
            continue;
        }
        let cols = src_schema
            .table_columns(source, &request.source_database, &item.name)
            .await?;
        let indexes = src_schema
            .list_indexes(source, &request.source_database, &item.name)
            .await
            .unwrap_or_default();
        let fks = all_fks.get(&item.name).cloned().unwrap_or_default();
        let (ddl, later, w) = build_table_ddl_parts(
            source_engine,
            target_engine,
            &request.target_database,
            &item.name,
            &cols,
            &indexes,
            &fks,
            &request.options,
        )?;
        statements.extend(ddl);
        deferred_fks.extend(later);
        warnings.extend(w);
    }
    statements.extend(deferred_fks);

    if !request.views.is_empty() {
        let views_map = fetch_views_for_engine(source, &request.source_database).await?;
        for view_name in &request.views {
            if let Some(view) = views_map.get(view_name) {
                let (ddl, w) = adapt_view_sql(
                    source_engine,
                    target_engine,
                    &request.source_database,
                    &request.target_database,
                    view_name,
                    &view.definition,
                    view.materialized,
                    &request.options,
                )?;
                statements.extend(ddl);
                warnings.extend(w);
            }
        }
    }

    if cross_engine && (!request.routines.is_empty() || !request.events.is_empty()) {
        warnings.push(crate::tr!("db.transfer.__5"));
    }
    if cross_engine && !request.triggers.is_empty() {
        warnings.push(crate::tr!("db.transfer.__6"));
    }
    if cross_engine && target_engine == DbEngine::Oracle && !request.tables.is_empty() {
        warnings.push(crate::tr!("db.transfer.__7"));
    }

    Ok(TransferPreview {
        source_engine,
        target_engine,
        cross_engine,
        warnings,
        statements,
    })
}

/// View definition read from the source.
struct SourceView {
    definition: String,
    materialized: bool,
}

async fn fetch_views_for_engine(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HashMap<String, SourceView>, PyroError> {
    let plain = |map: HashMap<String, String>| {
        map.into_iter()
            .map(|(name, definition)| {
                (
                    name,
                    SourceView {
                        definition,
                        materialized: false,
                    },
                )
            })
            .collect::<HashMap<_, _>>()
    };
    match backend.engine() {
        DbEngine::Firebird => {
            let sql = "SELECT TRIM(RDB$RELATION_NAME), RDB$VIEW_SOURCE \
                 FROM RDB$RELATIONS \
                 WHERE RDB$VIEW_BLR IS NOT NULL AND COALESCE(RDB$SYSTEM_FLAG, 0) = 0";
            let res = backend.execute_query(sql, None).await?;
            let mut map = HashMap::new();
            for row in res.rows {
                if let (Some(name), Some(src)) = (
                    row.first().and_then(|v| v.as_str()),
                    row.get(1).and_then(|v| v.as_str()),
                ) {
                    let name = name.trim();
                    let q_name = crate::db::dialect::FIREBIRD_DIALECT.quote_name(name);
                    map.insert(
                        name.to_string(),
                        format!("CREATE OR ALTER VIEW {q_name} AS\n{};", src.trim()),
                    );
                }
            }
            Ok(plain(map))
        }
        DbEngine::SqlServer => {
            let schema = target_database(database).unwrap_or("dbo");
            let sql = format!(
                "SELECT o.name, m.definition \
                 FROM sys.objects o \
                 JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 JOIN sys.sql_modules m ON m.object_id = o.object_id \
                 WHERE s.name = {} AND o.type = 'V' AND m.definition IS NOT NULL",
                crate::db::dialect::SQLSERVER_DIALECT.string_literal(schema)
            );
            let res = backend.execute_query(&sql, Some(schema)).await?;
            let mut map = HashMap::new();
            for row in res.rows {
                if let (Some(name), Some(def)) = (
                    row.first().and_then(|v| v.as_str()),
                    row.get(1).and_then(|v| v.as_str()),
                ) {
                    map.insert(name.to_string(), def.trim().to_string());
                }
            }
            Ok(plain(map))
        }
        DbEngine::Sqlite => {
            let schema = target_database(database).unwrap_or("main");
            let q_schema = SQLITE_DIALECT.quote_identifier(schema)?;
            let sql = format!(
                "SELECT name, sql FROM {q_schema}.sqlite_master WHERE type = 'view' AND sql IS NOT NULL"
            );
            let res = backend.execute_query(&sql, Some(schema)).await?;
            let mut map = HashMap::new();
            for row in res.rows {
                if let (Some(name), Some(sql_def)) = (
                    row.first().and_then(|v| v.as_str()),
                    row.get(1).and_then(|v| v.as_str()),
                ) {
                    map.insert(name.to_string(), sql_def.to_string());
                }
            }
            Ok(plain(map))
        }
        DbEngine::DuckDb => {
            let sql = format!(
                "SELECT view_name, sql FROM duckdb_views() WHERE NOT internal \
                 AND database_name = current_database() AND schema_name = {}",
                crate::db::dialect::DUCKDB_DIALECT
                    .string_literal(super::duckdb::backend::schema_or_main(database))
            );
            let res = backend.execute_query(&sql, None).await?;
            Ok(plain(
                res.rows
                    .iter()
                    .filter_map(|row| {
                        Some((
                            row.first()?.as_str()?.to_string(),
                            row.get(1)?.as_str()?.to_string(),
                        ))
                    })
                    .collect(),
            ))
        }
        DbEngine::Postgres => {
            let mut map = plain(fetch_schema_views(backend, database).await?);
            // information_schema.views leaves out materialized views.
            let sql = format!(
                "SELECT matviewname::text, definition FROM pg_matviews WHERE schemaname = {}",
                backend.engine().dialect().string_literal(database)
            );
            if let Ok(res) = backend.execute_query(&sql, Some(database)).await {
                for row in res.rows {
                    if let (Some(name), Some(definition)) = (
                        row.first().and_then(|v| v.as_str()),
                        row.get(1).and_then(|v| v.as_str()),
                    ) {
                        map.insert(
                            name.to_string(),
                            SourceView {
                                definition: definition.to_string(),
                                materialized: true,
                            },
                        );
                    }
                }
            }
            Ok(map)
        }
        DbEngine::MySql => Ok(plain(fetch_schema_views(backend, database).await?)),
        DbEngine::Oracle => {
            let sql = format!(
                "SELECT view_name, text_vc FROM all_views WHERE owner = {}",
                super::oracle::introspector::owner_sql(database)
            );
            let res = backend.execute_query(&sql, None).await?;
            Ok(plain(
                res.rows
                    .iter()
                    .filter_map(|row| {
                        Some((
                            row.first()?.as_str()?.to_string(),
                            row.get(1)?.as_str()?.to_string(),
                        ))
                    })
                    .collect(),
            ))
        }
    }
}

pub async fn execute_data_transfer(
    request: TransferRequest,
    state: &DbState,
) -> Result<TransferResult, PyroError> {
    let endpoints = OpenedEndpoints::open(
        request.source_connection.clone(),
        request.target_connection.clone(),
        state,
    )
    .await?;

    if endpoints.target_config().read_only {
        endpoints.close().await;
        return Err(read_only_error(&crate::tr!("db.transfer.__8")));
    }

    let result = run_transfer(endpoints.source(), endpoints.target(), &request).await;
    endpoints.close().await;
    result
}

async fn set_foreign_keys_enabled(backend: &dyn DatabaseBackend, database: &str, enabled: bool) {
    let db_arg = target_database(database);
    let sql = backend.engine().dialect().foreign_key_checks(enabled);
    let _ = backend.execute_query(sql, db_arg).await;
}

pub(crate) async fn run_transfer(
    source: &dyn DatabaseBackend,
    target: &dyn DatabaseBackend,
    request: &TransferRequest,
) -> Result<TransferResult, PyroError> {
    let started = Instant::now();
    if target.engine() == DbEngine::DuckDb {
        // It always checks foreign keys: nothing to switch off in a session.
        return run_transfer_inner(source, target, request, started).await;
    }
    let same_sqlite_pool = target.engine() == DbEngine::Sqlite
        && std::ptr::eq(
            source as *const dyn DatabaseBackend as *const (),
            target as *const dyn DatabaseBackend as *const (),
        );
    if request.options.disable_foreign_keys && !same_sqlite_pool {
        if let Ok(session) = target.open_dedicated_session().await {
            let dedicated = crate::db::backend::DedicatedSessionBackend::new(target, session);
            set_foreign_keys_enabled(&dedicated, &request.target_database, false).await;
            let inner_res = run_transfer_inner(source, &dedicated, request, started).await;
            set_foreign_keys_enabled(&dedicated, &request.target_database, true).await;
            dedicated.release().await;
            return inner_res;
        }
    }

    if request.options.disable_foreign_keys {
        set_foreign_keys_enabled(target, &request.target_database, false).await;
    }

    let inner_res = run_transfer_inner(source, target, request, started).await;

    if request.options.disable_foreign_keys {
        set_foreign_keys_enabled(target, &request.target_database, true).await;
    }

    inner_res
}

async fn run_transfer_inner(
    source: &dyn DatabaseBackend,
    target: &dyn DatabaseBackend,
    request: &TransferRequest,
    started: Instant,
) -> Result<TransferResult, PyroError> {
    let source_engine = source.engine();
    let target_engine = target.engine();
    let cross_engine = source_engine != target_engine;
    let target_db_arg = target_database(&request.target_database);
    let batch_size = request.options.batch_size.clamp(1, MAX_BATCH_SIZE);

    let total_objects = request.tables.len()
        + request.views.len()
        + request.routines.len()
        + request.triggers.len()
        + request.events.len();

    let mut completed_objects = 0usize;
    let mut total_rows_transferred = 0u64;
    let mut items = Vec::with_capacity(total_objects);

    emit_progress(TransferProgressEvent {
        transfer_id: request.transfer_id.clone(),
        phase: "preparing".into(),
        current_object: String::new(),
        completed_objects: 0,
        total_objects,
        current_rows: 0,
        total_rows_transferred: 0,
        status: "running".into(),
        message: crate::tr!("db.transfer.__9").into(),
    });

    let src_schema = introspector(source);
    let mut all_fks = src_schema
        .foreign_keys(source, &request.source_database)
        .await
        .unwrap_or_default();

    let mut abort = false;
    let mut deferred_fks: Vec<(String, String)> = Vec::new();

    let mut tables = request.tables.clone();
    let mut plan_warnings: HashMap<String, Vec<String>> = HashMap::new();
    if target_engine == DbEngine::DuckDb && !tables.is_empty() {
        let plan = super::duckdb::transfer::LoadPlan::new(target, request, &all_fks).await?;
        plan.clear_target(target, request).await;
        tables = plan.tables;
        all_fks = plan.foreign_keys;
        plan_warnings = plan.warnings;
    }

    // 0. Enums and domains the PostgreSQL tables may use.
    for schema_type in postgres_type_statements(source, target_engine, request).await {
        if let Err(err) = target
            .execute_query(&schema_type.create, target_db_arg)
            .await
        {
            let message = err.to_string();
            if !message.contains("already exists") && !message.contains("ya existe") {
                items.push(TransferItemResult {
                    object_type: "type".into(),
                    name: schema_type.name.clone(),
                    status: "error".into(),
                    rows_transferred: 0,
                    message,
                });
            }
        }
    }

    // 1. Tables (structure + data)
    for item in &tables {
        if abort {
            break;
        }
        let mut table_rows = 0u64;
        let mut table_warnings = plan_warnings.remove(&item.name).unwrap_or_default();
        let mut table_err: Option<String> = None;

        emit_progress(TransferProgressEvent {
            transfer_id: request.transfer_id.clone(),
            phase: "structure".into(),
            current_object: item.name.clone(),
            completed_objects,
            total_objects,
            current_rows: 0,
            total_rows_transferred,
            status: "running".into(),
            message: crate::tr!("db.transfer._b3", name = item.name),
        });

        let cols_res = src_schema
            .table_columns(source, &request.source_database, &item.name)
            .await;

        let cols = match cols_res {
            Ok(c) => c,
            Err(err) => {
                let msg = err.to_string();
                items.push(TransferItemResult {
                    object_type: "table".into(),
                    name: item.name.clone(),
                    status: "error".into(),
                    rows_transferred: 0,
                    message: msg.clone(),
                });
                completed_objects += 1;
                if !request.options.continue_on_error {
                    abort = true;
                }
                continue;
            }
        };

        if item.mode != TableTransferMode::DataOnly {
            let indexes = src_schema
                .list_indexes(source, &request.source_database, &item.name)
                .await
                .unwrap_or_default();
            let fks = all_fks.get(&item.name).cloned().unwrap_or_default();
            match build_table_ddl_parts(
                source_engine,
                target_engine,
                &request.target_database,
                &item.name,
                &cols,
                &indexes,
                &fks,
                &request.options,
            ) {
                Ok((stmts, later, w)) => {
                    table_warnings.extend(w);
                    deferred_fks.extend(later.into_iter().map(|sql| (item.name.clone(), sql)));
                    for stmt in stmts {
                        if let Err(err) = target.execute_query(&stmt, target_db_arg).await {
                            table_err = Some(err.to_string());
                            break;
                        }
                    }
                }
                Err(err) => {
                    table_err = Some(err.to_string());
                }
            }
        }

        if table_err.is_none() && item.mode != TableTransferMode::StructureOnly {
            if request.options.truncate_before_insert {
                match qualify(
                    target_engine,
                    &request.target_database,
                    &target_case(source_engine, target_engine, &item.name),
                ) {
                    Ok(_) if target_engine == DbEngine::DuckDb => {
                        if let Err(err) =
                            truncate_table(target, &request.target_database, &item.name).await
                        {
                            table_err = Some(crate::tr!("db.transfer.__10", err = err));
                        }
                    }
                    Ok(tref) => {
                        let trunc_sql = target_engine.dialect().truncate_table(&tref);
                        if let Err(err) = target.execute_query(&trunc_sql, target_db_arg).await {
                            table_err = Some(crate::tr!("db.transfer.__10", err = err));
                        }
                    }
                    Err(err) => {
                        table_err = Some(err.to_string());
                    }
                }
            }

            if table_err.is_none() {
                match transfer_table_rows(
                    source,
                    target,
                    request,
                    &item.name,
                    &cols,
                    batch_size,
                    completed_objects,
                    total_objects,
                    total_rows_transferred,
                )
                .await
                {
                    Ok(rows) => {
                        table_rows = rows;
                        total_rows_transferred += rows;
                    }
                    Err(err) => {
                        table_err = Some(err.to_string());
                    }
                }
            }
        }

        completed_objects += 1;
        let (status, message) = if let Some(err) = table_err {
            if !request.options.continue_on_error {
                abort = true;
            }
            ("error".to_string(), err)
        } else if !table_warnings.is_empty() {
            (
                "warning".to_string(),
                crate::tr!(
                    "db.transfer._b4",
                    v0 = table_warnings.join(" "),
                    table_rows = table_rows
                ),
            )
        } else {
            (
                "success".to_string(),
                match item.mode {
                    TableTransferMode::StructureOnly => "Estructura creada".to_string(),
                    TableTransferMode::DataOnly => {
                        crate::tr!("db.transfer._b5", table_rows = table_rows)
                    }
                    TableTransferMode::StructureAndData => {
                        crate::tr!("db.transfer.__11", table_rows = table_rows)
                    }
                },
            )
        };

        emit_progress(TransferProgressEvent {
            transfer_id: request.transfer_id.clone(),
            phase: "data".into(),
            current_object: item.name.clone(),
            completed_objects,
            total_objects,
            current_rows: table_rows,
            total_rows_transferred,
            status: status.clone(),
            message: message.clone(),
        });

        items.push(TransferItemResult {
            object_type: "table".into(),
            name: item.name.clone(),
            status,
            rows_transferred: table_rows,
            message,
        });
    }

    // 1b. Foreign keys that had to wait for every table and its rows.
    for (table, sql) in &deferred_fks {
        if let Err(err) = target.execute_query(sql, target_db_arg).await {
            let message = crate::tr!("db.transfer.__12", err = err);
            match items
                .iter_mut()
                .find(|i| i.object_type == "table" && &i.name == table)
            {
                Some(item) => {
                    if item.status == "success" {
                        item.status = "warning".into();
                    }
                    item.message = format!("{} {message}", item.message);
                }
                None => items.push(TransferItemResult {
                    object_type: "table".into(),
                    name: table.clone(),
                    status: "warning".into(),
                    rows_transferred: 0,
                    message,
                }),
            }
        }
    }

    // 2. Views
    if !abort && !request.views.is_empty() {
        let views_map = fetch_views_for_engine(source, &request.source_database)
            .await
            .unwrap_or_default();
        for view_name in &request.views {
            if abort {
                break;
            }
            let mut status = "success".to_string();
            let mut message = crate::tr!("db.transfer._b6");

            if let Some(view) = views_map.get(view_name) {
                match adapt_view_sql(
                    source_engine,
                    target_engine,
                    &request.source_database,
                    &request.target_database,
                    view_name,
                    &view.definition,
                    view.materialized,
                    &request.options,
                ) {
                    Ok((stmts, w)) => {
                        for stmt in stmts {
                            if let Err(err) = target.execute_query(&stmt, target_db_arg).await {
                                status = if cross_engine { "warning" } else { "error" }.into();
                                message = err.to_string();
                                if !cross_engine && !request.options.continue_on_error {
                                    abort = true;
                                }
                                break;
                            }
                        }
                        if status == "success" && !w.is_empty() {
                            status = "warning".into();
                            message = w.join(" ");
                        }
                    }
                    Err(err) => {
                        status = "error".into();
                        message = err.to_string();
                        if !request.options.continue_on_error {
                            abort = true;
                        }
                    }
                }
            } else {
                status = "error".into();
                message = crate::tr!("db.transfer.__13").into();
            }

            completed_objects += 1;
            emit_progress(TransferProgressEvent {
                transfer_id: request.transfer_id.clone(),
                phase: "views".into(),
                current_object: view_name.clone(),
                completed_objects,
                total_objects,
                current_rows: 0,
                total_rows_transferred,
                status: status.clone(),
                message: message.clone(),
            });
            items.push(TransferItemResult {
                object_type: "view".into(),
                name: view_name.clone(),
                status,
                rows_transferred: 0,
                message,
            });
        }
    }

    // 3. Routines (Functions & Procedures)
    for r in &request.routines {
        if abort {
            break;
        }
        let (status, message) = if cross_engine {
            ("skipped".to_string(), crate::tr!("db.transfer.__14"))
        } else if !EngineFeature::supported_by(target_engine).contains(&EngineFeature::Routines) {
            (
                "skipped".to_string(),
                crate::tr!("db.transfer._b7", v0 = target_engine.display_name()),
            )
        } else {
            match get_routine_definition(source, &request.source_database, &r.name, &r.routine_type)
                .await
            {
                Ok(detail) => {
                    let mut ok = true;
                    let mut err_msg = String::new();
                    if request.options.drop_existing {
                        let r_ref = qualify(target_engine, &request.target_database, &r.name)?;
                        let kind = if r.routine_type.eq_ignore_ascii_case("PROCEDURE") {
                            "PROCEDURE"
                        } else {
                            "FUNCTION"
                        };
                        let _ = target
                            .execute_query(&format!("DROP {kind} IF EXISTS {r_ref}"), target_db_arg)
                            .await;
                    }
                    let ddl = retarget_ddl(target_engine, &detail.ddl, &request.source_database);
                    if let Err(err) = target.execute_query(&ddl, target_db_arg).await {
                        ok = false;
                        err_msg = err.to_string();
                        if !request.options.continue_on_error {
                            abort = true;
                        }
                    }
                    if ok {
                        ("success".to_string(), format!("{} migrada", r.routine_type))
                    } else {
                        ("error".to_string(), err_msg)
                    }
                }
                Err(err) => ("error".to_string(), err.to_string()),
            }
        };

        completed_objects += 1;
        emit_progress(TransferProgressEvent {
            transfer_id: request.transfer_id.clone(),
            phase: "routines".into(),
            current_object: r.name.clone(),
            completed_objects,
            total_objects,
            current_rows: 0,
            total_rows_transferred,
            status: status.clone(),
            message: message.clone(),
        });
        items.push(TransferItemResult {
            object_type: "routine".into(),
            name: r.name.clone(),
            status,
            rows_transferred: 0,
            message,
        });
    }

    // 4. Triggers. PostgreSQL and DuckDB trigger names are only unique per table, so a
    // name stands for every trigger that carries it (pagila has one
    // `last_updated` per table).
    let source_triggers = if !cross_engine && triggers_belong_to_tables(source_engine) {
        list_triggers(source, &request.source_database, None)
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut seen_triggers: HashSet<&str> = HashSet::new();
    for trig_name in &request.triggers {
        if !seen_triggers.insert(trig_name.as_str()) {
            continue;
        }
        let tables: Vec<Option<String>> =
            if triggers_belong_to_tables(source_engine) && !cross_engine {
                let found: Vec<Option<String>> = source_triggers
                    .iter()
                    .filter(|t| &t.name == trig_name)
                    .map(|t| Some(t.table_name.clone()))
                    .collect();
                if found.is_empty() {
                    vec![None]
                } else {
                    found
                }
            } else {
                vec![None]
            };
        for trig_table in tables {
            if abort {
                break;
            }
            let label = match &trig_table {
                Some(table) if triggers_belong_to_tables(source_engine) => {
                    format!("{trig_name} ({table})")
                }
                _ => trig_name.clone(),
            };
            let (status, message) = if cross_engine {
                ("skipped".to_string(), crate::tr!("db.transfer.__15"))
            } else {
                match get_trigger_definition(
                    source,
                    &request.source_database,
                    trig_name,
                    trig_table.as_deref(),
                )
                .await
                {
                    Ok(detail) => {
                        if request.options.drop_existing {
                            let drop_sql = if triggers_belong_to_tables(target_engine) {
                                format!(
                                    "DROP TRIGGER IF EXISTS {} ON {}",
                                    qi(target_engine, trig_name)?,
                                    qualify(
                                        target_engine,
                                        &request.target_database,
                                        &detail.table_name
                                    )?
                                )
                            } else if target_engine == DbEngine::Oracle {
                                format!(
                                    "DROP TRIGGER {}",
                                    qualify(target_engine, &request.target_database, trig_name)?
                                )
                            } else {
                                format!(
                                    "DROP TRIGGER IF EXISTS {}",
                                    qualify(target_engine, &request.target_database, trig_name)?
                                )
                            };
                            let _ = target.execute_query(&drop_sql, target_db_arg).await;
                        }
                        let ddl =
                            retarget_ddl(target_engine, &detail.ddl, &request.source_database);
                        match target.execute_query(&ddl, target_db_arg).await {
                            Ok(_) => ("success".to_string(), "Trigger migrado".to_string()),
                            Err(err) => {
                                if !request.options.continue_on_error {
                                    abort = true;
                                }
                                ("error".to_string(), err.to_string())
                            }
                        }
                    }
                    Err(err) => ("error".to_string(), err.to_string()),
                }
            };

            completed_objects += 1;
            emit_progress(TransferProgressEvent {
                transfer_id: request.transfer_id.clone(),
                phase: "triggers".into(),
                current_object: label.clone(),
                completed_objects,
                total_objects,
                current_rows: 0,
                total_rows_transferred,
                status: status.clone(),
                message: message.clone(),
            });
            items.push(TransferItemResult {
                object_type: "trigger".into(),
                name: label,
                status,
                rows_transferred: 0,
                message,
            });
        }
    }

    // 5. Events
    for ev_name in &request.events {
        if abort {
            break;
        }
        let (status, message) = if cross_engine
            || !EngineFeature::supported_by(target_engine).contains(&EngineFeature::Events)
        {
            (
                "skipped".to_string(),
                format!(
                    "{} no soporta eventos programados.",
                    target_engine.display_name()
                ),
            )
        } else {
            match get_event_definition(source, &request.source_database, ev_name).await {
                Ok(detail) => {
                    if request.options.drop_existing {
                        let e_ref = qualify(target_engine, &request.target_database, ev_name)?;
                        let _ = target
                            .execute_query(&format!("DROP EVENT IF EXISTS {e_ref}"), target_db_arg)
                            .await;
                    }
                    let ddl = strip_mysql_definer(&detail.ddl);
                    match target.execute_query(&ddl, target_db_arg).await {
                        Ok(_) => ("success".to_string(), "Evento migrado".to_string()),
                        Err(err) => {
                            if !request.options.continue_on_error {
                                abort = true;
                            }
                            ("error".to_string(), err.to_string())
                        }
                    }
                }
                Err(err) => ("error".to_string(), err.to_string()),
            }
        };

        completed_objects += 1;
        emit_progress(TransferProgressEvent {
            transfer_id: request.transfer_id.clone(),
            phase: "events".into(),
            current_object: ev_name.clone(),
            completed_objects,
            total_objects,
            current_rows: 0,
            total_rows_transferred,
            status: status.clone(),
            message: message.clone(),
        });
        items.push(TransferItemResult {
            object_type: "event".into(),
            name: ev_name.clone(),
            status,
            rows_transferred: 0,
            message,
        });
    }

    let mut verifications: Vec<TableVerificationResult> = Vec::new();
    let mut verification_status = "skipped".to_string();

    if request.options.verify_after_transfer {
        let data_tables: Vec<&TableTransferItem> = request
            .tables
            .iter()
            .filter(|t| t.mode != TableTransferMode::StructureOnly)
            .collect();

        if !data_tables.is_empty() {
            emit_progress(TransferProgressEvent {
                transfer_id: request.transfer_id.clone(),
                phase: "verifying".into(),
                current_object: String::new(),
                completed_objects,
                total_objects,
                current_rows: 0,
                total_rows_transferred,
                status: "running".into(),
                message: crate::tr!("db.transfer._b8").into(),
            });

            for tbl in data_tables {
                let cols = src_schema
                    .table_columns(source, &request.source_database, &tbl.name)
                    .await
                    .unwrap_or_default();
                let check = verify_transferred_table(
                    source,
                    target,
                    &request.source_database,
                    &request.target_database,
                    &tbl.name,
                    &cols,
                )
                .await;
                verifications.push(check);
            }

            let all_ok = verifications.iter().all(|v| v.verified);
            verification_status = if all_ok {
                "verified".into()
            } else {
                "discrepancy".into()
            };
        }
    }

    let succeeded = items.iter().filter(|i| i.status == "success").count();
    let warnings = items
        .iter()
        .filter(|i| i.status == "warning" || i.status == "skipped")
        .count();
    let failed = items.iter().filter(|i| i.status == "error").count();
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let has_discrepancies = verification_status == "discrepancy";

    emit_progress(TransferProgressEvent {
        transfer_id: request.transfer_id.clone(),
        phase: "completed".into(),
        current_object: String::new(),
        completed_objects,
        total_objects,
        current_rows: 0,
        total_rows_transferred,
        status: if failed > 0 || has_discrepancies {
            "warning"
        } else {
            "success"
        }
        .into(),
        message: crate::tr!(
            "db.transfer.__16",
            elapsed_ms = elapsed_ms,
            succeeded = succeeded,
            warnings = warnings,
            failed = failed,
            verification_status = verification_status
        ),
    });

    Ok(TransferResult {
        source_engine,
        target_engine,
        total_objects,
        succeeded,
        warnings,
        failed,
        total_rows_transferred,
        elapsed_ms,
        items,
        verification_status,
        verifications,
    })
}

const VERIFY_SAMPLE_ROWS: usize = 100;
const MAX_DISCREPANCIES_PER_TABLE: usize = 20;

fn json_to_u64(val: &Value) -> Option<u64> {
    match val {
        Value::Number(n) => n.as_u64().or_else(|| n.as_i64().map(|v| v.max(0) as u64)),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn format_cell_for_report(val: &Value) -> String {
    match val {
        Value::Null => "NULL".into(),
        Value::String(s) if s.is_empty() => "\"\"".into(),
        Value::String(s) => {
            if s.len() > 80 {
                format!("{}… ({} bytes)", &s[..80], s.len())
            } else {
                s.clone()
            }
        }
        other => other.to_string(),
    }
}

fn normalize_decimal_str(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    if !rest.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || rest.matches('.').count() > 1
        || rest == "."
    {
        return None;
    }
    let (int_part, frac_part) = rest.split_once('.').unwrap_or((rest, ""));
    let int_trimmed = int_part.trim_start_matches('0');
    let int_norm = if int_trimmed.is_empty() {
        "0"
    } else {
        int_trimmed
    };
    let frac_norm = frac_part.trim_end_matches('0');
    if int_norm == "0" && frac_norm.is_empty() {
        return Some("0".into());
    }
    let sign = if neg { "-" } else { "" };
    if frac_norm.is_empty() {
        Some(format!("{sign}{int_norm}"))
    } else {
        Some(format!("{sign}{int_norm}.{frac_norm}"))
    }
}

/// Strict cell comparison that never confuses `NULL`, `""`, and `0`,
/// while tolerating cross-engine JSON representations of identical numbers/booleans.
pub(crate) fn transfer_values_equivalent(src: &Value, tgt: &Value) -> bool {
    match (src, tgt) {
        (Value::Null, Value::Null) => true,
        (Value::Null, _) | (_, Value::Null) => false,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Bool(b), Value::Number(n)) | (Value::Number(n), Value::Bool(b)) => n
            .as_i64()
            .is_some_and(|v| (v != 0) == *b && (v == 0 || v == 1)),
        (Value::Number(a), Value::Number(b)) => {
            if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
                x == y
            } else if let (Some(x), Some(y)) = (a.as_u64(), b.as_u64()) {
                x == y
            } else if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
                (x - y).abs() <= 1e-9
            } else {
                a == b
            }
        }
        (Value::String(a), Value::String(b)) => {
            if a == b {
                return true;
            }
            if let (Some(na), Some(nb)) = (normalize_decimal_str(a), normalize_decimal_str(b)) {
                return na == nb;
            }
            false
        }
        (Value::Number(n), Value::String(s)) | (Value::String(s), Value::Number(n)) => {
            if s.is_empty() {
                return false;
            }
            match (
                normalize_decimal_str(&n.to_string()),
                normalize_decimal_str(s),
            ) {
                (Some(na), Some(nb)) => na == nb,
                _ => false,
            }
        }
        _ => src == tgt,
    }
}

fn verify_rename(source_engine: DbEngine, target_engine: DbEngine, name: &str) -> String {
    if source_engine == target_engine {
        return name.to_string();
    }
    if target_engine == DbEngine::Oracle && name.chars().all(|c| !c.is_ascii_uppercase()) {
        name.to_ascii_uppercase()
    } else if source_engine == DbEngine::Oracle && name.chars().all(|c| !c.is_ascii_lowercase()) {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    }
}

fn limit_clause(engine: DbEngine, limit: usize) -> String {
    match engine {
        DbEngine::Oracle => format!(" FETCH FIRST {limit} ROWS ONLY"),
        DbEngine::Firebird => format!(" ROWS 1 TO {limit}"),
        DbEngine::SqlServer => format!(" OFFSET 0 ROWS FETCH NEXT {limit} ROWS ONLY"),
        _ => format!(" LIMIT {limit}"),
    }
}

/// Compares row counts and a deterministic sample of rows between source and target
/// after a transfer, reporting exact discrepancies by table and column.
pub(crate) async fn verify_transferred_table(
    source: &dyn DatabaseBackend,
    target: &dyn DatabaseBackend,
    source_db: &str,
    target_db: &str,
    table_name: &str,
    columns: &[ColumnMetadata],
) -> TableVerificationResult {
    let src_engine = source.engine();
    let tgt_engine = target.engine();
    let tgt_table_name = verify_rename(src_engine, tgt_engine, table_name);

    let (src_ref, tgt_ref) = match (
        qualify(src_engine, source_db, table_name),
        qualify(tgt_engine, target_db, &tgt_table_name),
    ) {
        (Ok(s), Ok(t)) => (s, t),
        (Err(e), _) | (_, Err(e)) => {
            return TableVerificationResult {
                table: table_name.to_string(),
                verified: false,
                source_rows: 0,
                target_rows: 0,
                sampled_rows: 0,
                column_discrepancies: vec![],
                message: crate::tr!("db.transfer.__17", e = e),
            };
        }
    };

    let src_db_arg = target_database(source_db);
    let tgt_db_arg = target_database(target_db);

    let src_count_res = source
        .execute_query(&format!("SELECT COUNT(*) FROM {src_ref}"), src_db_arg)
        .await;
    let tgt_count_res = target
        .execute_query(&format!("SELECT COUNT(*) FROM {tgt_ref}"), tgt_db_arg)
        .await;

    let (source_rows, target_rows) = match (src_count_res, tgt_count_res) {
        (Ok(sr), Ok(tr)) => (
            sr.rows
                .first()
                .and_then(|r| r.first())
                .and_then(json_to_u64)
                .unwrap_or(0),
            tr.rows
                .first()
                .and_then(|r| r.first())
                .and_then(json_to_u64)
                .unwrap_or(0),
        ),
        (Err(e), _) => {
            return TableVerificationResult {
                table: table_name.to_string(),
                verified: false,
                source_rows: 0,
                target_rows: 0,
                sampled_rows: 0,
                column_discrepancies: vec![],
                message: crate::tr!("db.transfer._b9", e = e),
            };
        }
        (_, Err(e)) => {
            return TableVerificationResult {
                table: table_name.to_string(),
                verified: false,
                source_rows: 0,
                target_rows: 0,
                sampled_rows: 0,
                column_discrepancies: vec![],
                message: crate::tr!("db.transfer._b10", e = e),
            };
        }
    };

    let active_cols: Vec<&ColumnMetadata> = columns
        .iter()
        .filter(|c| !is_generated_extra(&c.extra))
        .collect();

    if active_cols.is_empty() || (source_rows == 0 && target_rows == 0) {
        let verified = source_rows == target_rows;
        return TableVerificationResult {
            table: table_name.to_string(),
            verified,
            source_rows,
            target_rows,
            sampled_rows: 0,
            column_discrepancies: vec![],
            message: if verified {
                crate::tr!("db.transfer.__18", source_rows = source_rows)
            } else {
                crate::tr!(
                    "db.transfer.__19",
                    source_rows = source_rows,
                    target_rows = target_rows
                )
            },
        };
    }

    let pk_cols: Vec<&ColumnMetadata> = active_cols
        .iter()
        .copied()
        .filter(|c| c.column_key.eq_ignore_ascii_case("pri"))
        .collect();
    let order_cols: &[&ColumnMetadata] = if pk_cols.is_empty() {
        &active_cols
    } else {
        &pk_cols
    };

    // Compare binary values as hexadecimal on both sides. Firebird's row
    // adapter recognizes the internal alias and encodes raw BLOB bytes in Rust;
    // other dialects expose their native HEX/encode expression here.
    let src_select_result = active_cols
        .iter()
        .enumerate()
        .map(|(idx, c)| {
            let quoted = qi(src_engine, &c.name)?;
            if is_binary_column_type(&transfer_column_type(src_engine, c)) {
                Ok(format!(
                    "{} AS {}",
                    src_engine.dialect().hex_expression(&quoted),
                    qi(src_engine, &binary_hex_alias(idx))?
                ))
            } else {
                Ok(quoted)
            }
        })
        .collect::<Result<Vec<_>, PyroError>>();
    let tgt_select_result = active_cols
        .iter()
        .enumerate()
        .map(|(idx, c)| {
            let name = verify_rename(src_engine, tgt_engine, &c.name);
            let quoted = qi(tgt_engine, &name)?;
            if is_binary_column_type(&transfer_column_type(src_engine, c)) {
                Ok(format!(
                    "{} AS {}",
                    tgt_engine.dialect().hex_expression(&quoted),
                    qi(tgt_engine, &binary_hex_alias(idx))?
                ))
            } else {
                Ok(quoted)
            }
        })
        .collect::<Result<Vec<_>, PyroError>>();
    let (src_select, tgt_select) = match (src_select_result, tgt_select_result) {
        (Ok(src), Ok(tgt)) => (src.join(", "), tgt.join(", ")),
        (Err(error), _) | (_, Err(error)) => {
            return TableVerificationResult {
                table: table_name.to_string(),
                verified: false,
                source_rows,
                target_rows,
                sampled_rows: 0,
                column_discrepancies: vec![],
                message: crate::tr!("db.transfer.__20", error = error),
            };
        }
    };
    let src_order = order_cols
        .iter()
        .filter_map(|c| qi(src_engine, &c.name).ok())
        .collect::<Vec<_>>()
        .join(", ");
    let tgt_order = order_cols
        .iter()
        .filter_map(|c| qi(tgt_engine, &verify_rename(src_engine, tgt_engine, &c.name)).ok())
        .collect::<Vec<_>>()
        .join(", ");

    let src_sql = format!(
        "SELECT {src_select} FROM {src_ref} ORDER BY {src_order}{}",
        limit_clause(src_engine, VERIFY_SAMPLE_ROWS)
    );
    let tgt_sql = format!(
        "SELECT {tgt_select} FROM {tgt_ref} ORDER BY {tgt_order}{}",
        limit_clause(tgt_engine, VERIFY_SAMPLE_ROWS)
    );

    let (src_sample, tgt_sample) = match (
        source.execute_query(&src_sql, src_db_arg).await,
        target.execute_query(&tgt_sql, tgt_db_arg).await,
    ) {
        (Ok(s), Ok(t)) => (s.rows, t.rows),
        (Err(e), _) | (_, Err(e)) => {
            return TableVerificationResult {
                table: table_name.to_string(),
                verified: false,
                source_rows,
                target_rows,
                sampled_rows: 0,
                column_discrepancies: vec![],
                message: crate::tr!("db.transfer.__21", e = e),
            };
        }
    };

    let sampled_rows = src_sample.len().min(tgt_sample.len());
    let mut discrepancies: Vec<ColumnDiscrepancy> = Vec::new();

    'outer: for row_idx in 0..sampled_rows {
        let srow = &src_sample[row_idx];
        let trow = &tgt_sample[row_idx];
        for (col_idx, col) in active_cols.iter().enumerate() {
            let sv = srow.get(col_idx).unwrap_or(&Value::Null);
            let tv = trow.get(col_idx).unwrap_or(&Value::Null);
            if !transfer_values_equivalent(sv, tv) {
                discrepancies.push(ColumnDiscrepancy {
                    column: col.name.clone(),
                    row_index: row_idx,
                    source_value: format_cell_for_report(sv),
                    target_value: format_cell_for_report(tv),
                });
                if discrepancies.len() >= MAX_DISCREPANCIES_PER_TABLE {
                    break 'outer;
                }
            }
        }
    }

    let verified = source_rows == target_rows && discrepancies.is_empty();
    let message = if verified {
        crate::tr!(
            "db.transfer.__22",
            source_rows = source_rows,
            sampled_rows = sampled_rows
        )
    } else if source_rows != target_rows && discrepancies.is_empty() {
        crate::tr!(
            "db.transfer._b11",
            source_rows = source_rows,
            target_rows = target_rows
        )
    } else {
        crate::tr!(
            "db.transfer._b12",
            source_rows = source_rows,
            target_rows = target_rows,
            discrepancies_len = discrepancies.len(),
            sampled_rows = sampled_rows
        )
    };

    TableVerificationResult {
        table: table_name.to_string(),
        verified,
        source_rows,
        target_rows,
        sampled_rows,
        column_discrepancies: discrepancies,
        message,
    }
}

#[allow(clippy::too_many_arguments)]
async fn transfer_table_rows(
    source: &dyn DatabaseBackend,
    target: &dyn DatabaseBackend,
    request: &TransferRequest,
    table_name: &str,
    columns: &[ColumnMetadata],
    batch_size: usize,
    completed_objects: usize,
    total_objects: usize,
    total_rows_so_far: u64,
) -> Result<u64, PyroError> {
    let copy = |destination: Option<String>| async move {
        copy_table_rows(
            source,
            target,
            request,
            table_name,
            columns,
            batch_size,
            completed_objects,
            total_objects,
            total_rows_so_far,
            destination.as_deref(),
        )
        .await
    };
    if target.engine() != DbEngine::DuckDb {
        return copy(None).await;
    }
    let insertable: Vec<String> = columns
        .iter()
        .filter(|column| !is_generated_extra(&column.extra))
        .map(|column| {
            qi(
                DbEngine::DuckDb,
                &target_case(source.engine(), DbEngine::DuckDb, &column.name),
            )
        })
        .collect::<Result<_, _>>()?;
    let schema = &request.target_database;
    let table_name = &target_case(source.engine(), DbEngine::DuckDb, table_name);
    let staging = Staging::open(target, schema, table_name, &insertable.join(", ")).await?;
    let copied = copy(staging.as_ref().map(|staging| staging.table_ref.clone())).await;
    if let Some(staging) = staging {
        staging.close(target, copied.is_ok()).await?;
    }
    if copied.is_ok() {
        continue_numbering(target, schema, table_name).await?;
    }
    copied
}

/// Copies the rows to `destination`, which is the table itself unless told otherwise.
#[allow(clippy::too_many_arguments)]
async fn copy_table_rows(
    source: &dyn DatabaseBackend,
    target: &dyn DatabaseBackend,
    request: &TransferRequest,
    table_name: &str,
    columns: &[ColumnMetadata],
    batch_size: usize,
    completed_objects: usize,
    total_objects: usize,
    total_rows_so_far: u64,
    destination: Option<&str>,
) -> Result<u64, PyroError> {
    let source_engine = source.engine();
    let target_engine = target.engine();
    let src_db_arg = target_database(&request.source_database);
    let tgt_db_arg = target_database(&request.target_database);

    let insertable_cols: Vec<&ColumnMetadata> = columns
        .iter()
        .filter(|c| !is_generated_extra(&c.extra))
        .collect();
    if insertable_cols.is_empty() {
        return Ok(0);
    }

    let src_table_ref = qualify(source_engine, &request.source_database, table_name)?;
    let tgt_table_ref = match destination {
        Some(destination) => destination.to_string(),
        None => qualify(
            target_engine,
            &request.target_database,
            &target_case(source_engine, target_engine, table_name),
        )?,
    };

    let col_types: Vec<String> = insertable_cols
        .iter()
        .map(|c| transfer_column_type(source_engine, c))
        .collect();
    // Binary columns are selected as HEX(col) so the exact bytes survive the JSON
    // round trip (the default display encoding is lossy/ambiguous for binary data).
    // The alias must not reuse the column name: `ORDER BY <pk>` would then sort by
    // the hex expression and lose the primary key index (full filesort per batch).
    let src_select_cols = insertable_cols
        .iter()
        .zip(&col_types)
        .enumerate()
        .map(|(idx, (c, ty))| {
            let quoted = qi(source_engine, &c.name)?;
            Ok(if is_binary_column_type(ty) {
                let alias = qi(source_engine, &binary_hex_alias(idx))?;
                format!(
                    "{} AS {alias}",
                    source_engine.dialect().hex_expression(&quoted)
                )
            } else {
                quoted
            })
        })
        .collect::<Result<Vec<_>, PyroError>>()?
        .join(", ");

    let tgt_columns = insertable_cols
        .iter()
        .map(|c| {
            qi(
                target_engine,
                &target_case(source_engine, target_engine, &c.name),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let tgt_insert_cols = tgt_columns.join(", ");

    let pk_cols: Vec<String> = insertable_cols
        .iter()
        .filter(|c| c.column_key.eq_ignore_ascii_case("pri"))
        .map(|c| qi(source_engine, &c.name))
        .collect::<Result<Vec<_>, _>>()?;

    let order_clause = if pk_cols.is_empty() && source_engine == DbEngine::DuckDb {
        " ORDER BY rowid".to_string()
    } else if pk_cols.is_empty() && source_engine == DbEngine::Oracle {
        // LOB columns cannot be sorted; the physical order is stable.
        " ORDER BY ROWID".to_string()
    } else if pk_cols.is_empty() {
        let ordinals: Vec<String> = (1..=insertable_cols.len()).map(|i| i.to_string()).collect();
        if ordinals.is_empty() {
            String::new()
        } else {
            format!(" ORDER BY {}", ordinals.join(", "))
        }
    } else {
        format!(" ORDER BY {}", pk_cols.join(", "))
    };

    // `timestamptz` text carries an offset (`…+00`) that a DATETIME rejects.
    let utc_columns: Vec<bool> = col_types
        .iter()
        .map(|ty| {
            target_engine != DbEngine::Postgres
                && parse_type(source_engine, ty) == LogicalType::TimestampTz
        })
        .collect();
    let target_dialect = target_engine.dialect();
    let mut offset = 0usize;
    let mut copied = 0u64;
    // Firebird's native cursor avoids materializing the complete result set.
    // Other engines retain their existing paginated query path.
    let mut firebird_stream = if source_engine == DbEngine::Firebird {
        let select_sql = format!("SELECT {src_select_cols} FROM {src_table_ref}{order_clause}");
        Some(
            source
                .stream_transfer_rows(&select_sql, src_db_arg)
                .await
                .map_err(|error| PyroError::Database(error.to_string()))?,
        )
    } else {
        None
    };
    // A one-row producer channel limits prefetching to one extra row.
    let mut pending_firebird_row: Option<Vec<Value>> = None;
    let mut firebird_exhausted = false;

    loop {
        let rows = if let Some(stream) = firebird_stream.as_mut() {
            let mut rows = Vec::with_capacity(batch_size.min(64));
            let mut estimated_bytes = 0usize;
            while rows.len() < batch_size {
                let next_row = if let Some(row) = pending_firebird_row.take() {
                    Some(row)
                } else {
                    match stream.next().await {
                        Some(Ok(row)) => Some(row),
                        Some(Err(error)) => {
                            return Err(PyroError::Database(error.to_string()));
                        }
                        None => {
                            firebird_exhausted = true;
                            None
                        }
                    }
                };
                let Some(row) = next_row else {
                    break;
                };
                let row_bytes = estimate_transfer_row_bytes(&row);
                if !rows.is_empty()
                    && estimated_bytes.saturating_add(row_bytes) > MAX_TRANSFER_BATCH_BYTES
                {
                    pending_firebird_row = Some(row);
                    break;
                }
                estimated_bytes = estimated_bytes.saturating_add(row_bytes);
                rows.push(row);
                // A single oversized row is allowed, but never shares a batch.
                if estimated_bytes >= MAX_TRANSFER_BATCH_BYTES {
                    break;
                }
            }
            rows
        } else {
            let select_sql = format!(
                "SELECT {src_select_cols} FROM {src_table_ref}{order_clause}{}",
                source_engine
                    .dialect()
                    .page_clause(batch_size as u64, offset as u64)
            );
            source.execute_query(&select_sql, src_db_arg).await?.rows
        };
        let row_count = rows.len();
        if row_count == 0 {
            break;
        }

        if target_engine == DbEngine::Oracle {
            let logical: Vec<LogicalType> = col_types
                .iter()
                .map(|ty| parse_type(source_engine, ty))
                .collect();
            let rows = rows
                .iter()
                .map(|row| {
                    (0..insertable_cols.len())
                        .map(|idx| {
                            let val = row.get(idx).unwrap_or(&Value::Null);
                            let val = if utc_columns[idx] {
                                val.as_str()
                                    .and_then(timestamptz_to_utc)
                                    .map(Value::String)
                                    .unwrap_or_else(|| val.clone())
                            } else {
                                val.clone()
                            };
                            super::oracle::dump::transfer_literal(&logical[idx], &val)
                        })
                        .collect()
                })
                .collect();
            for statement in
                super::oracle::dump::insert_statements(&tgt_table_ref, &tgt_insert_cols, rows)
            {
                target.execute_query(&statement, tgt_db_arg).await?;
            }
        } else if matches!(target_engine, DbEngine::Firebird | DbEngine::MySql) {
            // Bind raw bytes: never expand a binary BLOB into a huge SQL literal.
            // These engines support native binary parameters and real transactions.
            // SQLite stays on the literal path: its pool has a single
            // connection, so when the transfer holds a dedicated session (to
            // keep `PRAGMA foreign_keys = OFF`) a second transaction would wait
            // for that connection until the pool times out.
            // Keep each fetched chunk atomic and reuse one connection/transaction
            // instead of committing once per row.
            let mut transaction = target
                .begin_transaction()
                .await
                .map_err(|error| PyroError::Database(error.to_string()))?;

            // MySQL's FOREIGN_KEY_CHECKS is also session-scoped. Apply it to
            // the connection that performs the inserts, then restore it before
            // returning that connection to the pool.
            let disable_mysql_fk_checks =
                target_engine == DbEngine::MySql && request.options.disable_foreign_keys;
            if disable_mysql_fk_checks {
                let disable_checks = ParamQuery::new("SET FOREIGN_KEY_CHECKS = 0".to_string());
                if let Err(error) = transaction.execute(&disable_checks).await {
                    let _ = transaction.rollback().await;
                    return Err(PyroError::Database(error.to_string()));
                }
            }

            for row in &rows {
                let mut query = ParamQuery::new(format!(
                    "INSERT INTO {tgt_table_ref} ({tgt_insert_cols}) VALUES ("
                ));
                for idx in 0..insertable_cols.len() {
                    if idx > 0 {
                        query.push(", ");
                    }
                    let value = row.get(idx).unwrap_or(&Value::Null);
                    let param = if is_binary_column_type(&col_types[idx]) {
                        match value {
                            Value::Null => SqlParam::Null,
                            Value::String(hex) => SqlParam::Binary(decode_transfer_hex(hex)?),
                            _ => {
                                if disable_mysql_fk_checks {
                                    let restore_checks =
                                        ParamQuery::new("SET FOREIGN_KEY_CHECKS = 1".to_string());
                                    let _ = transaction.execute(&restore_checks).await;
                                }
                                let _ = transaction.rollback().await;
                                return Err(PyroError::Database(crate::tr!(
                                    "db.transfer.__23",
                                    v0 = insertable_cols[idx].name
                                )));
                            }
                        }
                    } else if utc_columns[idx] {
                        value
                            .as_str()
                            .and_then(timestamptz_to_utc)
                            .map(SqlParam::Text)
                            .unwrap_or_else(|| SqlParam::from_json(value))
                    } else {
                        SqlParam::from_json(value)
                    };
                    query.push_bind(param);
                }
                query.push(")");
                if let Err(error) = transaction.execute(&query).await {
                    if disable_mysql_fk_checks {
                        let restore_checks =
                            ParamQuery::new("SET FOREIGN_KEY_CHECKS = 1".to_string());
                        let _ = transaction.execute(&restore_checks).await;
                    }
                    let _ = transaction.rollback().await;
                    return Err(PyroError::Database(error.to_string()));
                }
            }
            if disable_mysql_fk_checks {
                let restore_checks = ParamQuery::new("SET FOREIGN_KEY_CHECKS = 1".to_string());
                if let Err(error) = transaction.execute(&restore_checks).await {
                    let _ = transaction.rollback().await;
                    return Err(PyroError::Database(error.to_string()));
                }
            }
            transaction
                .commit()
                .await
                .map_err(|error| PyroError::Database(error.to_string()))?;
        } else if target.appends_rows() {
            let binary: Vec<bool> = col_types
                .iter()
                .map(|ty| is_binary_column_type(ty))
                .collect();
            let text = |idx: usize, value: &Value| match value {
                Value::Null => None,
                Value::String(text) if utc_columns[idx] => {
                    Some(timestamptz_to_utc(text).unwrap_or_else(|| text.clone()))
                }
                Value::String(text) => Some(text.clone()),
                other => Some(other.to_string()),
            };
            let rows = rows
                .iter()
                .map(|row| {
                    (0..insertable_cols.len())
                        .map(|idx| text(idx, row.get(idx).unwrap_or(&Value::Null)))
                        .collect()
                })
                .collect();
            let batch = AppendRows {
                table: tgt_table_ref.clone(),
                columns: tgt_columns.clone(),
                binary,
                rows,
            };
            target.append_rows(tgt_db_arg, batch).await?;
        } else {
            let mut values_sql = Vec::with_capacity(row_count);
            for row in &rows {
                let row_literals: Vec<String> = (0..insertable_cols.len())
                    .map(|idx| {
                        let val = row.get(idx).unwrap_or(&Value::Null);
                        if utc_columns[idx] {
                            if let Some(utc) = val.as_str().and_then(timestamptz_to_utc) {
                                return target_dialect.value_literal(&Value::String(utc));
                            }
                        }
                        format_value_for_target(target_dialect, val, &col_types[idx])
                    })
                    .collect();
                values_sql.push(format!("({})", row_literals.join(", ")));
            }
            let insert_sql = if target_engine == DbEngine::SqlServer {
                // Explicit identity values need IDENTITY_INSERT, and one VALUES
                // list takes at most 1000 rows.
                let names: Vec<String> = insertable_cols
                    .iter()
                    .map(|c| target_case(source_engine, target_engine, &c.name))
                    .collect();
                super::sqlserver::sql::insert_rows_batch(
                    &tgt_table_ref,
                    &tgt_insert_cols,
                    &names,
                    &values_sql,
                )
            } else {
                format!(
                    "INSERT INTO {tgt_table_ref} ({tgt_insert_cols}) VALUES {};",
                    values_sql.join(", ")
                )
            };
            target.execute_query(&insert_sql, tgt_db_arg).await?;
        }

        copied += row_count as u64;
        if firebird_stream.is_none() {
            offset += row_count;
        }

        emit_progress(TransferProgressEvent {
            transfer_id: request.transfer_id.clone(),
            phase: "data".into(),
            current_object: table_name.to_string(),
            completed_objects,
            total_objects,
            current_rows: copied,
            total_rows_transferred: total_rows_so_far + copied,
            status: "running".into(),
            message: crate::tr!("db.transfer._b13", table_name = table_name, copied = copied),
        });

        if firebird_stream.is_some() {
            if firebird_exhausted && pending_firebird_row.is_none() {
                break;
            }
        } else if row_count < batch_size {
            break;
        }
    }

    if copied > 0 {
        // Only integer keys can own a sequence; `max()` of any other key
        // column (a date in pagila's `payment`) cannot feed `setval`.
        for column in insertable_cols.iter().filter(|c| {
            c.column_key.eq_ignore_ascii_case("pri")
                && should_sync_transfer_sequence(source_engine, c)
        }) {
            let column_name = target_case(source_engine, target_engine, &column.name);
            if let Some(sql) = target_dialect.sync_sequence(&tgt_table_ref, &column_name) {
                target.execute_query(&sql, tgt_db_arg).await?;
            }
        }
    }

    Ok(copied)
}

/// Estimates the heap footprint of a JSON transfer row. Strings include
/// hex-encoded BLOB payloads, so their cost is counted before decoding.
fn estimate_transfer_row_bytes(row: &[Value]) -> usize {
    fn value_size(value: &Value) -> usize {
        match value {
            Value::Null | Value::Bool(_) => 1,
            Value::Number(number) => number.to_string().len(),
            Value::String(text) => text.len(),
            Value::Array(items) => items
                .iter()
                .fold(16usize, |size, item| size.saturating_add(value_size(item))),
            Value::Object(items) => items.iter().fold(16usize, |size, (key, item)| {
                size.saturating_add(key.len())
                    .saturating_add(value_size(item))
            }),
        }
    }

    row.iter().fold(32usize, |size, value| {
        size.saturating_add(value_size(value))
    })
}

/// `2024-05-01 10:00:00.5+02` (PostgreSQL `timestamptz` text) as the UTC
/// date and time without offset; `None` when the text has no offset.
fn timestamptz_to_utc(text: &str) -> Option<String> {
    let parsed = chrono::DateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M:%S%.f%#z").ok()?;
    Some(parsed.naive_utc().to_string())
}

/// Alias of the `HEX()` projection of the binary column at `index` (rows are read by position).
fn binary_hex_alias(index: usize) -> String {
    format!("__pyro_hex_{index}")
}

/// Type that decides how a source value is read and written. PostgreSQL's
/// `bit` is a bit string read as `0101` text, not bytes like MySQL's BIT.
fn transfer_column_type(engine: DbEngine, column: &ColumnMetadata) -> String {
    let ty = column_type_of(column);
    if engine == DbEngine::Postgres && ty.trim().to_ascii_lowercase().starts_with("bit") {
        return "text".into();
    }
    // A single bit is a yes/no value in SQL Server and MySQL, not binary data.
    let declared = column.column_type.trim().to_ascii_lowercase();
    if declared.starts_with("bit") && parse_type(engine, &declared) == LogicalType::Boolean {
        return "boolean".into();
    }
    ty
}

/// Declared type of a column, preferring the base `data_type` over the full `column_type`.
fn column_type_of(column: &ColumnMetadata) -> String {
    if column.data_type.is_empty() {
        column.column_type.clone()
    } else {
        column.data_type.clone()
    }
}

fn should_sync_transfer_sequence(source_engine: DbEngine, column: &ColumnMetadata) -> bool {
    matches!(
        parse_type(source_engine, &column.column_type),
        LogicalType::Integer | LogicalType::UnsignedBigInteger
    )
}

/// Decodes hexadecimal bytes from a source engine without text conversion.
fn decode_transfer_hex(hex: &str) -> Result<Vec<u8>, PyroError> {
    if hex.len() % 2 != 0 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(PyroError::Database(crate::tr!("db.transfer.__24").into()));
    }
    (0..hex.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&hex[index..index + 2], 16)
                .map_err(|_| PyroError::Database(crate::tr!("db.transfer.__24").into()))
        })
        .collect()
}

/// `value` is the hexadecimal text produced by `HEX()` for binary columns.
fn format_value_for_target(dialect: &dyn Dialect, value: &Value, column_type: &str) -> String {
    if is_binary_column_type(column_type) {
        return match value {
            Value::Null => "NULL".to_string(),
            Value::String(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                dialect.hex_literal(hex)
            }
            other => format_sql_value_typed_with_dialect(other, column_type, dialect),
        };
    }
    // PostgreSQL quotes every value so its type comes from the target column
    // (a `1` read from MySQL's TINYINT(1) lands in a BOOLEAN).
    dialect.value_literal(value)
}

#[cfg(test)]
mod tests {

    #[test]
    fn transfer_verification_uses_engine_specific_row_limit_syntax() {
        assert_eq!(limit_clause(DbEngine::Firebird, 50), " ROWS 1 TO 50");
        assert_eq!(
            limit_clause(DbEngine::Oracle, 50),
            " FETCH FIRST 50 ROWS ONLY"
        );
        assert_eq!(limit_clause(DbEngine::MySql, 50), " LIMIT 50");
    }

    use super::*;
    use crate::db::dialect::MYSQL_DIALECT;
    use crate::db::models::IndexColumn;

    #[test]
    fn names_take_the_case_of_the_target() {
        use DbEngine::*;
        assert_eq!(target_case(Oracle, Postgres, "CLIENTES"), "clientes");
        assert_eq!(target_case(Oracle, MySql, "ORDER_ITEMS2"), "order_items2");
        assert_eq!(target_case(Oracle, Sqlite, "MiTabla"), "MiTabla");
        assert_eq!(target_case(Sqlite, Oracle, "clientes"), "CLIENTES");
        assert_eq!(target_case(MySql, Oracle, "productLine"), "productLine");
        assert_eq!(target_case(Oracle, Oracle, "clientes"), "clientes");
        assert_eq!(target_case(MySql, Postgres, "CLIENTES"), "CLIENTES");
        assert_eq!(target_case(Firebird, Postgres, "CLIENTES"), "clientes");
        assert_eq!(
            target_case(Firebird, Sqlite, "RDB$RELATIONS"),
            "rdb$relations"
        );
        assert_eq!(target_case(Postgres, Firebird, "clientes"), "CLIENTES");
        assert_eq!(target_case(Sqlite, Firebird, "productLine"), "productLine");
        assert_eq!(target_case(Firebird, Oracle, "CLIENTES"), "CLIENTES");
        assert_eq!(target_case(Oracle, Firebird, "clientes"), "clientes");
    }

    #[test]
    fn unsigned_bigint_sequence_sync_runs_on_every_target() {
        let column = ColumnMetadata {
            name: "id".into(),
            ordinal_position: 1,
            column_default: None,
            is_nullable: false,
            data_type: "bigint".into(),
            column_type: "bigint(20) unsigned".into(),
            column_key: "PRI".into(),
            extra: "auto_increment".into(),
            comment: "".into(),
            collation: None,
            character_set: None,
        };
        assert!(should_sync_transfer_sequence(DbEngine::MySql, &column));
    }
    #[test]
    fn timestamptz_text_becomes_utc_datetime() {
        assert_eq!(
            timestamptz_to_utc("2022-02-15 09:46:16.5+02").as_deref(),
            Some("2022-02-15 07:46:16.500")
        );
        assert_eq!(
            timestamptz_to_utc("2022-02-15 09:46:16+00").as_deref(),
            Some("2022-02-15 09:46:16")
        );
        assert_eq!(timestamptz_to_utc("2022-02-15 09:46:16"), None);
        assert_eq!(timestamptz_to_utc("infinity"), None);
    }

    #[test]
    fn transfer_row_size_estimate_counts_large_strings_and_nested_values() {
        let row = vec![
            Value::String("x".repeat(1024)),
            serde_json::json!({"nested": ["abc", 123]}),
        ];
        let estimated = estimate_transfer_row_bytes(&row);
        assert!(estimated >= 1024);
        assert!(estimated >= "nested".len() + "abc".len());
    }

    #[test]
    fn decodes_transfer_binary_hex_losslessly() {
        assert_eq!(
            decode_transfer_hex("007F80FF").unwrap(),
            [0x00, 0x7F, 0x80, 0xFF]
        );
        assert_eq!(decode_transfer_hex("").unwrap(), Vec::<u8>::new());
        assert!(decode_transfer_hex("ABC").is_err());
        assert!(decode_transfer_hex("GG").is_err());
    }

    #[test]
    fn binary_hex_alias_never_shadows_a_column_name() {
        assert_eq!(binary_hex_alias(3), "__pyro_hex_3");
    }

    #[test]
    fn binary_values_become_hex_literals_not_ascii_text() {
        let hex = Value::String("ABCD01".into());
        assert_eq!(
            format_value_for_target(&MYSQL_DIALECT, &hex, "blob"),
            "0xABCD01"
        );
        assert_eq!(
            format_value_for_target(&SQLITE_DIALECT, &hex, "varbinary"),
            "X'ABCD01'"
        );
        assert_eq!(
            format_value_for_target(&MYSQL_DIALECT, &Value::Null, "blob"),
            "NULL"
        );
        assert_eq!(
            format_value_for_target(&MYSQL_DIALECT, &Value::String(String::new()), "binary"),
            "''"
        );
        // Non-binary text that looks like hex stays a string.
        assert_eq!(
            format_value_for_target(&MYSQL_DIALECT, &Value::String("0xAB".into()), "varchar"),
            "'0xAB'"
        );
    }

    #[test]
    fn maps_mysql_types_to_sqlite() {
        assert_eq!(
            map_column_type(DbEngine::MySql, DbEngine::Sqlite, "int(11)", true),
            "INTEGER"
        );
        assert_eq!(
            map_column_type(DbEngine::MySql, DbEngine::Sqlite, "tinyint(1)", false),
            "INTEGER"
        );
        assert_eq!(
            map_column_type(DbEngine::MySql, DbEngine::Sqlite, "varchar(255)", false),
            "TEXT"
        );
        assert_eq!(
            map_column_type(DbEngine::MySql, DbEngine::Sqlite, "decimal(10,2)", false),
            "NUMERIC"
        );
        assert_eq!(
            map_column_type(DbEngine::MySql, DbEngine::Sqlite, "longblob", false),
            "BLOB"
        );
    }

    #[test]
    fn maps_sqlite_types_to_mysql_including_indexed_text() {
        assert_eq!(
            map_column_type(DbEngine::Sqlite, DbEngine::MySql, "INTEGER", true),
            "BIGINT"
        );
        assert_eq!(
            map_column_type(DbEngine::Sqlite, DbEngine::MySql, "TEXT", false),
            "LONGTEXT"
        );
        assert_eq!(
            map_column_type(DbEngine::Sqlite, DbEngine::MySql, "TEXT", true),
            "VARCHAR(255)"
        );
        assert_eq!(
            map_column_type(DbEngine::Sqlite, DbEngine::MySql, "REAL", false),
            "DOUBLE"
        );
    }

    #[test]
    fn builds_cross_engine_table_ddl_mysql_to_sqlite() {
        let cols = vec![
            ColumnMetadata {
                name: "id".into(),
                ordinal_position: 1,
                column_default: None,
                is_nullable: false,
                data_type: "int".into(),
                column_type: "int(11)".into(),
                column_key: "PRI".into(),
                extra: "auto_increment".into(),
                comment: "pk".into(),
                collation: Some("utf8mb4_general_ci".into()),
                character_set: None,
            },
            ColumnMetadata {
                name: "email".into(),
                ordinal_position: 2,
                column_default: None,
                is_nullable: false,
                data_type: "varchar".into(),
                column_type: "varchar(180)".into(),
                column_key: "UNI".into(),
                extra: "".into(),
                comment: "".into(),
                collation: Some("utf8mb4_general_ci".into()),
                character_set: None,
            },
            ColumnMetadata {
                name: "created_at".into(),
                ordinal_position: 3,
                column_default: Some("CURRENT_TIMESTAMP".into()),
                is_nullable: false,
                data_type: "timestamp".into(),
                column_type: "timestamp".into(),
                column_key: "".into(),
                extra: "DEFAULT_GENERATED on update CURRENT_TIMESTAMP".into(),
                comment: "".into(),
                collation: None,
                character_set: None,
            },
        ];
        let indexes = vec![IndexMetadata {
            key_name: "idx_email".into(),
            is_primary: false,
            is_unique: true,
            index_type: "BTREE".into(),
            columns: vec![IndexColumn {
                seq_in_index: 1,
                column_name: "email".into(),
                sub_part: None,
                collation: None,
            }],
            comment: None,
        }];
        let opts = TransferOptions {
            drop_existing: true,
            create_if_not_exists: true,
            ..Default::default()
        };

        let (stmts, warnings) = build_table_ddl(
            DbEngine::MySql,
            DbEngine::Sqlite,
            "main",
            "users",
            &cols,
            &indexes,
            &[],
            &opts,
        )
        .unwrap();

        assert!(warnings.is_empty());
        assert_eq!(stmts[0], "DROP TABLE IF EXISTS \"main\".\"users\";");
        assert!(stmts[1].contains("\"id\" INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT"));
        assert!(stmts[1].contains("\"email\" TEXT NOT NULL"));
        assert!(stmts[1].contains("DEFAULT (datetime('now'))"));
        assert!(!stmts[1].contains("ENGINE=InnoDB"));
        assert!(stmts[2].contains("CREATE UNIQUE INDEX IF NOT EXISTS \"main\".\"users_idx_email\" ON \"users\" (\"email\")"));
    }

    #[test]
    fn unsigned_bigint_primary_key_keeps_identity_as_signed_bigint() {
        let cols = vec![ColumnMetadata {
            name: "id".into(),
            ordinal_position: 1,
            column_default: None,
            is_nullable: false,
            data_type: "bigint".into(),
            column_type: "bigint(20) unsigned".into(),
            column_key: "PRI".into(),
            extra: "auto_increment".into(),
            comment: "".into(),
            collation: None,
            character_set: None,
        }];
        let opts = TransferOptions::default();

        for (target, expected_type) in [
            (DbEngine::Sqlite, ["INTEGER", "AUTOINCREMENT"]),
            (
                DbEngine::Postgres,
                ["BIGINT", "GENERATED BY DEFAULT AS IDENTITY"],
            ),
            (
                DbEngine::Firebird,
                ["BIGINT", "GENERATED BY DEFAULT AS IDENTITY"],
            ),
        ] {
            let (statements, warnings) = build_table_ddl(
                DbEngine::MySql,
                target,
                if target == DbEngine::Sqlite {
                    "main"
                } else {
                    "public"
                },
                "wide_ids",
                &cols,
                &[],
                &[],
                &opts,
            )
            .unwrap();

            assert!(warnings.is_empty(), "{warnings:?}");
            for expected in expected_type {
                assert!(
                    statements[0].contains(expected),
                    "{target:?}: {}",
                    statements[0]
                );
            }
        }
    }

    #[test]
    fn adapts_view_between_mysql_and_sqlite() {
        let opts = TransferOptions::default();
        let (stmts, warnings) = adapt_view_sql(
            DbEngine::MySql,
            DbEngine::Sqlite,
            "app_db",
            "main",
            "active_users",
            "select `app_db`.`users`.`id` AS `id` from `app_db`.`users`",
            false,
            &opts,
        )
        .unwrap();

        assert_eq!(warnings.len(), 1);
        assert!(stmts[0].starts_with(
            "CREATE VIEW IF NOT EXISTS \"main\".\"active_users\" AS select \"users\".\"id\""
        ));
    }

    #[test]
    fn builds_cross_engine_table_ddl_sqlite_to_mysql() {
        let cols = vec![
            ColumnMetadata {
                name: "id".into(),
                ordinal_position: 1,
                column_default: None,
                is_nullable: false,
                data_type: "INTEGER".into(),
                column_type: "INTEGER".into(),
                column_key: "PRI".into(),
                extra: "auto_increment".into(),
                comment: "".into(),
                collation: None,
                character_set: None,
            },
            ColumnMetadata {
                name: "status".into(),
                ordinal_position: 2,
                column_default: Some("'active'".into()),
                is_nullable: false,
                data_type: "TEXT".into(),
                column_type: "TEXT".into(),
                column_key: "".into(),
                extra: "".into(),
                comment: "".into(),
                collation: None,
                character_set: None,
            },
            ColumnMetadata {
                name: "amount".into(),
                ordinal_position: 3,
                column_default: None,
                is_nullable: true,
                data_type: "REAL".into(),
                column_type: "REAL".into(),
                column_key: "".into(),
                extra: "".into(),
                comment: "".into(),
                collation: None,
                character_set: None,
            },
            ColumnMetadata {
                name: "payload".into(),
                ordinal_position: 4,
                column_default: None,
                is_nullable: true,
                data_type: "BLOB".into(),
                column_type: "BLOB".into(),
                column_key: "".into(),
                extra: "".into(),
                comment: "".into(),
                collation: None,
                character_set: None,
            },
        ];
        let indexes = vec![IndexMetadata {
            key_name: "idx_status".into(),
            is_primary: false,
            is_unique: false,
            index_type: "BTREE".into(),
            columns: vec![IndexColumn {
                seq_in_index: 1,
                column_name: "status".into(),
                sub_part: None,
                collation: None,
            }],
            comment: None,
        }];
        let opts = TransferOptions::default();

        let (stmts, warnings) = build_table_ddl(
            DbEngine::Sqlite,
            DbEngine::MySql,
            "target_mariadb",
            "orders",
            &cols,
            &indexes,
            &[],
            &opts,
        )
        .unwrap();

        assert!(warnings.is_empty());
        assert!(stmts[0].contains("CREATE TABLE IF NOT EXISTS `target_mariadb`.`orders`"));
        assert!(stmts[0].contains("`id` BIGINT NOT NULL AUTO_INCREMENT"));
        assert!(stmts[0].contains("`status` VARCHAR(255) NOT NULL DEFAULT 'active'"));
        assert!(stmts[0].contains("`amount` DOUBLE NULL"));
        assert!(stmts[0].contains("`payload` LONGBLOB NULL"));
        assert!(stmts[0].contains("PRIMARY KEY (`id`)"));
        assert!(stmts[0].contains("ENGINE=InnoDB;"));
        assert_eq!(
            stmts[1],
            "CREATE INDEX `idx_status` ON `target_mariadb`.`orders` (`status`);"
        );
    }

    #[tokio::test]
    async fn transfers_real_sqlite_databases_end_to_end() {
        use crate::db::sqlite::connect::{create_database_file, open_backend};
        use std::sync::atomic::{AtomicU64, Ordering};

        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let src_path = std::env::temp_dir().join(format!("pyro-xfer-src-{id}.db"));
        let tgt_path = std::env::temp_dir().join(format!("pyro-xfer-tgt-{id}.db"));
        let _ = std::fs::remove_file(&src_path);
        let _ = std::fs::remove_file(&tgt_path);

        create_database_file(src_path.to_str().unwrap())
            .await
            .unwrap();
        create_database_file(tgt_path.to_str().unwrap())
            .await
            .unwrap();

        let (src_backend, _) = open_backend(src_path.to_str().unwrap(), false)
            .await
            .unwrap();
        let (tgt_backend, _) = open_backend(tgt_path.to_str().unwrap(), false)
            .await
            .unwrap();

        src_backend
            .execute_query(
                "CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, note TEXT);
                 INSERT INTO users (name, note) VALUES ('O''Reilly', 'line1'), ('Bob', NULL), ('Ana', 'ok');
                 CREATE VIEW active_users AS SELECT id, name FROM users WHERE note IS NOT NULL;",
                None,
            )
            .await
            .unwrap();

        let req = TransferRequest {
            transfer_id: "test-e2e".into(),
            source_connection: None,
            source_database: "main".into(),
            target_connection: None,
            target_database: "main".into(),
            tables: vec![TableTransferItem {
                name: "users".into(),
                mode: TableTransferMode::StructureAndData,
            }],
            views: vec!["active_users".into()],
            routines: vec![],
            triggers: vec![],
            events: vec![],
            options: TransferOptions {
                batch_size: 2,
                ..Default::default()
            },
        };

        let result = run_transfer(&src_backend, &tgt_backend, &req)
            .await
            .unwrap();
        assert_eq!(result.succeeded, 2);
        assert_eq!(result.failed, 0);
        assert_eq!(result.total_rows_transferred, 3);

        let rows = tgt_backend
            .execute_query("SELECT id, name, note FROM users ORDER BY id", None)
            .await
            .unwrap()
            .rows;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0][1], Value::String("O'Reilly".into()));
        assert_eq!(rows[1][2], Value::Null);

        let view_rows = tgt_backend
            .execute_query("SELECT COUNT(*) FROM active_users", None)
            .await
            .unwrap()
            .rows;
        assert_eq!(view_rows[0][0], serde_json::json!(2));

        src_backend.close().await;
        tgt_backend.close().await;
        let _ = std::fs::remove_file(&src_path);
        let _ = std::fs::remove_file(&tgt_path);
    }
}
