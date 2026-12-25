import type { AnalysisImport, AnalysisState } from "../types/localAnalysis";
import { Channel, invoke } from "@tauri-apps/api/core";
import { killThreadSql } from "../utils/killSql";
import type { RagnosDatasetDraft, RagnosMakeOutput, RagnosSpecIssue } from "../utils/ragnosSpec";
import type {
  MaskingPreset,
  AuditEntry,
  ManualTxStatus,
  AiDatabaseContext,
  CellUpdateRequest,
  ColumnMetadata,
  ConnectionConfig,
  ConnectionStatus,
  CreateIndexRequest,
  DbEngine,
  DatabaseDashboardInfo,
  LiveEngineMetrics,
  DatabaseSchema,
  PostgresServerDatabases,
  DatabaseTablesOverview,
  DeleteRowRequest,
  SqliteColumnChangeRequest,
  ExcelPreviewData,
  ExportProgressEvent,
  ExportRequest,
  ExportSummary,
  ImportProgressEvent,
  DataCompareRequest,
  DataCompareResult,
  TransferDatabaseCatalog,
  TransferObjectsCatalog,
  TransferRequest,
  TransferPreview,
  TransferResult,
  ErRelation,
  ErSchema,
  DesignedSchema,
  DesignColumn,
  ColumnChangePlan,
  MySqlColumnChangeRequest,
  SchemaMigration,
  TestDataPlan,
  TestDataRequest,
  TestDataSummary,
  ForeignKeyMetadata,
  HealthReport,
  ImportRequest,
  ImportSummary,
  IndexAdvisorReport,
  IndexMetadata,
  MigrationPlan,
  PrimaryKey,
  QueryExecutionResult,
  RoutineDetail,
  RoutineMetadata,
  SchemaDiffResult,
  ScriptExecutionResult,
  ServerInfo,
  ServerSlowQueriesReport,
  SlowQueryAnalysis,
  SqlAssistantDiagnosis,
  SqlDumpRequest,
  SshHostKey,
  SshTunnelConfig,
  SqlDumpSummary,
  SqlRestoreRequest,
  SqlRestoreSummary,
  SqlSafetyAnalysis,
  TableChunkRequest,
  TableChunkResult,
  TableDataResult,
  TableInspectorDetails,
  TableMetadata,
  TableOperationResult,
  TriggerDetail,
  TriggerMetadata,
  AnalyzeExecutionResult,
  DatabaseUserMetadata,
  EventDetail,
  EventMetadata,
  SequenceDetail,
  SequenceMetadata,
  ServerCapabilities,
  SystemVersionedTableInfo,
  TablePartitioningInfo,
  UserPrivilegeInfo,
  UserChangeRequest,
  UserPermissions,
  DirectoryBackupOptions,
  DirectoryBackupSummary,
  DirectoryBackupVerificationResult,
  DirectoryRestoreRequest,
  DirectoryRestoreSummary,
  BackupProfile,
  KillThreadMode,
  LocksAndTransactionsReport,
  BackupExecutionRecord,
  RetentionResult,
  BinlogRequirements,
  BinlogChainCheck,
  BinlogBackupOptions,
  BinlogBackupSummary,
  PointInTimeRestoreRequest,
  PointInTimeRestoreSummary,
  TableOptionsInfo,
  TableOptionsChange,
  GbakStatus,
  GbakBackupRequest,
  GbakRestoreRequest,
  GbakRunResult,
} from "../types/database";
import type {
  ChartRows,
  DataProfile,
  NotebookPreview,
  NotebookRequest,
  NotebookSummary,
  PivotData,
  PivotField,
  Timeline,
} from "../types/dataProfile";
import i18n from "../i18n";

export const isTauriEnvironment = (): boolean => {
  if (typeof window === "undefined") return false;
  return Boolean(
    (window as any).__TAURI_INTERNALS__ ||
    (window as any).__TAURI__ ||
    (window as any).isTauri
  );
};

const safeInvoke = async <T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T> => {
  if (!isTauriEnvironment()) {
    throw new Error(
      i18n.t("errors:ui.tauriRequired")
    );
  }
  return await invoke<T>(cmd, args);
};

export type VaultKeyStorage =
  | { storage: "keychain" }
  | { storage: "file_fallback"; reason: string };

export interface ExecuteQueryOptions {
  /** User's Safe Mode preference. Omitted = on. Ignored (forced on) in Production. */
  safeMode?: boolean;
  /** Token from `confirmSqlExecution` for statements the backend would otherwise reject. */
  confirmationToken?: string;
}

export interface ExecuteScriptOptions extends ExecuteQueryOptions {
  stopOnError?: boolean;
}

