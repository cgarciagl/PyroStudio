export type EnvironmentTag = "local" | "development" | "staging" | "production";

/** Database engine. Profiles saved before SQLite support have none: MariaDB/MySQL. */
export type DbEngine = "mysql" | "sqlite" | "postgres" | "oracle" | "firebird" | "sqlserver" | "duckdb";

export const DEFAULT_ENGINE: DbEngine = "mysql";

export function connectionEngine(connection?: { engine?: DbEngine }): DbEngine {
  return connection?.engine ?? DEFAULT_ENGINE;
}

/** Engines whose database is a file, without a server, user or password. */
export function isFileEngine(engine: DbEngine): boolean {
  return engine === "sqlite" || engine === "duckdb";
}

/** Database a server opens when the profile names none. */
export function defaultServerDatabase(engine: DbEngine): string {
  return engine === "sqlserver" ? "master" : "postgres";
}

/**
 * Tree node selected after connecting. In PostgreSQL the profile names the
 * database and the tree lists its schemas, so the server's current schema is
 * selected instead.
 */
export function initialTreeDatabase(
  config: { engine?: DbEngine; database?: string } | undefined,
  serverInfo?: { current_database?: string },
): string | undefined {
  // Oracle and SQL Server too: the profile names the service/database and the tree lists its schemas.
  // Firebird: the tree shows one node named after the server's display db name.
  const engine = connectionEngine(config);
  // A file: the tree starts on its main schema (the only one in SQLite).
  if (isFileEngine(engine)) return serverInfo?.current_database?.trim() || "main";
  if (engine === "postgres" || engine === "oracle" || engine === "firebird" || engine === "sqlserver") {
    return serverInfo?.current_database?.trim() || undefined;
  }
  return config?.database?.trim() || undefined;
}

/** Vault id of the database password; files have none. */
export function databaseCredentialId(connection: SavedConnection): string | undefined {
  if (isFileEngine(connectionEngine(connection))) return undefined;
  return connection.credentialId || `cred-${connection.id}`;
}

export interface HttpTunnelConfig {
  enabled: boolean;
  url: string;
  http_user?: string;
  http_password?: string;
  auth_token?: string;
  tunnel_credential_id?: string;
  token_credential_id?: string;
  encode_base64?: boolean;
  timeout_seconds?: number;
  max_response_bytes?: number;
}

export interface TlsConfig {
  enabled: boolean;
  ca_cert_path?: string;
  verify_certificate: boolean;
  allow_insecure_tls: boolean;
}

export type SshAuthentication = "agent" | "private_key";

/** Key presented by an SSH server that is not trusted yet. */
export interface SshHostKey {
  host: string;
  key_type: string;
  fingerprint: string;
}

export interface SshTunnelConfig {
  enabled: boolean;
  ssh_host: string;
  ssh_port: number;
  ssh_user: string;
  remote_host: string;
  remote_port: number;
  authentication: SshAuthentication;
  private_key_path?: string;
}

export interface SavedConnection {
  id: string;
  name: string;
  engine?: DbEngine;
  /** SQLite or DuckDB database file: local path, or path on the server for the HTTP tunnel. */
  filePath?: string;
  host: string;
  port: number;
  user: string;
  credentialId?: string;
  tunnelCredentialId?: string;
  database?: string;
  /** Optional Firebird SQL role. */
  role?: string;
  /** Legacy charset for Firebird CHARACTER SET NONE columns (default WIN1252). */
  legacyCharset?: string;
  environment?: EnvironmentTag;
  /** Blocks every data write; enforced by the backend. */
  readOnly?: boolean;
  colorTag?: string;
  /** Folder used to group connections in the UI (shared with the workspace). */
  folder?: string;
  tunnel?: HttpTunnelConfig;
  tls?: TlsConfig;
  ssh_tunnel?: SshTunnelConfig;
  createdAt: number;
  lastConnectedAt?: number;
  // Deprecated legacy field - automatically migrated to encrypted vault on launch
  password?: string;
}

export interface ConnectionConfig {
  engine?: DbEngine;
  file_path?: string;
  host: string;
  port: number;
  user: string;
  password?: string;
  credential_id?: string;
  database?: string;
  role?: string;
  legacy_charset?: string;
  environment?: EnvironmentTag;
  read_only?: boolean;
  tunnel?: HttpTunnelConfig;
  tls?: TlsConfig;
  ssh_tunnel?: SshTunnelConfig;
  savedConnectionId?: string;
  savedConnectionName?: string;
}

export interface ConnectionInfo {
  engine?: DbEngine;
  file_path?: string;
  host: string;
  port: number;
  username: string;
  user?: string;
  database?: string;
  role?: string;
  legacy_charset?: string;
  environment?: EnvironmentTag;
  read_only?: boolean;
  tunnel_enabled: boolean;
  credential_id?: string;
  saved_connection_name?: string;
  savedConnectionName?: string;
  saved_connection_id?: string;
  savedConnectionId?: string;
  /** Transport settings of the live session (never contain secrets). */
  tunnel?: HttpTunnelConfig;
  tls?: TlsConfig;
  ssh_tunnel?: SshTunnelConfig;
}

/** Saved profile id of the active session, whichever shape the config has. */
export function activeSavedConnectionId(config?: ConnectionConfig | ConnectionInfo): string | undefined {
  if (!config) return undefined;
  const c = config as { savedConnectionId?: string; saved_connection_id?: string };
  return c.savedConnectionId || c.saved_connection_id || undefined;
}

export interface ServerInfo {
  version: string;
  current_user: string;
  current_database?: string;
  ping_ms: number;
  /** Non-blocking notices, e.g. the tunnel → database hop is not encrypted. */
  warnings?: string[];
}

export interface DatabaseSchema {
  name: string;
  tables_count: number;
}

export interface PostgresServerDatabases {
  current_database: string;
  databases: string[];
}

export interface TableMetadata {
  name: string;
  table_type: string;
  engine?: string;
  rows_count?: number;
  data_length?: number;
  collation?: string;
  comment?: string;
}

export interface ColumnMetadata {
  name: string;
  ordinal_position: number;
  column_default?: string;
  is_nullable: boolean;
  data_type: string;
  column_type: string;
  column_key: string;
  extra: string;
  comment: string;
  collation?: string;
  character_set?: string;
}

export interface ConnectionStatus {
  is_connected: boolean;
  connection_info?: ConnectionInfo;
  config?: ConnectionInfo | ConnectionConfig;
  server_info?: ServerInfo;
}

export interface OpenTab {
  id: string;
  title: string;
  /** Catalog key of a generated title, so it follows a live language switch. */
  titleKey?: string;
  titleParams?: Record<string, string | number>;
  /** Text appended to the translated title, such as " (shop)". */
  titleSuffix?: string;
  type:
    | "table"
    | "query"
    | "columns"
    | "routine"
    | "trigger"
    | "dashboard"
    | "health"
    | "slow_query"
    | "advisor"
    | "diff"
    | "operations"
    | "tables_overview"
    | "agent"
    | "reports"
    | "objects"
    | "er"
    | "data_diff"
    | "data_transfer"
    | "users"
    | "locks"
    | "local_analysis";
  database: string;
  tableName?: string;
  initialView?: "custom" | "server_log";
  queryContent?: string;
  /** Cursor offset in the query editor, restored with the session. */
  cursorPos?: number;
  routineName?: string;
  routineType?: "PROCEDURE" | "FUNCTION" | "PACKAGE";
  triggerName?: string;
  /** Table of an existing trigger (PostgreSQL trigger names are per table). */
  triggerTable?: string;
  targetDatabase?: string;
  isPinned?: boolean;
  isModified?: boolean;
  /** Query tabs opened from (or saved as) a saved query. */
  savedQueryId?: string;
  /** New query tabs created inside a query folder: default folder when saving. */
  pendingFolder?: string;
  /** Object browser tabs: which kind of object they list. */
  objectKind?: "tables" | "views" | "functions" | "procedures" | "queries";
  /** Query tabs: run the initial query once when the tab opens (not persisted). */
  autoRun?: boolean;
  /** Table tabs opened from a foreign key jump: WHERE condition applied on load. */
  initialFilter?: string;
}

