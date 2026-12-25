pub mod advisor;
pub mod ai;
pub mod assistant;
pub mod audit;
pub mod backend;
#[cfg(test)]
pub(crate) mod backend_contract;
pub mod backup;
pub mod capabilities;
pub mod column_change;
pub mod connection;
pub mod credentials;
pub mod data_compare;
pub mod database;
pub mod dialect;
pub mod diff;
pub mod duckdb;
pub mod engine;
pub mod er;
pub mod error;
pub mod event;
pub mod explain;
pub mod features;
pub mod firebird;
pub mod health;
pub mod index;
pub mod inspector;
pub mod introspect;
pub mod locks;
pub mod manual_tx;
pub mod masking;
pub mod migration;
pub mod models;
pub mod mysql;
pub mod operations;
pub mod oracle;
pub mod param_query;
pub mod partition;
#[cfg(test)]
mod perf_benchmarks;
pub mod postgres;
pub mod profile;
pub mod query;
pub mod ragnos;
pub mod read_only;
pub mod restore;
pub mod routine;
pub mod row;
pub mod row_filter;
pub mod safe_mode;
pub mod safe_mode_gate;
pub mod schema_design;
pub mod script_progress;
pub mod sequence;
pub mod service;
pub mod session;
pub mod sql_dump;
pub mod sql_utils;
pub mod sqlite;
pub mod sqlserver;
pub mod sqlx_support;
pub mod ssh;
pub mod ssh_link;
pub mod state;
pub mod table;
pub mod table_options;
pub mod temporal;
pub mod test_data;
pub mod transfer;
#[cfg(test)]
mod transfer_integrity_tests;
pub mod trigger;
pub mod tunnel;
pub mod tunnel_script;
pub mod type_mapping;
pub mod user;

pub use ai::*;
pub use backend::{DatabaseBackend, DirectBackend, TunnelBackend};
pub use error::PyroError;
pub use models::*;
pub use safe_mode::{DangerLevel, SqlSafetyAnalysis};
pub use state::DbState;
use tauri::State;

// ─── Keyring credential commands (P0.1, P0.2) ────────────────────────────────

#[tauri::command]
pub async fn save_credential(id: String, secret: String) -> Result<(), PyroError> {
    credentials::save_credential(&id, &secret)
}

#[tauri::command]
pub async fn get_credential(id: String) -> Result<bool, PyroError> {
    // Verifies whether credential exists in the secure store
    // NEVER returns the plaintext secret to the frontend (P0.1, P0.2)
    Ok(credentials::has_credential(&id))
}

#[tauri::command]
pub async fn has_credential(id: String) -> Result<bool, PyroError> {
    Ok(credentials::has_credential(&id))
}

#[tauri::command]
pub async fn delete_credential(id: String) -> Result<(), PyroError> {
    credentials::delete_credential(&id)
}

/// Where the vault master key lives (OS keychain or file fallback), so the UI can warn.
#[tauri::command]
pub async fn get_vault_status() -> Result<credentials::KeyStorage, PyroError> {
    credentials::vault_status()
}

// ─── Database connection & metadata commands ─────────────────────────────────

#[tauri::command]
pub async fn test_connection(config: ConnectionConfig) -> Result<ServerInfo, PyroError> {
    connection::test_connection(config).await
}

/// Key of an SSH server that is not trusted yet, to show it to the user.
#[tauri::command]
pub async fn probe_ssh_host_key(
    config: models::SshTunnelConfig,
) -> Result<ssh::SshHostKey, PyroError> {
    ssh::probe_host_key(&config).await
}

/// Trusts the SSH server if it still has the fingerprint the user accepted.
#[tauri::command]
pub async fn trust_ssh_host_key(
    config: models::SshTunnelConfig,
    fingerprint: String,
) -> Result<(), PyroError> {
    ssh::trust_host_key(&config, &fingerprint).await
}

#[tauri::command]
pub async fn list_postgres_databases_for_config(
    config: ConnectionConfig,
) -> Result<Vec<String>, PyroError> {
    connection::list_postgres_databases_for_config(config).await
}

#[tauri::command]
pub async fn list_postgres_databases(
    state: State<'_, DbState>,
) -> Result<models::PostgresServerDatabases, PyroError> {
    connection::list_postgres_databases(&state).await
}

#[tauri::command]
pub async fn switch_postgres_database(
    database: String,
    state: State<'_, DbState>,
) -> Result<ServerInfo, PyroError> {
    let result = connection::switch_postgres_database(database, &state).await;
    match &result {
        Ok(_) => tracing::info!(engine = "Postgres", "Base de datos PostgreSQL cambiada"),
        Err(error) => tracing::warn!(
            engine = "Postgres",
            "Fallo al cambiar de base de datos PostgreSQL: {error}"
        ),
    }
    result
}

#[tauri::command]
pub async fn connect_db(
    config: ConnectionConfig,
    state: State<'_, DbState>,
) -> Result<ServerInfo, PyroError> {
    // Engine only: hosts and paths stay out of the log.
    let engine = format!("{:?}", config.engine);
    let result = connection::connect(config, &state).await;
    match &result {
        Ok(_) => tracing::info!(engine, "Conexión abierta"),
        Err(error) => tracing::warn!(engine, "Fallo al conectar: {error}"),
    }
    result
}

#[tauri::command]
pub async fn disconnect_db(state: State<'_, DbState>) -> Result<(), PyroError> {
    tracing::info!("Desconexión");
    connection::disconnect(&state).await
}

#[tauri::command]
pub async fn get_connection_status(
    state: State<'_, DbState>,
) -> Result<ConnectionStatus, PyroError> {
    connection::get_connection_status(&state).await
}

#[tauri::command]
pub async fn ping_database(state: State<'_, DbState>) -> Result<u64, PyroError> {
    service::ping_database(&state).await
}

#[tauri::command]
pub async fn get_connection_pool_stats(
    state: State<'_, DbState>,
) -> Result<Option<models::PoolStats>, PyroError> {
    service::get_connection_pool_stats(&state).await
}

#[tauri::command]
pub async fn list_databases(state: State<'_, DbState>) -> Result<Vec<DatabaseSchema>, PyroError> {
    service::list_databases(&state).await
}

#[tauri::command]
pub async fn list_tables(
    database: String,
    state: State<'_, DbState>,
) -> Result<Vec<TableMetadata>, PyroError> {
    service::list_tables(database, &state).await
}

