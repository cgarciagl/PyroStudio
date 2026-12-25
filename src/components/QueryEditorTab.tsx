import React, { useState, useCallback, useMemo, useEffect, useLayoutEffect, useReducer, useRef } from "react";
import { tabTitle } from "../utils/tabTitle";
import { useTranslation } from "react-i18next";
import { formatExportProgress } from "../utils/exportProgress";
import { listen } from "@tauri-apps/api/event";
import type { ScriptProgress } from "../types/database";
import { FirstTimeHint } from "./ui/FirstTimeHint";
import CodeMirror, { type EditorView } from "@uiw/react-codemirror";
import { sql } from "@codemirror/lang-sql";
import { useSqlDialect } from "../services/sqlDialect";
import { snippet, snippetCompletion, type CompletionContext } from "@codemirror/autocomplete";
import { SqlCompletionIndex } from "../services/sqlCompletionIndex";
import { INSERT_SNIPPET_EVENT, useSnippets, type SqlSnippet } from "../services/snippetsStorage";
import { useSchemaStore } from "../stores/schemaStore";
import { analyzeCrossDatabase } from "../utils/crossDatabase";
import {
  extractSqlStatements,
  isDdlQuery,
  resolveExecutionTarget,
  type ExecutionTargetMode,
} from "../services/sqlStatementExtractor";
import { DataGridCanvas } from "./DataGridCanvas";
import {
  CheckCircle2,
  AlertCircle,
  Database,
  Loader2,
  Activity,
  FileSearch,
  FileSpreadsheet,
  Shield,
  ShieldAlert,
  History,
  Star,
  Sparkles,
  Eye,
  Save,
  PanelBottom,
  PanelRight,
  GitCommitHorizontal,
  NotebookPen,
} from "lucide-react";
import { isClientTimeoutError, isTunnelTimeoutError, liveTunnelConfig, switchLiveTransport } from "./connectionTransport";
import { ManualTxBar } from "./ManualTxBar";
import { ghostBtn, tabClass } from "./ui/styles";
import { activeSavedConnectionId, connectionEngine } from "../types/database";
import { uiLocale } from "../i18n/format";

const ResultChart = React.lazy(() => import("./charts/ResultChart"));
const PythonNotebookModal = React.lazy(() => import("./explore/PythonNotebookModal").then(m => ({ default: m.PythonNotebookModal })));

import { ResultPivotView } from "./explore/ResultPivotView";
import { ResultProfileView } from "./explore/ResultProfileView";
import type { NotebookOrigin } from "./explore/PythonNotebookModal";
import { inferColumns, type ExploreSelection } from "../utils/exploreChart";
import { suggestRulesForResult } from "../utils/maskingInference";
import { dbService } from "../services/tauriDb";
import { explainCache } from "../services/explainCache";
import { queryHistoryStorage } from "../services/queryHistoryStorage";
import { diagnoseSqlError } from "../services/sqlDiagnostics";
import { explainSqlError } from "../services/sqlErrorInsight";
import { usePreferenceStore } from "../stores/preferenceStore";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { useConnectionStore } from "../stores/connectionStore";
import { useLocalAnalysisStore } from "../stores/localAnalysisStore";
import { useUIStore } from "../stores/uiStore";
import { useEnvVariablesStore } from "../stores/envVariablesStore";
import { applyEnvVariables } from "../utils/envVariables";
import { useStagedChangesStore } from "../stores/stagedChangesStore";
import type {
  QueryExecutionResult,
  ScriptStatementResult,
  SqlSafetyAnalysis,
  SlowQueryAnalysis,
  AnalyzeExecutionResult,
} from "../types/database";
import { isQueryStatement } from "../utils/queryStatement";
import { QueryPlanViewer } from "./QueryPlanViewer";
import { isDuckDbPlan } from "../utils/explainTreeParser";
import { SafeExecutionModal } from "./SafeExecutionModal";
import { QueryHistoryModal } from "./QueryHistoryModal";
import { FavoritesModal } from "./FavoritesModal";
import { SqlCopilotDrawer, type CopilotActionType } from "./SqlCopilotDrawer";
import { RightDock } from "./ui/RightDock";
import { SqlFormatButton } from "./SqlFormatButton";
import { formatSql } from "../services/sqlFormat";
import { SqlVariablesModal, extractSqlVariables } from "./SqlVariablesModal";
import { uid } from "../utils/uid";
import { errorText } from "../utils/errors";
import { buildQueryExportDefaultName, isGenericQueryTabTitle } from "../utils/exportFilename";
import type { ExportProgressEvent } from "../types/database";
import { useManualTransaction } from "./queryEditor/useManualTransaction";
import { useEditorLayout } from "./queryEditor/useEditorLayout";
import { extractTargetTableAndDb } from "./queryEditor/sqlTarget";
import { RunButton } from "./queryEditor/RunButton";
import { ExecutionStatus } from "./queryEditor/ExecutionStatus";
import { EditTargetBar } from "./queryEditor/EditTargetBar";
import { ScriptMessagesPanel } from "./queryEditor/ScriptMessagesPanel";
import { SqlErrorPanel } from "./queryEditor/SqlErrorPanel";
import { EmptyResults } from "./queryEditor/EmptyResults";
import { useElapsedTimer } from "./queryEditor/useElapsedTimer";
import { useSavedQueryLink } from "./queryEditor/useSavedQueryLink";
import {
  executionReducer,
  initialExecutionView,
  summarizeScript,
  type ResultsSubTab,
} from "./queryEditor/executionReducer";
import { useEditorPreferences } from "./queryEditor/useEditorPreferences";
import { editorZoomExtension } from "./queryEditor/editorZoom";
import { useEditableTarget } from "./queryEditor/useEditableTarget";

/** Engines whose actual plan runs in a transaction that is always rolled back. */
const ROLLED_BACK_ANALYZE_ENGINES = new Set(["postgres", "oracle", "sqlserver", "duckdb"]);


interface QueryEditorTabProps {
  /** Tab id, used to link the tab to the saved query after Ctrl+S. */
  tabId?: string;
  /** When set, Ctrl+S updates this saved query directly. */
  savedQueryId?: string;
  /** Default folder for a new saved query (tab created inside a query folder). */
  pendingFolder?: string;
  database: string;
  initialQuery?: string;
  onQueryChange?: (newQuery: string) => void;
  /** Cursor offset to restore when the editor is created. */
  initialCursor?: number;
  /** Reports cursor moves (debounced), so the session can restore them. */
  onCursorChange?: (pos: number) => void;
  /** Run the initial query once on mount (tab opened with «Ejecutar en nueva pestaña»). */
  autoRun?: boolean;
}