export interface TableDataResult {
  columns: string[];
  column_types: string[];
  rows: any[][];
  total_rows?: number;
  /** True when total_rows is an engine estimate, not an exact COUNT(*). */
  total_rows_estimated?: boolean;
  /** True when more rows exist beyond `offset + rows.length`. */
  has_more?: boolean;
  execution_time_ms: number;
  limit: number;
  offset: number;
}

export interface TableChunkRequest {
  database: string;
  table: string;
  chunk_size: number;
  offset: number;
  order_by?: string;
  order_dir?: "ASC" | "DESC" | string;
  filter_sql?: string;
  last_primary_key_values?: any[];
  include_total_count?: boolean;
}

export interface TableChunkResult {
  columns: string[];
  column_types: string[];
  rows: any[][];
  total_rows?: number;
  total_rows_estimated?: boolean;
  has_more: boolean;
  next_offset: number;
  next_primary_key_values?: any[];
  execution_time_ms: number;
}

export interface PrimaryKey {
  columns: string[];
}

export interface PrimaryKeyCondition {
  column: string;
  value: any;
  /** Column type, for whole-row keys (tables without a primary key). */
  columnType?: string;
}

export interface CellUpdateRequest {
  database: string;
  table: string;
  primary_keys?: PrimaryKeyCondition[];
  column_name: string;
  new_value: any;
  // Legacy single PK compatibility
  primary_key_column?: string;
  primary_key_value?: any;
}

export interface DeleteRowRequest {
  database: string;
  table: string;
  primary_keys: PrimaryKeyCondition[];
}

export interface QueryExecutionResult {
  columns: string[];
  rows: any[][];
  affected_rows: number;
  execution_time_ms: number;
  message: string;
  /** Error from a later statement of a script whose first result set was kept. */
  warning?: string;
}

export interface ScriptStatementResult extends QueryExecutionResult {
  statement_index: number;
  sql: string;
  is_result_set: boolean;
  error?: string;
}

/** `script-progress` event: emitted as each statement of a script finishes. */
export interface ScriptProgress {
  queryId: string;
  /** Statements finished so far (the next one, if any, is running). */
  completed: number;
  total: number;
  elapsedMs: number;
}

export interface ScriptExecutionResult {
  statements: ScriptStatementResult[];
  total_time_ms: number;
  success: boolean;
  error?: string;
  failed_statement_index?: number;
}

export interface ExcelPreviewData {
  file_path: string;
  sheets: string[];
  selected_sheet: string;
  headers: string[];
  preview_rows: any[][];
  total_rows: number;
}

export interface ColumnMapping {
  excel_column: string;
  db_column: string;
  ignored: boolean;
  is_key?: boolean;
}

export type ImportModeType =
  | { type: "Append" }
  | { type: "Update"; config?: { primary_key_db?: string; primary_key_excel?: string } }
  | { type: "AppendUpdate"; config?: { primary_key_db?: string; primary_key_excel?: string } }
  | { type: "AppendWithoutUpdate" }
  | { type: "Delete"; config?: { primary_key_db?: string; primary_key_excel?: string } }
  | { type: "Copy" }
  | { type: "Replace" };

export interface NewTableColumnDef {
  name: string;
  data_type: string;
  is_primary_key: boolean;
  is_nullable: boolean;
  auto_increment: boolean;
}

export interface NewTableConfig {
  table_name: string;
  engine?: string;
  collation?: string;
  columns: NewTableColumnDef[];
}

export interface ImportRequest {
  file_path: string;
  sheet_name?: string;
  database: string;
  table: string;
  mappings: ColumnMapping[];
  mode: ImportModeType;
  batch_size?: number;
  new_table_config?: NewTableConfig;
  error_strategy?: "strict" | "tolerant";
  dry_run?: boolean;
  truncate_before_import?: boolean;
}

export interface ImportErrorDetail {
  row_index: number;
  error_message: string;
  column?: string;
  value?: string;
}

export interface ImportProgressEvent {
  current_row: number;
  total_rows: number;
  percentage: number;
  successful_rows: number;
  failed_rows: number;
  stage: string;
  rows_per_sec?: number;
}

export interface ImportSummary {
  total_processed: number;
  successful_rows: number;
  failed_rows: number;
  skipped_rows?: number;
  error_count?: number;
  execution_time_ms: number;
  errors: ImportErrorDetail[];
}

export interface ExportRequest {
  database: string;
  table: string;
  file_path?: string;
  query?: string;
  /** CSV only: start a new file every this many rows. */
  csv_part_rows?: number;
  /** Table exports only: personal-data masking. */
  masking?: MaskingRequest;
}

export interface ExportSummary {
  file_path: string;
  total_rows: number;
  execution_time_ms: number;
  file_size_bytes: number;
  masking_notes?: string[];
}

export interface ExportProgressEvent {
  rows_written: number;
  stage: string;
  rows_per_sec?: number;
}

export interface ExplainRow {
  id: number | string;
  select_type: string;
  table: string;
  partitions?: string;
  type: string;
  possible_keys?: string;
  key?: string;
  key_len?: string;
  ref?: string;
  rows: number;
  filtered?: number;
  extra?: string;
}

/** New definition of a SQLite column (`sqlite::alter::ColumnChangeRequest`). */
export interface SqliteColumnChangeRequest {
  database: string;
  table: string;
  column: string;
  new_name: string;
  new_type: string;
  nullable: boolean;
  default_value: string | null;
}

export interface ColumnDefinition {
  id: string;
  name: string;
  dataType: string;
  length?: string;
  isPrimaryKey: boolean;
  isAutoIncrement: boolean;
  isNullable: boolean;
  isUnique: boolean;
  defaultValue?: string;
  comment?: string;
  charset?: string;
  collation?: string;
}

export interface CreateTableOptions {
  database: string;
  tableName: string;
  engine: string;
  collation: string;
  comment?: string;
  columns: ColumnDefinition[];
}

export interface RoutineMetadata {
  name: string;
  routine_type: "PROCEDURE" | "FUNCTION" | "PACKAGE";
  data_type?: string;
  definer?: string;
  created?: string;
  last_altered?: string;
  security_type?: string;
  comment?: string;
}

export interface RoutineParam {
  mode: "IN" | "OUT" | "INOUT";
  name: string;
  data_type: string;
}

export interface RoutineDetail {
  name: string;
  routine_type: "PROCEDURE" | "FUNCTION" | "PACKAGE";
  ddl: string;
  params: RoutineParam[];
  return_type?: string;
  comment?: string;
}

export interface TriggerMetadata {
  name: string;
  table_name: string;
  timing: "BEFORE" | "AFTER";
  event: "INSERT" | "UPDATE" | "DELETE";
  definer?: string;
  created?: string;
}

export interface TriggerDetail {
  name: string;
  table_name: string;
  timing: string;
  event: string;
  ddl: string;
}