#[tauri::command]
pub async fn get_table_columns(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<Vec<ColumnMetadata>, PyroError> {
    service::get_table_columns(database, table, &state).await
}

#[tauri::command]
pub async fn get_database_completion_schema(
    database: String,
    state: State<'_, DbState>,
) -> Result<std::collections::HashMap<String, Vec<String>>, PyroError> {
    service::get_database_completion_schema(database, &state).await
}

#[tauri::command]
pub async fn get_table_primary_key(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<PrimaryKey, PyroError> {
    service::get_table_primary_key(database, table, &state).await
}

#[tauri::command]
pub async fn get_column_enum_values(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<std::collections::HashMap<String, Vec<String>>, PyroError> {
    service::get_column_enum_values(database, table, &state).await
}

#[tauri::command]
pub async fn drop_table(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::drop_table(database, table, &state).await
}

#[tauri::command]
pub async fn truncate_table(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::truncate_table(database, table, &state).await
}

#[tauri::command]
pub async fn rename_table(
    database: String,
    table: String,
    new_name: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::rename_table(database, table, new_name, &state).await
}

#[tauri::command]
pub async fn duplicate_table(
    database: String,
    table: String,
    new_name: String,
    with_data: bool,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::duplicate_table(database, table, new_name, with_data, &state).await
}

#[tauri::command]
pub async fn plan_sqlite_column_change(
    req: sqlite::alter::ColumnChangeRequest,
    state: State<'_, DbState>,
) -> Result<Vec<String>, PyroError> {
    service::plan_sqlite_column_change(req, &state).await
}

#[tauri::command]
pub async fn apply_sqlite_column_change(
    req: sqlite::alter::ColumnChangeRequest,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::apply_sqlite_column_change(req, &state).await
}

// The IPC contract takes named arguments from the frontend.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn query_table_data(
    database: String,
    table: String,
    limit: u32,
    offset: u32,
    order_by: Option<String>,
    order_dir: Option<String>,
    filter_sql: Option<String>,
    state: State<'_, DbState>,
) -> Result<TableDataResult, PyroError> {
    let req = TableDataRequest {
        database,
        table,
        limit,
        offset,
        order_by,
        order_dir,
        filter_sql,
    };
    service::query_table_data(req, &state).await
}

#[tauri::command]
pub async fn fetch_table_chunk(
    req: TableChunkRequest,
    state: State<'_, DbState>,
) -> Result<TableChunkResult, PyroError> {
    service::fetch_table_chunk(req, &state).await
}

#[tauri::command]
pub async fn count_table_rows(
    database: String,
    table: String,
    filter_sql: Option<String>,
    state: State<'_, DbState>,
) -> Result<i64, PyroError> {
    service::count_table_rows(database, table, filter_sql, &state).await
}

#[tauri::command]
pub async fn update_cell(
    req: CellUpdateRequest,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::update_cell(req, &state).await
}

#[tauri::command]
pub async fn delete_row(req: DeleteRowRequest, state: State<'_, DbState>) -> Result<(), PyroError> {
    service::delete_row(req, &state).await
}

#[tauri::command]
pub async fn execute_query(
    sql: String,
    database: Option<String>,
    query_id: Option<String>,
    safe_mode: Option<bool>,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<QueryExecutionResult, PyroError> {
    // Safe Mode is on unless the caller explicitly opts out (ignored in Production).
    let guard = service::SafeModeGuard {
        enabled: safe_mode.unwrap_or(true),
        confirmation_token,
    };
    let result = service::execute_query(sql, database, query_id, guard, &state).await;
    if let Err(error) = &result {
        // The SQL is not logged (it may contain data); the audit log keeps writes.
        tracing::debug!("Consulta con error: {error}");
    }
    result
}

#[tauri::command]
pub async fn execute_script(
    sql: String,
    database: Option<String>,
    query_id: Option<String>,
    stop_on_error: Option<bool>,
    safe_mode: Option<bool>,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<ScriptExecutionResult, PyroError> {
    let guard = service::SafeModeGuard {
        enabled: safe_mode.unwrap_or(true),
        confirmation_token,
    };
    let result =
        service::execute_script(sql, database, query_id, stop_on_error, guard, &state).await;
    if let Err(error) = &result {
        tracing::debug!("Script con error: {error}");
    }
    result
}

#[tauri::command]
pub async fn read_audit_log(
    limit: Option<usize>,
    filter: Option<String>,
) -> Result<Vec<audit::AuditEntry>, PyroError> {
    let limit = limit.unwrap_or(500).clamp(1, 5000);
    tokio::task::spawn_blocking(move || audit::read_recent(limit, filter.as_deref()))
        .await
        .map_err(|e| PyroError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn manual_tx_begin(
    tab_id: String,
    state: State<'_, DbState>,
) -> Result<manual_tx::ManualTxStatus, PyroError> {
    manual_tx::begin(tab_id, &state).await
}

#[derive(serde::Serialize)]
pub struct ManualTxExecution {
    pub result: QueryExecutionResult,
    pub status: manual_tx::ManualTxStatus,
}

#[tauri::command]
pub async fn manual_tx_execute(
    tab_id: String,
    sql: String,
    database: Option<String>,
    safe_mode: Option<bool>,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<ManualTxExecution, PyroError> {
    let guard = service::SafeModeGuard {
        enabled: safe_mode.unwrap_or(true),
        confirmation_token,
    };
    let (result, status) = manual_tx::execute(tab_id, sql, database, guard, &state).await?;
    Ok(ManualTxExecution { result, status })
}

#[derive(serde::Serialize)]
pub struct ManualTxScriptExecution {
    pub result: ScriptExecutionResult,
    pub status: manual_tx::ManualTxStatus,
}

#[tauri::command]
pub async fn manual_tx_execute_script(
    tab_id: String,
    sql: String,
    database: Option<String>,
    stop_on_error: Option<bool>,
    safe_mode: Option<bool>,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<ManualTxScriptExecution, PyroError> {
    let guard = service::SafeModeGuard {
        enabled: safe_mode.unwrap_or(true),
        confirmation_token,
    };
    let (result, status) =
        manual_tx::execute_script(tab_id, sql, database, stop_on_error, guard, &state).await?;
    Ok(ManualTxScriptExecution { result, status })
}

#[tauri::command]
pub async fn manual_tx_commit(tab_id: String) -> Result<manual_tx::ManualTxStatus, PyroError> {
    manual_tx::commit(tab_id).await
}

#[tauri::command]
pub async fn manual_tx_rollback(tab_id: String) -> Result<manual_tx::ManualTxStatus, PyroError> {
    manual_tx::rollback(tab_id).await
}

/// The user was told that the tab's transaction was lost with the SSH tunnel.
#[tauri::command]
pub async fn manual_tx_acknowledge_loss(
    tab_id: String,
) -> Result<manual_tx::ManualTxStatus, PyroError> {
    manual_tx::acknowledge_loss(tab_id).await
}

#[tauri::command]
pub async fn manual_tx_end(tab_id: String) -> Result<(), PyroError> {
    manual_tx::end(tab_id).await
}

#[tauri::command]
pub async fn cancel_query(query_id: String, state: State<'_, DbState>) -> Result<bool, PyroError> {
    service::cancel_query(query_id, &state).await
}

#[tauri::command]
pub async fn list_routines(
    database: String,
    routine_type: Option<String>,
    state: State<'_, DbState>,
) -> Result<Vec<RoutineMetadata>, PyroError> {
    service::list_routines(database, routine_type, &state).await
}

#[tauri::command]
pub async fn get_routine_definition(
    database: String,
    name: Option<String>,
    routine_name: Option<String>,
    routine_type: String,
    state: State<'_, DbState>,
) -> Result<RoutineDetail, PyroError> {
    let final_name = name.or(routine_name).unwrap_or_default();
    service::get_routine_definition(database, final_name, routine_type, &state).await
}

#[tauri::command]
pub async fn list_triggers(
    database: String,
    table: Option<String>,
    state: State<'_, DbState>,
) -> Result<Vec<TriggerMetadata>, PyroError> {
    service::list_triggers(database, table, &state).await
}

#[tauri::command]
pub async fn get_trigger_definition(
    database: String,
    name: Option<String>,
    trigger_name: Option<String>,
    table: Option<String>,
    state: State<'_, DbState>,
) -> Result<TriggerDetail, PyroError> {
    let final_name = name.or(trigger_name).unwrap_or_default();
    service::get_trigger_definition(database, final_name, table, &state).await
}

#[tauri::command]
pub async fn drop_routine(
    database: String,
    name: Option<String>,
    routine_name: Option<String>,
    routine_type: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    let final_name = name.or(routine_name).unwrap_or_default();
    service::drop_routine(database, final_name, routine_type, &state).await
}

#[tauri::command]
pub async fn drop_trigger(
    database: String,
    name: Option<String>,
    trigger_name: Option<String>,
    table: Option<String>,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    let final_name = name.or(trigger_name).unwrap_or_default();
    service::drop_trigger(database, final_name, table, &state).await
}

#[tauri::command]
pub async fn save_routine(
    database: String,
    old_name: Option<String>,
    routine_type: String,
    ddl: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::save_routine(database, old_name, routine_type, ddl, &state).await
}

#[tauri::command]
pub async fn save_trigger(
    database: String,
    old_name: Option<String>,
    old_table: Option<String>,
    ddl: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::save_trigger(database, old_name, old_table, ddl, &state).await
}

#[tauri::command]
pub async fn execute_routine(
    database: String,
    name: Option<String>,
    routine_name: Option<String>,
    routine_type: String,
    params: Vec<serde_json::Value>,
    state: State<'_, DbState>,
) -> Result<QueryExecutionResult, PyroError> {
    let final_name = name.or(routine_name).unwrap_or_default();
    service::execute_routine(database, final_name, routine_type, params, &state).await
}

// ─── Index management ────────────────────────────────────────────────────────

#[tauri::command]
pub async fn list_indexes(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<Vec<IndexMetadata>, PyroError> {
    service::list_indexes(database, table, &state).await
}

#[tauri::command]
pub async fn create_index(
    req: CreateIndexRequest,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::create_index(req, &state).await
}

#[tauri::command]
pub async fn drop_index(
    database: String,
    table: String,
    index_name: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::drop_index(database, table, index_name, &state).await
}

// ─── Safe Mode Analysis ──────────────────────────────────────────────────────

#[tauri::command]
pub async fn check_sql_safety(
    sql: String,
    state: State<'_, DbState>,
) -> Result<safe_mode::SqlSafetyAnalysis, PyroError> {
    Ok(service::check_sql_safety(&sql, &state).await)
}

/// Issues a single-use token authorizing `execute_query` to run exactly `sql`.
/// The frontend calls it only after the user confirms `SafeExecutionModal`.
#[tauri::command]
pub async fn confirm_sql_execution(sql: String) -> Result<String, PyroError> {
    safe_mode_gate::ConfirmationStore::global().issue(&sql)
}

// ─── P3: Operational Intelligence & Advanced Administration Commands ────────

#[tauri::command]
pub async fn get_database_dashboard(
    database: String,
    state: State<'_, DbState>,
) -> Result<DatabaseDashboardInfo, PyroError> {
    service::get_database_dashboard(database, &state).await
}

#[tauri::command]
pub async fn get_live_engine_metrics(
    state: State<'_, DbState>,
) -> Result<LiveEngineMetrics, PyroError> {
    service::get_live_engine_metrics(&state).await
}

#[tauri::command]
pub async fn get_health_report(
    database: String,
    state: State<'_, DbState>,
) -> Result<HealthReport, PyroError> {
    service::get_health_report(database, &state).await
}

#[tauri::command]
pub async fn analyze_slow_query(
    sql: String,
    database: Option<String>,
    state: State<'_, DbState>,
) -> Result<SlowQueryAnalysis, PyroError> {
    service::analyze_slow_query(sql, database, &state).await
}

#[tauri::command]
pub async fn analyze_database_indexes(
    database: String,
    state: State<'_, DbState>,
) -> Result<IndexAdvisorReport, PyroError> {
    service::analyze_database_indexes(database, &state).await
}

#[tauri::command]
pub async fn analyze_table_indexes(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<IndexAdvisorReport, PyroError> {
    service::analyze_table_indexes(database, table, &state).await
}

#[tauri::command]
pub async fn compare_schemas(
    source_database: String,
    target_database: String,
    state: State<'_, DbState>,
) -> Result<SchemaDiffResult, PyroError> {
    service::compare_schemas(source_database, target_database, &state).await
}

#[tauri::command]
pub async fn compare_cross_connection_schemas(
    source_config: ConnectionConfig,
    source_database: String,
    target_config: ConnectionConfig,
    target_database: String,
) -> Result<SchemaDiffResult, PyroError> {
    service::compare_cross_connection_schemas(
        source_config,
        source_database,
        target_config,
        target_database,
    )
    .await
}

#[tauri::command]
pub fn generate_migration_plan(diff: SchemaDiffResult) -> MigrationPlan {
    service::generate_migration_plan(diff)
}

#[tauri::command]
pub async fn get_table_options(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<table_options::TableOptionsInfo, PyroError> {
    service::get_table_options(database, table, &state).await
}

#[tauri::command]
pub async fn preview_table_options(
    database: String,
    table: String,
    change: table_options::TableOptionsChange,
    state: State<'_, DbState>,
) -> Result<Option<String>, PyroError> {
    service::preview_table_options(database, table, change, &state).await
}

#[tauri::command]
pub async fn apply_table_options(
    database: String,
    table: String,
    change: table_options::TableOptionsChange,
    state: State<'_, DbState>,
) -> Result<Option<String>, PyroError> {
    service::apply_table_options(database, table, change, &state).await
}

#[tauri::command]
pub async fn get_table_inspector_details(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<TableInspectorDetails, PyroError> {
    service::get_table_inspector_details(database, table, &state).await
}

#[tauri::command]
pub async fn execute_table_operation(
    database: String,
    table: String,
    operation: String,
    state: State<'_, DbState>,
) -> Result<TableOperationResult, PyroError> {
    service::execute_table_operation(database, table, operation, &state).await
}

#[tauri::command]
pub async fn execute_maintenance_flush(
    flush_type: String,
    state: State<'_, DbState>,
) -> Result<String, PyroError> {
    service::execute_maintenance_flush(flush_type, &state).await
}

#[tauri::command]
pub async fn execute_kill_process(
    process_id: u64,
    kill_type: String,
    state: State<'_, DbState>,
) -> Result<String, PyroError> {
    service::execute_kill_process(process_id, kill_type, &state).await
}

#[tauri::command]
pub async fn diagnose_query_with_metadata(
    sql: String,
    database: Option<String>,
    state: State<'_, DbState>,
) -> Result<SqlAssistantDiagnosis, PyroError> {
    service::diagnose_query_with_metadata(sql, database, &state).await
}

#[tauri::command]
pub async fn build_sanitized_ai_context(
    database: String,
    tables: Vec<String>,
    query: Option<String>,
    error_message: Option<String>,
    include_indexes: bool,
    state: State<'_, DbState>,
) -> Result<AiDatabaseContext, PyroError> {
    service::build_sanitized_ai_context(
        database,
        tables,
        query,
        error_message,
        include_indexes,
        &state,
    )
    .await
}

#[tauri::command]
pub async fn get_server_slow_queries(
    database: Option<String>,
    state: State<'_, DbState>,
) -> Result<ServerSlowQueriesReport, PyroError> {
    service::get_server_slow_queries(database, &state).await
}

#[tauri::command]
pub async fn get_database_tables_overview(
    database: String,
    state: State<'_, DbState>,
) -> Result<DatabaseTablesOverview, PyroError> {
    service::get_database_tables_overview(database, &state).await
}

#[tauri::command]
pub async fn export_sql_dump(
    req: SqlDumpRequest,
    state: State<'_, DbState>,
) -> Result<SqlDumpSummary, PyroError> {
    if let Some(path) = &req.output_file_path {
        crate::file_grants::require(path).map_err(PyroError::InvalidOperation)?;
    }
    service::export_sql_dump(req, &state).await
}

/// Masking strategy catalog for the UI (Roadmap V3 · Fase 3).
#[tauri::command]
pub fn get_masking_presets() -> Vec<masking::MaskingPreset> {
    masking::presets()
}

/// SQL dump with personal data masked; refuses to run without masking rules so a
/// "masked" export can never silently contain the original data.
#[tauri::command]
pub async fn export_masked_dump(
    req: SqlDumpRequest,
    state: State<'_, DbState>,
) -> Result<SqlDumpSummary, PyroError> {
    let has_rules = req.masking.as_ref().is_some_and(|m| {
        m.rules
            .iter()
            .any(|r| r.strategy != masking::MaskingStrategy::Keep)
    });
    if !has_rules {
        return Err(PyroError::InvalidOperation(crate::tr!("db._b1").into()));
    }
    export_sql_dump(req, state).await
}

#[tauri::command]
pub async fn execute_directory_backup(
    options: crate::db::backup::BackupOptions,
    state: State<'_, DbState>,
) -> Result<crate::db::backup::BackupSummary, PyroError> {
    crate::file_grants::require(options.output_dir.to_str().unwrap_or(""))
        .map_err(PyroError::InvalidOperation)?;
    service::execute_directory_backup(options, &state).await
}

#[tauri::command]
pub async fn verify_directory_backup(
    backup_dir: String,
) -> Result<crate::db::backup::BackupVerificationResult, PyroError> {
    crate::file_grants::require(&backup_dir).map_err(PyroError::InvalidOperation)?;
    service::verify_directory_backup(backup_dir)
}

#[tauri::command]
pub async fn execute_directory_restore(
    req: crate::db::backup::DirectoryRestoreRequest,
    app_handle: tauri::AppHandle,
    state: State<'_, DbState>,
) -> Result<crate::db::backup::DirectoryRestoreSummary, PyroError> {
    crate::file_grants::require(&req.backup_dir).map_err(PyroError::InvalidOperation)?;
    if let Some(ref base_dir) = req.base_backup_dir {
        crate::file_grants::require(base_dir).map_err(PyroError::InvalidOperation)?;
    }
    service::execute_directory_restore(req, Some(&app_handle), &state).await
}

#[tauri::command]
pub async fn get_backup_profiles() -> Result<Vec<crate::db::backup::BackupProfile>, PyroError> {
    service::get_backup_profiles()
}

#[tauri::command]
pub async fn save_backup_profile(
    profile: crate::db::backup::BackupProfile,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    let granted = |dir: &str| crate::file_grants::require(dir).is_ok();
    let base_dir = profile.base_backup_dir.as_deref().unwrap_or("");
    if !granted(&profile.target_dir) || !(base_dir.is_empty() || granted(base_dir)) {
        // Allow editing an existing profile whose folders have not changed.
        let saved = service::get_backup_profiles()
            .unwrap_or_default()
            .into_iter()
            .find(|p| p.id == profile.id);
        let known = |dir: &str, pick: fn(&crate::db::backup::BackupProfile) -> Option<&str>| {
            granted(dir) || saved.as_ref().and_then(pick) == Some(dir)
        };
        if !known(&profile.target_dir, |p| Some(p.target_dir.as_str()))
            || !(base_dir.is_empty() || known(base_dir, |p| p.base_backup_dir.as_deref()))
        {
            return Err(PyroError::InvalidOperation(crate::tr!("db.__1").into()));
        }
    }
    service::save_backup_profile(profile, &state).await
}

#[tauri::command]
pub async fn delete_backup_profile(id: String) -> Result<(), PyroError> {
    service::delete_backup_profile(id)
}

#[tauri::command]
pub async fn get_backup_history(
    limit: Option<usize>,
) -> Result<Vec<crate::db::backup::BackupExecutionRecord>, PyroError> {
    service::get_backup_history(limit)
}

#[tauri::command]
pub async fn clear_backup_history() -> Result<(), PyroError> {
    service::clear_backup_history()
}

#[tauri::command]
pub async fn run_backup_profile(
    id: String,
    state: State<'_, DbState>,
) -> Result<crate::db::backup::BackupExecutionRecord, PyroError> {
    service::run_backup_profile(id, &state).await
}

#[tauri::command]
pub async fn enforce_profile_retention(
    id: String,
) -> Result<crate::db::backup::RetentionResult, PyroError> {
    service::enforce_profile_retention(id)
}

#[tauri::command]
pub async fn check_binlog_requirements(
    state: State<'_, DbState>,
) -> Result<crate::db::backup::BinlogRequirements, PyroError> {
    service::check_binlog_requirements(&state).await
}

#[tauri::command]
pub async fn verify_binlog_chain(
    base_backup_dir: String,
    state: State<'_, DbState>,
) -> Result<crate::db::backup::BinlogChainCheck, PyroError> {
    crate::file_grants::require(&base_backup_dir).map_err(PyroError::InvalidOperation)?;
    service::verify_binlog_chain(base_backup_dir, &state).await
}

#[tauri::command]
pub async fn execute_binlog_backup(
    options: crate::db::backup::BinlogBackupOptions,
    state: State<'_, DbState>,
) -> Result<crate::db::backup::BinlogBackupSummary, PyroError> {
    let base_dir_str = options.base_backup_dir.to_string_lossy();
    crate::file_grants::require(&base_dir_str).map_err(PyroError::InvalidOperation)?;
    let output_dir_str = options.output_dir.to_string_lossy();
    crate::file_grants::require(&output_dir_str).map_err(PyroError::InvalidOperation)?;
    service::execute_binlog_backup(options, &state).await
}

#[tauri::command]
pub async fn execute_point_in_time_restore(
    request: crate::db::backup::PointInTimeRestoreRequest,
    state: State<'_, DbState>,
) -> Result<crate::db::backup::PointInTimeRestoreSummary, PyroError> {
    crate::file_grants::require(&request.base_backup_dir).map_err(PyroError::InvalidOperation)?;
    for dir in &request.incremental_dirs {
        crate::file_grants::require(dir).map_err(PyroError::InvalidOperation)?;
    }
    service::execute_point_in_time_restore(request, &state).await
}

#[tauri::command]
pub async fn pick_backup_directory_dialog(
    default_path: Option<String>,
) -> Result<Option<String>, String> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(&crate::tr!("db.__2"));
    // Start in the folder the field already shows (#66: the argument was ignored).
    if let Some(dir) = default_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(std::path::Path::new)
        .filter(|p| p.is_dir())
    {
        dialog = dialog.set_directory(dir);
    }
    let folder = dialog.pick_folder().await;

    Ok(folder.map(|f| crate::file_grants::grant(f.path())))
}

#[tauri::command]
pub async fn save_sql_dialog(
    default_name: Option<String>,
    default_filename: Option<String>,
) -> Result<Option<String>, String> {
    let raw_name = default_name
        .or(default_filename)
        .unwrap_or_else(|| "database_dump.sql".to_string());

    let file_name = if raw_name.trim().is_empty() {
        "database_dump.sql".to_string()
    } else {
        raw_name
    };

    let file = rfd::AsyncFileDialog::new()
        .add_filter("SQL Script (*.sql)", &["sql"])
        .set_file_name(&file_name)
        .set_title(&crate::tr!("db._b2"))
        .save_file()
        .await;

    Ok(file.map(|f| crate::file_grants::grant(f.path())))
}

// ─── Database files (SQLite, DuckDB) ─────────────────────────────────────────

/// Name and extensions of the files of an engine without a server.
fn database_file_filter(engine: engine::DbEngine) -> (String, &'static [&'static str]) {
    if engine == engine::DbEngine::DuckDb {
        let extensions = &duckdb::connect::DUCKDB_FILE_EXTENSIONS;
        return (crate::tr!("db.databaseFile", engine = "DuckDB"), extensions);
    }
    let extensions = &sqlite::connect::SQLITE_FILE_EXTENSIONS;
    (crate::tr!("db.databaseFile", engine = "SQLite"), extensions)
}

/// Asks for an existing database file.
#[tauri::command]
pub async fn open_database_file_dialog(engine: engine::DbEngine) -> Result<Option<String>, String> {
    let (name, extensions) = database_file_filter(engine);
    let file = rfd::AsyncFileDialog::new()
        .add_filter(name, extensions)
        .set_title(&crate::tr!(
            "db.openDatabaseFile",
            engine = engine.display_name()
        ))
        .pick_file()
        .await;
    Ok(file.map(|f| crate::file_grants::grant(f.path())))
}

/// Asks where to create a new, empty database and creates it.
#[tauri::command]
pub async fn create_database_file_dialog(
    engine: engine::DbEngine,
) -> Result<Option<String>, PyroError> {
    let (name, extensions) = database_file_filter(engine);
    let file = rfd::AsyncFileDialog::new()
        .add_filter(name, extensions)
        .set_file_name(format!(
            "{}.{}",
            crate::tr!("db.newDatabaseName"),
            extensions[0]
        ))
        .set_title(&crate::tr!(
            "db.createDatabaseFile",
            engine = engine.display_name()
        ))
        .save_file()
        .await;
    let Some(file) = file else {
        return Ok(None);
    };
    let path = crate::file_grants::grant(file.path());
    if engine == engine::DbEngine::DuckDb {
        duckdb::connect::create_database_file(&path).await?;
    } else {
        sqlite::connect::create_database_file(&path).await?;
    }
    Ok(Some(path))
}

/// Creates (or reuses) the optional demo SQLite database and returns its path.
#[tauri::command]
pub async fn create_demo_database() -> Result<String, PyroError> {
    let path = sqlite::demo::ensure_demo_database().await?;
    Ok(crate::file_grants::grant(&path))
}

/// Saves an embedded PHP tunnel script (`pyro_tunnel.php` or `pyro_tunnel_sqlite.php`)
/// to a user-chosen file, optionally injecting `$tunnelToken`.
#[tauri::command]
pub async fn save_tunnel_script(
    kind: String,
    token: Option<String>,
    dialog_title: Option<String>,
) -> Result<Option<String>, PyroError> {
    let script_kind = tunnel_script::TunnelScriptKind::parse(&kind)?;
    let content = tunnel_script::render_tunnel_script(script_kind, token.as_deref())?;
    let title = dialog_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| crate::tr!("db.__3"));

    let file = rfd::AsyncFileDialog::new()
        .add_filter("PHP", &["php"])
        .set_file_name(script_kind.default_filename())
        .set_title(title)
        .save_file()
        .await;

    let Some(file) = file else {
        return Ok(None);
    };

    tokio::fs::write(file.path(), content.as_bytes())
        .await
        .map_err(|e| PyroError::Io(crate::tr!("db.__4", e = e)))?;

    Ok(Some(file.path().to_string_lossy().to_string()))
}

/// Asks where to save a copy of the open database file.
#[tauri::command]
pub async fn save_file_backup_dialog(
    engine: engine::DbEngine,
    default_filename: Option<String>,
) -> Result<Option<String>, String> {
    let (name, extensions) = database_file_filter(engine);
    let file_name = default_filename.unwrap_or_else(|| format!("backup.{}", extensions[0]));
    let file = rfd::AsyncFileDialog::new()
        .add_filter(name, extensions)
        .set_file_name(&file_name)
        .set_title(&crate::tr!(
            "db.saveFileBackup",
            engine = engine.display_name()
        ))
        .save_file()
        .await;
    Ok(file.map(|f| crate::file_grants::grant(f.path())))
}

#[tauri::command]
pub async fn backup_database_file(
    file_path: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    crate::file_grants::require(&file_path).map_err(PyroError::InvalidOperation)?;
    service::backup_database_file(&file_path, &state).await
}

/// Server, credentials and database of the active Firebird session, as gbak needs them.
async fn firebird_gbak_target(
    state: &DbState,
) -> Result<(firebird::gbak::GbakConnection, String, bool), PyroError> {
    let session = session::get_session(state).await?;
    let state::SessionTransport::Firebird { backend, .. } = &session.backend.transport else {
        return Err(PyroError::InvalidOperation(crate::tr!("db.__5").into()));
    };
    let config = backend.config();
    Ok((
        firebird::gbak::GbakConnection {
            host: config.host.clone(),
            port: config.port,
            user: config.user.clone(),
            password: config.password.clone(),
            role: config.role.clone(),
        },
        config.database.clone(),
        session.backend.read_only,
    ))
}

fn emit_gbak_progress(
    app: &tauri::AppHandle,
) -> impl FnMut(firebird::gbak::GbakProgressEvent) + '_ {
    use tauri::Emitter;
    move |event| {
        let _ = app.emit(firebird::gbak::PROGRESS_EVENT, event);
    }
}

#[tauri::command]
pub async fn firebird_gbak_status(gbak_path: Option<String>) -> firebird::gbak::GbakStatus {
    match firebird::gbak::resolve_gbak(gbak_path.as_deref()).await {
        Ok(installation) => firebird::gbak::GbakStatus {
            found: true,
            executable: Some(installation.executable.to_string_lossy().to_string()),
            version: Some(installation.version),
            error: None,
        },
        Err(error) => firebird::gbak::GbakStatus {
            found: false,
            executable: None,
            version: None,
            error: Some(error.to_string()),
        },
    }
}

#[tauri::command]
pub async fn firebird_gbak_backup(
    app: tauri::AppHandle,
    request: firebird::gbak::GbakBackupRequest,
    state: State<'_, DbState>,
) -> Result<firebird::gbak::GbakRunResult, PyroError> {
    if request.location == firebird::gbak::GbakFileLocation::Local {
        crate::file_grants::require(&request.file_path).map_err(PyroError::InvalidOperation)?;
    }
    let (connection, database, _) = firebird_gbak_target(&state).await?;
    let installation = firebird::gbak::resolve_gbak(request.gbak_path.as_deref()).await?;
    firebird::gbak::backup(
        &installation,
        &connection,
        &database,
        &request,
        emit_gbak_progress(&app),
    )
    .await
}

#[tauri::command]
pub async fn firebird_gbak_restore(
    app: tauri::AppHandle,
    request: firebird::gbak::GbakRestoreRequest,
    state: State<'_, DbState>,
) -> Result<firebird::gbak::GbakRunResult, PyroError> {
    if request.location == firebird::gbak::GbakFileLocation::Local {
        crate::file_grants::require(&request.backup_path).map_err(PyroError::InvalidOperation)?;
    }
    let (connection, database, read_only) = firebird_gbak_target(&state).await?;
    if read_only {
        return Err(read_only::read_only_error(&crate::tr!("db.__6")));
    }
    if request.replace && same_firebird_database(&request.target_database, &database) {
        return Err(PyroError::InvalidOperation(crate::tr!("db.__7").into()));
    }
    let installation = firebird::gbak::resolve_gbak(request.gbak_path.as_deref()).await?;
    firebird::gbak::restore(
        &installation,
        &connection,
        &request,
        emit_gbak_progress(&app),
    )
    .await
}

/// Paths compare case-insensitively with either slash: Firebird runs on
/// Windows and Linux servers, and aliases are case-insensitive.
fn same_firebird_database(a: &str, b: &str) -> bool {
    let normalize = |value: &str| value.trim().replace('\\', "/").to_lowercase();
    normalize(a) == normalize(b)
}

#[tauri::command]
pub fn cancel_firebird_gbak(operation_id: String) -> bool {
    firebird::gbak::cancel(&operation_id)
}

#[tauri::command]
pub async fn save_firebird_backup_dialog(
    default_filename: Option<String>,
) -> Result<Option<String>, String> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter("Firebird backup (*.fbk)", &["fbk", "gbk"])
        .set_file_name(default_filename.unwrap_or_else(|| "backup.fbk".into()))
        .set_title(crate::tr!("db.gbakSaveTitle"))
        .save_file()
        .await;
    Ok(file.map(|f| crate::file_grants::grant(f.path())))
}

#[tauri::command]
pub async fn open_firebird_backup_dialog() -> Result<Option<String>, String> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter("Firebird backup (*.fbk)", &["fbk", "gbk"])
        .set_title(crate::tr!("db.gbakOpenTitle"))
        .pick_file()
        .await;
    Ok(file.map(|f| crate::file_grants::grant(f.path())))
}

#[tauri::command]
pub async fn pick_gbak_executable_dialog() -> Result<Option<String>, String> {
    let file = rfd::AsyncFileDialog::new()
        .set_title(crate::tr!("db.gbakPickTitle"))
        .pick_file()
        .await;
    Ok(file.map(|f| f.path().to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn open_sql_dialog() -> Result<Option<String>, String> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter("SQL Script (*.sql)", &["sql"])
        .set_title(&crate::tr!("db._b7"))
        .pick_file()
        .await;

    Ok(file.map(|f| crate::file_grants::grant(f.path())))
}

#[tauri::command]
pub async fn execute_sql_restore(
    req: SqlRestoreRequest,
    app_handle: tauri::AppHandle,
    state: State<'_, DbState>,
) -> Result<SqlRestoreSummary, PyroError> {
    crate::file_grants::require(&req.file_path).map_err(PyroError::InvalidOperation)?;
    service::execute_sql_restore(req, Some(&app_handle), &state).await
}

// ─── P4: AI Intelligence & Automation Commands ──────────────────────────────

#[tauri::command]
pub async fn explain_sql_ai(
    database: String,
    sql: String,
    config: ai::AiConfig,
    state: State<'_, DbState>,
) -> Result<ai::SqlExplanationResult, PyroError> {
    service::explain_sql_ai(database, sql, config, &state).await
}

#[tauri::command]
pub async fn generate_sql_ai(
    database: String,
    prompt: String,
    config: ai::AiConfig,
    state: State<'_, DbState>,
) -> Result<ai::SqlGenerationResult, PyroError> {
    service::generate_sql_ai(database, prompt, config, &state).await
}

#[tauri::command]
pub async fn optimize_sql_ai(
    database: String,
    sql: String,
    config: ai::AiConfig,
    state: State<'_, DbState>,
) -> Result<ai::SqlOptimizationResult, PyroError> {
    service::optimize_sql_ai(database, sql, config, &state).await
}

#[tauri::command]
pub async fn fix_sql_error_ai(
    database: String,
    sql: String,
    error_message: String,
    sqlstate: Option<String>,
    error_code: Option<u32>,
    config: ai::AiConfig,
    state: State<'_, DbState>,
) -> Result<ai::SqlErrorFixResult, PyroError> {
    service::fix_sql_error_ai(
        database,
        sql,
        error_message,
        sqlstate,
        error_code,
        config,
        &state,
    )
    .await
}

#[tauri::command]
pub async fn generate_sql_tests_ai(
    database: String,
    sql: String,
    config: ai::AiConfig,
    state: State<'_, DbState>,
) -> Result<ai::SqlTestCasesResult, PyroError> {
    service::generate_sql_tests_ai(database, sql, config, &state).await
}

#[tauri::command]
pub async fn generate_documentation_ai(
    database: String,
    target_type: String,
    target_name: String,
    config: ai::AiConfig,
    state: State<'_, DbState>,
) -> Result<ai::SqlDocumentationResult, PyroError> {
    service::generate_documentation_ai(database, target_type, target_name, config, &state).await
}

#[tauri::command]
pub async fn run_database_agent_ai(
    database: String,
    question: String,
    config: ai::AiConfig,
    max_steps: Option<usize>,
    state: State<'_, DbState>,
) -> Result<ai::AgentRunResult, PyroError> {
    service::run_database_agent_ai(database, question, config, max_steps, &state).await
}

#[tauri::command]
pub async fn smart_search_schema_ai(
    database: String,
    query: String,
    config: Option<ai::AiConfig>,
    state: State<'_, DbState>,
) -> Result<ai::SmartSearchResult, PyroError> {
    service::smart_search_schema_ai(database, query, config, &state).await
}

#[tauri::command]
pub async fn get_database_health_summary_ai(
    database: String,
    config: Option<ai::AiConfig>,
    state: State<'_, DbState>,
) -> Result<ai::DatabaseHealthSummaryResult, PyroError> {
    service::get_database_health_summary_ai(database, config, &state).await
}

#[tauri::command]
pub async fn review_schema_migration_ai(
    diff: models::SchemaDiffResult,
    config: ai::AiConfig,
) -> Result<ai::MigrationReviewResult, PyroError> {
    service::review_schema_migration_ai(diff, config).await
}

#[tauri::command]
pub async fn generate_database_report_ai(
    database: String,
    report_type: String,
    config: Option<ai::AiConfig>,
    state: State<'_, DbState>,
) -> Result<ai::GeneratedReport, PyroError> {
    service::generate_database_report_ai(database, report_type, config, &state).await
}

#[tauri::command]
pub async fn test_ai_provider(config: ai::AiConfig) -> Result<ai::AiCompletionResponse, PyroError> {
    service::test_ai_provider(config).await
}

#[tauri::command]
pub async fn list_local_ai_models(endpoint: Option<String>) -> Result<Vec<String>, PyroError> {
    service::list_local_ai_models(endpoint).await
}

#[tauri::command]
pub async fn execute_transaction(
    database: String,
    statements: Vec<String>,
    safe_mode: Option<bool>,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<usize, PyroError> {
    let guard = service::SafeModeGuard {
        enabled: safe_mode.unwrap_or(true),
        confirmation_token,
    };
    service::execute_transaction(database, statements, guard, &state).await
}

#[tauri::command]
pub async fn compare_table_data(
    request: data_compare::DataCompareRequest,
    state: State<'_, DbState>,
) -> Result<data_compare::DataCompareResult, PyroError> {
    service::compare_table_data(request, &state).await
}

#[tauri::command]
pub async fn plan_test_data(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<test_data::TestDataPlan, PyroError> {
    service::plan_test_data(database, table, &state).await
}

#[tauri::command]
pub async fn generate_test_data(
    request: test_data::TestDataRequest,
    state: State<'_, DbState>,
) -> Result<test_data::TestDataSummary, PyroError> {
    service::generate_test_data(request, &state).await
}

#[tauri::command]
pub async fn get_er_schema(
    database: String,
    state: State<'_, DbState>,
) -> Result<er::ErSchema, PyroError> {
    service::get_er_schema(database, &state).await
}

#[tauri::command]
pub async fn get_design_schema(
    database: String,
    state: State<'_, DbState>,
) -> Result<schema_design::DesignedSchema, PyroError> {
    service::get_design_schema(database, &state).await
}

#[tauri::command]
pub async fn generate_schema_migration(
    database: String,
    desired: schema_design::DesignedSchema,
    state: State<'_, DbState>,
) -> Result<schema_design::SchemaMigration, PyroError> {
    service::generate_schema_migration(database, desired, &state).await
}

/// Applies the UP migration for `desired`. It is computed again from the live
/// schema and run statement by statement (trigger bodies stay whole); Safe Mode
/// checks the token against that exact script, so a schema that changed after
/// the review is refused instead of migrated with different SQL.
#[tauri::command]
pub async fn apply_schema_migration(
    database: String,
    desired: schema_design::DesignedSchema,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<ScriptExecutionResult, PyroError> {
    service::apply_schema_migration(database, desired, confirmation_token, &state).await
}

#[tauri::command]
pub async fn get_referencing_foreign_keys(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<Vec<er::ErRelation>, PyroError> {
    service::get_referencing_foreign_keys(database, table, &state).await
}

#[tauri::command]
pub async fn get_table_foreign_keys(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<Vec<models::ForeignKeyMetadata>, PyroError> {
    service::get_table_foreign_keys(database, table, &state).await
}

#[tauri::command]
pub async fn preview_affected_rows(
    database: String,
    query: String,
    state: State<'_, DbState>,
) -> Result<Option<u64>, PyroError> {
    service::preview_affected_rows(database, query, &state).await
}

// ─── MariaDB Modern Capabilities & Diagnostics Commands ─────────────────────

#[tauri::command]
pub async fn get_server_capabilities(
    state: State<'_, DbState>,
) -> Result<capabilities::ServerCapabilities, PyroError> {
    service::get_server_capabilities(&state).await
}

#[tauri::command]
pub async fn execute_analyze_format_json(
    sql: String,
    database: Option<String>,
    allow_execution: bool,
    state: State<'_, DbState>,
) -> Result<models::AnalyzeExecutionResult, PyroError> {
    service::execute_analyze_format_json(sql, database, allow_execution, &state).await
}

#[tauri::command]
pub async fn list_events(
    database: String,
    state: State<'_, DbState>,
) -> Result<Vec<models::EventMetadata>, PyroError> {
    service::list_events(database, &state).await
}

#[tauri::command]
pub async fn get_event_definition(
    database: String,
    event_name: String,
    state: State<'_, DbState>,
) -> Result<models::EventDetail, PyroError> {
    service::get_event_definition(database, event_name, &state).await
}

#[tauri::command]
pub async fn toggle_event(
    database: String,
    event_name: String,
    enable: bool,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::toggle_event(database, event_name, enable, &state).await
}

#[tauri::command]
pub async fn drop_event(
    database: String,
    event_name: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::drop_event(database, event_name, &state).await
}

#[tauri::command]
pub async fn list_sequences(
    database: String,
    state: State<'_, DbState>,
) -> Result<Vec<models::SequenceMetadata>, PyroError> {
    service::list_sequences(database, &state).await
}

#[tauri::command]
pub async fn get_sequence_definition(
    database: String,
    sequence_name: String,
    state: State<'_, DbState>,
) -> Result<models::SequenceDetail, PyroError> {
    service::get_sequence_definition(database, sequence_name, &state).await
}

#[tauri::command]
pub async fn drop_sequence(
    database: String,
    sequence_name: String,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::drop_sequence(database, sequence_name, &state).await
}

#[tauri::command]
pub async fn get_table_partitions(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<models::TablePartitioningInfo, PyroError> {
    service::get_table_partitions(database, table, &state).await
}

#[tauri::command]
pub async fn inspect_system_versioning(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<models::SystemVersionedTableInfo, PyroError> {
    service::inspect_system_versioning(database, table, &state).await
}

#[tauri::command]
pub async fn list_database_users(
    state: State<'_, DbState>,
) -> Result<Vec<models::DatabaseUserMetadata>, PyroError> {
    service::list_database_users(&state).await
}

#[tauri::command]
pub async fn get_user_grants(
    user: String,
    host: String,
    state: State<'_, DbState>,
) -> Result<models::UserPrivilegeInfo, PyroError> {
    service::get_user_grants(user, host, &state).await
}

#[tauri::command]
pub async fn get_user_permissions(
    user: String,
    host: String,
    state: State<'_, DbState>,
) -> Result<user::UserPermissions, PyroError> {
    service::get_user_permissions(user, host, &state).await
}

/// Statements (passwords masked) that would bring the account to the desired state.
#[tauri::command]
pub async fn plan_user_changes(
    request: user::UserChangeRequest,
    state: State<'_, DbState>,
) -> Result<Vec<String>, PyroError> {
    service::plan_user_changes(request, &state).await
}

/// Applies account changes; the plan is recomputed and must match the confirmed preview.
#[tauri::command]
pub async fn save_user_permissions(
    request: user::UserChangeRequest,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<ScriptExecutionResult, PyroError> {
    service::save_user_permissions(request, confirmation_token, &state).await
}

/// Creates an account (`request.create` is required) with its attributes and grants.
#[tauri::command]
pub async fn create_user(
    request: user::UserChangeRequest,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<ScriptExecutionResult, PyroError> {
    if request.create.is_none() {
        return Err(PyroError::InvalidOperation(crate::tr!("db.__8").into()));
    }
    service::save_user_permissions(request, confirmation_token, &state).await
}

#[tauri::command]
pub async fn delete_user(
    user: String,
    host: String,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::delete_user(user, host, confirmation_token, &state).await
}

#[tauri::command]
pub async fn get_active_locks_and_transactions(
    state: State<'_, DbState>,
) -> Result<locks::LocksAndTransactionsReport, PyroError> {
    service::get_active_locks_and_transactions(&state).await
}

#[tauri::command]
pub async fn kill_server_thread(
    thread_id: u64,
    mode: locks::KillThreadMode,
    confirmation_token: Option<String>,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    service::kill_server_thread(thread_id, mode, confirmation_token, &state).await
}

/// Columns of a table in the designer's model (defaults, ON UPDATE, generated).
#[tauri::command]
pub async fn get_design_columns(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<Vec<schema_design::DesignColumn>, PyroError> {
    let session = service::active_session(&state).await?;
    column_change::design_columns(&session.backend, &database, &table).await
}

#[tauri::command]
pub async fn plan_mysql_column_change(
    req: column_change::MySqlColumnChangeRequest,
    state: State<'_, DbState>,
) -> Result<column_change::ColumnChangePlan, PyroError> {
    let session = service::active_session(&state).await?;
    column_change::plan_column_change(&session.backend, &req).await
}

#[tauri::command]
pub async fn apply_mysql_column_change(
    req: column_change::MySqlColumnChangeRequest,
    state: State<'_, DbState>,
) -> Result<(), PyroError> {
    let session = service::active_session(&state).await?;
    column_change::apply_column_change(&session.backend, &req).await
}

#[tauri::command]
pub async fn inspect_transfer_databases(
    connection: Option<ConnectionConfig>,
    state: State<'_, DbState>,
) -> Result<transfer::TransferDatabaseCatalog, PyroError> {
    transfer::inspect_transfer_databases(connection, &state).await
}

#[tauri::command]
pub async fn inspect_transfer_objects(
    connection: Option<ConnectionConfig>,
    database: String,
    state: State<'_, DbState>,
) -> Result<transfer::TransferObjectsCatalog, PyroError> {
    transfer::inspect_transfer_objects(connection, database, &state).await
}

#[tauri::command]
pub async fn preview_transfer_plan(
    request: transfer::TransferRequest,
    state: State<'_, DbState>,
) -> Result<transfer::TransferPreview, PyroError> {
    transfer::preview_transfer_plan(request, &state).await
}

#[tauri::command]
pub async fn execute_data_transfer(
    request: transfer::TransferRequest,
    state: State<'_, DbState>,
) -> Result<transfer::TransferResult, PyroError> {
    transfer::execute_data_transfer(request, &state).await
}

// ─── Ragnos dataset spec ("Generar dataset Ragnos") ──────────────────────────

/// Drafts the Ragnos dataset spec of a table from its schema.
#[tauri::command]
pub async fn ragnos_draft_spec(
    database: String,
    table: String,
    state: State<'_, DbState>,
) -> Result<ragnos::DatasetDraft, PyroError> {
    service::ragnos_draft_spec(database, table, &state).await
}

/// Problems of a spec against Ragnos' JSON Schema and the guide's rules.
#[tauri::command]
pub async fn validate_ragnos_spec(
    spec: serde_json::Value,
) -> Result<Vec<ragnos::SpecIssue>, PyroError> {
    Ok(ragnos::validate_spec(&spec))
}

/// Validates the spec and, only if it is valid, asks where to save it.
#[tauri::command]
pub async fn save_ragnos_spec_dialog(
    spec_text: String,
    dialog_title: Option<String>,
) -> Result<Option<String>, PyroError> {
    let spec = ragnos::parse_spec_text(&spec_text)?;
    if !ragnos::validate_spec(&spec).is_empty() {
        return Err(PyroError::InvalidOperation(crate::tr!("db.__9").into()));
    }
    let title = dialog_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| crate::tr!("db._b8"));
    let file = rfd::AsyncFileDialog::new()
        .add_filter("JSON", &["json"])
        .set_file_name(ragnos::suggested_file_name(&spec))
        .set_title(title)
        .save_file()
        .await;
    let Some(file) = file else {
        return Ok(None);
    };
    tokio::fs::write(file.path(), ragnos::normalize_file_text(&spec_text))
        .await
        .map_err(|e| PyroError::Io(crate::tr!("db.__10", e = e)))?;
    Ok(Some(file.path().to_string_lossy().to_string()))
}

/// Asks for the folder of a Ragnos project (the one with `spark`).
#[tauri::command]
pub async fn pick_ragnos_project_dialog(
    default_path: Option<String>,
    dialog_title: Option<String>,
) -> Result<Option<String>, PyroError> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(
        dialog_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&crate::tr!("db._b9")),
    );
    if let Some(dir) = default_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(std::path::Path::new)
        .filter(|p| p.is_dir())
    {
        dialog = dialog.set_directory(dir);
    }
    let Some(folder) = dialog.pick_folder().await else {
        return Ok(None);
    };
    if !ragnos::make::is_ragnos_project(folder.path()) {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "db.__11",
            v0 = folder.path().display()
        )));
    }
    Ok(Some(crate::file_grants::grant(folder.path())))
}

/// Runs `php spark ragnos:make --from-spec=... [--dry-run]` in a project folder
/// chosen with `pick_ragnos_project_dialog`.
#[tauri::command]
pub async fn run_ragnos_make(
    project_dir: String,
    spec_text: String,
    file_name: String,
    dry_run: bool,
    php: Option<String>,
) -> Result<ragnos::make::RagnosMakeOutput, PyroError> {
    crate::file_grants::require(&project_dir).map_err(PyroError::InvalidOperation)?;
    ragnos::make::run_make(
        std::path::Path::new(&project_dir),
        &spec_text,
        &file_name,
        dry_run,
        php.as_deref(),
    )
    .await
}

/// Data profile of a table: a sample by default, every row with `full`.
#[tauri::command]
pub async fn profile_table(
    request: profile::TableProfileRequest,
    on_progress: tauri::ipc::Channel<profile::ProfileProgress>,
    state: State<'_, DbState>,
) -> Result<profile::DataProfile, PyroError> {
    let session = service::get_session(&state).await?;
    profile::cancellable(
        &request.operation_id,
        profile::profile_table(&session.backend, &request, |progress| {
            let _ = on_progress.send(progress);
        }),
    )
    .await
}

/// Data profile of the rows of a query result.
#[tauri::command]
pub async fn profile_rows(
    columns: Vec<String>,
    rows: Vec<Vec<serde_json::Value>>,
) -> Result<profile::DataProfile, PyroError> {
    tokio::task::spawn_blocking(move || profile::profile_rows(columns, &rows))
        .await
        .map_err(|error| PyroError::Database(error.to_string()))
}

/// Sampled values of the chosen columns of a table, for its charts.
#[tauri::command]
pub async fn sample_chart_rows(
    request: profile::ChartRowsRequest,
    state: State<'_, DbState>,
) -> Result<profile::ChartRows, PyroError> {
    let session = service::get_session(&state).await?;
    profile::cancellable(
        &request.operation_id,
        profile::chart_rows(&session.backend, &request),
    )
    .await
}

/// Groups of a pivot table. `cancel_query` with its operation id stops it.
#[tauri::command]
pub async fn table_pivot(
    request: profile::pivot::PivotRequest,
    state: State<'_, DbState>,
) -> Result<profile::pivot::PivotData, PyroError> {
    let session = service::get_session(&state).await?;
    profile::pivot::pivot(&session.backend, &request).await
}

/// Totals per day of a table, for its chart over time.
#[tauri::command]
pub async fn table_timeline(
    request: profile::timeline::TimelineRequest,
    state: State<'_, DbState>,
) -> Result<profile::timeline::Timeline, PyroError> {
    let session = service::get_session(&state).await?;
    profile::cancellable(
        &request.operation_id,
        profile::timeline::timeline(&session.backend, &request),
    )
    .await
}

#[tauri::command]
pub async fn explain_profile_ai(
    summary: String,
    config: ai::AiConfig,
    state: State<'_, DbState>,
) -> Result<String, PyroError> {
    service::explain_profile_ai(summary, config, &state).await
}

#[tauri::command]
pub fn cancel_profile(operation_id: String) -> bool {
    profile::cancel(&operation_id)
}