export const QueryEditorTab: React.FC<QueryEditorTabProps> = ({
  tabId,
  savedQueryId,
  pendingFolder,
  database,
  initialQuery: initialQueryProp,
  onQueryChange,
  initialCursor,
  onCursorChange,
  autoRun,
}) => {
  const { t } = useTranslation(["queryEditor", "explore"]);
  const dialect = useSqlDialect();
  const initialQuery = initialQueryProp ?? dialect.starterQuery;
  const [query, setQuery] = useState(initialQuery);
  const [view, dispatch] = useReducer(executionReducer, initialExecutionView);
  const {
    status: executionState,
    error,
    result,
    resultSql,
    scriptResults,
    activeResultSetIndex,
    activeSubTab,
  } = view;
  const setActiveSubTab = (tab: ResultsSubTab) => dispatch({ type: "setSubTab", tab });
  const { txActiveRef, txStatus, setTxStatus, txBusy, runTxAction, enterManualTx, exitManualTx } = useManualTransaction(tabId);
  const [isCopilotOpen, setIsCopilotOpen] = useState(false);
  const [copilotAction, setCopilotAction] = useState<CopilotActionType>("menu");
  const { elapsedMs, start: startTimer, stop: stopTimer, finish: finishTimer } = useElapsedTimer();
  const [isExplaining, setIsExplaining] = useState(false);
  const [isExporting, setIsExporting] = useState(false);
  const [exportProgress, setExportProgress] = useState<ExportProgressEvent | null>(null);
  const [explainResult, setExplainResult] = useState<QueryExecutionResult | null>(null);
  const [explainAnalysis, setExplainAnalysis] = useState<SlowQueryAnalysis | null>(null);
  const [analyzeResult, setAnalyzeResult] = useState<AnalyzeExecutionResult | null>(null);
  const [isAnalyzing, setIsAnalyzing] = useState(false);
  // MariaDB needs ANALYZE FORMAT=JSON (10.1+); PostgreSQL, Oracle and SQL
  // Server always support it.
  const canAnalyze = useCapabilitiesStore(
    (state) =>
      state.supportsFeature("analyzeExecution") &&
      (ROLLED_BACK_ANALYZE_ENGINES.has(state.capabilities?.engine ?? "") ||
        state.isAvailable("analyze_format_json"))
  );
  const [saveStatus, setSaveStatus] = useState<{
    success?: boolean;
    message?: string;
  } | null>(null);
  const [isVariablesModalOpen, setIsVariablesModalOpen] = useState(false);
  const [pendingVariableSql, setPendingVariableSql] = useState("");
  const [pendingVariables, setPendingVariables] = useState<string[]>([]);

  const { completionSchemas, routines, loadCompletionSchema } = useSchemaStore();
  const dbCompletionSchema = completionSchemas[database];

  useEffect(() => {
    if (database && (!dbCompletionSchema || Object.keys(dbCompletionSchema).length === 0)) {
      loadCompletionSchema(database);
    }
  }, [database, dbCompletionSchema, loadCompletionSchema]);

  const snippets = useSnippets();

  const sqlExtensions = useMemo(() => {
    const schema = dbCompletionSchema || {};
    const snippetItems = snippets.map((s) =>
      snippetCompletion(s.body, {
        label: s.prefix,
        detail: s.name,
        info: s.description,
        type: "text",
        boost: 50,
      }),
    );
    const index = new SqlCompletionIndex();
    index.buildIndex(schema, routines[database] || [], snippetItems);

    return [
      sql({
        dialect: dialect.codeMirror,
        schema,
        defaultSchema: database,
      }),
      dialect.codeMirror.language.data.of({
        autocomplete: (context: CompletionContext) => index.getCompletions(context),
      }),
      editorZoomExtension,
    ];
  }, [dbCompletionSchema, routines, database, dialect, snippets]);

  // Editor & Execution control refs
  const editorViewRef = useRef<EditorView | null>(null);
  const cursorTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  // Snippets inserted from the command palette go to the active query tab only.
  useEffect(() => {
    const onInsert = (event: Event) => {
      const view = editorViewRef.current;
      if (!view || useUIStore.getState().activeTabId !== tabId) return;
      const { body } = (event as CustomEvent<SqlSnippet>).detail;
      const { from, to } = view.state.selection.main;
      snippet(body)(view, null, from, to);
      view.focus();
    };
    window.addEventListener(INSERT_SNIPPET_EVENT, onInsert);
    return () => window.removeEventListener(INSERT_SNIPPET_EVENT, onInsert);
  }, [tabId]);
  const cancelRequestedRef = useRef(false);
  /** The client-side time limit fired for the running query (not a user cancel). */
  const timedOutRef = useRef(false);
  const activeQueryIdRef = useRef<string | null>(null);
  const executionEpochRef = useRef<number>(0);
  const timeoutTimerRef = useRef<number | null>(null);
  /** Restarts the client time limit: it counts per statement, not per script. */
  const armTimeoutRef = useRef<(() => void) | null>(null);
  /** Statements finished of the running script (sent by the backend). */
  const [scriptProgress, setScriptProgress] = useState<ScriptProgress | null>(null);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    listen<ScriptProgress>("script-progress", (event) => {
      if (event.payload.queryId !== activeQueryIdRef.current) return;
      setScriptProgress(event.payload);
      if (event.payload.completed > 0) armTimeoutRef.current?.();
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {
        /* outside Tauri (tests): no progress */
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Execution mode & Timeout
  const [executionMode, setExecutionMode] = useState<ExecutionTargetMode>("all");
  // Per-statement client time limit (persisted preference); 0 = unlimited.
  const timeoutSec = usePreferenceStore((s) => s.queryTimeoutSec);
  const editorPrefs = useEditorPreferences();
  const setTimeoutSec = usePreferenceStore((s) => s.setQueryTimeoutSec);
  /** Last SQL actually sent to the engine, to retry it after switching transport. */
  const lastExecutedSqlRef = useRef<string | null>(null);
  /** Next execution runs without the client-side timeout (retry over a direct connection). */
  const skipTimeoutOnceRef = useRef(false);

  // Safe Mode from store & Connection state
  const { safeModeEnabled, theme, noPrimaryKeyMode } = usePreferenceStore();
  const { connectionStatus } = useConnectionStore();
  const [isSafeModalOpen, setIsSafeModalOpen] = useState(false);
  const [safetyAnalysis, setSafetyAnalysis] = useState<SqlSafetyAnalysis | null>(null);
  // Exact SQL the modal is asking about (may be a selection, not the whole editor)
  const [pendingSafeSql, setPendingSafeSql] = useState<string | null>(null);
  const [estimatedAffectedRows, setEstimatedAffectedRows] = useState<number | null>(null);

  // History & Favorites Modals
  const [isHistoryModalOpen, setIsHistoryModalOpen] = useState(false);
  const [isFavoritesModalOpen, setIsFavoritesModalOpen] = useState(false);

  // The editor has a single right dock: opening one panel closes the others.
  useEffect(() => {
    if (isCopilotOpen) {
      setIsHistoryModalOpen(false);
      setIsFavoritesModalOpen(false);
    }
  }, [isCopilotOpen]);
  useEffect(() => {
    if (isHistoryModalOpen) {
      setIsCopilotOpen(false);
      setIsFavoritesModalOpen(false);
    }
  }, [isHistoryModalOpen]);
  useEffect(() => {
    if (isFavoritesModalOpen) {
      setIsCopilotOpen(false);
      setIsHistoryModalOpen(false);
    }
  }, [isFavoritesModalOpen]);
  const [initialFavToSave, setInitialFavToSave] = useState<string | undefined>(undefined);

  const activeConnectionId = activeSavedConnectionId(connectionStatus.config);

  /** Ctrl+S: update the linked saved query, or ask where to save a new one. */
  const { isDirty, saveCurrentQuery, markSaved } = useSavedQueryLink({
    tabId,
    savedQueryId,
    query,
    initialQuery,
    onSaveAsNew: (sql) => {
      setInitialFavToSave(sql);
      setIsFavoritesModalOpen(true);
    },
    onStatus: (status) => {
      setSaveStatus(status);
      if (status.success) setTimeout(() => setSaveStatus(null), 2500);
    },
  });


  const openCopilot = (action: CopilotActionType) => {
    setCopilotAction(action);
    setIsCopilotOpen(true);
  };

  /** Show one result set of a script (from its tab or from the messages list). */
  const showResultSet = (rs: ScriptStatementResult) => {
    dispatch({ type: "showResultSet", resultSet: rs });
  };

  // Structured SQL diagnostic parsing on error
  const diagnostic = useMemo(
    () => (error ? diagnoseSqlError(error, dialect.engine) : null),
    [error, dialect.engine],
  );
  const failedStatement = scriptResults?.find((statement) => statement.error);
  const failedSql = failedStatement?.sql ?? lastExecutedSqlRef.current ?? "";
  const errorInsight = useMemo(
    () => (error ? explainSqlError(error, dialect.engine, failedSql, dbCompletionSchema) : null),
    [error, dialect.engine, failedSql, dbCompletionSchema],
  );
  const canApplyErrorFix = Boolean(errorInsight?.fix && failedSql && query.includes(failedSql));

  /** Write the suggested name in the failed statement; Ctrl+Z undoes it. */
  const applyErrorFix = () => {
    const view = editorViewRef.current;
    if (!view || !errorInsight?.fix) return;
    const text = view.state.doc.toString();
    // The failed statement is selected or near the cursor when it is repeated.
    const { head } = view.state.selection.main;
    const before = text.lastIndexOf(failedSql, head);
    const from = before >= 0 ? before : text.indexOf(failedSql);
    if (from < 0) return;
    view.dispatch({
      changes: { from, to: from + failedSql.length, insert: errorInsight.fix.sql },
      selection: { anchor: from, head: from + errorInsight.fix.sql.length },
      scrollIntoView: true,
    });
    view.focus();
  };

  const {
    editorHeight,
    editorWidth,
    isSideBySide,
    toggleResultsLayout,
    isWideLayout,
    dockWidth,
    setDockWidth,
    handleSplitterMouseDown,
    handleVerticalSplitterMouseDown,
  } = useEditorLayout();



  // Available tables in active database for auto-suggestions
  const { tables: schemaTables } = useSchemaStore();
  const availableTables = useMemo(() => {
    const fromStore = (schemaTables[database] || []).map((t) => t.name);
    if (fromStore.length > 0) return fromStore;
    if (dbCompletionSchema) return Object.keys(dbCompletionSchema);
    return [];
  }, [schemaTables, dbCompletionSchema, database]);


  // Pre-filter statements that return a result set (or columns/rows)
  const resultSets = useMemo(() => {
    if (!scriptResults || scriptResults.length === 0) {
      return result && result.columns.length > 0
        ? [
            {
              ...result,
              statement_index: 0,
              sql: resultSql || query,
              is_result_set: true,
              targetTable: extractTargetTableAndDb(resultSql || query).table,
            },
          ]
        : [];
    }
    return scriptResults
      .filter((s) => s.is_result_set || s.columns.length > 0)
      .map((s) => ({
        ...s,
        targetTable: extractTargetTableAndDb(s.sql).table,
      }));
  }, [scriptResults, result, resultSql, query]);

  const connectionReadOnly = Boolean(connectionStatus.config?.read_only);
  const {
    targetTableOverride,
    setTargetTableOverride,
    targetPkOverride,
    setTargetPkOverride,
    detectedTarget,
    activeTargetTable,
    activeTargetDb,
    activePkColumns,
    hasPrimaryKey,
    tablePkColumns,
    canEditResult,
  } = useEditableTarget({
    // The SQL of the visible result decides the target, not later edits in the editor.
    database,
    sql: resultSql || query,
    result,
    readOnly: connectionReadOnly,
    noPrimaryKeyMode,
  });

  // Resolves the SQL segment to execute based on selection, cursor and preferred mode
  const getTargetSql = useCallback(
    (preferredMode: ExecutionTargetMode = executionMode) => {
      let selectionText: string | undefined;
      let cursorOffset: number | undefined;

      if (editorViewRef.current) {
        const state = editorViewRef.current.state;
        const sel = state.selection.main;
        if (!sel.empty) {
          selectionText = state.sliceDoc(sel.from, sel.to);
        }
        cursorOffset = sel.head;
      }

      const engine = connectionEngine(connectionStatus.config);
      return resolveExecutionTarget({
        fullText: query,
        selectionText,
        cursorOffset,
        preferredMode,
        backslashEscapes: engine === "mysql",
        // DuckDB shares its dollar-quoted strings.
        postgres: engine === "postgres" || engine === "duckdb",
        oracle: engine === "oracle",
        firebird: engine === "firebird",
        sqlserver: engine === "sqlserver",
      });
    },
    [query, executionMode, connectionStatus.config?.engine],
  );

  // Direct internal query executor (called after Safe Mode check passes)
  /** Select the statement that failed so the user sees where the script stopped. */
  const highlightStatement = (sqlText: string, index: number) => {
    try {
      const engine = connectionEngine(connectionStatus.config);
      const segment = extractSqlStatements(sqlText, {
        backslashEscapes: engine === "mysql",
        // DuckDB shares its dollar-quoted strings.
        postgres: engine === "postgres" || engine === "duckdb",
        oracle: engine === "oracle",
        firebird: engine === "firebird",
        sqlserver: engine === "sqlserver",
      })[index];
      const view = editorViewRef.current;
      if (!segment || !view) return;
      const len = view.state.doc.length;
      view.dispatch({
        selection: { anchor: Math.min(segment.start, len), head: Math.min(segment.end, len) },
        scrollIntoView: true,
      });
    } catch {
      /* the editor changed meanwhile: nothing to highlight */
    }
  };

  const executeQueryInternal = useCallback(
    async (sqlToRun: string, confirmationToken?: string) => {
      const currentEpoch = ++executionEpochRef.current;
      lastExecutedSqlRef.current = sqlToRun;
      const effectiveTimeoutSec = skipTimeoutOnceRef.current ? 0 : timeoutSec;
      skipTimeoutOnceRef.current = false;
      const queryId = `query_${uid()}`;
      activeQueryIdRef.current = queryId;
      cancelRequestedRef.current = false;
      timedOutRef.current = false;
      setScriptProgress(null);
      dispatch({ type: "start" });
      startTimer();

      // Client-side configurable time limit. It is restarted each time a
      // statement of a script finishes, so it applies to each statement.
      const armTimeout = () => {
        if (timeoutTimerRef.current) {
          clearTimeout(timeoutTimerRef.current);
          timeoutTimerRef.current = null;
        }
        if (effectiveTimeoutSec <= 0 || executionEpochRef.current !== currentEpoch) return;
        timeoutTimerRef.current = window.setTimeout(async () => {
          if (executionEpochRef.current === currentEpoch) {
            timedOutRef.current = true;
            try {
              await dbService.cancelQuery(queryId);
            } catch {}
            dispatch({ type: "timedOut", seconds: effectiveTimeoutSec });
            stopTimer();
          }
        }, effectiveTimeoutSec * 1000);
      };
      armTimeoutRef.current = armTimeout;
      armTimeout();

      try {
        const scriptRes =
          tabId && txActiveRef.current
            ? await dbService
                .manualTxExecuteScript(tabId, sqlToRun, database, {
                  stopOnError: true,
                  safeMode: safeModeEnabled,
                  confirmationToken,
                })
                .then(({ result, status }) => {
                  setTxStatus(status);
                  return result;
                })
            : await dbService.executeScript(sqlToRun, database, queryId, {
                stopOnError: true,
                safeMode: safeModeEnabled,
                confirmationToken,
              });

        // Guard against race conditions from previous slow executions
        if (executionEpochRef.current !== currentEpoch) {
          return;
        }

        if (cancelRequestedRef.current) {
          dispatch({ type: "cancelled" });
          return;
        }
        // After a client timeout: keep the timeout message unless the query really
        // finished (the cancel signal arrived too late), in which case show its result.
        // Statements of a script that finished before the timeout are still listed.
        if (timedOutRef.current && !scriptRes.success) {
          if ((scriptRes.failed_statement_index ?? 0) > 0) {
            dispatch({ type: "scriptDone", script: scriptRes });
            dispatch({ type: "timedOut", seconds: effectiveTimeoutSec });
          }
          return;
        }

        const duration = finishTimer();
        dispatch({ type: "scriptDone", script: scriptRes });
        const summary = summarizeScript(scriptRes);
        const historyBase = {
          connectionName: connectionStatus.config?.savedConnectionName || "Local",
          database,
          sql: sqlToRun,
        };

        if (!summary.ok) {
          highlightStatement(sqlToRun, summary.failedIndex);
          queryHistoryStorage.addEntry({ ...historyBase, durationMs: duration, success: false, errorMessage: summary.error });
        } else {
          // DDL changes the schema shown in the sidebar and used for completion.
          if (database && isDdlQuery(sqlToRun)) {
            useSchemaStore.getState().invalidateSchema(database);
            void useSchemaStore.getState().loadSchemaObjects(database, true);
          }
          queryHistoryStorage.addEntry({
            ...historyBase,
            durationMs: scriptRes.total_time_ms || duration,
            success: true,
            affectedRows: summary.affectedRows,
            errorMessage: summary.warning,
          });
        }
      } catch (err: unknown) {
        // Discard stale responses
        if (executionEpochRef.current !== currentEpoch) {
          return;
        }

        setExportProgress(null);
        if (cancelRequestedRef.current) {
          dispatch({ type: "cancelled" });
          return;
        }
        if (timedOutRef.current) {
          return; // the timeout message is already shown
        }

        const duration = finishTimer();
        const msg = errorText(err, t("editor.executeFallbackError"));
        dispatch({ type: "failed", message: msg });

        // Log failed execution in persistent history
        queryHistoryStorage.addEntry({
          connectionName: connectionStatus.config?.savedConnectionName || "Local",
          database,
          sql: sqlToRun,
          durationMs: duration,
          success: false,
          errorMessage: msg,
        });
      } finally {
        // Only the current execution owns the timeout timer: a superseded one must
        // not cancel the timeout of the query that replaced it (#46).
        if (executionEpochRef.current === currentEpoch) {
          if (timeoutTimerRef.current) {
            clearTimeout(timeoutTimerRef.current);
            timeoutTimerRef.current = null;
          }
          stopTimer();
          armTimeoutRef.current = null;
          setScriptProgress(null);
        }
      }
    },
    [database, timeoutSec, connectionStatus.config?.savedConnectionName, safeModeEnabled, tabId, t],
  );

  // Main entry point for query execution (checks Safe Mode first)
  const handleRunQuery = useCallback(
    async (
      forcedModeOrSql?: ExecutionTargetMode | string,
      explicitSql?: string,
      crossDbConfirmed = false,
    ) => {
      let targetSql = explicitSql?.trim();
      let forcedMode: ExecutionTargetMode = executionMode;

      if (forcedModeOrSql) {
        if (
          forcedModeOrSql === "auto" ||
          forcedModeOrSql === "selection" ||
          forcedModeOrSql === "statement" ||
          forcedModeOrSql === "all"
        ) {
          forcedMode = forcedModeOrSql;
        } else {
          targetSql = forcedModeOrSql.trim();
        }
      }

      if (!targetSql) {
        const target = getTargetSql(forcedMode);
        targetSql = target.sql.trim();
      }

      // ${variable} from the active environment (7.2), before any safety check.
      const envVars = useEnvVariablesStore.getState().activeVariables();
      if (targetSql && envVars) targetSql = applyEnvVariables(targetSql, envVars).sql;
      if (!targetSql) return;

      // Single active database: writes aimed at another database are blocked,
      // cross-database reads only need confirmation.
      if (database && !crossDbConfirmed) {
        const knownDbs = useSchemaStore.getState().databases.map((d) => d.name);
        const { foreignDatabases, isWrite } = analyzeCrossDatabase(targetSql, database, knownDbs);
        if (foreignDatabases.length > 0) {
          const others = foreignDatabases.map((d) => `'${d}'`).join(", ");
          if (isWrite) {
            useUIStore.getState().showAlert({
              title: t("editor.crossDbBlockedTitle"),
              message: t("editor.crossDbBlockedMsg", { others, database }),
              details: t("editor.crossDbBlockedDetails"),
              variant: "danger",
              icon: "alert",
            });
            return;
          }
          const sqlToConfirm = targetSql;
          useUIStore.getState().showConfirm({
            title: t("editor.crossDbReadTitle"),
            message: t("editor.crossDbReadMsg", { others, database }),
            variant: "warning",
            icon: "alert",
            confirmText: t("editor.crossDbReadConfirm"),
            onConfirm: () => handleRunQuery(forcedModeOrSql, sqlToConfirm, true),
          });
          return;
        }
      }

      // Check if there are pending unapplied changes in the current target table
      if (!explicitSql && activeTargetTable) {
        const hasPending = useStagedChangesStore.getState().hasPendingChanges(activeTargetDb, activeTargetTable);
        if (hasPending) {
          useUIStore.getState().showConfirm({
            title: t("editor.pendingChangesTitle"),
            message: t("editor.pendingChangesMsg", { table: activeTargetTable }),
            variant: "warning",
            icon: "alert",
            confirmText: t("editor.pendingChangesConfirm"),
            cancelText: t("editor.pendingChangesCancel"),
            onConfirm: () => {
              useStagedChangesStore.getState().clearTableChanges(activeTargetDb, activeTargetTable);
              handleRunQuery(forcedModeOrSql, targetSql, crossDbConfirmed);
            },
          });
          return;
        }
      }

      // Check for named dynamic parameters (:variable)
      const dynamicVars = extractSqlVariables(targetSql);
      if (dynamicVars.length > 0) {
        setPendingVariableSql(targetSql);
        setPendingVariables(dynamicVars);
        setIsVariablesModalOpen(true);
        return;
      }

      const isProduction = connectionStatus.config?.environment === "production";

      // In production, Safe Mode safety checks are always enforced
      if (safeModeEnabled || isProduction) {
        try {
          const analysis = await dbService.checkSqlSafety(targetSql);
          // In production, any destructive or non-safe query requires confirmation
          if (analysis.is_destructive || (isProduction && analysis.danger_level !== "Safe")) {
            setSafetyAnalysis(analysis);
            setPendingSafeSql(targetSql);
            let affected: number | null = null;
            try {
              affected = await dbService.previewAffectedRows(database, targetSql);
            } catch {
              // Non-blocking if estimation query cannot run
            }
            setEstimatedAffectedRows(affected);
            setIsSafeModalOpen(true);
            return;
          }
        } catch (analysisErr) {
          // If safety analysis fails, apply conservative policy: do not run blindly
          setPendingSafeSql(targetSql);
          setSafetyAnalysis({
            is_destructive: true,
            danger_level: "Critical",
            operation: t("editor.safetyNotEvaluated"),
            message: t("editor.safetyErrorMsg", {
              error: analysisErr instanceof Error ? analysisErr.message : String(analysisErr),
            }),
            requires_explicit_confirmation: true,
            is_uncertain: true,
          });
          setIsSafeModalOpen(true);
          return;
        }
      }

      await executeQueryInternal(targetSql);
    },
    [
      getTargetSql,
      executionMode,
      safeModeEnabled,
      executeQueryInternal,
      connectionStatus.config?.environment,
      database,
      activeTargetTable,
      activeTargetDb,
      t,
    ],
  );

  // Tab opened with «Ejecutar en nueva pestaña»: run once and clear the flag so a
  // restored session does not re-run it.
  const autoRanRef = useRef(false);
  useEffect(() => {
    if (!autoRun || autoRanRef.current) return;
    autoRanRef.current = true;
    if (tabId) {
      useUIStore.setState((s) => ({
        tabs: s.tabs.map((t) => (t.id === tabId ? { ...t, autoRun: undefined } : t)),
      }));
    }
    void handleRunQuery(initialQuery);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoRun]);

  // A tunnel timeout can be retried over a direct connection (no HTTP/proxy time limit).
  const canRetryDirect =
    Boolean(liveTunnelConfig(connectionStatus.config)?.tunnel?.enabled) &&
    (isTunnelTimeoutError(error) || isClientTimeoutError(error));
  // A client timeout over a direct connection can be retried without the limit.
  const canRetryUnlimited = !canRetryDirect && isClientTimeoutError(error);
  const [isRetryingDirect, setIsRetryingDirect] = useState(false);
  const handleRetryDirect = useCallback(async () => {
    const sql = lastExecutedSqlRef.current;
    if (!sql) return;
    setIsRetryingDirect(true);
    try {
      if (!(await switchLiveTransport())) return;
      skipTimeoutOnceRef.current = true;
      await handleRunQuery(undefined, sql, true);
    } finally {
      setIsRetryingDirect(false);
    }
  }, [handleRunQuery]);

  const handleRetryUnlimited = useCallback(() => {
    const sql = lastExecutedSqlRef.current;
    if (!sql) return;
    skipTimeoutOnceRef.current = true;
    void handleRunQuery(undefined, sql, true);
  }, [handleRunQuery]);

  // Cancel running query and forward signal to backend
  const handleCancelQuery = useCallback(async () => {
    cancelRequestedRef.current = true;
    executionEpochRef.current++;
    if (timeoutTimerRef.current) {
      clearTimeout(timeoutTimerRef.current);
      timeoutTimerRef.current = null;
    }
    stopTimer();
    dispatch({ type: "cancelled" });

    if (activeQueryIdRef.current) {
      try {
        await dbService.cancelQuery(activeQueryIdRef.current);
      } catch (cancelErr) {
        console.warn("No se pudo enviar KILL QUERY al motor:", cancelErr);
      }
    }
  }, []);

  const handleExplainQuery = useCallback(async () => {
    if (!query.trim()) return;
    setIsExplaining(true);
    setAnalyzeResult(null);
    dispatch({ type: "setError", message: null });
    try {
      const engine = useCapabilitiesStore.getState().capabilities?.engine;
      const isSqlite = engine === "sqlite";
      const hasPlainExplain = !engine || engine === "mysql" || engine === "postgres";

      if (isSqlite) {
        setExplainAnalysis(null);
        const explainSql = `EXPLAIN QUERY PLAN ${query.trim().replace(/;+$/, "")};`;
        const res = await dbService.executeQuery(explainSql, database);
        setExplainResult(res);
        setActiveSubTab("plan");
      } else {
        // 1. Fetch deep SlowQueryAnalysis (JSON plan, visual nodes, tree plan, bottlenecks)
        try {
          const { analysis } = await explainCache.analyzeWithCache(query, database);
          setExplainAnalysis(analysis);
        } catch (analysisErr) {
          setExplainAnalysis(null);
          // Without a tabular EXPLAIN fallback the analysis is the plan, so
          // its error must reach the user instead of failing silently.
          if (!hasPlainExplain) throw analysisErr;
          console.warn("analyzeSlowQuery fallback:", analysisErr);
        }

        // Only MySQL/MariaDB and PostgreSQL accept `EXPLAIN <query>`. Firebird
        // (statement_plan), Oracle (EXPLAIN PLAN FOR), SQL Server
        // (SHOWPLAN_XML) and DuckDB (EXPLAIN with FORMAT json) get their plan from the backend analysis alone.
        if (!hasPlainExplain) {
          setExplainResult(null);
          setActiveSubTab("plan");
          return;
        }

        // 2. Fetch raw tabular explain result for execution timing and column metadata
        const explainSql = `EXPLAIN ${query.trim().replace(/;+$/, "")};`;
        const res = await dbService.executeQuery(explainSql, database);
        setExplainResult(res);
        setActiveSubTab("plan");
      }
    } catch (err: unknown) {
      const msg =
        errorText(err, t("editor.explainErrorFallback"));
      dispatch({ type: "setError", message: msg });
    } finally {
      setIsExplaining(false);
    }
  }, [query, database, t]);

  // EXPLAIN ANALYZE runs the statement. PostgreSQL, Oracle and SQL Server
  // roll it back; MariaDB
  // keeps its changes, so anything but a query asks first.
  const handleRunAnalyze = useCallback(() => {
    const sql = query.trim();
    if (!sql) return;
    const run = async () => {
      setIsAnalyzing(true);
      dispatch({ type: "setError", message: null });
      try {
        setAnalyzeResult(await dbService.executeAnalyzeFormatJson(sql, database, true));
      } catch (err: unknown) {
        dispatch({ type: "setError", message: errorText(err, t("editor.analyzeErrorFallback")) });
      } finally {
        setIsAnalyzing(false);
      }
    };
    const engine = useCapabilitiesStore.getState().capabilities?.engine;
    if (ROLLED_BACK_ANALYZE_ENGINES.has(engine ?? "") || isQueryStatement(sql)) {
      void run();
      return;
    }
    useUIStore.getState().showConfirm({
      title: t("editor.analyzeConfirmTitle"),
      message: t("editor.analyzeConfirmMsg"),
      details: sql,
      variant: "warning",
      icon: "alert",
      confirmText: t("editor.analyzeConfirm"),
      onConfirm: () => void run(),
    });
  }, [query, database, t]);

  // Columns to chart, chosen in the grid or in the profile; `id` restarts the chart.
  const [chartRequest, setChartRequest] = useState<{ id: number; columns: string[]; initial?: ExploreSelection }>({
    id: 0,
    columns: [],
  });
  const [isPivotOpen, setIsPivotOpen] = useState(false);
  // Row of the result opened from a point of the chart.
  const [focusRow, setFocusRow] = useState<number | null>(null);
  const openChartRow = (row: number, initial: ExploreSelection) => {
    setFocusRow(row);
    setChartRequest((current) => ({ id: current.id + 1, columns: [], initial }));
    setActiveSubTab("results");
  };
  const chartColumns = (columns: string[]) => {
    setChartRequest((current) => ({ id: current.id + 1, columns }));
    setActiveSubTab("chart");
  };
  // A new result starts with the suggested chart again.
  useEffect(() => {
    setChartRequest((current) => (current.columns.length || current.initial ? { id: current.id + 1, columns: [] } : current));
    setFocusRow(null);
  }, [result]);

  const queryName = t("explore:python.defaultQueryName");
  const [notebookOrigin, setNotebookOrigin] = useState<NotebookOrigin | null>(null);
  const openInPython = () => {
    if (!result || !resultSql) return;
    const kinds = inferColumns(result.columns, result.rows);
    const named = (kind: string) => kinds.filter((c) => c.kind === kind).map((c) => c.name);
    setNotebookOrigin({
      database,
      name: queryName,
      query: resultSql,
      dateColumns: named("date"),
      textColumns: named("text"),
      resultColumns: result.columns,
      resultRules: suggestRulesForResult(queryName, resultSql, result.columns, result.rows),
    });
  };

  const handleExportExcel = useCallback(async () => {
    if (!result || !result.columns || result.rows.length === 0 || !resultSql) {
      setSaveStatus({
        success: false,
        message: t("editor.noRowsToExport"),
      });
      setTimeout(() => setSaveStatus(null), 4000);
      return;
    }
    setIsExporting(true);
    setSaveStatus(null);
    setExportProgress({ rows_written: 0, stage: t("editor.preparingExport") });
    try {
      const uiState = useUIStore.getState();
      const targetTabId = tabId ?? uiState.activeTabId;
      const targetTab = uiState.tabs.find((t) => t.id === targetTabId);
      // Sin extensión: el diálogo añade la del tipo elegido (Excel, CSV o CSV.gz).
      const defaultName = buildQueryExportDefaultName(targetTab && tabTitle(targetTab), database);
      const chosenPath = await dbService.saveExcelDialog(defaultName);
      if (!chosenPath) {
        setExportProgress(null);
        setIsExporting(false);
        return;
      }

      const summary = await dbService.exportExcelFile(
        {
          database,
          table: "",
          query: resultSql,
          file_path: chosenPath,
          csv_part_rows: usePreferenceStore.getState().csvPartRows || undefined,
        },
        (event) => setExportProgress(event),
      );

      setSaveStatus({
        success: true,
        message: t("editor.exportSuccess", {
          count: summary.total_rows.toLocaleString(uiLocale()),
          ms: summary.execution_time_ms,
        }),
      });
      setTimeout(() => setSaveStatus(null), 5000);
    } catch (err: unknown) {
      const msg =
        errorText(err, t("editor.exportErrorFallback"));
      setSaveStatus({
        success: false,
        message: msg,
      });
      setTimeout(() => setSaveStatus(null), 6000);
    } finally {
      setExportProgress(null);
      setIsExporting(false);
    }
  }, [result, resultSql, database, tabId, t]);

  // Tab modified tracking
  const { activeTabId, setTabModified } = useUIStore();
  useEffect(() => {
    // A tab linked to a saved query is tracked by useSavedQueryLink against the last
    // saved SQL; comparing with the opening text here overwrote it after saving (#64).
    if (tabId && !savedQueryId) {
      setTabModified(tabId, query !== initialQuery);
    }
  }, [query, initialQuery, tabId, savedQueryId, setTabModified]);

  // Formats the selection (or the whole script) in place, as one undoable change.
  const handleFormatQuery = () => {
    const view = editorViewRef.current;
    if (!view) return;
    const sel = view.state.selection.main;
    const from = sel.empty ? 0 : sel.from;
    const to = sel.empty ? view.state.doc.length : sel.to;
    const source = view.state.sliceDoc(from, to);
    if (!source.trim()) return;
    try {
      const formatted = formatSql(
        source,
        usePreferenceStore.getState().sqlFormat,
        dialect.formatterLanguage,
      );
      if (formatted === source) return;
      view.dispatch({
        changes: { from, to, insert: formatted },
        selection: sel.empty ? undefined : { anchor: from, head: from + formatted.length },
      });
      view.focus();
    } catch (e) {
      useUIStore.getState().showAlert({
        title: t("editor.formatErrorTitle"),
        message: e instanceof Error ? e.message : String(e),
        variant: "warning",
      });
    }
  };

  // Keyboard shortcuts:
  // - Ctrl+Shift+F: Format SQL
  // - Ctrl+Enter / Cmd+Enter: Run
  // - Ctrl+Shift+Enter / Alt+X: Explain
  // - Ctrl+I: Ask the Copilot in natural language
  // - Ctrl+H: Open history
  // - Ctrl+S: Open Favorites to save
  // - Escape: Cancel query execution if running
  const handleKeyDown = (e: React.KeyboardEvent) => {
    // Alt + X for EXPLAIN
    if (e.altKey && e.key.toLowerCase() === "x") {
      e.preventDefault();
      handleExplainQuery();
      return;
    }

    // Escape to cancel execution
    if (e.key === "Escape" && executionState === "executing") {
      e.preventDefault();
      handleCancelQuery();
      return;
    }

    if (e.ctrlKey || e.metaKey) {
      if (e.shiftKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        handleFormatQuery();
      } else if (e.key === "Enter") {
        e.preventDefault();
        if (e.shiftKey) {
          // Ctrl+Shift+Enter: ejecuta solo la sentencia bajo el cursor (o la selección activa)
          handleRunQuery("auto");
        } else {
          // Ctrl+Enter: ejecuta según el modo elegido (por defecto, todo el script)
          handleRunQuery();
        }
      } else if (e.key.toLowerCase() === "i" && !e.shiftKey) {
        e.preventDefault();
        setCopilotAction("menu");
        setIsCopilotOpen(true);
      } else if (e.key.toLowerCase() === "h") {
        e.preventDefault();
        e.stopPropagation();
        setIsHistoryModalOpen(true);
      } else if (e.key.toLowerCase() === "s") {
        // Already handled by the results grid (apply staged changes): do not also save the query.
        if (e.defaultPrevented) return;
        e.preventDefault();
        if (e.shiftKey) {
          setInitialFavToSave(query);
          setIsFavoritesModalOpen(true);
        } else {
          void saveCurrentQuery();
        }
      }
    }
  };

  const isLight =
    theme === "light" ||
    (theme === "system" &&
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-color-scheme: light)").matches);

  // Switch buttons from "Save" onward to icon-only whenever the toolbar would
  // otherwise wrap onto a second row.
  const toolbarRef = useRef<HTMLDivElement>(null);
  const expandedToolbarWidthRef = useRef(0);
  const [isToolbarCompact, setIsToolbarCompact] = useState(false);

  const updateToolbarCompact = useCallback(() => {
    const el = toolbarRef.current;
    if (!el) return;
    const available = el.clientWidth;
    if (available === 0) return;

    setIsToolbarCompact((prev) => {
      if (!prev) {
        if (el.scrollWidth > available + 1) {
          expandedToolbarWidthRef.current = el.scrollWidth;
          return true;
        }
        return false;
      }
      if (expandedToolbarWidthRef.current > 0 && available >= expandedToolbarWidthRef.current + 8) {
        return false;
      }
      return true;
    });
  }, []);

  useLayoutEffect(() => {
    updateToolbarCompact();
  }, [
    updateToolbarCompact,
    isToolbarCompact,
    database,
    txStatus,
    saveStatus,
    isExporting,
    executionState,
    result,
    error,
    safeModeEnabled,
    isSideBySide,
  ]);

  useEffect(() => {
    const el = toolbarRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => updateToolbarCompact());
    ro.observe(el);
    return () => ro.disconnect();
  }, [updateToolbarCompact]);

  return (
    <div
      onKeyDown={handleKeyDown}
      className="pyro-view pyro-sql-workspace flex-1 flex flex-col h-full bg-canvas overflow-hidden relative"
      style={isWideLayout && (isCopilotOpen || isHistoryModalOpen || isFavoritesModalOpen) ? { paddingRight: dockWidth } : undefined}
    >
      {/* Top toolbar: one primary action, everything else ghost */}
      <div
        ref={toolbarRef}
        data-view-toolbar
        data-sql-toolbar
        data-compact={isToolbarCompact ? "true" : undefined}
        className="px-3 py-1.5 bg-surface border-b border-line flex flex-nowrap items-center justify-between gap-2 text-xs select-none min-w-0"
      >
        <div className="flex items-center gap-1 flex-nowrap shrink-0 whitespace-nowrap">
          <span
            data-active-db
            data-empty={!database ? "true" : undefined}
            className="flex items-center gap-1.5 min-w-0 max-w-[14rem] shrink-0 text-xs"
            title={database ? `${t("editor.activeDbTooltip")}: ${database}` : t("editor.activeDbTooltip")}
          >
            <Database className="w-3.5 h-3.5 shrink-0" />
            <span className="truncate font-mono">{database || "—"}</span>
          </span>

          <div className="w-px h-4 bg-line mx-1" />

          <RunButton
            isExecuting={executionState === "executing"}
            target={getTargetSql()}
            executionMode={executionMode}
            timeoutSec={timeoutSec}
            onRun={() => handleRunQuery()}
            onCancel={handleCancelQuery}
            onModeChange={setExecutionMode}
            onTimeoutChange={setTimeoutSec}
          />

          <div className="w-px h-4 bg-line mx-1" />

          <button
            onClick={() => void saveCurrentQuery()}
            title={
              savedQueryId
                ? t("editor.saveTooltipLinked")
                : t("editor.saveTooltipNew")
            }
            className={`${ghostBtn} relative`}
          >
            <Save className="w-3.5 h-3.5" />
            {!isToolbarCompact && <span>{t("editor.save")}</span>}
            {isDirty && savedQueryId && <span className="w-1.5 h-1.5 rounded-full bg-accent" aria-label={t("editor.unsavedChangesAria")} />}
          </button>
          <button
            onClick={handleExplainQuery}
            disabled={isExplaining || executionState === "executing"}
            title={t("editor.planTooltip")}
            className={ghostBtn}
          >
            {isExplaining ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Activity className="w-3.5 h-3.5" />}
            {!isToolbarCompact && <span>{t("editor.plan")}</span>}
          </button>
          <button
            onClick={() => {
              setCopilotAction("menu");
              setIsCopilotOpen(true);
            }}
            disabled={executionState === "executing"}
            title={t("editor.askAiTooltip")}
            className={`${ghostBtn} ${isCopilotOpen ? "text-fg bg-hover" : ""}`}
          >
            <Sparkles className="w-3.5 h-3.5 text-accent" />
            {!isToolbarCompact && <span>{t("editor.askAi")}</span>}
          </button>
          <SqlFormatButton onFormat={handleFormatQuery} disabled={executionState === "executing"} compact={isToolbarCompact} />
          {tabId && !connectionReadOnly && (
            <button
              onClick={txStatus ? exitManualTx : enterManualTx}
              disabled={txBusy || executionState === "executing"}
              title={
                txStatus
                  ? t("editor.autoCommitExitTooltip")
                  : t("editor.autoCommitEnterTooltip")
              }
              className={`${ghostBtn} ${txStatus ? "text-fg bg-hover" : ""}`}
            >
              <GitCommitHorizontal className="w-3.5 h-3.5" />
              {!isToolbarCompact && <span>{txStatus ? t("editor.autoCommitOff") : t("editor.autoCommit")}</span>}
            </button>
          )}
          <button
            onClick={toggleResultsLayout}
            title={isSideBySide ? t("editor.layoutBottomTooltip") : t("editor.layoutRightTooltip")}
            className={ghostBtn}
          >
            {isSideBySide ? <PanelBottom className="w-3.5 h-3.5" /> : <PanelRight className="w-3.5 h-3.5" />}
          </button>
          <button onClick={() => setIsHistoryModalOpen(true)} title={t("editor.historyTooltip")} className={ghostBtn}>
            <History className="w-3.5 h-3.5" />
            {!isToolbarCompact && <span>{t("editor.history")}</span>}
          </button>
          <button
            onClick={() => {
              setInitialFavToSave(undefined);
              setIsFavoritesModalOpen(true);
            }}
            title={t("editor.savedTooltip")}
            className={ghostBtn}
          >
            <Star className="w-3.5 h-3.5" />
            {!isToolbarCompact && <span>{t("editor.saved")}</span>}
          </button>
        </div>

        <div className="flex items-center gap-3 text-[11px] text-fg-muted font-mono min-w-0 shrink-0">
          {saveStatus && (
            <span className="flex items-center gap-1.5 min-w-0" title={saveStatus.message}>
              {saveStatus.success ? (
                <CheckCircle2 className="w-3.5 h-3.5 text-success shrink-0" />
              ) : (
                <AlertCircle className="w-3.5 h-3.5 text-danger shrink-0" />
              )}
              <span className="truncate max-w-xs">{saveStatus.message}</span>
            </span>
          )}
          {isExporting && exportProgress && (
            <span role="status" aria-live="polite" className="flex items-center gap-1.5">
              <Loader2 className="h-3.5 w-3.5 animate-spin text-accent" />
              {formatExportProgress(exportProgress)}
            </span>
          )}
          <ExecutionStatus
            executionState={executionState}
            elapsedMs={elapsedMs}
            error={error}
            result={result}
            scriptResults={scriptResults}
            scriptProgress={scriptProgress}
          />
          <button
            onClick={() => useUIStore.getState().openSettingsModal("safety")}
            title={t("editor.safeModeTooltip", {
              state: safeModeEnabled ? t("editor.safeModeOn") : t("editor.safeModeOff"),
            })}
            className={`flex items-center gap-1 rounded px-1 hover:bg-hover ${safeModeEnabled ? "" : "text-warning"}`}
          >
            {safeModeEnabled ? <Shield className="w-3.5 h-3.5" /> : <ShieldAlert className="w-3.5 h-3.5" />}
            {!safeModeEnabled && <span>{t("editor.safeModeOffBadge")}</span>}
          </button>
        </div>
      </div>

      {txStatus && tabId && (
        <ManualTxBar
          status={txStatus}
          busy={txBusy || executionState === "executing"}
          onCommit={() => void runTxAction(() => dbService.manualTxCommit(tabId))}
          onRollback={() => void runTxAction(() => dbService.manualTxRollback(tabId))}
          onExit={exitManualTx}
        />
      )}

      <div className={`flex-1 flex min-h-0 overflow-hidden ${isSideBySide ? "flex-row" : "flex-col"}`}>
      {/* SQL Editor Area (CodeMirror 6) with Dynamic Height */}
      <div
        style={isSideBySide ? { width: `${editorWidth}px` } : { height: `${editorHeight}px` }}
        data-sql-editor className={`overflow-hidden bg-surface relative shrink-0 ${isSideBySide ? "h-full" : "border-b border-line"}`}
      >
        <FirstTimeHint id="editor" className="absolute top-2 right-3 z-10 max-w-xs">
          {t("editor.firstTimeHint")}
        </FirstTimeHint>
        <CodeMirror
          value={query}
          height={isSideBySide ? "100%" : `${editorHeight}px`}
          theme={isLight ? "light" : "dark"}
          extensions={sqlExtensions}
          basicSetup={editorPrefs.basicSetup}
          style={editorPrefs.style}
          onCreateEditor={(view) => {
            editorViewRef.current = view;
            if (initialCursor !== undefined) {
              const pos = Math.min(initialCursor, view.state.doc.length);
              view.dispatch({ selection: { anchor: pos }, scrollIntoView: true });
            }
          }}
          onUpdate={(update) => {
            if (!update.selectionSet || !onCursorChange) return;
            if (cursorTimerRef.current) clearTimeout(cursorTimerRef.current);
            const pos = update.state.selection.main.head;
            cursorTimerRef.current = setTimeout(() => onCursorChange(pos), 500);
          }}
          onChange={(val) => {
            setQuery(val);
            onQueryChange?.(val);
          }}
          className="font-mono h-full"
        />
      </div>

      {/* Splitter / Resizer Handle */}
      {isSideBySide ? (
        <div
          onMouseDown={handleVerticalSplitterMouseDown}
          title={t("editor.resizeHorizontalTooltip")}
          className="w-1.5 h-full bg-surface hover:bg-hover active:bg-accent/60 border-x border-line cursor-col-resize transition-colors select-none shrink-0 z-10"
        />
      ) : (
        <div
          onMouseDown={handleSplitterMouseDown}
          title={t("editor.resizeVerticalTooltip")}
          className="h-1.5 w-full bg-surface hover:bg-hover active:bg-accent/60 border-b border-line cursor-row-resize transition-colors select-none shrink-0 z-10"
        />
      )}

      <div data-sql-results className="flex-1 flex flex-col min-w-0 min-h-0 overflow-hidden">

      {/* Results sub-tabs + edit target binding */}
      {(result || explainResult || explainAnalysis || (scriptResults && scriptResults.length > 0)) && (
        <div className="px-3 bg-surface border-b border-line flex flex-wrap items-center justify-between gap-2 text-xs select-none">
          <div className="flex items-center gap-1">
            {resultSets.length > 1 ? (
              resultSets.map((rs, idx) => {
                const isCurrent = activeSubTab === "results" && activeResultSetIndex === rs.statement_index;
                const label = t("editor.resultTab", {
                  index: idx + 1,
                  table: rs.targetTable ? `: ${rs.targetTable}` : "",
                });
                return (
                  <button
                    key={rs.statement_index}
                    onClick={() => showResultSet(rs)}
                    className={tabClass(isCurrent)}
                    title={rs.sql}
                  >
                    {label} ({rs.rows.length})
                  </button>
                );
              })
            ) : result ? (
              <button onClick={() => setActiveSubTab("results")} className={tabClass(activeSubTab === "results")}>
                {t("editor.resultsTab", { count: result.rows.length })}
              </button>
            ) : null}

            {result && result.rows.length > 0 && (
              <>
                <button onClick={() => setActiveSubTab("profile")} className={tabClass(activeSubTab === "profile")}>
                  {t("explore:profile.tab")}
                </button>
                <button onClick={() => setActiveSubTab("chart")} className={tabClass(activeSubTab === "chart")}>
                  {t("editor.chartTab")}
                </button>
                <button
                  onClick={() => {
                    setIsPivotOpen(true);
                    setActiveSubTab("pivot");
                  }}
                  className={tabClass(activeSubTab === "pivot")}
                >
                  {t("explore:pivot.tab")}
                </button>
              </>
            )}

            {(explainResult || explainAnalysis) && (
              <button onClick={() => setActiveSubTab("plan")} className={tabClass(activeSubTab === "plan")}>
                {t("editor.explainTab")}
              </button>
            )}

            {scriptResults && (scriptResults.length > 1 || resultSets.length === 0) && (
              <button
                onClick={() => setActiveSubTab("messages")}
                className={tabClass(activeSubTab === "messages")}
              >
                <span>{t("editor.messagesTab")}</span>
                {scriptResults.some((s) => s.error) && (
                  <span className="w-1.5 h-1.5 rounded-full bg-danger ml-1 inline-block" />
                )}
              </button>
            )}
          </div>

          {result && activeSubTab === "results" && result.rows.length > 0 && (
            <div className="flex flex-wrap items-center gap-2 py-1 text-[11px] font-mono text-fg-muted">
              <EditTargetBar
                database={database}
                columns={result.columns}
                availableTables={availableTables}
                tableOverride={targetTableOverride}
                detectedTable={detectedTarget.table}
                targetTable={activeTargetTable}
                pkOverride={targetPkOverride}
                tablePkColumns={tablePkColumns}
                hasPrimaryKey={hasPrimaryKey}
                canEdit={canEditResult}
                readOnly={connectionReadOnly}
                onTableChange={setTargetTableOverride}
                onPkChange={setTargetPkOverride}
              />

              <div className="w-px h-4 bg-line" />

              <button
                onClick={() => {
                  setCopilotAction("create_view");
                  setIsCopilotOpen(true);
                }}
                title={t("editor.createViewTooltip")}
                className={ghostBtn}
              >
                <Eye className="w-3.5 h-3.5" />
                {t("editor.createView")}
              </button>
              <button
                onClick={handleExportExcel}
                disabled={isExporting}
                title={t("editor.excelTooltip")}
                className={ghostBtn}
              >
                {isExporting ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <FileSpreadsheet className="w-3.5 h-3.5" />}
                {t("editor.excel")}
              </button>
              <button
                onClick={() =>
                  useLocalAnalysisStore.getState().openBring({
                    database,
                    query: resultSql ?? "",
                    name: detectedTarget.table || queryName,
                  })
                }
                disabled={!resultSql}
                title={t("editor.localAnalysisTooltip")}
                className={ghostBtn}
              >
                <FileSearch className="w-3.5 h-3.5" />
                {t("editor.localAnalysis")}
              </button>
              <button onClick={openInPython} disabled={!resultSql} className={ghostBtn}>
                <NotebookPen className="w-3.5 h-3.5" />
                {t("explore:python.open")}
              </button>
            </div>
          )}
        </div>
      )}

      {/* Results / Plan Section */}
      <div className="flex-1 flex flex-col overflow-hidden bg-canvas">
        {error && diagnostic && (activeSubTab === "messages" || !scriptResults || scriptResults.length <= 1) && (
          <SqlErrorPanel
            key={error}
            diagnostic={diagnostic}
            insight={errorInsight}
            onApplyFix={canApplyErrorFix ? applyErrorFix : undefined}
            canRetryDirect={canRetryDirect}
            isRetryingDirect={isRetryingDirect}
            onRetryDirect={() => void handleRetryDirect()}
            canRetryUnlimited={canRetryUnlimited}
            onRetryUnlimited={handleRetryUnlimited}
            onFixWithAi={() => openCopilot("fix")}
          />
        )}
        {/* Kept mounted once opened: going to the rows and back keeps the table. */}
        {isPivotOpen && !error && result && result.rows.length > 0 && (
          <div className={activeSubTab === "pivot" ? "flex-1 min-h-0 flex flex-col" : "hidden"}>
            <ResultPivotView
              key={result.columns.join("|")}
              columns={result.columns}
              rows={result.rows}
              name={queryName}
            />
          </div>
        )}
        {activeSubTab === "pivot" && !error && result && result.rows.length > 0 ? null : activeSubTab === "messages" && scriptResults && (!error || scriptResults.length > 1) ? (
          <ScriptMessagesPanel scriptResults={scriptResults} elapsedMs={elapsedMs} onOpenResult={showResultSet} />
        ) : error && (!scriptResults || scriptResults.length <= 1) ? null : activeSubTab === "chart" && result ? (
          <React.Suspense fallback={<div className="h-40 flex items-center justify-center text-[11px] text-fg-muted">{t("editor.loadingChart")}</div>}>
            <ResultChart
              key={`${chartRequest.id}-${result.columns.join("|")}`}
              columns={result.columns}
              rows={result.rows}
              picked={chartRequest.columns}
              name={queryName}
              initial={chartRequest.initial}
              keys={activePkColumns}
              onOpenRow={openChartRow}
            />
          </React.Suspense>
        ) : activeSubTab === "profile" && result ? (
          <ResultProfileView
            columns={result.columns}
            rows={result.rows}
            engine={dialect.engine}
            name={queryName}
            onOpenPython={resultSql ? openInPython : undefined}
            onChart={(column) => chartColumns([column])}
          />
        ) : activeSubTab === "plan" && (explainResult || explainAnalysis) ? (
          <QueryPlanViewer
            initialTab={!isDuckDbPlan(explainAnalysis?.json_plan) && (explainResult || explainAnalysis?.execution_plan?.length) ? "table" : "tree"}
            planRows={explainAnalysis?.execution_plan || []}
            rawResult={
              explainResult
                ? {
                    columns: explainResult.columns,
                    rows: explainResult.rows,
                    execution_time_ms: explainResult.execution_time_ms,
                  }
                : undefined
            }
            jsonPlan={explainAnalysis?.json_plan}
            estimatedTotalRows={explainAnalysis?.estimated_total_rows}
            treePlan={explainAnalysis?.tree_plan}
            visualNodes={explainAnalysis?.visual_nodes}
            bottlenecks={explainAnalysis?.bottlenecks}
            potentialOptimizations={explainAnalysis?.potential_optimizations}
            querySql={query}
            analyzeTelemetry={analyzeResult ?? undefined}
            onRunAnalyze={canAnalyze ? handleRunAnalyze : undefined}
            onCloseAnalyze={() => setAnalyzeResult(null)}
            isAnalyzing={isAnalyzing}
            analyzeRolledBack={ROLLED_BACK_ANALYZE_ENGINES.has(
              useCapabilitiesStore.getState().capabilities?.engine ?? ""
            )}
          />
        ) : result ? (
          result.columns.length > 0 ? (
            <div className="flex-1 w-full h-full flex flex-col overflow-hidden">
              {result.warning && (
                <div className="px-3 py-1.5 border-b border-line flex items-start gap-2 text-xs font-mono text-fg-muted select-text">
                  <AlertCircle className="w-3.5 h-3.5 mt-px shrink-0 text-warning" />
                  <span className="break-all">{result.warning}</span>
                </div>
              )}
              <div className="flex-1 w-full relative overflow-hidden">
                <DataGridCanvas
                  key={`grid-${activeResultSetIndex}`}
                  database={activeTargetDb || database}
                  table={activeTargetTable}
                  primaryKeyColumns={activePkColumns}
                  externalData={result}
                  isReadonly={!canEditResult}
                  isExternalLoading={executionState === "executing"}
                  onCancel={handleCancelQuery}
                  onRefresh={() => {
                    if (resultSql) void handleRunQuery(undefined, resultSql);
                  }}
                  onChartColumns={chartColumns}
                  focusRow={focusRow}
                />
              </div>
            </div>
          ) : (
            <div className="p-6 flex items-center space-x-3 text-xs text-success font-mono">
              <CheckCircle2 className="w-5 h-5 text-success" />
              <span>{result.message}</span>
            </div>
          )
        ) : (
          <EmptyResults onAskAi={() => openCopilot("menu")} />
        )}
      </div>
      </div>
      </div>

      {/* Safe Execution Warning Modal */}
      {isSafeModalOpen && safetyAnalysis && (
        <SafeExecutionModal
          isOpen={isSafeModalOpen}
          onClose={() => {
            setIsSafeModalOpen(false);
            setSafetyAnalysis(null);
            setPendingSafeSql(null);
          }}
          onConfirm={async () => {
            const confirmedSql = pendingSafeSql ?? query;
            setIsSafeModalOpen(false);
            setSafetyAnalysis(null);
            setPendingSafeSql(null);
            // The backend only runs confirmed statements with a token bound to this exact SQL
            try {
              const token = await dbService.confirmSqlExecution(confirmedSql);
              await executeQueryInternal(confirmedSql, token);
            } catch (err) {
              dispatch({ type: "failed", message: errorText(err) });
            }
          }}
          analysis={safetyAnalysis}
          sql={pendingSafeSql ?? query}
          estimatedAffectedRows={estimatedAffectedRows}
          database={activeTargetDb}
        />
      )}

      {/* Query History Modal */}
      {isHistoryModalOpen && (() => {
        const panel = (
          <QueryHistoryModal
            isOpen={isHistoryModalOpen}
            onClose={() => setIsHistoryModalOpen(false)}
            currentDatabase={database}
            onSelectQuery={(selectedSql, runImmediately) => {
              setQuery(selectedSql);
              onQueryChange?.(selectedSql);
              if (runImmediately) {
                handleRunQuery(selectedSql);
              }
            }}
            docked={isWideLayout}
          />
        );
        return isWideLayout ? (
          <RightDock width={dockWidth} onResize={setDockWidth}>
            {panel}
          </RightDock>
        ) : (
          panel
        );
      })()}

      {/* Favorites / Snippets Modal */}
      {isFavoritesModalOpen && (() => {
        const currentTab = useUIStore.getState().tabs.find((t) => t.id === (tabId ?? activeTabId));
        const currentTabTitle = currentTab && tabTitle(currentTab);
        const suggestedTitle = !isGenericQueryTabTitle(currentTabTitle) ? currentTabTitle : undefined;
        const panel = (
          <FavoritesModal
            isOpen={isFavoritesModalOpen}
            onClose={() => {
              setIsFavoritesModalOpen(false);
              setInitialFavToSave(undefined);
            }}
            initialQueryToSave={initialFavToSave}
            defaultConnectionId={activeConnectionId}
            defaultDatabase={database || undefined}
            defaultFolder={pendingFolder}
            defaultTitle={suggestedTitle}
            onSaved={(fav) => {
              if (tabId && initialFavToSave !== undefined) {
                useUIStore.getState().linkTabToSavedQuery(tabId, fav.id, fav.title);
                markSaved(fav.sql);
              }
            }}
            onSelectQuery={(selectedSql, runImmediately) => {
              setQuery(selectedSql);
              onQueryChange?.(selectedSql);
              if (runImmediately) {
                handleRunQuery(selectedSql);
              }
            }}
            docked={isWideLayout}
          />
        );
        return isWideLayout ? (
          <RightDock width={dockWidth} onResize={setDockWidth}>
            {panel}
          </RightDock>
        ) : (
          panel
        );
      })()}

      {/* SQL Copilot Drawer */}
      {isCopilotOpen && (() => {
        const copilot = (
          <SqlCopilotDrawer
            isOpen={isCopilotOpen}
            onClose={() => setIsCopilotOpen(false)}
            tabId={tabId}
            database={database}
            query={query}
            editorModified={query !== initialQuery}
            errorMessage={error || undefined}
            initialAction={copilotAction}
            onApplySql={(newSql) => {
              setQuery(newSql);
              onQueryChange?.(newSql);
            }}
            onAppendSql={(extraSql) => {
              const base = query.trimEnd();
              const combined = base ? `${base}\n\n${extraSql}` : extraSql;
              setQuery(combined);
              onQueryChange?.(combined);
            }}
            onOpenInNewTab={(newSql, suggestedTitle) => {
              useUIStore.getState().openTab({
                id: `query-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
                type: "query",
                title: suggestedTitle?.trim() || `AI · ${database}`,
                database,
                queryContent: newSql,
              });
            }}
            onRunSql={(newSql) => {
              setQuery(newSql);
              onQueryChange?.(newSql);
              void handleRunQuery(newSql);
            }}
            docked={isWideLayout}
          />
        );
        return isWideLayout ? (
          <RightDock width={dockWidth} onResize={setDockWidth}>
            {copilot}
          </RightDock>
        ) : (
          copilot
        );
      })()}

      {notebookOrigin && (
        <React.Suspense fallback={null}>
          <PythonNotebookModal origin={notebookOrigin} onClose={() => setNotebookOrigin(null)} />
        </React.Suspense>
      )}

      {/* Dynamic Parameters Modal */}
      <SqlVariablesModal
        isOpen={isVariablesModalOpen}
        onClose={() => setIsVariablesModalOpen(false)}
        rawSql={pendingVariableSql}
        variableNames={pendingVariables}
        onExecuteWithParams={(finalSql) => {
          handleRunQuery(finalSql);
        }}
      />
    </div>
  );
};