// ─── Index types ─────────────────────────────────────────────────────────────

export interface IndexColumn {
  seq_in_index: number;
  column_name: string;
  sub_part?: number;
  collation?: string;
}

export interface IndexMetadata {
  key_name: string;
  is_primary: boolean;
  is_unique: boolean;
  index_type: string; // "BTREE" | "HASH" | "FULLTEXT" | "SPATIAL"
  columns: IndexColumn[];
  comment?: string;
}

export interface CreateIndexRequest {
  database: string;
  table: string;
  index_name: string;
  index_type: string; // "INDEX" | "UNIQUE" | "FULLTEXT" | "SPATIAL"
  columns: string[];
  comment?: string;
}

// ─── Safe Mode & History / Favorites types ───────────────────────────────────

export type DangerLevel = "Safe" | "Medium" | "Critical";

export interface SqlSafetyAnalysis {
  is_destructive: boolean;
  danger_level: DangerLevel;
  operation: string;
  message: string;
  requires_explicit_confirmation: boolean;
  is_uncertain?: boolean;
  affected_scope?: string;
  /** i18n key under `modals:safeExecution.messages`; `message` is the Spanish fallback. */
  message_key?: string | null;
  /** i18n key under `modals:safeExecution.scopes`. */
  scope_key?: string | null;
  /** i18n key under `modals:safeExecution.operations`. */
  operation_key?: string | null;
  /** Interpolation values for the keys above. */
  i18n_params?: Record<string, string>;
}


export interface QueryHistoryItem {
  id: string;
  timestamp: number;
  connectionName: string;
  database: string;
  sql: string;
  durationMs: number;
  success: boolean;
  errorMessage?: string;
  affectedRows?: number;
}

export interface SqlFavorite {
  id: string;
  title: string;
  sql: string;
  category: string;
  description?: string;
  /** Saved connection this query belongs to (optional). */
  connectionId?: string;
  /** Database inside that connection (optional). */
  database?: string;
  /** Folder inside that database's query list (optional). */
  folder?: string;
  /** Engine the SQL is written for (built-in presets); absent means any engine. */
  engine?: DbEngine;
  createdAt: number;
  updatedAt: number;
}

// ─── Phase 1: Dashboard & Health Types ───────────────────────────────────────

export interface TableSizeSummary {
  name: string;
  rows_count: number;
  data_bytes: number;
  index_bytes: number;
  total_bytes: number;
}

export interface ServerPerformanceSummary {
  version: string;
  uptime_seconds: number;
  current_connections: number;
  max_connections: number;
  threads_running: number;
  threads_connected: number;
  innodb_buffer_pool_bytes: number;
  innodb_buffer_pool_hit_rate: number;
  queries_total: number;
  slow_queries: number;
  open_tables: number;
  qps: number;
}

export interface DatabaseDashboardInfo {
  database_name: string;
  tables_count: number;
  views_count: number;
  routines_count: number;
  triggers_count: number;
  total_data_bytes: number;
  total_index_bytes: number;
  estimated_total_rows: number;
  top_tables_by_size: TableSizeSummary[];
  server_summary?: ServerPerformanceSummary;
}

export interface LiveEngineMetrics {
  timestamp_ms: number;
  uptime_seconds: number;
  queries_total: number;
  threads_connected: number;
  threads_running: number;
  max_connections: number;
  buffer_pool_hit_ratio: number;
  innodb_rows_read: number;
  innodb_rows_inserted: number;
  innodb_rows_updated: number;
  innodb_rows_deleted: number;
  row_lock_current_waits: number;
  table_locks_waited: number;
  slow_queries: number;
  bytes_received: number;
  bytes_sent: number;
}

export type HealthSeverity = "Information" | "Warning" | "Critical";

export interface HealthIssue {
  id: string;
  category: string;
  severity: HealthSeverity;
  title: string;
  description: string;
  metric_name?: string;
  metric_value?: string;
  threshold?: string;
  suggestion?: string;
}

export interface HealthReportSummary {
  critical_count: number;
  warning_count: number;
  info_count: number;
}

export interface HealthReport {
  database_name: string;
  server_version: string;
  uptime_seconds: number;
  overall_score: number;
  issues: HealthIssue[];
  summary: HealthReportSummary;
}

// ─── Phase 2: Explain & Slow Query Types ─────────────────────────────────────

export interface ExplainCostInfo {
  query_cost?: string;
  eval_cost?: string;
  prefix_cost?: string;
  data_read_per_join?: string;
}

export interface ExplainNode {
  id: number;
  select_type: string;
  table_name: string;
  access_type: string;
  possible_keys: string[];
  key?: string;
  key_len?: string;
  ref_columns: string[];
  estimated_rows: number;
  filtered_percent?: number;
  actual_rows?: number;
  actual_time_ms?: number;
  cost_info?: ExplainCostInfo;
  flags: string[];
  attached_condition?: string;
  children: ExplainNode[];
}

export interface SlowQueryAnalysis {
  sql: string;
  execution_plan: ExplainRow[];
  json_plan?: any;
  visual_nodes: ExplainNode[];
  bottlenecks: string[];
  indexes_involved: string[];
  estimated_total_rows: number;
  actual_rows?: number;
  actual_time_ms?: number;
  join_strategy?: string;
  potential_optimizations: string[];
  is_analyze_supported: boolean;
  tree_plan?: string;
}

export interface ExplainPlanTreeNode {
  id: string;
  name: string;
  operationType:
    | "query_block"
    | "nested_loop"
    | "table"
    | "index_scan"
    | "table_scan"
    | "range_scan"
    | "filesort"
    | "temporary"
    | "grouping"
    | "ordering"
    | "subquery"
    | "union"
    | "aggregate"
    | "filter"
    | "other";
  tableName?: string;
  accessType?: string;
  keyUsed?: string;
  possibleKeys?: string[];
  keyLen?: string;
  refColumns?: string[];
  rowsExamined?: number;
  rowsProduced?: number;
  filteredPercent?: number;
  cost?: string;
  flags: string[];
  condition?: string;
  children: ExplainPlanTreeNode[];
}

// ─── Phase 3: Index Advisor Types ────────────────────────────────────────────

export interface IndexRecommendation {
  table_name: string;
  recommendation: string;
  reason: string;
  estimated_benefit: string;
  potential_cost: string;
  sql_proposal: string;
  index_name: string;
  columns: string[];
  is_redundant: boolean;
  redundant_with?: string;
}

export interface IndexAdvisorReport {
  database_name: string;
  recommendations: IndexRecommendation[];
  redundant_indexes_count: number;
  missing_indexes_count: number;
  analyzed_tables_count: number;
}

// ─── Phase 4 & 5: Schema Diff & Migration Types ──────────────────────────────

export type DiffType = "Added" | "Removed" | "Modified" | "Identical";

export interface ColumnDiff {
  name: string;
  diff_type: DiffType;
  source_column?: ColumnMetadata;
  target_column?: ColumnMetadata;
  change_details: string[];
}

export interface IndexDiff {
  name: string;
  diff_type: DiffType;
  source_index?: IndexMetadata;
  target_index?: IndexMetadata;
  change_details: string[];
}

export interface ForeignKeyMetadata {
  name: string;
  column_name: string;
  referenced_table: string;
  referenced_column: string;
  update_rule: string;
  delete_rule: string;
  /** Schema of the referenced table when the key points into another schema. */
  referenced_schema?: string;
}

// ─── ER diagram ─────────────────────────────────────────────────────────────

