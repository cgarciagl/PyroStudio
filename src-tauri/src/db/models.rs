use serde::{Deserialize, Serialize};

use super::engine::DbEngine;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpTunnelConfig {
    pub enabled: bool,
    pub url: String,
    pub http_user: Option<String>,
    #[serde(skip_serializing, default)]
    pub http_password: Option<String>,
    #[serde(skip_serializing, default)]
    pub auth_token: Option<String>,
    #[serde(alias = "tunnelCredentialId", alias = "tunnel_credential_id", default)]
    pub tunnel_credential_id: Option<String>,
    #[serde(alias = "tokenCredentialId", alias = "token_credential_id", default)]
    pub token_credential_id: Option<String>,
    #[serde(alias = "encodeBase64", alias = "encode_base64", default)]
    pub encode_base64: Option<bool>,
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
    #[serde(default)]
    pub max_response_bytes: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TlsConfig {
    pub enabled: bool,
    #[serde(default)]
    pub ca_cert_path: Option<String>,
    #[serde(default = "default_true")]
    pub verify_certificate: bool,
    #[serde(default)]
    pub allow_insecure_tls: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum SshAuthentication {
    #[default]
    Agent,
    PrivateKey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshTunnelConfig {
    pub enabled: bool,
    pub ssh_host: String,
    #[serde(default = "default_ssh_port")]
    pub ssh_port: u16,
    pub ssh_user: String,
    pub remote_host: String,
    #[serde(default = "default_mysql_port")]
    pub remote_port: u16,
    #[serde(default)]
    pub authentication: SshAuthentication,
    #[serde(default)]
    pub private_key_path: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_ssh_port() -> u16 {
    22
}

fn default_mysql_port() -> u16 {
    3306
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionConfig {
    /// Profiles saved before SQLite support have no engine: MariaDB/MySQL.
    #[serde(default)]
    pub engine: DbEngine,
    /// SQLite database file: local path, or path on the server for the tunnel.
    #[serde(alias = "filePath", default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub user: String,
    #[serde(skip_serializing, default)]
    pub password: Option<String>,
    #[serde(alias = "credentialId", alias = "credential_id", default)]
    pub credential_id: Option<String>,
    pub database: Option<String>,
    pub tunnel: Option<HttpTunnelConfig>,
    #[serde(default)]
    pub tls: Option<TlsConfig>,
    #[serde(default)]
    pub ssh_tunnel: Option<SshTunnelConfig>,
    #[serde(alias = "savedConnectionId", alias = "saved_connection_id", default)]
    pub saved_connection_id: Option<String>,
    #[serde(
        alias = "savedConnectionName",
        alias = "saved_connection_name",
        default
    )]
    pub saved_connection_name: Option<String>,
    #[serde(default)]
    pub environment: Option<String>,
    /// Blocks every data write in the backend (`read_only` module).
    #[serde(alias = "readOnly", default)]
    pub read_only: bool,
    /// Optional SQL role (Firebird `ROLE`).
    #[serde(default)]
    pub role: Option<String>,
    /// Legacy single-byte charset used to decode `CHARACTER SET NONE` columns
    /// in Firebird (defaults to `WIN1252`).
    #[serde(alias = "legacyCharset", default)]
    pub legacy_charset: Option<String>,
}

/// Sanitized connection information safe to send to React.
/// Never contains passwords, secrets, or raw authentication tokens.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionInfo {
    #[serde(default)]
    pub engine: DbEngine,
    #[serde(default)]
    pub file_path: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub user: String,
    pub database: Option<String>,
    pub tunnel_enabled: bool,
    pub credential_id: Option<String>,
    pub saved_connection_name: Option<String>,
    /// Logical id of the saved profile (not a secret); scopes saved queries.
    #[serde(default)]
    pub saved_connection_id: Option<String>,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub legacy_charset: Option<String>,
    /// Transport settings of the session, so the UI can reconnect or switch
    /// between tunnel and direct after a restart. Secrets are never serialized.
    #[serde(default)]
    pub tunnel: Option<HttpTunnelConfig>,
    #[serde(default)]
    pub tls: Option<TlsConfig>,
    #[serde(default)]
    pub ssh_tunnel: Option<SshTunnelConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    pub version: String,
    pub current_user: String,
    pub current_database: Option<String>,
    pub ping_ms: u64,
    /// Non-blocking notices for the UI (e.g. unencrypted tunnel → database hop).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseSchema {
    pub name: String,
    pub tables_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostgresServerDatabases {
    pub current_database: String,
    pub databases: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableMetadata {
    pub name: String,
    pub table_type: String,
    pub engine: Option<String>,
    pub rows_count: Option<i64>,
    pub data_length: Option<i64>,
    pub collation: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnMetadata {
    pub name: String,
    pub ordinal_position: i32,
    pub column_default: Option<String>,
    pub is_nullable: bool,
    pub data_type: String,
    pub column_type: String,
    pub column_key: String,
    pub extra: String,
    pub comment: String,
    pub collation: Option<String>,
    pub character_set: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionStatus {
    pub is_connected: bool,
    pub connection_info: Option<ConnectionInfo>,
    /// Alias for backward compatibility with frontend, never exposes secrets
    pub config: Option<ConnectionInfo>,
    pub server_info: Option<ServerInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableDataResult {
    pub columns: Vec<String>,
    pub column_types: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub total_rows: Option<i64>,
    /// True when `total_rows` is the engine's statistical estimate, not an exact count.
    #[serde(default)]
    pub total_rows_estimated: bool,
    /// True when more rows exist beyond `offset + rows.len()`.
    #[serde(default)]
    pub has_more: bool,
    pub execution_time_ms: u64,
    pub limit: u32,
    pub offset: u32,
}

/// Primary key model representing an ordered list of columns.
/// Fully supports both single-column and composite primary keys.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrimaryKey {
    pub columns: Vec<String>,
}

/// Single column condition for identifying rows by primary key
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrimaryKeyCondition {
    pub column: String,
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellUpdateRequest {
    pub database: String,
    pub table: String,
    /// List of PK column-value conditions supporting composite keys
    #[serde(default)]
    pub primary_keys: Vec<PrimaryKeyCondition>,
    pub column_name: String,
    pub new_value: serde_json::Value,
    /// Optional legacy single-column PK fields for backward-compatibility
    #[serde(default)]
    pub primary_key_column: Option<String>,
    #[serde(default)]
    pub primary_key_value: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteRowRequest {
    pub database: String,
    pub table: String,
    pub primary_keys: Vec<PrimaryKeyCondition>,
}

/// Page of table rows requested by the data grid.
#[derive(Debug, Clone, Default)]
pub struct TableDataRequest {
    pub database: String,
    pub table: String,
    pub limit: u32,
    pub offset: u32,
    pub order_by: Option<String>,
    pub order_dir: Option<String>,
    pub filter_sql: Option<String>,
}

/// Request for streaming/keyset continuous chunk loading in the grid.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableChunkRequest {
    pub database: String,
    pub table: String,
    pub chunk_size: u32,
    pub offset: u64,
    #[serde(default)]
    pub order_by: Option<String>,
    #[serde(default)]
    pub order_dir: Option<String>,
    #[serde(default)]
    pub filter_sql: Option<String>,
    /// Last seen primary key values in key column order from the previous chunk.
    #[serde(default)]
    pub last_primary_key_values: Option<Vec<serde_json::Value>>,
    /// True if total count should be computed (typically on initial chunk).
    #[serde(default)]
    pub include_total_count: bool,
}

/// Result returned for an interactive table chunk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableChunkResult {
    pub columns: Vec<String>,
    pub column_types: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub total_rows: Option<i64>,
    /// True when `total_rows` is the engine's statistical estimate, not an exact count.
    #[serde(default)]
    pub total_rows_estimated: bool,
    pub has_more: bool,
    pub next_offset: u64,
    pub next_primary_key_values: Option<Vec<serde_json::Value>>,
    pub execution_time_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryExecutionResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub affected_rows: u64,
    pub execution_time_ms: u64,
    pub message: String,
    /// Error from a later statement of a multi-statement script whose first
    /// result set was still retrieved (e.g. `SHOW PROCESSLIST; KILL 123;`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScriptStatementResult {
    pub statement_index: usize,
    pub sql: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub affected_rows: u64,
    pub execution_time_ms: u64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    pub is_result_set: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ScriptStatementResult {
    pub fn from_query_result(
        statement_index: usize,
        sql: String,
        result: QueryExecutionResult,
    ) -> Self {
        let is_result_set = !result.columns.is_empty();
        Self {
            statement_index,
            sql,
            columns: result.columns,
            rows: result.rows,
            affected_rows: result.affected_rows,
            execution_time_ms: result.execution_time_ms,
            message: result.message,
            warning: result.warning,
            is_result_set,
            error: None,
        }
    }
}

impl From<ScriptStatementResult> for QueryExecutionResult {
    fn from(s: ScriptStatementResult) -> Self {
        Self {
            columns: s.columns,
            rows: s.rows,
            affected_rows: s.affected_rows,
            execution_time_ms: s.execution_time_ms,
            message: s.message,
            warning: s.warning,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScriptExecutionResult {
    pub statements: Vec<ScriptStatementResult>,
    pub total_time_ms: u64,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_statement_index: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineMetadata {
    pub name: String,
    pub routine_type: String, // "PROCEDURE" | "FUNCTION"
    pub data_type: Option<String>,
    pub definer: Option<String>,
    pub created: Option<String>,
    pub last_altered: Option<String>,
    pub security_type: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineParam {
    pub mode: String, // "IN", "OUT", "INOUT"
    pub name: String,
    pub data_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineDetail {
    pub name: String,
    pub routine_type: String,
    pub ddl: String,
    pub params: Vec<RoutineParam>,
    pub return_type: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerMetadata {
    pub name: String,
    pub table_name: String,
    pub timing: String, // "BEFORE" | "AFTER"
    pub event: String,  // "INSERT" | "UPDATE" | "DELETE"
    pub definer: Option<String>,
    pub created: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerDetail {
    pub name: String,
    pub table_name: String,
    pub timing: String,
    pub event: String,
    pub ddl: String,
}

/// A single column participating in an index
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexColumn {
    pub seq_in_index: u32,
    pub column_name: String,
    pub sub_part: Option<i64>,
    pub collation: Option<String>,
}

/// Metadata for a table index (from SHOW INDEX)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexMetadata {
    pub key_name: String, // Index name ("PRIMARY", or user-defined)
    pub is_primary: bool,
    pub is_unique: bool,
    pub index_type: String, // "BTREE" | "HASH" | "FULLTEXT" | "SPATIAL"
    pub columns: Vec<IndexColumn>,
    pub comment: Option<String>,
}

/// Request payload to create or replace an index
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateIndexRequest {
    pub database: String,
    pub table: String,
    pub index_name: String,
    pub index_type: String, // "INDEX" | "UNIQUE" | "FULLTEXT" | "SPATIAL"
    pub columns: Vec<String>,
    pub comment: Option<String>,
}

// ─── Phase 1: Dashboard & Health Models ──────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableSizeSummary {
    pub name: String,
    pub rows_count: i64,
    pub data_bytes: i64,
    pub index_bytes: i64,
    pub total_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerPerformanceSummary {
    pub version: String,
    pub uptime_seconds: u64,
    pub current_connections: u64,
    pub max_connections: u64,
    pub threads_running: u64,
    pub threads_connected: u64,
    pub innodb_buffer_pool_bytes: u64,
    pub innodb_buffer_pool_hit_rate: f64,
    pub queries_total: u64,
    pub slow_queries: u64,
    pub open_tables: u64,
    pub qps: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseDashboardInfo {
    pub database_name: String,
    pub tables_count: usize,
    pub views_count: usize,
    pub routines_count: usize,
    pub triggers_count: usize,
    pub total_data_bytes: i64,
    pub total_index_bytes: i64,
    pub estimated_total_rows: i64,
    pub top_tables_by_size: Vec<TableSizeSummary>,
    pub server_summary: Option<ServerPerformanceSummary>,
}

/// Instantaneous telemetry metrics collected for the live monitoring dashboard.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveEngineMetrics {
    pub timestamp_ms: u64,
    pub uptime_seconds: u64,
    pub queries_total: u64,
    pub threads_connected: u64,
    pub threads_running: u64,
    pub max_connections: u64,
    pub buffer_pool_hit_ratio: f64,
    pub innodb_rows_read: u64,
    pub innodb_rows_inserted: u64,
    pub innodb_rows_updated: u64,
    pub innodb_rows_deleted: u64,
    pub row_lock_current_waits: u64,
    pub table_locks_waited: u64,
    pub slow_queries: u64,
    pub bytes_received: u64,
    pub bytes_sent: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HealthSeverity {
    Information,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthIssue {
    pub id: String,
    pub category: String, // "Connections" | "MemoryBuffer" | "LocksContention" | "TablesStorage" | "SlowQueriesErrors" | "General"
    pub severity: HealthSeverity,
    pub title: String,
    pub description: String,
    pub metric_name: Option<String>,
    pub metric_value: Option<String>,
    pub threshold: Option<String>,
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthReportSummary {
    pub critical_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthReport {
    pub database_name: String,
    pub server_version: String,
    pub uptime_seconds: u64,
    pub overall_score: u32,
    pub issues: Vec<HealthIssue>,
    pub summary: HealthReportSummary,
}

// ─── Phase 2: Explain & Slow Query Models ────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExplainCostInfo {
    pub query_cost: Option<String>,
    pub eval_cost: Option<String>,
    pub prefix_cost: Option<String>,
    pub data_read_per_join: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExplainNode {
    pub id: usize,
    pub select_type: String,
    pub table_name: String,
    pub access_type: String,
    pub possible_keys: Vec<String>,
    pub key: Option<String>,
    pub key_len: Option<String>,
    pub ref_columns: Vec<String>,
    pub estimated_rows: f64,
    pub filtered_percent: Option<f64>,
    pub actual_rows: Option<f64>,
    pub actual_time_ms: Option<f64>,
    pub cost_info: Option<ExplainCostInfo>,
    pub flags: Vec<String>,
    pub attached_condition: Option<String>,
    pub children: Vec<ExplainNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlowQueryAnalysis {
    pub sql: String,
    pub execution_plan: Vec<ExplainRow>,
    pub json_plan: Option<serde_json::Value>,
    pub visual_nodes: Vec<ExplainNode>,
    pub bottlenecks: Vec<String>,
    pub indexes_involved: Vec<String>,
    pub estimated_total_rows: f64,
    pub actual_rows: Option<f64>,
    pub actual_time_ms: Option<f64>,
    pub join_strategy: Option<String>,
    pub potential_optimizations: Vec<String>,
    pub is_analyze_supported: bool,
    pub tree_plan: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExplainRow {
    pub id: serde_json::Value,
    pub select_type: String,
    pub table: String,
    pub partitions: Option<String>,
    pub r#type: String,
    pub possible_keys: Option<String>,
    pub key: Option<String>,
    pub key_len: Option<String>,
    pub r#ref: Option<String>,
    pub rows: i64,
    pub filtered: Option<f64>,
    pub extra: Option<String>,
}

// ─── Phase 3: Index Advisor Models ───────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexRecommendation {
    pub table_name: String,
    pub recommendation: String,
    pub reason: String,
    pub estimated_benefit: String,
    pub potential_cost: String,
    pub sql_proposal: String,
    pub index_name: String,
    pub columns: Vec<String>,
    pub is_redundant: bool,
    pub redundant_with: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexAdvisorReport {
    pub database_name: String,
    pub recommendations: Vec<IndexRecommendation>,
    pub redundant_indexes_count: usize,
    pub missing_indexes_count: usize,
    pub analyzed_tables_count: usize,
}

// ─── Phase 4 & 5: Schema Diff & Migration Models ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffType {
    Added,
    Removed,
    Modified,
    Identical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnDiff {
    pub name: String,
    pub diff_type: DiffType,
    pub source_column: Option<ColumnMetadata>,
    pub target_column: Option<ColumnMetadata>,
    pub change_details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexDiff {
    pub name: String,
    pub diff_type: DiffType,
    pub source_index: Option<IndexMetadata>,
    pub target_index: Option<IndexMetadata>,
    pub change_details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForeignKeyMetadata {
    pub name: String,
    pub column_name: String,
    pub referenced_table: String,
    pub referenced_column: String,
    pub update_rule: String,
    pub delete_rule: String,
    /// Schema (database) of the referenced table when it is not the one
    /// being inspected: a foreign key that crosses schemas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referenced_schema: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForeignKeyDiff {
    pub name: String,
    pub diff_type: DiffType,
    pub source_fk: Option<ForeignKeyMetadata>,
    pub target_fk: Option<ForeignKeyMetadata>,
    pub change_details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableDiff {
    pub table_name: String,
    pub diff_type: DiffType,
    pub columns: Vec<ColumnDiff>,
    pub indexes: Vec<IndexDiff>,
    pub foreign_keys: Vec<ForeignKeyDiff>,
    pub source_engine: Option<String>,
    pub target_engine: Option<String>,
    pub source_collation: Option<String>,
    pub target_collation: Option<String>,
    pub change_details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineDiff {
    pub name: String,
    pub routine_type: String,
    pub diff_type: DiffType,
    pub source_ddl: Option<String>,
    pub target_ddl: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerDiff {
    pub name: String,
    pub table_name: String,
    pub diff_type: DiffType,
    pub source_ddl: Option<String>,
    pub target_ddl: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewDiff {
    pub name: String,
    pub diff_type: DiffType,
    pub source_definition: Option<String>,
    pub target_definition: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchemaDiffResult {
    pub source_schema: String,
    pub target_schema: String,
    pub tables: Vec<TableDiff>,
    pub routines: Vec<RoutineDiff>,
    pub triggers: Vec<TriggerDiff>,
    pub views: Vec<ViewDiff>,
    pub total_differences: usize,
    /// Engine of the target schema: the migration is written in its syntax.
    #[serde(default)]
    pub engine: super::engine::DbEngine,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationStatement {
    pub sql: String,
    pub description: String,
    pub is_destructive: bool,
    pub danger_level: super::safe_mode::DangerLevel,
    pub target_object: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationPlan {
    pub source_schema: String,
    pub target_schema: String,
    pub statements: Vec<MigrationStatement>,
    pub full_sql: String,
    pub warnings: Vec<String>,
    pub total_statements: usize,
}

// ─── Phase 7: Table Inspector, Operations, Diagnostics & Assistant ───────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableExtendedStats {
    pub table_name: String,
    pub database_name: String,
    pub engine: String,
    pub row_format: Option<String>,
    pub table_rows: i64,
    pub avg_row_length: i64,
    pub data_length: i64,
    pub index_length: i64,
    pub data_free: i64,
    pub auto_increment: Option<i64>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
    pub check_time: Option<String>,
    pub collation: Option<String>,
    pub comment: Option<String>,
}

impl TableExtendedStats {
    /// Statistics with only the identity filled in.
    pub fn empty(database: &str, table: &str, engine: &str) -> Self {
        Self {
            table_name: table.to_string(),
            database_name: database.to_string(),
            engine: engine.to_string(),
            row_format: None,
            table_rows: 0,
            avg_row_length: 0,
            data_length: 0,
            index_length: 0,
            data_free: 0,
            auto_increment: None,
            create_time: None,
            update_time: None,
            check_time: None,
            collation: None,
            comment: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableInspectorDetails {
    pub structure: Vec<ColumnMetadata>,
    pub indexes: Vec<IndexMetadata>,
    pub foreign_keys: Vec<ForeignKeyMetadata>,
    pub triggers: Vec<TriggerMetadata>,
    pub statistics: TableExtendedStats,
    pub ddl: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableOperationResult {
    pub database: String,
    pub table: String,
    pub operation: String,
    pub msg_type: String,
    pub msg_text: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlDiagnosticResult {
    pub original_error: String,
    pub error_code: Option<u32>,
    pub sqlstate: Option<String>,
    pub message: String,
    pub error_position: Option<usize>,
    pub category: String,
    pub suggested_action: String,
    pub explanation: String,
    pub documentation_link: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlAssistantDiagnosis {
    pub sql: String,
    pub is_valid_syntax: bool,
    pub issues: Vec<String>,
    pub suggested_indexes: Vec<String>,
    pub suggested_query_rewrite: Option<String>,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiDatabaseContext {
    pub database_name: String,
    pub server_version: String,
    pub selected_tables_ddl: Vec<String>,
    pub query: Option<String>,
    pub explain_plan: Option<Vec<ExplainRow>>,
    pub error_message: Option<String>,
    pub include_indexes: bool,
    pub table_statistics: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlowLogEntry {
    pub start_time: String,
    pub user_host: String,
    pub query_time_seconds: f64,
    pub lock_time_seconds: f64,
    pub rows_sent: i64,
    pub rows_examined: i64,
    pub database: Option<String>,
    pub sql_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerformanceDigestEntry {
    pub schema_name: Option<String>,
    pub digest_text: String,
    pub exec_count: u64,
    pub sum_timer_wait_sec: f64,
    pub avg_timer_wait_sec: f64,
    pub max_timer_wait_sec: f64,
    pub sum_rows_examined: u64,
    pub sum_rows_sent: u64,
    pub sum_no_index_used: u64,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningProcessEntry {
    pub id: u64,
    pub user: String,
    pub host: String,
    pub db: Option<String>,
    pub command: String,
    pub time_seconds: u64,
    pub state: Option<String>,
    pub info: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerSlowQueriesReport {
    pub is_slow_log_enabled: bool,
    pub log_output: String,
    pub long_query_time: f64,
    pub slow_log_file: Option<String>,
    pub log_queries_not_using_indexes: bool,
    pub slow_log_entries: Vec<SlowLogEntry>,
    pub performance_digest_entries: Vec<PerformanceDigestEntry>,
    pub running_queries: Vec<RunningProcessEntry>,
    pub total_server_slow_queries_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableDetailedStats {
    pub name: String,
    pub table_type: String,
    pub engine: Option<String>,
    pub rows_count: i64,
    pub data_bytes: i64,
    pub index_bytes: i64,
    pub total_bytes: i64,
    pub data_free_bytes: i64,
    pub auto_increment: Option<i64>,
    pub collation: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseTablesOverview {
    pub database_name: String,
    pub tables_count: usize,
    pub views_count: usize,
    pub total_rows: i64,
    pub total_data_bytes: i64,
    pub total_index_bytes: i64,
    pub total_bytes: i64,
    pub total_free_bytes: i64,
    pub tables: Vec<TableDetailedStats>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlDumpRequest {
    pub database: String,
    pub tables: Option<Vec<String>>,
    pub export_mode: String, // "structure_and_data" | "structure_only" | "data_only"
    pub include_drop_table: bool,
    pub include_routines: bool,
    pub include_triggers: bool,
    pub include_views: bool,
    pub include_create_database: Option<bool>,
    pub insert_batch_size: Option<usize>,
    pub output_file_path: Option<String>,
    #[serde(default)]
    pub include_replication_coordinates: Option<bool>,
    /// Data masking applied to the exported rows (Roadmap V3 · Fase 3).
    #[serde(default)]
    pub masking: Option<crate::db::masking::MaskingRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlDumpSummary {
    pub database: String,
    pub tables_exported: Vec<String>,
    pub total_tables: usize,
    pub total_views: usize,
    pub total_routines: usize,
    pub total_triggers: usize,
    pub total_rows_exported: u64,
    pub file_path: Option<String>,
    pub file_size_bytes: u64,
    pub duration_ms: u64,
    pub sql_preview: Option<String>,
    #[serde(default)]
    pub consistent_snapshot: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binlog_coordinates: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub non_transactional_tables: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Columns masked in the export (0 when masking was not requested).
    #[serde(default)]
    pub masked_columns: usize,
    /// Adjustments made to keep masked keys consistent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masking_notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlRestoreRequest {
    pub file_path: String,
    pub target_database: String,
    pub create_database_if_not_exists: bool,
    pub stop_on_error: bool,
    pub disable_foreign_keys: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlRestoreProgressEvent {
    pub stage: String,
    pub bytes_read: u64,
    pub total_bytes: u64,
    pub statements_executed: u64,
    pub current_statement_preview: String,
    pub percent_complete: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlRestoreSummary {
    pub target_database: String,
    pub total_statements: usize,
    pub successful_statements: usize,
    pub failed_statements: usize,
    pub errors: Vec<String>,
    pub duration_ms: u64,
    pub bytes_processed: u64,
}

// ─── Phase 8: MariaDB Modern Capabilities & Diagnostics Models ──────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanDiscrepancy {
    pub target: String,
    pub metric: String,
    pub estimated: f64,
    pub actual: f64,
    pub ratio: f64,
    pub severity: HealthSeverity,
    pub description: String,
    pub recommendation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeTelemetry {
    pub table_name: String,
    pub access_type: String,
    pub estimated_rows: f64,
    pub actual_rows: Option<f64>,
    pub estimated_filtered: Option<f64>,
    pub actual_filtered: Option<f64>,
    pub loops: Option<u64>,
    pub read_time_ms: Option<f64>,
    pub discrepancy_ratio: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyzeExecutionResult {
    pub sql: String,
    pub total_execution_time_ms: f64,
    pub estimated_total_rows: f64,
    pub actual_total_rows: f64,
    pub json_plan: serde_json::Value,
    pub discrepancies: Vec<PlanDiscrepancy>,
    pub node_telemetry: Vec<NodeTelemetry>,
    pub rows_affected: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventMetadata {
    pub name: String,
    pub definer: Option<String>,
    pub time_zone: Option<String>,
    pub event_type: String, // "RECURRING" | "ONE TIME"
    pub execute_at: Option<String>,
    pub interval_value: Option<String>,
    pub interval_field: Option<String>,
    pub status: String, // "ENABLED" | "DISABLED" | "SLAVESIDE_DISABLED"
    pub starts: Option<String>,
    pub ends: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventDetail {
    pub name: String,
    pub ddl: String,
    pub status: String,
    pub event_type: String,
    pub body: String,
    pub starts: Option<String>,
    pub ends: Option<String>,
    pub interval_expr: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceMetadata {
    pub name: String,
    pub next_value: Option<i64>,
    pub min_value: Option<i64>,
    pub max_value: Option<i64>,
    pub start: Option<i64>,
    pub increment: Option<i64>,
    pub cache_size: Option<i64>,
    pub cycle: bool,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceDetail {
    pub name: String,
    pub ddl: String,
    pub properties: SequenceMetadata,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartitionMetadata {
    pub partition_name: String,
    pub subpartition_name: Option<String>,
    pub partition_ordinal_position: u32,
    pub partition_method: Option<String>,
    pub partition_expression: Option<String>,
    pub partition_description: Option<String>,
    pub table_rows: i64,
    pub avg_row_length: i64,
    pub data_length: i64,
    pub index_length: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TablePartitioningInfo {
    pub table_name: String,
    pub is_partitioned: bool,
    pub partition_method: Option<String>,
    pub partition_expression: Option<String>,
    pub partitions: Vec<PartitionMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemVersionedTableInfo {
    pub table_name: String,
    pub is_system_versioned: bool,
    pub row_start_column: Option<String>,
    pub row_end_column: Option<String>,
    pub history_rows_count: Option<i64>,
    pub current_rows_count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseUserMetadata {
    pub user: String,
    pub host: String,
    pub plugin: Option<String>,
    pub account_locked: bool,
    pub password_expired: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserPrivilegeInfo {
    pub user: String,
    pub host: String,
    pub grants: Vec<String>,
}

/// Statistics and health metrics of the database connection pool.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolStats {
    /// Total number of connections currently opened by the pool.
    pub size: u32,
    /// Number of connections currently idle and immediately reusable.
    pub idle: usize,
    /// Configured maximum connections allowed in the pool.
    #[serde(alias = "maxConnections")]
    pub max_connections: u32,
    /// Maximum concurrent background task slots allocated to prevent pool starvation.
    #[serde(alias = "maxBackgroundSlots")]
    pub max_background_slots: usize,
    /// Number of background task slots currently available.
    #[serde(alias = "availableBackgroundSlots")]
    pub available_background_slots: usize,
}