export const dbService = {
  // ─── Connection & Session ──────────────────────────────────────────────────

  async testConnection(config: ConnectionConfig): Promise<ServerInfo> {
    return await safeInvoke<ServerInfo>("test_connection", { config });
  },

  /** Key of an SSH server that is not in known_hosts yet. */
  async probeSshHostKey(config: SshTunnelConfig): Promise<SshHostKey> {
    return await safeInvoke<SshHostKey>("probe_ssh_host_key", { config });
  },

  /** Saves the server in known_hosts if it still has that fingerprint. */
  async trustSshHostKey(config: SshTunnelConfig, fingerprint: string): Promise<void> {
    await safeInvoke("trust_ssh_host_key", { config, fingerprint });
  },

  async listPostgresDatabasesForConfig(config: ConnectionConfig): Promise<string[]> {
    return await safeInvoke<string[]>("list_postgres_databases_for_config", { config });
  },

  async listPostgresDatabases(): Promise<PostgresServerDatabases> {
    return await safeInvoke<PostgresServerDatabases>("list_postgres_databases");
  },

  async switchPostgresDatabase(database: string): Promise<ServerInfo> {
    return await safeInvoke<ServerInfo>("switch_postgres_database", { database });
  },

  async connect(config: ConnectionConfig): Promise<ServerInfo> {
    return await safeInvoke<ServerInfo>("connect_db", { config });
  },

  async disconnect(): Promise<void> {
    await safeInvoke<void>("disconnect_db");
  },

  async getConnectionStatus(): Promise<ConnectionStatus> {
    return await safeInvoke<ConnectionStatus>("get_connection_status");
  },

  // ─── Databases & Tables ────────────────────────────────────────────────────

  async listDatabases(): Promise<DatabaseSchema[]> {
    return await safeInvoke<DatabaseSchema[]>("list_databases");
  },

  async listTables(database: string): Promise<TableMetadata[]> {
    return await safeInvoke<TableMetadata[]>("list_tables", { database });
  },

  async getTableColumns(
    database: string,
    table: string,
  ): Promise<ColumnMetadata[]> {
    return await safeInvoke<ColumnMetadata[]>("get_table_columns", { database, table });
  },

  async getDatabaseCompletionSchema(
    database: string,
  ): Promise<Record<string, string[]>> {
    return await safeInvoke<Record<string, string[]>>("get_database_completion_schema", { database });
  },

  /** Draft of the Ragnos dataset spec of a table ("Generar dataset Ragnos"). */
  async ragnosDraftSpec(database: string, table: string): Promise<RagnosDatasetDraft> {
    return await safeInvoke<RagnosDatasetDraft>("ragnos_draft_spec", { database, table });
  },

  /** Problems of a spec against Ragnos' JSON Schema; empty when valid. */
  async validateRagnosSpec(spec: Record<string, unknown>): Promise<RagnosSpecIssue[]> {
    return await safeInvoke<RagnosSpecIssue[]>("validate_ragnos_spec", { spec });
  },

  /** Validates and saves the spec text through a native dialog; null if cancelled. */
  async saveRagnosSpecDialog(specText: string, dialogTitle?: string): Promise<string | null> {
    return await safeInvoke<string | null>("save_ragnos_spec_dialog", { specText, dialogTitle });
  },

  /** Asks for a Ragnos project folder (must contain `spark`); null if cancelled. */
  async pickRagnosProjectDialog(defaultPath?: string, dialogTitle?: string): Promise<string | null> {
    return await safeInvoke<string | null>("pick_ragnos_project_dialog", { defaultPath, dialogTitle });
  },

  /** Runs `php spark ragnos:make --from-spec=... [--dry-run]` in the chosen project. */
  async runRagnosMake(args: {
    projectDir: string;
    specText: string;
    fileName: string;
    dryRun: boolean;
    php?: string;
  }): Promise<RagnosMakeOutput> {
    return await safeInvoke<RagnosMakeOutput>("run_ragnos_make", args);
  },

  /** Allowed values of each enum column of a table (empty on SQLite). */
  async getColumnEnumValues(database: string, table: string): Promise<Record<string, string[]>> {
    return await safeInvoke<Record<string, string[]>>("get_column_enum_values", { database, table });
  },

  async getTablePrimaryKey(
    database: string,
    table: string,
  ): Promise<PrimaryKey> {
    return await safeInvoke<PrimaryKey>("get_table_primary_key", { database, table });
  },

  async dropTable(database: string, table: string): Promise<void> {
    await safeInvoke<void>("drop_table", { database, table });
  },

  async truncateTable(database: string, table: string): Promise<void> {
    await safeInvoke<void>("truncate_table", { database, table });
  },

  /** Engine, charset, collation, AUTO_INCREMENT and other table options (MariaDB/MySQL). */
  async getTableOptions(database: string, table: string): Promise<TableOptionsInfo> {
    return await safeInvoke<TableOptionsInfo>("get_table_options", { database, table });
  },

  /** ALTER TABLE the options editor would run; null when nothing changed. */
  async previewTableOptions(database: string, table: string, change: TableOptionsChange): Promise<string | null> {
    return await safeInvoke<string | null>("preview_table_options", { database, table, change });
  },

  /** Applies the edited options; returns the executed SQL (null when nothing changed). */
  async applyTableOptions(database: string, table: string, change: TableOptionsChange): Promise<string | null> {
    return await safeInvoke<string | null>("apply_table_options", { database, table, change });
  },

  async renameTable(database: string, table: string, newName: string): Promise<void> {
    await safeInvoke<void>("rename_table", { database, table, newName });
  },

  /** Copies a table under a new name: its structure and, optionally, its rows. */
  async duplicateTable(database: string, table: string, newName: string, withData: boolean): Promise<void> {
    await safeInvoke<void>("duplicate_table", { database, table, newName, withData });
  },

  /** Statements that would change a SQLite column (12-step rebuild or rename). */
  async planSqliteColumnChange(req: SqliteColumnChangeRequest): Promise<string[]> {
    return await safeInvoke<string[]>("plan_sqlite_column_change", { req });
  },

  async applySqliteColumnChange(req: SqliteColumnChangeRequest): Promise<void> {
    await safeInvoke<void>("apply_sqlite_column_change", { req });
  },

  async queryTableData(
    database: string,
    table: string,
    limit: number = 100,
    offset: number = 0,
    orderBy?: string,
    orderDir?: "ASC" | "DESC",
    filterSql?: string,
  ): Promise<TableDataResult> {
    return await safeInvoke<TableDataResult>("query_table_data", {
      database,
      table,
      limit,
      offset,
      orderBy: orderBy || null,
      order_by: orderBy || null,
      orderDir: orderDir || null,
      order_dir: orderDir || null,
      filterSql: filterSql || null,
      filter_sql: filterSql || null,
    });
  },

  async fetchTableChunk(req: TableChunkRequest): Promise<TableChunkResult> {
    return await safeInvoke<TableChunkResult>("fetch_table_chunk", { req });
  },

  /** Exact COUNT(*) of a table; may be slow on large tables. */
  async countTableRows(database: string, table: string, filterSql?: string): Promise<number> {
    return await safeInvoke<number>("count_table_rows", { database, table, filterSql });
  },

  async updateCell(req: CellUpdateRequest): Promise<void> {
    await safeInvoke<void>("update_cell", { req });
  },

  async deleteRow(req: DeleteRowRequest): Promise<void> {
    await safeInvoke<void>("delete_row", { req });
  },

  // ─── Query execution ───────────────────────────────────────────────────────

  async executeQuery(
    sql: string,
    database?: string,
    queryId?: string,
    options?: ExecuteQueryOptions,
  ): Promise<QueryExecutionResult> {
    return await safeInvoke<QueryExecutionResult>("execute_query", {
      sql,
      database,
      queryId,
      query_id: queryId,
      // The backend enforces Safe Mode (default on; always on in Production).
      safeMode: options?.safeMode,
      confirmationToken: options?.confirmationToken,
    });
  },

  async executeScript(
    sql: string,
    database?: string,
    queryId?: string,
    options?: ExecuteScriptOptions,
  ): Promise<ScriptExecutionResult> {
    return await safeInvoke<ScriptExecutionResult>("execute_script", {
      sql,
      database,
      queryId,
      query_id: queryId,
      stopOnError: options?.stopOnError ?? true,
      stop_on_error: options?.stopOnError ?? true,
      safeMode: options?.safeMode,
      confirmationToken: options?.confirmationToken,
    });
  },

  /**
   * Runs SQL generated by a dedicated UI (create table, add column, insert row…)
   * after the user confirmed that specific action in its own dialog.
   * Never use it for free-form SQL typed by the user: that goes through SafeExecutionModal.
   */
  async executeConfirmedQuery(sql: string, database?: string): Promise<QueryExecutionResult> {
    const confirmationToken = await dbService.confirmSqlExecution(sql);
    return await dbService.executeQuery(sql, database, undefined, { confirmationToken });
  },

  /** Single-use token that lets `executeQuery` run exactly `sql` after the user confirms SafeExecutionModal. */
  async confirmSqlExecution(sql: string): Promise<string> {
    return await safeInvoke<string>("confirm_sql_execution", { sql });
  },

  /** Newest audited writes first, optionally filtered by text. */
  async readAuditLog(limit = 500, filter?: string): Promise<AuditEntry[]> {
    return await safeInvoke<AuditEntry[]>("read_audit_log", { limit, filter });
  },

  /** Reserves a connection for the tab in manual-commit mode (autocommit = 0). */
  async manualTxBegin(tabId: string): Promise<ManualTxStatus> {
    return await safeInvoke<ManualTxStatus>("manual_tx_begin", { tabId });
  },

  async manualTxExecute(
    tabId: string,
    sql: string,
    database?: string,
    options: { safeMode?: boolean; confirmationToken?: string } = {},
  ): Promise<{ result: QueryExecutionResult; status: ManualTxStatus }> {
    return await safeInvoke("manual_tx_execute", {
      tabId,
      sql,
      database,
      safeMode: options.safeMode,
      confirmationToken: options.confirmationToken,
    });
  },

  async manualTxExecuteScript(
    tabId: string,
    sql: string,
    database?: string,
    options: ExecuteScriptOptions = {},
  ): Promise<{ result: ScriptExecutionResult; status: ManualTxStatus }> {
    return await safeInvoke("manual_tx_execute_script", {
      tabId,
      sql,
      database,
      stopOnError: options.stopOnError ?? true,
      stop_on_error: options.stopOnError ?? true,
      safeMode: options.safeMode,
      confirmationToken: options.confirmationToken,
    });
  },

  async manualTxCommit(tabId: string): Promise<ManualTxStatus> {
    return await safeInvoke<ManualTxStatus>("manual_tx_commit", { tabId });
  },

  async manualTxRollback(tabId: string): Promise<ManualTxStatus> {
    return await safeInvoke<ManualTxStatus>("manual_tx_rollback", { tabId });
  },

  /** The user knows the tab's transaction was lost: it can start another one. */
  async manualTxAcknowledgeLoss(tabId: string): Promise<ManualTxStatus> {
    return await safeInvoke<ManualTxStatus>("manual_tx_acknowledge_loss", { tabId });
  },

  /** Leaves manual mode: rolls back pending work and frees the connection. */
  async manualTxEnd(tabId: string): Promise<void> {
    await safeInvoke<void>("manual_tx_end", { tabId });
  },

  async cancelQuery(queryId: string): Promise<boolean> {
    return await safeInvoke<boolean>("cancel_query", {
      queryId,
      query_id: queryId,
    });
  },

  // ─── Routines & Triggers ───────────────────────────────────────────────────

  async listRoutines(
    database: string,
    routineType?: string,
  ): Promise<RoutineMetadata[]> {
    return await safeInvoke<RoutineMetadata[]>("list_routines", {
      database,
      routineType,
    });
  },

  async getRoutineDefinition(
    database: string,
    routineName: string,
    routineType: string,
  ): Promise<RoutineDetail> {
    return await safeInvoke<RoutineDetail>("get_routine_definition", {
      database,
      name: routineName,
      routineName,
      routine_name: routineName,
      routineType,
      routine_type: routineType,
    });
  },

  async listTriggers(database: string, table?: string): Promise<TriggerMetadata[]> {
    return await safeInvoke<TriggerMetadata[]>("list_triggers", {
      database,
      table,
    });
  },

  /** `table` tells apart PostgreSQL triggers that share a name on different tables. */
  async getTriggerDefinition(
    database: string,
    triggerName: string,
    table?: string,
  ): Promise<TriggerDetail> {
    return await safeInvoke<TriggerDetail>("get_trigger_definition", {
      database,
      name: triggerName,
      triggerName,
      trigger_name: triggerName,
      table: table || null,
    });
  },

  async dropRoutine(
    database: string,
    routineName: string,
    routineType: string,
  ): Promise<void> {
    await safeInvoke<void>("drop_routine", {
      database,
      name: routineName,
      routineName,
      routine_name: routineName,
      routineType,
      routine_type: routineType,
    });
  },

  async dropTrigger(database: string, triggerName: string, table?: string): Promise<void> {
    await safeInvoke<void>("drop_trigger", {
      database,
      name: triggerName,
      triggerName,
      trigger_name: triggerName,
      table: table || null,
    });
  },

  async saveRoutine(
    database: string,
    oldName: string | null,
    routineType: string,
    ddl: string,
  ): Promise<void> {
    await safeInvoke<void>("save_routine", {
      database,
      oldName,
      old_name: oldName,
      routineType,
      routine_type: routineType,
      ddl,
    });
  },

  async saveTrigger(
    database: string,
    oldName: string | null,
    ddl: string,
    oldTable?: string | null,
  ): Promise<void> {
    await safeInvoke<void>("save_trigger", {
      database,
      oldName,
      old_name: oldName,
      oldTable: oldTable || null,
      ddl,
    });
  },

  async executeRoutine(
    database: string,
    routineName: string,
    routineType: string,
    params: any[] | Record<string, any>,
  ): Promise<QueryExecutionResult> {
    let paramsList: any[] = [];
    if (Array.isArray(params)) {
      paramsList = params;
    } else if (params && typeof params === "object") {
      paramsList = Object.values(params);
    }
    return await safeInvoke<QueryExecutionResult>("execute_routine", {
      database,
      name: routineName,
      routineName,
      routine_name: routineName,
      routineType,
      routine_type: routineType,
      params: paramsList,
    });
  },

  // ─── Secure Credential Vault (P0.1, P0.2) ──────────────────────────────────

  async saveCredential(id: string, secret: string): Promise<void> {
    await safeInvoke<void>("save_credential", { id, secret });
  },

  async getCredential(id: string): Promise<boolean> {
    return await safeInvoke<boolean>("get_credential", { id });
  },

  async hasCredential(id: string): Promise<boolean> {
    return await safeInvoke<boolean>("has_credential", { id });
  },

  /** Where the vault master key is stored; `file_fallback` means no OS keychain was available. */
  async getVaultStatus(): Promise<VaultKeyStorage> {
    return await safeInvoke<VaultKeyStorage>("get_vault_status");
  },

  async deleteCredential(id: string): Promise<void> {
    await safeInvoke<void>("delete_credential", { id });
  },

  // ─── Excel engine ─────────────────────────────────────────────────────────

  async pickExcelFile(dialogTitle?: string): Promise<string | null> {
    return await safeInvoke<string | null>("pick_excel_file", {
      dialogTitle,
      dialog_title: dialogTitle,
      title: dialogTitle,
    });
  },

  async saveExcelDialog(defaultFilename?: string): Promise<string | null> {
    return await safeInvoke<string | null>("save_excel_dialog", {
      defaultName: defaultFilename,
      default_name: defaultFilename,
      defaultFilename,
      default_filename: defaultFilename,
    });
  },

  // The preview size is fixed by the backend (#66: `maxPreviewRows` was silently ignored).
  async previewExcelFile(filePath: string, sheetName?: string): Promise<ExcelPreviewData> {
    return await safeInvoke<ExcelPreviewData>("preview_excel_file", {
      filePath,
      file_path: filePath,
      sheetName,
      sheet_name: sheetName,
    });
  },

  async importExcelFile(
    req: ImportRequest,
    onProgress?: (event: ImportProgressEvent) => void,
  ): Promise<ImportSummary> {
    const channel = new Channel<ImportProgressEvent>();
    channel.onmessage = onProgress ?? (() => {});
    return await safeInvoke<ImportSummary>("import_excel_file", {
      req,
      onProgress: channel,
    });
  },

  async exportExcelFile(
    req: ExportRequest,
    onProgress?: (event: ExportProgressEvent) => void,
  ): Promise<ExportSummary> {
    const channel = new Channel<ExportProgressEvent>();
    channel.onmessage = onProgress ?? (() => {});
    return await safeInvoke<ExportSummary>("export_excel_file", {
      req,
      onProgress: channel,
    });
  },

  async exportDataset(
    columns: string[],
    rows: any[][],
    filePath: string,
  ): Promise<ExportSummary> {
    return await safeInvoke<ExportSummary>("export_dataset_file", {
      columns,
      rows,
      filePath,
      file_path: filePath,
    });
  },

  // ─── Data profile, charts of a table and Python notebooks ─────────────────

  async profileTable(
    request: { operationId: string; database: string; table: string; full: boolean },
    onProgress?: (event: { rows: number }) => void,
  ): Promise<DataProfile> {
    const channel = new Channel<{ rows: number }>();
    channel.onmessage = onProgress ?? (() => {});
    return await safeInvoke<DataProfile>("profile_table", { request, onProgress: channel });
  },

  // ─── Local analysis ───────────────────────────────────────────────────────

  async localAnalysisState(): Promise<AnalysisState> {
    return await safeInvoke<AnalysisState>("local_analysis_state");
  },

  async pickAnalysisFiles(): Promise<string[]> {
    return await safeInvoke<string[]>("pick_analysis_files_dialog");
  },

  async addAnalysisFiles(paths: string[], asText = false): Promise<AnalysisState> {
    return await safeInvoke<AnalysisState>("local_analysis_add_files", { paths, asText });
  },

  async importToAnalysis(
    request: AnalysisImport,
    onProgress: (rows: number) => void,
  ): Promise<{ name: string; state: AnalysisState }> {
    const channel = new Channel<{ rows: number }>();
    channel.onmessage = ({ rows }) => onProgress(rows);
    return await safeInvoke("local_analysis_import", { request, onProgress: channel });
  },

  async refreshAnalysisSource(
    name: string,
    onProgress: (rows: number) => void,
  ): Promise<{ name: string; state: AnalysisState }> {
    const channel = new Channel<{ rows: number }>();
    channel.onmessage = ({ rows }) => onProgress(rows);
    return await safeInvoke("local_analysis_refresh", { name, onProgress: channel });
  },

  async refreshAnalysisFile(name: string, path: string): Promise<AnalysisState> {
    return await safeInvoke<AnalysisState>("local_analysis_refresh_file", { name, path });
  },

  async canReadAnalysisFile(path: string): Promise<boolean> {
    return await safeInvoke<boolean>("local_analysis_can_read", { path });
  },

  async removeAnalysisSource(name: string): Promise<AnalysisState> {
    return await safeInvoke<AnalysisState>("local_analysis_remove", { name });
  },

  async queryAnalysis(sql: string): Promise<QueryExecutionResult> {
    return await safeInvoke<QueryExecutionResult>("local_analysis_query", { sql });
  },

  async cancelAnalysis(): Promise<void> {
    await safeInvoke<void>("local_analysis_cancel");
  },

  async saveAnalysisDialog(defaultName: string): Promise<string | null> {
    return await safeInvoke<string | null>("save_analysis_dialog", { defaultName });
  },

  async saveAnalysis(path: string): Promise<AnalysisState> {
    return await safeInvoke<AnalysisState>("local_analysis_save", { path });
  },

  async openAnalysisDialog(): Promise<string | null> {
    return await safeInvoke<string | null>("open_analysis_dialog");
  },

  async openAnalysis(path: string): Promise<AnalysisState> {
    return await safeInvoke<AnalysisState>("local_analysis_open", { path });
  },

  async closeAnalysis(): Promise<AnalysisState> {
    return await safeInvoke<AnalysisState>("local_analysis_close");
  },

  async saveAnalysisExportDialog(defaultName: string): Promise<string | null> {
    return await safeInvoke<string | null>("save_analysis_export_dialog", { defaultName });
  },

  async exportAnalysis(sql: string, path: string): Promise<{ path: string; rows: number }> {
    return await safeInvoke("local_analysis_export", { sql, path });
  },

  async profileRows(columns: string[], rows: unknown[][]): Promise<DataProfile> {
    return await safeInvoke<DataProfile>("profile_rows", { columns, rows });
  },

  async sampleChartRows(request: {
    operationId: string;
    database: string;
    table: string;
    columns: string[];
  }): Promise<ChartRows> {
    return await safeInvoke<ChartRows>("sample_chart_rows", { request });
  },

  /** Totals per day of a whole table, added up by the server. */
  async tableTimeline(request: {
    operationId: string;
    database: string;
    table: string;
    dateColumn: string;
    valueColumn?: string;
  }): Promise<Timeline> {
    return await safeInvoke<Timeline>("table_timeline", { request });
  },

  /** Groups of a pivot table; `cancelQuery` with the same id stops it. */
  async tablePivot(request: {
    operationId: string;
    database: string;
    table: string;
    fields: PivotField[];
    measures: string[];
  }): Promise<PivotData> {
    return await safeInvoke<PivotData>("table_pivot", { request });
  },

  async copyChartImage(pngBase64: string): Promise<void> {
    await safeInvoke<void>("copy_chart_image", { pngBase64 });
  },

  /** Asks where to save the image; null when cancelled. */
  async saveChartImage(pngBase64: string, fileName: string): Promise<string | null> {
    return await safeInvoke<string | null>("save_chart_image", { pngBase64, fileName });
  },

  async cancelProfile(operationId: string): Promise<boolean> {
    return await safeInvoke<boolean>("cancel_profile", { operationId });
  },

  async previewNotebook(request: NotebookRequest): Promise<NotebookPreview> {
    return await safeInvoke<NotebookPreview>("preview_notebook", { request });
  },

  async pickNotebookFolder(): Promise<string | null> {
    return await safeInvoke<string | null>("pick_notebook_folder");
  },

  async createNotebook(
    request: NotebookRequest,
    folder: string,
    onProgress?: (event: ExportProgressEvent) => void,
  ): Promise<NotebookSummary> {
    const channel = new Channel<ExportProgressEvent>();
    channel.onmessage = onProgress ?? (() => {});
    return await safeInvoke<NotebookSummary>("create_notebook", { request, folder, onProgress: channel });
  },

  // ─── Index management ─────────────────────────────────────────────────────

  async listIndexes(database: string, table: string): Promise<IndexMetadata[]> {
    return await safeInvoke<IndexMetadata[]>("list_indexes", { database, table });
  },

  async createIndex(req: CreateIndexRequest): Promise<void> {
    await safeInvoke<void>("create_index", { req });
  },

  async dropIndex(
    database: string,
    table: string,
    indexName: string,
  ): Promise<void> {
    await safeInvoke<void>("drop_index", { database, table, indexName });
  },

  // ─── Safe Mode Analysis ───────────────────────────────────────────────────

  async checkSqlSafety(sql: string): Promise<SqlSafetyAnalysis> {
    return await safeInvoke<SqlSafetyAnalysis>("check_sql_safety", { sql });
  },

  // ─── Phase 1: Database Dashboard & Health ──────────────────────────────────

  async getDatabaseDashboard(database: string): Promise<DatabaseDashboardInfo> {
    return await safeInvoke<DatabaseDashboardInfo>("get_database_dashboard", { database });
  },

  async getLiveEngineMetrics(): Promise<LiveEngineMetrics> {
    return await safeInvoke<LiveEngineMetrics>("get_live_engine_metrics");
  },

  async getHealthReport(database: string): Promise<HealthReport> {
    return await safeInvoke<HealthReport>("get_health_report", { database });
  },

  // ─── Phase 2: Slow Query & EXPLAIN Analysis ────────────────────────────────

  async analyzeSlowQuery(
    sql: string,
    database?: string,
  ): Promise<SlowQueryAnalysis> {
    return await safeInvoke<SlowQueryAnalysis>("analyze_slow_query", {
      sql,
      database,
    });
  },

  // ─── Phase 3: Index Advisor ────────────────────────────────────────────────

  async analyzeDatabaseIndexes(database: string): Promise<IndexAdvisorReport> {
    return await safeInvoke<IndexAdvisorReport>("analyze_database_indexes", { database });
  },

  async analyzeTableIndexes(database: string, table: string): Promise<IndexAdvisorReport> {
    return await safeInvoke<IndexAdvisorReport>("analyze_table_indexes", { database, table });
  },

  // ─── Phase 4, 5, 6: Schema Diff & Migrations ───────────────────────────────

  async compareSchemas(
    sourceDatabase: string,
    targetDatabase: string,
  ): Promise<SchemaDiffResult> {
    return await safeInvoke<SchemaDiffResult>("compare_schemas", {
      sourceDatabase,
      source_database: sourceDatabase,
      targetDatabase,
      target_database: targetDatabase,
    });
  },

  async compareCrossConnectionSchemas(
    sourceConfig: ConnectionConfig,
    sourceDatabase: string,
    targetConfig: ConnectionConfig,
    targetDatabase: string,
  ): Promise<SchemaDiffResult> {
    return await safeInvoke<SchemaDiffResult>("compare_cross_connection_schemas", {
      sourceConfig,
      source_config: sourceConfig,
      sourceDatabase,
      source_database: sourceDatabase,
      targetConfig,
      target_config: targetConfig,
      targetDatabase,
      target_database: targetDatabase,
    });
  },

  async generateMigrationPlan(diff: SchemaDiffResult): Promise<MigrationPlan> {
    return await safeInvoke<MigrationPlan>("generate_migration_plan", { diff });
  },

  // ─── Phase 7: Table Inspector, Operations & Assistant ──────────────────────

  async getTableInspectorDetails(
    database: string,
    table: string,
  ): Promise<TableInspectorDetails> {
    return await safeInvoke<TableInspectorDetails>("get_table_inspector_details", {
      database,
      table,
    });
  },

  async executeTableOperation(
    database: string,
    table: string,
    operation: "ANALYZE" | "OPTIMIZE" | "CHECK" | "REPAIR" | "CHECKSUM" | "VACUUM" | "REINDEX",
  ): Promise<TableOperationResult> {
    return await safeInvoke<TableOperationResult>("execute_table_operation", {
      database,
      table,
      operation,
    });
  },

  async executeMaintenanceFlush(flushType: "TABLES" | "PRIVILEGES" | "STATUS"): Promise<string> {
    return await safeInvoke<string>("execute_maintenance_flush", {
      flushType,
      flush_type: flushType,
    });
  },

  async executeKillProcess(
    processId: number,
    killType: "QUERY" | "CONNECTION",
  ): Promise<string> {
    return await safeInvoke<string>("execute_kill_process", {
      processId,
      process_id: processId,
      killType,
      kill_type: killType,
    });
  },

  async diagnoseQueryWithMetadata(
    sql: string,
    database?: string,
  ): Promise<SqlAssistantDiagnosis> {
    return await safeInvoke<SqlAssistantDiagnosis>("diagnose_query_with_metadata", {
      sql,
      database,
    });
  },

  async buildSanitizedAiContext(
    database: string,
    tables: string[],
    query?: string,
    errorMessage?: string,
    includeIndexes: boolean = true,
  ): Promise<AiDatabaseContext> {
    return await safeInvoke<AiDatabaseContext>("build_sanitized_ai_context", {
      database,
      tables,
      query,
      errorMessage,
      error_message: errorMessage,
      includeIndexes,
      include_indexes: includeIndexes,
    });
  },

  async getServerSlowQueries(database?: string): Promise<ServerSlowQueriesReport> {
    return await safeInvoke<ServerSlowQueriesReport>("get_server_slow_queries", {
      database,
    });
  },

  async getDatabaseTablesOverview(database: string): Promise<DatabaseTablesOverview> {
    return await safeInvoke<DatabaseTablesOverview>("get_database_tables_overview", {
      database,
    });
  },

  async getMaskingPresets(): Promise<MaskingPreset[]> {
    return await safeInvoke<MaskingPreset[]>("get_masking_presets");
  },

  /** SQL dump with personal data masked; the backend refuses it without rules. */
  async exportMaskedDump(req: SqlDumpRequest): Promise<SqlDumpSummary> {
    return await safeInvoke<SqlDumpSummary>("export_masked_dump", { req });
  },

  async exportSqlDump(req: SqlDumpRequest): Promise<SqlDumpSummary> {
    return await safeInvoke<SqlDumpSummary>("export_sql_dump", {
      req,
      request: req,
    });
  },

  // Always backs up the active session (#66: `connectionId` was silently ignored).
  async executeDirectoryBackup(options: DirectoryBackupOptions): Promise<DirectoryBackupSummary> {
    return await safeInvoke<DirectoryBackupSummary>("execute_directory_backup", { options });
  },

  async verifyDirectoryBackup(backupDir: string): Promise<DirectoryBackupVerificationResult> {
    return await safeInvoke<DirectoryBackupVerificationResult>("verify_directory_backup", {
      backupDir,
      backup_dir: backupDir,
    });
  },

  async executeDirectoryRestore(req: DirectoryRestoreRequest): Promise<DirectoryRestoreSummary> {
    return await safeInvoke<DirectoryRestoreSummary>("execute_directory_restore", {
      req,
      request: req,
    });
  },

  async getBackupProfiles(): Promise<BackupProfile[]> {
    return await safeInvoke<BackupProfile[]>("get_backup_profiles");
  },

  async saveBackupProfile(profile: BackupProfile): Promise<void> {
    await safeInvoke<void>("save_backup_profile", { profile });
  },

  async deleteBackupProfile(id: string): Promise<void> {
    await safeInvoke<void>("delete_backup_profile", { id });
  },

  async getBackupHistory(limit?: number): Promise<BackupExecutionRecord[]> {
    return await safeInvoke<BackupExecutionRecord[]>("get_backup_history", { limit });
  },

  async clearBackupHistory(): Promise<void> {
    await safeInvoke<void>("clear_backup_history");
  },

  async runBackupProfile(id: string): Promise<BackupExecutionRecord> {
    return await safeInvoke<BackupExecutionRecord>("run_backup_profile", { id });
  },

  async enforceProfileRetention(id: string): Promise<RetentionResult> {
    return await safeInvoke<RetentionResult>("enforce_profile_retention", { id });
  },

  async checkBinlogRequirements(): Promise<BinlogRequirements> {
    return await safeInvoke<BinlogRequirements>("check_binlog_requirements");
  },

  async verifyBinlogChain(baseBackupDir: string): Promise<BinlogChainCheck> {
    return await safeInvoke<BinlogChainCheck>("verify_binlog_chain", {
      baseBackupDir,
      base_backup_dir: baseBackupDir,
    });
  },

  async executeBinlogBackup(options: BinlogBackupOptions): Promise<BinlogBackupSummary> {
    return await safeInvoke<BinlogBackupSummary>("execute_binlog_backup", { options });
  },

  async executePointInTimeRestore(request: PointInTimeRestoreRequest): Promise<PointInTimeRestoreSummary> {
    return await safeInvoke<PointInTimeRestoreSummary>("execute_point_in_time_restore", { request });
  },

  async pickBackupDirectoryDialog(defaultPath?: string): Promise<string | null> {
    return await safeInvoke<string | null>("pick_backup_directory_dialog", {
      defaultPath,
      default_path: defaultPath,
    });
  },

  async saveSqlDialog(defaultName?: string): Promise<string | null> {
    return await safeInvoke<string | null>("save_sql_dialog", {
      defaultName,
      default_name: defaultName,
    });
  },

  /** Native dialog to pick an existing database file. */
  async openDatabaseFileDialog(engine: DbEngine): Promise<string | null> {
    return await safeInvoke<string | null>("open_database_file_dialog", { engine });
  },

  /** Native dialog to choose where a new, empty database file is created. */
  async createDatabaseFileDialog(engine: DbEngine): Promise<string | null> {
    return await safeInvoke<string | null>("create_database_file_dialog", { engine });
  },

  /** Creates (or reuses) the optional demo SQLite database; returns its path. */
  async createDemoDatabase(): Promise<string> {
    return await safeInvoke<string>("create_demo_database");
  },

  /** Native dialog to choose where a copy of the database file is saved. */
  async saveFileBackupDialog(engine: DbEngine, defaultFilename?: string): Promise<string | null> {
    return await safeInvoke<string | null>("save_file_backup_dialog", {
      engine,
      defaultFilename,
      default_filename: defaultFilename,
    });
  },

  /** Copies the open SQLite or DuckDB database to another file. */
  async backupDatabaseFile(filePath: string): Promise<void> {
    return await safeInvoke<void>("backup_database_file", {
      filePath,
      file_path: filePath,
    });
  },

  /** Locates gbak (or validates `gbakPath`) for Firebird backups. */
  async firebirdGbakStatus(gbakPath?: string | null): Promise<GbakStatus> {
    return await safeInvoke<GbakStatus>("firebird_gbak_status", { gbakPath: gbakPath || null });
  },

  /** Runs `gbak -b` against the active Firebird connection. */
  async firebirdGbakBackup(request: GbakBackupRequest): Promise<GbakRunResult> {
    return await safeInvoke<GbakRunResult>("firebird_gbak_backup", { request });
  },

  /** Runs `gbak -c` / `-rep` into a database of the connected Firebird server. */
  async firebirdGbakRestore(request: GbakRestoreRequest): Promise<GbakRunResult> {
    return await safeInvoke<GbakRunResult>("firebird_gbak_restore", { request });
  },

  async cancelFirebirdGbak(operationId: string): Promise<boolean> {
    return await safeInvoke<boolean>("cancel_firebird_gbak", { operationId });
  },

  async saveFirebirdBackupDialog(defaultFilename?: string): Promise<string | null> {
    return await safeInvoke<string | null>("save_firebird_backup_dialog", {
      defaultFilename,
    });
  },

  async openFirebirdBackupDialog(): Promise<string | null> {
    return await safeInvoke<string | null>("open_firebird_backup_dialog");
  },

  async pickGbakExecutableDialog(): Promise<string | null> {
    return await safeInvoke<string | null>("pick_gbak_executable_dialog");
  },

  async openSqlDialog(): Promise<string | null> {
    return await safeInvoke<string | null>("open_sql_dialog");
  },

  async executeSqlRestore(req: SqlRestoreRequest): Promise<SqlRestoreSummary> {
    return await safeInvoke<SqlRestoreSummary>("execute_sql_restore", {
      req,
      request: req,
    });
  },

  async executeTransaction(
    database: string,
    statements: string[],
    options?: { safeMode?: boolean; confirmationToken?: string },
  ): Promise<number> {
    return await safeInvoke<number>("execute_transaction", {
      database,
      statements,
      safeMode: options?.safeMode,
      confirmationToken: options?.confirmationToken,
    });
  },

  /** Runs a UI-confirmed transaction batch (e.g. staged DataGrid changes) with a single-use Safe Mode token. */
  async executeConfirmedTransaction(database: string, statements: string[]): Promise<number> {
    const combinedSql = statements.join("\n");
    const confirmationToken = await dbService.confirmSqlExecution(combinedSql);
    return await dbService.executeTransaction(database, statements, { confirmationToken });
  },

  async planTestData(database: string, table: string): Promise<TestDataPlan> {
    return await safeInvoke<TestDataPlan>("plan_test_data", { database, table });
  },

  async generateTestData(request: TestDataRequest): Promise<TestDataSummary> {
    return await safeInvoke<TestDataSummary>("generate_test_data", { request });
  },

  async compareTableData(request: DataCompareRequest): Promise<DataCompareResult> {
    return await safeInvoke<DataCompareResult>("compare_table_data", { request });
  },

  async inspectTransferDatabases(
    connection?: ConnectionConfig | null,
  ): Promise<TransferDatabaseCatalog> {
    return await safeInvoke<TransferDatabaseCatalog>("inspect_transfer_databases", {
      connection: connection ?? null,
    });
  },

  async inspectTransferObjects(
    connection: ConnectionConfig | null | undefined,
    database: string,
  ): Promise<TransferObjectsCatalog> {
    return await safeInvoke<TransferObjectsCatalog>("inspect_transfer_objects", {
      connection: connection ?? null,
      database,
    });
  },

  async previewTransferPlan(request: TransferRequest): Promise<TransferPreview> {
    return await safeInvoke<TransferPreview>("preview_transfer_plan", { request });
  },

  async executeDataTransfer(request: TransferRequest): Promise<TransferResult> {
    return await safeInvoke<TransferResult>("execute_data_transfer", { request });
  },

  async getErSchema(database: string): Promise<ErSchema> {
    return await safeInvoke<ErSchema>("get_er_schema", { database });
  },

  /** Columns of one table in the designer's model (plain defaults, ON UPDATE, generated). */
  async getDesignColumns(database: string, table: string): Promise<DesignColumn[]> {
    return await safeInvoke<DesignColumn[]>("get_design_columns", { database, table });
  },

  /** MariaDB/MySQL column change: statements and data-loss warnings to review. */
  async planMysqlColumnChange(req: MySqlColumnChangeRequest): Promise<ColumnChangePlan> {
    return await safeInvoke<ColumnChangePlan>("plan_mysql_column_change", { req });
  },

  /** Plans again on the server and applies; dropped foreign keys are restored on failure. */
  async applyMysqlColumnChange(req: MySqlColumnChangeRequest): Promise<void> {
    await safeInvoke<void>("apply_mysql_column_change", { req });
  },

  async getDesignSchema(database: string): Promise<DesignedSchema> {
    return await safeInvoke<DesignedSchema>("get_design_schema", { database });
  },

  async generateSchemaMigration(database: string, desired: DesignedSchema): Promise<SchemaMigration> {
    return await safeInvoke<SchemaMigration>("generate_schema_migration", { database, desired });
  },

  /**
   * Applies the migration for `desired` after the user reviewed `reviewedUpSql`.
   * The backend recomputes it and refuses to run if the SQL is no longer the reviewed one.
   */
  async applySchemaMigration(
    database: string,
    desired: DesignedSchema,
    reviewedUpSql: string,
  ): Promise<ScriptExecutionResult> {
    const confirmationToken = await dbService.confirmSqlExecution(reviewedUpSql);
    return await safeInvoke<ScriptExecutionResult>("apply_schema_migration", {
      database,
      desired,
      confirmationToken,
    });
  },

  async getReferencingForeignKeys(database: string, table: string): Promise<ErRelation[]> {
    return await safeInvoke<ErRelation[]>("get_referencing_foreign_keys", { database, table });
  },

  async getTableForeignKeys(database: string, table: string): Promise<ForeignKeyMetadata[]> {
    return await safeInvoke<ForeignKeyMetadata[]>("get_table_foreign_keys", {
      database,
      table,
    });
  },

  async previewAffectedRows(database: string, query: string): Promise<number | null> {
    return await safeInvoke<number | null>("preview_affected_rows", {
      database,
      query,
    });
  },

  async cancelExcelOperation(): Promise<boolean> {
    return await safeInvoke<boolean>("cancel_excel_operation");
  },

  async pingDatabase(): Promise<number> {
    return await safeInvoke<number>("ping_database");
  },

  // ─── MariaDB Modern Capabilities & Diagnostics ─────────────────────────────

  async getServerCapabilities(): Promise<ServerCapabilities> {
    return await safeInvoke<ServerCapabilities>("get_server_capabilities");
  },

  async executeAnalyzeFormatJson(
    sql: string,
    database?: string,
    allowExecution: boolean = false
  ): Promise<AnalyzeExecutionResult> {
    return await safeInvoke<AnalyzeExecutionResult>("execute_analyze_format_json", {
      sql,
      database: database || null,
      allowExecution,
      allow_execution: allowExecution,
    });
  },

  async listEvents(database: string): Promise<EventMetadata[]> {
    return await safeInvoke<EventMetadata[]>("list_events", { database });
  },

  async getEventDefinition(database: string, eventName: string): Promise<EventDetail> {
    return await safeInvoke<EventDetail>("get_event_definition", {
      database,
      eventName,
      event_name: eventName,
    });
  },

  async toggleEvent(database: string, eventName: string, enable: boolean): Promise<void> {
    await safeInvoke<void>("toggle_event", {
      database,
      eventName,
      event_name: eventName,
      enable,
    });
  },

  async dropEvent(database: string, eventName: string): Promise<void> {
    await safeInvoke<void>("drop_event", {
      database,
      eventName,
      event_name: eventName,
    });
  },

  async listSequences(database: string): Promise<SequenceMetadata[]> {
    return await safeInvoke<SequenceMetadata[]>("list_sequences", { database });
  },

  async getSequenceDefinition(database: string, sequenceName: string): Promise<SequenceDetail> {
    return await safeInvoke<SequenceDetail>("get_sequence_definition", {
      database,
      sequenceName,
      sequence_name: sequenceName,
    });
  },

  async dropSequence(database: string, sequenceName: string): Promise<void> {
    await safeInvoke<void>("drop_sequence", {
      database,
      sequenceName,
      sequence_name: sequenceName,
    });
  },

  async getTablePartitions(database: string, table: string): Promise<TablePartitioningInfo> {
    return await safeInvoke<TablePartitioningInfo>("get_table_partitions", {
      database,
      table,
    });
  },

  async inspectSystemVersioning(database: string, table: string): Promise<SystemVersionedTableInfo> {
    return await safeInvoke<SystemVersionedTableInfo>("inspect_system_versioning", {
      database,
      table,
    });
  },

  async listDatabaseUsers(): Promise<DatabaseUserMetadata[]> {
    return await safeInvoke<DatabaseUserMetadata[]>("list_database_users");
  },

  async getUserGrants(user: string, host: string): Promise<UserPrivilegeInfo> {
    return await safeInvoke<UserPrivilegeInfo>("get_user_grants", { user, host });
  },

  async getUserPermissions(user: string, host: string): Promise<UserPermissions> {
    return await safeInvoke<UserPermissions>("get_user_permissions", { user, host });
  },

  /** Statements that would apply `request`; passwords come back masked. */
  async planUserChanges(request: UserChangeRequest): Promise<string[]> {
    return await safeInvoke<string[]>("plan_user_changes", { request });
  },

  /**
   * Applies `request` after the user reviewed `reviewedSql` (the joined plan).
   * The backend recomputes the plan and refuses if it no longer matches.
   */
  async saveUserPermissions(request: UserChangeRequest, reviewedSql: string): Promise<ScriptExecutionResult> {
    const confirmationToken = await dbService.confirmSqlExecution(reviewedSql);
    const command = request.create ? "create_user" : "save_user_permissions";
    return await safeInvoke<ScriptExecutionResult>(command, { request, confirmationToken });
  },

  async deleteUser(user: string, host: string, reviewedSql: string): Promise<void> {
    const confirmationToken = await dbService.confirmSqlExecution(reviewedSql);
    await safeInvoke<void>("delete_user", { user, host, confirmationToken });
  },

  async getActiveLocksAndTransactions(): Promise<LocksAndTransactionsReport> {
    return await safeInvoke<LocksAndTransactionsReport>("get_active_locks_and_transactions");
  },

  async killServerThread(threadId: number, mode: KillThreadMode): Promise<void> {
    // Imported on demand: the capabilities store itself imports this service.
    const { useCapabilitiesStore } = await import("../stores/capabilitiesStore");
    const sql = killThreadSql(useCapabilitiesStore.getState().engine, threadId, mode);
    const confirmationToken = await dbService.confirmSqlExecution(sql);
    await safeInvoke<void>("kill_server_thread", { threadId, mode, confirmationToken });
  },
};