export interface ErColumn {
  name: string;
  column_type: string;
  is_nullable: boolean;
  is_primary_key: boolean;
}

export interface ErTable {
  /** `schema.table` for a table of another schema. */
  name: string;
  is_view: boolean;
  columns: ErColumn[];
  /** Set on tables of another schema that a foreign key points at. */
  external_schema?: string;
}

export interface ErRelation {
  /** Table that holds the foreign key. */
  table: string;
  foreign_key: ForeignKeyMetadata;
}

export interface ErSchema {
  database: string;
  tables: ErTable[];
  relations: ErRelation[];
}

// ── Visual schema designer ──

export interface DesignColumn {
  name: string;
  /** Name in the database when loaded; a different `name` means a rename. */
  original_name?: string | null;
  column_type: string;
  nullable: boolean;
  primary_key: boolean;
  auto_increment: boolean;
  default_value: string | null;
  comment: string;
  default_is_expression?: boolean;
  on_update?: string | null;
  collation?: string | null;
  charset?: string | null;
  generated?: boolean;
}

export interface DesignForeignKey {
  name: string;
  columns: string[];
  referenced_table: string;
  referenced_columns: string[];
  on_delete: string;
  on_update: string;
  /** Schema of the referenced table when it is outside the edited schema. */
  referenced_schema?: string;
}

export interface DesignTable {
  name: string;
  /** Name in the database when loaded; a different `name` means a rename. */
  original_name?: string | null;
  columns: DesignColumn[];
  foreign_keys: DesignForeignKey[];
  preserved_sql?: string[];
  rebuild_blocker?: string | null;
  create_sql?: string | null;
}

export interface DesignedSchema {
  tables: DesignTable[];
}

export interface MySqlColumnChangeRequest {
  database: string;
  table: string;
  /** Current name of the column. */
  column: string;
  definition: DesignColumn;
}

export interface ColumnChangePlan {
  statements: string[];
  warnings: string[];
}

export interface SchemaMigration {
  up: MigrationStatement[];
  down: MigrationStatement[];
  up_sql: string;
  down_sql: string;
  warnings: string[];
  has_changes: boolean;
}

// ─── Test data generator ────────────────────────────────────────────────────

export type TestDataGenerator =
  | { kind: "skip" }
  | { kind: "null" }
  | { kind: "sequence"; start: number }
  | { kind: "integer"; min: number; max: number }
  | { kind: "decimal"; min: number; max: number; scale: number }
  | { kind: "boolean" }
  | { kind: "text"; max_len: number }
  | { kind: "first_name" }
  | { kind: "last_name" }
  | { kind: "full_name" }
  | { kind: "email" }
  | { kind: "phone" }
  | { kind: "city" }
  | { kind: "country" }
  | { kind: "company" }
  | { kind: "url" }
  | { kind: "uuid" }
  | { kind: "date" }
  | { kind: "date_time" }
  | { kind: "time" }
  | { kind: "year" }
  | { kind: "json" }
  | { kind: "one_of"; values: string[] }
  | { kind: "foreign_key"; table: string; column: string; schema?: string };

export interface ColumnPlan {
  column: string;
  column_type: string;
  is_nullable: boolean;
  generator: TestDataGenerator;
}

export interface TestDataPlan {
  columns: ColumnPlan[];
  preview: unknown[][];
}

export interface TestDataRequest {
  database: string;
  table: string;
  rows: number;
  columns: ColumnPlan[];
}

export interface TestDataSummary {
  inserted: number;
  elapsed_ms: number;
}

// ─── Data comparison ────────────────────────────────────────────────────────

export interface DataCompareSide {
  /** Another saved connection; null uses the active session. */
  connection: ConnectionConfig | null;
  database: string;
  table: string;
}

export interface DataCompareRequest {
  source: DataCompareSide;
  target: DataCompareSide;
  max_differences?: number;
}

/** insert: only in source · delete: only in target · update: same key, other values. */
export type RowDifferenceKind = "insert" | "delete" | "update";

export interface RowDifference {
  kind: RowDifferenceKind;
  key: unknown[];
  source: unknown[] | null;
  target: unknown[] | null;
  changed_columns: string[];
}

export interface DataCompareResult {
  key_columns: string[];
  columns: string[];
  source_only_columns: string[];
  target_only_columns: string[];
  source_rows: number;
  target_rows: number;
  inserted: number;
  deleted: number;
  modified: number;
  chunks: number;
  identical_chunks: number;
  used_checksums: boolean;
  differences: RowDifference[];
  truncated: boolean;
  sync_statements: string[];
  elapsed_ms: number;
}

export interface ForeignKeyDiff {
  name: string;
  diff_type: DiffType;
  source_fk?: ForeignKeyMetadata;
  target_fk?: ForeignKeyMetadata;
  change_details: string[];
}

export interface TableDiff {
  table_name: string;
  diff_type: DiffType;
  columns: ColumnDiff[];
  indexes: IndexDiff[];
  foreign_keys: ForeignKeyDiff[];
  source_engine?: string;
  target_engine?: string;
  source_collation?: string;
  target_collation?: string;
  change_details: string[];
}

export interface RoutineDiff {
  name: string;
  routine_type: string;
  diff_type: DiffType;
  source_ddl?: string;
  target_ddl?: string;
}

export interface TriggerDiff {
  name: string;
  table_name: string;
  diff_type: DiffType;
  source_ddl?: string;
  target_ddl?: string;
}

export interface ViewDiff {
  name: string;
  diff_type: DiffType;
  source_definition?: string;
  target_definition?: string;
}

export interface SchemaDiffResult {
  source_schema: string;
  target_schema: string;
  tables: TableDiff[];
  routines: RoutineDiff[];
  triggers: TriggerDiff[];
  views: ViewDiff[];
  total_differences: number;
  /** Engine of the target schema; the migration is written in its syntax. */
  engine?: DbEngine;
}

export interface MigrationStatement {
  sql: string;
  description: string;
  is_destructive: boolean;
  danger_level: DangerLevel;
  target_object: string;
}

export interface MigrationPlan {
  source_schema: string;
  target_schema: string;
  statements: MigrationStatement[];
  full_sql: string;
  warnings: string[];
  total_statements: number;
}

// ─── Phase 7: Table Inspector, Operations, Diagnostics & Assistant ───────────

export interface TableExtendedStats {
  table_name: string;
  database_name: string;
  engine: string;
  row_format?: string;
  table_rows: number;
  avg_row_length: number;
  data_length: number;
  index_length: number;
  data_free: number;
  auto_increment?: number;
  create_time?: string;
  update_time?: string;
  check_time?: string;
  collation?: string;
  comment?: string;
}

/** Table-level options (Rust `table_options::TableOptions`). Empty / null = server default. */
export interface TableOptions {
  engine: string;
  charset: string;
  collation: string;
  auto_increment: number | null;
  row_format: string;
  avg_row_length: number | null;
  max_rows: number | null;
  key_block_size: number | null;
  stats_auto_recalc: string;
  stats_persistent: string;
  stats_sample_pages: number | null;
  checksum: boolean;
  encrypted: boolean;
  comment: string;
}

export interface TableOptionsInfo {
  options: TableOptions;
  engines: string[];
  charsets: { name: string; default_collation: string }[];
  collations: { name: string; charset: string }[];
  row_formats: string[];
  is_mariadb: boolean;
  partitioned: boolean;
}

export interface TableOptionsChange {
  current: TableOptions;
  desired: TableOptions;
  convert_charset: boolean;
}

export interface TableInspectorDetails {
  structure: ColumnMetadata[];
  indexes: IndexMetadata[];
  foreign_keys: ForeignKeyMetadata[];
  triggers: TriggerMetadata[];
  statistics: TableExtendedStats;
  ddl: string;
}

export interface TableOperationResult {
  database: string;
  table: string;
  operation: string;
  msg_type: string;
  msg_text: string;
  duration_ms: number;
}

export interface SqlDiagnosticResult {
  original_error: string;
  error_code?: number;
  sqlstate?: string;
  message: string;
  error_position?: number;
  category: string;
  suggested_action: string;
  explanation: string;
  documentation_link?: string;
}

export interface SqlAssistantDiagnosis {
  sql: string;
  is_valid_syntax: boolean;
  issues: string[];
  suggested_indexes: string[];
  suggested_query_rewrite?: string;
  explanation: string;
}

export interface AiDatabaseContext {
  database_name: string;
  server_version: string;
  selected_tables_ddl: string[];
  query?: string;
  explain_plan?: ExplainRow[];
  error_message?: string;
  include_indexes: boolean;
  table_statistics?: string;
}

export interface SlowLogEntry {
  start_time: string;
  user_host: string;
  query_time_seconds: number;
  lock_time_seconds: number;
  rows_sent: number;
  rows_examined: number;
  database?: string;
  sql_text: string;
}

export interface PerformanceDigestEntry {
  schema_name?: string;
  digest_text: string;
  exec_count: number;
  sum_timer_wait_sec: number;
  avg_timer_wait_sec: number;
  max_timer_wait_sec: number;
  sum_rows_examined: number;
  sum_rows_sent: number;
  sum_no_index_used: number;
  first_seen?: string;
  last_seen?: string;
}

export interface RunningProcessEntry {
  id: number;
  user: string;
  host: string;
  db?: string;
  command: string;
  time_seconds: number;
  state?: string;
  info: string;
}

export interface ServerSlowQueriesReport {
  is_slow_log_enabled: boolean;
  log_output: string;
  long_query_time: number;
  slow_log_file?: string;
  log_queries_not_using_indexes: boolean;
  slow_log_entries: SlowLogEntry[];
  performance_digest_entries: PerformanceDigestEntry[];
  running_queries: RunningProcessEntry[];
  total_server_slow_queries_count: number;
}

export interface TableDetailedStats {
  name: string;
  table_type: string;
  engine?: string;
  rows_count: number;
  data_bytes: number;
  index_bytes: number;
  total_bytes: number;
  data_free_bytes: number;
  auto_increment?: number;
  collation?: string;
  create_time?: string;
  update_time?: string;
  comment?: string;
}

export interface DatabaseTablesOverview {
  database_name: string;
  tables_count: number;
  views_count: number;
  total_rows: number;
  total_data_bytes: number;
  total_index_bytes: number;
  total_bytes: number;
  total_free_bytes: number;
  tables: TableDetailedStats[];
}

export interface SqlDumpRequest {
  database: string;
  tables?: string[];
  export_mode: "structure_and_data" | "structure_only" | "data_only";
  include_drop_table: boolean;
  include_routines: boolean;
  include_triggers: boolean;
  include_views: boolean;
  include_create_database?: boolean;
  insert_batch_size?: number;
  output_file_path?: string;
  include_replication_coordinates?: boolean;
  /** Personal-data masking applied to exported rows (Roadmap V3 · Fase 3). */
  masking?: MaskingRequest;
}

export interface SqlDumpSummary {
  database: string;
  tables_exported: string[];
  total_tables: number;
  total_views: number;
  total_routines: number;
  total_triggers: number;
  total_rows_exported: number;
  file_path?: string;
  file_size_bytes: number;
  duration_ms: number;
  sql_preview?: string;
  consistent_snapshot?: boolean;
  binlog_coordinates?: string;
  non_transactional_tables?: string[];
  warnings?: string[];
  /** Columns masked in the export (0 when no masking was requested). */
  masked_columns?: number;
  /** Adjustments made to keep masked keys and relations consistent. */
  masking_notes?: string[];
}

// ─── Data masking (Roadmap V3 · Fase 3) ─────────────────────────────────────

export type MaskingStrategy =
  | "keep"
  | "full_name"
  | "first_name"
  | "last_name"
  | "email_partial"
  | "email_synthetic"
  | "phone_digits"
  | "digits_zero"
  | "date_shift"
  | "card_mask"
  | "hash"
  | "fixed"
  | "null";

export interface MaskingRule {
  table: string;
  column: string;
  strategy: MaskingStrategy;
  /** date_shift: ± days (1-3650, default 30). */
  shiftDays?: number;
  /** fixed: replacement text. */
  fixedValue?: string;
}

/** Sent with an export. The seed itself never leaves Rust. */
export interface MaskingRequest {
  profileName?: string;
  rules: MaskingRule[];
  /** Vault entry for a stable seed (same output on every export). */
  seedCredentialId?: string;
}

export interface MaskingPreset {
  strategy: MaskingStrategy;
  label: string;
  description: string;
  example: string;
  /** Keeps distinct values distinct: valid for keys and unique indexes. */
  key_safe: boolean;
}

/** Reusable profile, stored in `.pyro/masking/<id>.json` (workspace) or locally. */
export interface MaskingProfile {
  id: string;
  name: string;
  description?: string;
  stableSeed: boolean;
  rules: MaskingRule[];
}

export interface SqlRestoreRequest {
  file_path: string;
  target_database: string;
  create_database_if_not_exists: boolean;
  stop_on_error: boolean;
  disable_foreign_keys: boolean;
}

export interface SqlRestoreProgressEvent {
  stage: string;
  bytes_read: number;
  total_bytes: number;
  statements_executed: number;
  current_statement_preview: string;
  percent_complete: number;
}

export interface SqlRestoreSummary {
  target_database: string;
  total_statements: number;
  successful_statements: number;
  failed_statements: number;
  errors: string[];
  duration_ms: number;
  bytes_processed: number;
}

// ─── Phase 4.1: High-Performance Structured Directory Backup Types ──────────

export type BackupCompressionFormat = "none" | "gzip" | "zstd";
/** Same names as `BackupOptions` in `src-tauri/src/db/backup/engine.rs`. */
export interface DirectoryBackupOptions {
  database: string;
  /** Folder chosen by the user; each copy gets its own subfolder. */
  output_dir: string;
  backup_type: "full" | "differential";
  compression: BackupCompressionFormat;
  chunk_size_rows?: number;
  zstd_level?: number;
  tables?: string[];
  structure_only?: boolean;
  include_views: boolean;
  include_routines: boolean;
  include_triggers: boolean;
  base_backup_dir?: string;
  include_replication_coordinates?: boolean;
}

/** `BackupSummary` in `src-tauri/src/db/backup/engine.rs`. */
export interface DirectoryBackupSummary {
  backup_id: string;
  directory: string;
  base_backup_dir?: string | null;
  database: string;
  compression: BackupCompressionFormat;
  total_tables: number;
  total_views: number;
  total_chunks: number;
  total_rows: number;
  total_compressed_bytes: number;
  total_uncompressed_bytes: number;
  duration_ms: number;
  consistent_snapshot: boolean;
  binlog_coordinates?: string | null;
  non_transactional_tables: string[];
  warnings: string[];
}

export interface DirectoryBackupVerificationResult {
  valid: boolean;
  total_files: number;
  verified_files: number;
  corrupted_files: string[];
  decompression_errors: string[];
  missing_files: string[];
  errors: string[];
}

export interface DirectoryRestoreRequest {
  backup_dir: string;
  target_database: string;
  create_database_if_not_exists: boolean;
  disable_foreign_keys: boolean;
  stop_on_error: boolean;
  base_backup_dir?: string;
}

export interface DirectoryRestoreProgressEvent {
  stage: string;
  current_table?: string;
  tables_completed: number;
  total_tables: number;
  chunks_completed: number;
  total_chunks: number;
  rows_restored: number;
  percent_complete: number;
}

export interface DirectoryRestoreSummary {
  target_database: string;
  backup_id: string;
  total_tables: number;
  total_chunks: number;
  total_rows: number;
  successful_statements: number;
  failed_statements: number;
  errors: string[];
  duration_ms: number;
  bytes_processed: number;
}

// ─── Phase 4.4 & 4.5: Backup Profiles, Scheduling & Retention ──────────────

export interface BackupProfile {
  id: string;
  name: string;
  connection_id: string;
  /** Set by the backend when the profile is created; missing means MariaDB/MySQL. */
  engine?: DbEngine;
  /** PostgreSQL: server database that holds the schema in `database`. */
  server_database?: string | null;
  database: string;
  target_dir: string;
  backup_format: "directory" | "sql";
  structured_type?: "full" | "differential";
  base_backup_dir?: string;
  compression?: BackupCompressionFormat;
  zstd_level?: number;
  chunk_size_rows?: number;
  tables?: string[];
  include_views: boolean;
  include_routines: boolean;
  include_triggers: boolean;
  schedule_enabled: boolean;
  schedule_interval_hours: number;
  retention_max_backups?: number;
  retention_max_days?: number;
  last_run_at?: string;
  last_status?: "success" | "failed" | string;
  created_at: string;
}

export interface BackupExecutionRecord {
  id: string;
  profile_id?: string;
  profile_name: string;
  database: string;
  backup_format: string;
  target_path: string;
  started_at: string;
  completed_at: string;
  duration_ms: number;
  status: "success" | "failed" | string;
  error_message?: string;
  total_tables: number;
  total_rows: number;
  total_bytes: number;
}

export interface RetentionResult {
  scanned_backups: number;
  deleted_backups: number;
  retained_backups: number;
  protected_base_backups: number;
  freed_bytes: number;
  deleted_directories: string[];
}

export interface SchedulerEventPayload {
  profile_id: string;
  profile_name: string;
  event_type: "started" | "completed" | "failed";
  message: string;
  timestamp: string;
}

// ─── Phase 4: AI Intelligence & Automation Types ────────────────────────────

export type AiProviderType =
  | "gemini"
  | "openai"
  | "openrouter"
  | "anthropic"
  | "ollama"
  | "custom"
  | "mock"
  | "none";

export interface ProviderSpecificConfig {
  model: string;
  custom_endpoint?: string;
  temperature?: number;
  max_tokens?: number;
}

export interface AiConfig {
  enabled: boolean;
  provider: AiProviderType;
  model: string;
  credential_id?: string;
  temperature?: number;
  max_tokens?: number;
  custom_endpoint?: string;
  privacy_mode: boolean;
  language?: "es" | "en" | "pt";
  providers?: Partial<Record<AiProviderType, ProviderSpecificConfig>>;
}

export interface AiCompletionResponse {
  content: string;
  tool_calls: Array<{ id: string; name: string; arguments: any }>;
  finish_reason: string;
  prompt_tokens?: number;
  completion_tokens?: number;
  total_tokens?: number;
  latency_ms: number;
  provider: string;
  model: string;
}

export interface SqlExplanationResult {
  sql: string;
  summary: string;
  tables_involved: string[];
  joins_explanation?: string;
  filters_explanation?: string;
  index_usage_explanation?: string;
  potential_issues: string[];
  full_markdown: string;
}

export interface SqlGenerationResult {
  prompt: string;
  generated_sql: string;
  explanation: string;
  tables_used: string[];
  suggested_title?: string;
}

export interface SqlOptimizationResult {
  original_sql: string;
  suggested_sql: string;
  why: string;
  expected_improvement: string;
  risks: string;
  suggested_indexes: string[];
  full_markdown: string;
}

export interface SqlErrorFixResult {
  original_sql: string;
  error_message: string;
  what_happened: string;
  likely_cause: string;
  how_to_fix: string;
  corrected_sql?: string;
  full_markdown: string;
}

export interface SqlTestCasesResult {
  sql: string;
  test_cases_markdown: string;
  test_queries: string[];
}

export interface SqlDocumentationResult {
  target_name: string;
  markdown_doc: string;
  html_doc: string;
  sql_comments: string;
}

export interface AgentActivityStep {
  step_number: number;
  title: string;
  tool_name?: string;
  status: "running" | "completed" | "error";
  details?: string;
}

export interface ProposedAction {
  title: string;
  sql: string;
  description: string;
  risk_level: "low" | "medium" | "high" | "critical";
  requires_confirmation: boolean;
}

export interface AgentAuditEntry {
  id: string;
  timestamp: string;
  question: string;
  tools_invoked: string[];
  total_steps: number;
  duration_ms: number;
  total_tokens?: number;
  proposed_actions: ProposedAction[];
  summary: string;
}

export interface AgentRunResult {
  question: string;
  final_answer: string;
  activity_steps: AgentActivityStep[];
  proposed_actions: ProposedAction[];
  audit_entry: AgentAuditEntry;
  duration_ms: number;
}

export interface SmartSearchResultItem {
  item_type: "table" | "column" | "index" | "routine" | "trigger";
  database: string;
  table_name?: string;
  name: string;
  data_type?: string;
  comment?: string;
  relevance_score: number;
  snippet: string;
}

export interface SmartSearchResult {
  query: string;
  results: SmartSearchResultItem[];
  ai_suggestion?: string;
  /** Why the AI part is missing or failed (invalid AI settings, provider error…). */
  ai_notice?: string;
}

export interface DatabaseHealthSummaryResult {
  database: string;
  overall_score: number;
  status: string;
  observed_facts: string[];
  ai_interpretation: string;
  priority_actions: string[];
  /** Why the AI part is missing or failed (invalid AI settings, provider error…). */
  ai_notice?: string;
}

export interface MigrationReviewResult {
  summary: string;
  risk_level: "low" | "medium" | "high" | "critical";
  potential_impacts: string[];
  suggested_migration_strategy: string[];
  full_markdown: string;
}

export interface GeneratedReport {
  title: string;
  database: string;
  report_type: "health" | "performance" | "schema" | "security" | "optimization";
  timestamp: string;
  markdown: string;
  html: string;
  json_data: any;
  /** Why the AI part is missing or failed (invalid AI settings, provider error…). */
  ai_notice?: string;
}

export interface DatabaseNote {
  id: string;
  connection_id?: string;
  database: string;
  target_type: "database" | "table" | "column" | "query";
  target_name: string;
  note_text: string;
  updated_at: string;
}

export interface ForeignKeyMetadata {
  name: string;
  column_name: string;
  referenced_table: string;
  referenced_column: string;
  update_rule: string;
  delete_rule: string;
}

// ─── Modern MariaDB Capabilities & Telemetry Types ──────────────────────────

export type ServerEngineVariant = "MariaDb" | "MySql" | "Sqlite" | "Unknown";

export interface ServerVersionInfo {
  raw_version: string;
  variant: ServerEngineVariant;
  major: number;
  minor: number;
  patch: number;
  normalized_display: string;
  is_lts: boolean;
}

export type CapabilityAvailability =
  | { status: "Compatible" }
  | { status: "UnsupportedVersion"; detail: { min_version: string; current_version: string } }
  | { status: "InsufficientPrivileges"; detail: { required_privilege: string } }
  | { status: "DisabledByConfig"; detail: { variable_name: string; current_value: string; expected_value: string } }
  | { status: "Unverified"; detail: { reason: string } }
  | { status: "UnsupportedEngine"; detail: { engine: string } };

/** Engine-dependent parts of the interface (see `features.rs`). */
export type EngineFeature =
  | "dashboard"
  | "healthMonitor"
  | "slowQueryAnalyzer"
  | "processList"
  | "indexAdvisor"
  | "schemaDiff"
  | "tableMaintenance"
  | "sqlDump"
  | "fileBackup"
  | "scheduledBackups"
  | "routines"
  | "events"
  | "sequences"
  | "partitions"
  | "systemVersioning"
  | "users"
  | "databaseManagement"
  | "tableStorageDetails"
  | "databaseAgent"
  | "databaseReports"
  | "analyzeExecution"
  | "storageEngines"
  | "collations"
  | "comments"
  | "columnPosition"
  | "locksInspector";

export interface CapabilityItem {
  id: string;
  name: string;
  description: string;
  status: CapabilityAvailability;
  category: "Diagnostics" | "Storage" | "AI & Vectors" | "Automation" | "Security" | string;
}

export interface ServerCapabilities {
  engine: DbEngine;
  /** Interface features available on `engine`. */
  features: EngineFeature[];
  version: ServerVersionInfo;
  current_user: string;
  current_database?: string;
  server_collation?: string;
  server_charset?: string;
  analyze_format_json: CapabilityItem;
  system_versioning: CapabilityItem;
  vector_search: CapabilityItem;
  scheduled_events: CapabilityItem;
  sequences: CapabilityItem;
  partitions: CapabilityItem;
  modern_collations: CapabilityItem;
  parsec_auth: CapabilityItem;
  items: CapabilityItem[];
}

export interface PlanDiscrepancy {
  target: string;
  metric: string;
  estimated: number;
  actual: number;
  ratio: number;
  severity: "Information" | "Warning" | "Critical";
  description: string;
  recommendation: string;
}

export interface NodeTelemetry {
  table_name: string;
  access_type: string;
  estimated_rows: number;
  actual_rows?: number;
  estimated_filtered?: number;
  actual_filtered?: number;
  loops?: number;
  read_time_ms?: number;
  discrepancy_ratio?: number;
}

export interface AnalyzeExecutionResult {
  sql: string;
  total_execution_time_ms: number;
  estimated_total_rows: number;
  actual_total_rows: number;
  json_plan: any;
  discrepancies: PlanDiscrepancy[];
  node_telemetry: NodeTelemetry[];
  rows_affected: number;
  warnings: string[];
}

export interface EventMetadata {
  name: string;
  definer?: string;
  time_zone?: string;
  event_type: "RECURRING" | "ONE TIME" | string;
  execute_at?: string;
  interval_value?: string;
  interval_field?: string;
  status: "ENABLED" | "DISABLED" | "SLAVESIDE_DISABLED" | string;
  starts?: string;
  ends?: string;
  comment?: string;
}

export interface EventDetail {
  name: string;
  ddl: string;
  status: string;
  event_type: string;
  body: string;
  starts?: string;
  ends?: string;
  interval_expr?: string;
}

export interface SequenceMetadata {
  name: string;
  next_value?: number;
  min_value?: number;
  max_value?: number;
  start?: number;
  increment?: number;
  cache_size?: number;
  cycle: boolean;
  comment?: string;
}

export interface SequenceDetail {
  name: string;
  ddl: string;
  properties: SequenceMetadata;
}

export interface PartitionMetadata {
  partition_name: string;
  subpartition_name?: string;
  partition_ordinal_position: number;
  partition_method?: string;
  partition_expression?: string;
  partition_description?: string;
  table_rows: number;
  avg_row_length: number;
  data_length: number;
  index_length: number;
}

export interface TablePartitioningInfo {
  table_name: string;
  is_partitioned: boolean;
  partition_method?: string;
  partition_expression?: string;
  partitions: PartitionMetadata[];
}

export interface SystemVersionedTableInfo {
  table_name: string;
  is_system_versioned: boolean;
  row_start_column?: string;
  row_end_column?: string;
  history_rows_count?: number;
  current_rows_count?: number;
}

export interface DatabaseUserMetadata {
  user: string;
  host: string;
  plugin?: string;
  account_locked: boolean;
  password_expired: boolean;
}

export interface UserPrivilegeInfo {
  user: string;
  host: string;
  grants: string[];
}

/** Object a privilege applies to (`user.rs` PrivilegeScope). */
export type PrivilegeScope =
  | { kind: "global" }
  | { kind: "database"; database: string }
  | { kind: "table"; database: string; table: string };

export interface ScopeGrant {
  scope: PrivilegeScope;
  /** Upper-case privilege names; `ALL PRIVILEGES` is kept as one entry. */
  privileges: string[];
  with_grant_option: boolean;
}

export interface RoleRef {
  name: string;
  /** Absent for MariaDB roles. */
  host?: string | null;
}

export type TlsRequirement = "none" | "ssl" | "x509" | "specified";

export type PasswordExpiry =
  | { kind: "default" }
  | { kind: "never" }
  | { kind: "interval"; days: number };

export interface AccountAttributes {
  plugin?: string | null;
  account_locked: boolean;
  password_expired: boolean;
  password_expiry: PasswordExpiry;
  tls: TlsRequirement;
  max_queries_per_hour: number;
  max_updates_per_hour: number;
  max_connections_per_hour: number;
  max_user_connections: number;
}

export interface UserPermissions {
  user: string;
  host: string;
  attributes: AccountAttributes;
  grants: ScopeGrant[];
  roles: RoleRef[];
  /** Column, routine and proxy grants the matrix does not edit. */
  unmanaged_grants: string[];
  raw_grants: string[];
}

/** Desired state of an account; the backend diffs it against the live one. */
export interface UserChangeRequest {
  user: string;
  host: string;
  /** Present when the account must be created. */
  create?: { password?: string | null; plugin?: string | null } | null;
  new_password?: string | null;
  attributes: AccountAttributes;
  grants: ScopeGrant[];
  roles: RoleRef[];
}





/** Manual-commit transaction of an editor tab (backend `manual_tx`). */
/** SSH tunnel of the session: the backend reopens it by itself when it goes down. */
export interface SshTunnelState {
  state: "up" | "reconnecting" | "failed";
  reason?: string | null;
}

/** Manual transaction of a tab that ended with the SSH tunnel. */
export interface LostTransaction {
  tab_id: string;
  pending_statements: number;
  /** It was being committed: the changes may have been saved. */
  in_doubt: boolean;
}

export interface ManualTxStatus {
  /** Statements run since the last COMMIT/ROLLBACK. */
  pending_statements: number;
  /** When the current transaction started (Unix ms). */
  started_at_ms: number;
}

/** One write recorded by the backend audit log. */
export interface AuditEntry {
  timestamp: string;
  connection: string;
  database?: string | null;
  sql: string;
  affected_rows?: number | null;
  duration_ms: number;
  success: boolean;
  error?: string | null;
}

// ─── Phase 4.2: Binlog Incremental & Point-in-Time Recovery ──────────────────

export interface BinlogRequirements {
  log_bin_enabled: boolean;
  binlog_format: string;
  binlog_row_image?: string;
  has_replication_slave: boolean;
  has_replication_client: boolean;
  can_use_binlog: boolean;
  current_binlog_file?: string;
  current_binlog_pos?: number;
  current_gtid?: string;
  available_logs_count: number;
  suggestions: string[];
}

export interface BinlogChainCheck {
  is_valid: boolean;
  base_file: string;
  base_pos: number;
  current_file: string;
  current_pos: number;
  missing_file?: string;
  message: string;
}

export interface BinlogBackupOptions {
  database: string;
  base_backup_dir: string;
  output_dir: string;
  compression: BackupCompressionFormat;
}

export interface BinlogBackupSummary {
  backup_id: string;
  base_backup_id: string;
  target_dir: string;
  database: string;
  start_coordinates: string;
  end_coordinates: string;
  total_events: number;
  total_uncompressed_bytes: number;
  total_compressed_bytes: number;
  duration_ms: number;
}

export interface PointInTimeRestoreRequest {
  base_backup_dir: string;
  incremental_dirs: string[];
  target_database: string;
  create_database_if_not_exists: boolean;
  target_timestamp?: string;
  disable_foreign_keys: boolean;
  stop_on_error: boolean;
}

export interface PointInTimeRestoreSummary {
  target_database: string;
  base_tables_restored: number;
  base_rows_restored: number;
  incrementals_applied: number;
  events_replayed: number;
  duration_ms: number;
  point_in_time_reached?: string;
}

export type KillThreadMode = "query" | "connection";

export interface LockWaitEdge {
  waiting_thread_id: number;
  blocking_thread_id: number;
  waiting_trx_id?: string | null;
  blocking_trx_id?: string | null;
  lock_mode?: string | null;
  lock_type?: string | null;
  locked_table?: string | null;
  locked_index?: string | null;
  wait_duration_seconds: number;
}

export interface ActiveTransactionEntry {
  thread_id: number;
  trx_id?: string | null;
  user: string;
  host: string;
  db?: string | null;
  command: string;
  process_state?: string | null;
  trx_state?: string | null;
  isolation_level?: string | null;
  duration_seconds: number;
  rows_locked: number;
  rows_modified: number;
  lock_structs: number;
  lock_mode?: string | null;
  lock_type?: string | null;
  locked_table?: string | null;
  locked_index?: string | null;
  sql_text: string;
  blocking_thread_id?: number | null;
  waiting_count: number;
  is_root_blocker: boolean;
}

export interface LockTreeNode {
  thread_id: number;
  trx_id?: string | null;
  user: string;
  host: string;
  db?: string | null;
  trx_state?: string | null;
  process_state?: string | null;
  isolation_level?: string | null;
  duration_seconds: number;
  rows_locked: number;
  rows_modified: number;
  lock_mode?: string | null;
  lock_type?: string | null;
  locked_table?: string | null;
  locked_index?: string | null;
  sql_text: string;
  is_root_blocker: boolean;
  blocking_thread_id?: number | null;
  /** Other threads this one also waits on; the node is shown only under `blocking_thread_id`. */
  other_blocking_thread_ids?: number[];
  has_cycle: boolean;
  children: LockTreeNode[];
}

export interface SqliteLockInfo {
  journal_mode: string;
  busy_timeout_ms: number;
  locking_mode: string;
  wal_autocheckpoint?: number | null;
  write_lock_active: boolean;
  note: string;
}

export interface LocksAndTransactionsReport {
  engine_label: string;
  detection_source: string;
  current_connection_id?: number | null;
  total_active_transactions: number;
  total_blocked_threads: number;
  root_blockers_count: number;
  lock_tree: LockTreeNode[];
  transactions: ActiveTransactionEntry[];
  wait_edges: LockWaitEdge[];
  sqlite_info?: SqliteLockInfo | null;
  warnings: string[];
}

export interface TransferDatabaseCatalog {
  engine: DbEngine;
  databases: DatabaseSchema[];
}

export interface TransferObjectsCatalog {
  engine: DbEngine;
  tables: TableMetadata[];
  views: string[];
  routines: RoutineMetadata[];
  triggers: TriggerMetadata[];
  events: EventMetadata[];
}

export type TableTransferMode = "structure_and_data" | "structure_only" | "data_only";

export interface TableTransferItem {
  name: string;
  mode: TableTransferMode;
}

export interface RoutineTransferItem {
  name: string;
  routine_type: string;
}

export interface TransferOptions {
  drop_existing: boolean;
  create_if_not_exists: boolean;
  truncate_before_insert: boolean;
  disable_foreign_keys: boolean;
  continue_on_error: boolean;
  batch_size: number;
  verify_after_transfer?: boolean;
}

export interface TransferRequest {
  transfer_id: string;
  source_connection?: ConnectionConfig | null;
  source_database: string;
  target_connection?: ConnectionConfig | null;
  target_database: string;
  tables: TableTransferItem[];
  views: string[];
  routines: RoutineTransferItem[];
  triggers: string[];
  events: string[];
  options: TransferOptions;
}

export interface TransferPreview {
  source_engine: DbEngine;
  target_engine: DbEngine;
  cross_engine: boolean;
  warnings: string[];
  statements: string[];
}

export interface TransferProgressEvent {
  transferId: string;
  phase: string;
  currentObject: string;
  completedObjects: number;
  totalObjects: number;
  currentRows: number;
  totalRowsTransferred: number;
  status: string;
  message: string;
}

export interface TransferItemResult {
  object_type: string;
  name: string;
  status: string;
  rows_transferred: number;
  message: string;
}

export interface ColumnDiscrepancy {
  column: string;
  row_index: number;
  source_value: string;
  target_value: string;
}

export interface TableVerificationResult {
  table: string;
  verified: boolean;
  source_rows: number;
  target_rows: number;
  sampled_rows: number;
  column_discrepancies: ColumnDiscrepancy[];
  message: string;
}

export interface TransferResult {
  source_engine: DbEngine;
  target_engine: DbEngine;
  total_objects: number;
  succeeded: number;
  warnings: number;
  failed: number;
  total_rows_transferred: number;
  elapsed_ms: number;
  items: TransferItemResult[];
  verification_status: "verified" | "discrepancy" | "skipped" | string;
  verifications: TableVerificationResult[];
}

/** Views of any kind: `VIEW`, PostgreSQL's `MATERIALIZED VIEW`, `SYSTEM VIEW`. */
export function isViewTableType(tableType: string | undefined | null): boolean {
  return /VIEW/i.test(tableType ?? "");
}

/** Where a Firebird `.fbk` lives: this machine (gbak client mode) or the server (`-se`). */
export type GbakFileLocation = "local" | "server";

export interface GbakStatus {
  found: boolean;
  executable: string | null;
  version: string | null;
  error: string | null;
}

export interface GbakBackupRequest {
  operationId: string;
  filePath: string;
  location: GbakFileLocation;
  gbakPath?: string | null;
  skipGarbageCollection?: boolean;
}

export interface GbakRestoreRequest {
  operationId: string;
  backupPath: string;
  location: GbakFileLocation;
  targetDatabase: string;
  replace?: boolean;
  pageSize?: number | null;
  gbakPath?: string | null;
}

export interface GbakRunResult {
  success: boolean;
  cancelled: boolean;
  exitCode: number | null;
  durationMs: number;
  fileSize: number | null;
  error: string | null;
  log: string[];
  gbakVersion: string;
}

export interface GbakProgressEvent {
  operationId: string;
  line: string;
  lineCount: number;
}
