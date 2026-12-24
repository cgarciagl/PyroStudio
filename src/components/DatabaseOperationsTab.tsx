import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  CheckCircle2,
  Cpu,
  RotateCw,
  Wrench,
  Zap,
} from "lucide-react";
import { dbService } from "../services/tauriDb";
import { useSchemaStore } from "../stores/schemaStore";
import { usePreferenceStore } from "../stores/preferenceStore";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import type { TableMetadata, TableOperationResult } from "../types/database";
import { ConfirmModal } from "./ConfirmModal";
import { DatabaseScopeBar } from "./ui/DatabaseScopeBar";
import { errorText } from "../utils/errors";

type TableOperation = "ANALYZE" | "OPTIMIZE" | "CHECK" | "REPAIR" | "CHECKSUM" | "VACUUM" | "REINDEX";

interface OperationButton {
  op: TableOperation;
  label: string;
  tooltipKey:
    | "dbOperations.analyzeTooltip"
    | "dbOperations.optimizeTooltip"
    | "dbOperations.checkTooltip"
    | "dbOperations.checksumTooltip"
    | "dbOperations.vacuumTooltip"
    | "dbOperations.vacuumFullTooltip"
    | "dbOperations.reindexTooltip";
  icon: React.ComponentType<{ className?: string }>;
  tone: "primary" | "warning" | "plain";
}

// OPTIMIZE is the heavy rewrite on both engines (VACUUM FULL in PostgreSQL),
// so it keeps the safe-mode confirmation.
const MYSQL_OPERATIONS: OperationButton[] = [
  { op: "ANALYZE", label: "ANALYZE TABLE", tooltipKey: "dbOperations.analyzeTooltip", icon: Zap, tone: "primary" },
  { op: "OPTIMIZE", label: "OPTIMIZE TABLE", tooltipKey: "dbOperations.optimizeTooltip", icon: Cpu, tone: "warning" },
  { op: "CHECK", label: "CHECK TABLE", tooltipKey: "dbOperations.checkTooltip", icon: CheckCircle2, tone: "plain" },
  { op: "CHECKSUM", label: "CHECKSUM", tooltipKey: "dbOperations.checksumTooltip", icon: RotateCw, tone: "plain" },
];

const POSTGRES_OPERATIONS: OperationButton[] = [
  { op: "ANALYZE", label: "ANALYZE", tooltipKey: "dbOperations.analyzeTooltip", icon: Zap, tone: "primary" },
  { op: "VACUUM", label: "VACUUM", tooltipKey: "dbOperations.vacuumTooltip", icon: RotateCw, tone: "plain" },
  { op: "OPTIMIZE", label: "VACUUM FULL", tooltipKey: "dbOperations.vacuumFullTooltip", icon: Cpu, tone: "warning" },
  { op: "REINDEX", label: "REINDEX", tooltipKey: "dbOperations.reindexTooltip", icon: CheckCircle2, tone: "plain" },
];

const ORACLE_OPERATIONS: OperationButton[] = [
  { op: "ANALYZE", label: "GATHER STATS", tooltipKey: "dbOperations.analyzeTooltip", icon: Zap, tone: "primary" },
  { op: "REINDEX", label: "REBUILD INDEXES", tooltipKey: "dbOperations.reindexTooltip", icon: RotateCw, tone: "plain" },
  { op: "OPTIMIZE", label: "SHRINK SPACE", tooltipKey: "dbOperations.optimizeTooltip", icon: Cpu, tone: "warning" },
  { op: "CHECK", label: "VALIDATE", tooltipKey: "dbOperations.checkTooltip", icon: CheckCircle2, tone: "plain" },
];

// Firebird has no SQL for OPTIMIZE/VALIDATE (sweep and gfix need the services API).
const FIREBIRD_OPERATIONS: OperationButton[] = [
  { op: "ANALYZE", label: "SET STATISTICS", tooltipKey: "dbOperations.analyzeTooltip", icon: Zap, tone: "primary" },
  { op: "REINDEX", label: "REBUILD INDEXES", tooltipKey: "dbOperations.reindexTooltip", icon: RotateCw, tone: "plain" },
];

const TONE_CLASS: Record<OperationButton["tone"], string> = {
  primary: "text-accent-fg bg-accent-solid hover:bg-accent-solid-hover",
  warning: "text-warning bg-warning/10 hover:bg-warning/20 border border-warning/40",
  plain: "text-fg bg-raised hover:bg-hover border border-line",
};

interface DatabaseOperationsTabProps {
  database: string;
  tables?: TableMetadata[];
  onRefreshDatabase?: () => Promise<void> | void;
}

export const DatabaseOperationsTab: React.FC<DatabaseOperationsTabProps> = ({
  database,
  tables: propsTables,
  onRefreshDatabase: _onRefreshDatabase,
}) => {
  const { t } = useTranslation("objects");
  const { tables: storeTables } = useSchemaStore();
  const { safeModeEnabled } = usePreferenceStore();
  const engine = useCapabilitiesStore((state) => state.capabilities?.engine ?? state.engine);
  const isPostgres = engine === "postgres";
  const isOracle = engine === "oracle";
  const isFirebird = engine === "firebird";
  const operations = isPostgres
    ? POSTGRES_OPERATIONS
    : isOracle
      ? ORACLE_OPERATIONS
      : isFirebird
        ? FIREBIRD_OPERATIONS
        : MYSQL_OPERATIONS;
  const optimizeLabel = operations.find((o) => o.op === "OPTIMIZE")?.label ?? "OPTIMIZE TABLE";

  // Las vistas no admiten ANALYZE/OPTIMIZE/CHECK/CHECKSUM.
  const dbTables = (propsTables || storeTables[database] || []).filter((t) => !/VIEW/i.test(t.table_type ?? ""));
  const [selectedTable, setSelectedTable] = useState<string>(
    dbTables.length > 0 ? dbTables[0].name : "",
  );
  // Si la pestaña se abrió antes de que cargaran las tablas, o la elegida ya
  // no existe, usar la primera disponible (es la que el <select> muestra).
  const currentTable = dbTables.some((t) => t.name === selectedTable)
    ? selectedTable
    : dbTables[0]?.name ?? "";
  const [isAllTables, setIsAllTables] = useState(false);
  const [isRunning, setIsRunning] = useState(false);
  const [results, setResults] = useState<TableOperationResult[]>([]);
  const [flushMessage, setFlushMessage] = useState<string | null>(null);
  const [pendingOptimizeOp, setPendingOptimizeOp] = useState<boolean>(false);

  const runOperation = async (op: TableOperation) => {
    setIsRunning(true);
    setFlushMessage(null);
    const targetTables = isAllTables ? dbTables.map((t) => t.name) : [currentTable];
    const newResults: TableOperationResult[] = [];

    for (const tbl of targetTables) {
      try {
        const res = await dbService.executeTableOperation(database, tbl, op);
        newResults.push(res);
      } catch (err: unknown) {
        newResults.push({
          database,
          table: tbl,
          operation: op,
          msg_type: "error",
          msg_text: errorText(err, t("dbOperations.unknownError")),
          duration_ms: 0,
        });
      }
    }
    setResults((prev) => [...newResults, ...prev]);
    setIsRunning(false);
  };

  const handleExecuteOperation = async (op: TableOperation) => {
    if (!isAllTables && !currentTable) return;

    if (op === "OPTIMIZE" && safeModeEnabled) {
      setPendingOptimizeOp(true);
      return;
    }

    await runOperation(op);
  };

  const handleFlush = async (flushType: "TABLES" | "PRIVILEGES" | "STATUS") => {
    setIsRunning(true);
    try {
      const msg = await dbService.executeMaintenanceFlush(flushType);
      setFlushMessage(msg);
      setTimeout(() => setFlushMessage(null), 5000);
    } catch (err: unknown) {
      setFlushMessage(
        t("dbOperations.flushErrorPrefix", { msg: errorText(err, t("dbOperations.flushFailed")) }),
      );
    } finally {
      setIsRunning(false);
    }
  };

  return (
    <div className="pyro-view pyro-database-operations flex-1 flex flex-col p-6 bg-canvas overflow-y-auto space-y-6 select-none min-h-0" data-database-operations>
      {/* Header */}
      <DatabaseScopeBar data-operations-header database={database} tool={t("dbOperations.scopeTool")} />

      {flushMessage && (
        <div className="p-3 border border-line rounded-xl text-success text-xs flex items-center space-x-2">
          <CheckCircle2 className="w-4 h-4 text-success shrink-0" />
          <span>{flushMessage}</span>
        </div>
      )}

      {/* Target Table Selector & Action Cards */}
      <div data-operations-controls className="grid grid-cols-1 sm:grid-cols-3 gap-4">
        {/* Table Selector */}
        <div className="p-4 rounded-xl bg-raised border border-line space-y-3 sm:col-span-1">
          <span className="text-[11px] font-medium text-fg-muted block">
            {t("dbOperations.targetTable")}
          </span>

          <div className="space-y-2">
            <div className="flex items-center space-x-2 text-xs text-fg">
              <input
                type="checkbox"
                id="allTablesCheck"
                checked={isAllTables}
                onChange={(e) => setIsAllTables(e.target.checked)}
                className="rounded bg-elevated border-line text-accent-text focus:ring-0"
              />
              <label htmlFor="allTablesCheck" className="cursor-pointer font-medium">
                {t("dbOperations.allTablesLabel", { count: dbTables.length })}
              </label>
            </div>

            {!isAllTables && (
              <select
                value={currentTable}
                onChange={(e) => setSelectedTable(e.target.value)}
                className="w-full px-3 py-2 bg-canvas border border-line rounded-lg text-xs font-mono text-fg focus:outline-hidden focus:border-accent"
              >
                {dbTables.map((t) => (
                  <option key={t.name} value={t.name}>
                    {t.name}
                  </option>
                ))}
              </select>
            )}
          </div>
        </div>

        {/* Operations Action Panel */}
        <div className="p-4 rounded-xl bg-raised border border-line space-y-3 sm:col-span-2 flex flex-col justify-between">
          <span className="text-[11px] font-medium text-fg-muted block">
            {t("dbOperations.maintenanceActions")}
          </span>

          <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
            {operations.map(({ op, label, tooltipKey, icon: Icon, tone }) => (
              <button
                key={op}
                onClick={() => handleExecuteOperation(op)}
                disabled={isRunning || (!isAllTables && !currentTable)}
                title={t(tooltipKey)}
                className={`px-3 py-2 text-xs font-semibold ${TONE_CLASS[tone]} disabled:opacity-50 rounded-lg transition-colors flex flex-col items-center justify-center space-y-1`}
              >
                <Icon className="w-4 h-4" />
                <span>{label}</span>
              </button>
            ))}
          </div>

          {/* Quick Flush Controls (MariaDB / MySQL only) */}
          {!isPostgres && !isOracle && !isFirebird && (
          <div className="flex items-center space-x-2 pt-2 border-t border-line text-xs">
            <span className="text-fg-subtle font-semibold text-[11px]">Flush:</span>
            <button
              onClick={() => handleFlush("TABLES")}
              disabled={isRunning}
              className="px-2.5 py-1 rounded bg-raised hover:bg-hover text-fg text-[11px] border border-line"
            >
              FLUSH TABLES
            </button>
            <button
              onClick={() => handleFlush("PRIVILEGES")}
              disabled={isRunning}
              className="px-2.5 py-1 rounded bg-raised hover:bg-hover text-fg text-[11px] border border-line"
            >
              FLUSH PRIVILEGES
            </button>
            <button
              onClick={() => handleFlush("STATUS")}
              disabled={isRunning}
              className="px-2.5 py-1 rounded bg-raised hover:bg-hover text-fg text-[11px] border border-line"
            >
              FLUSH STATUS
            </button>
          </div>
          )}
        </div>
      </div>

      {/* Operation Output Results Log */}
      <div data-operations-log className="rounded-xl bg-surface border border-line overflow-hidden">
        <div className="px-5 py-3.5 bg-raised border-b border-line flex items-center justify-between text-xs font-bold text-fg">
          <div className="flex items-center space-x-2">
            <Wrench className="w-4 h-4 text-fg-muted" />
            <span>{t("dbOperations.logTitle")}</span>
          </div>
          <span className="text-[11px] text-fg-subtle font-mono">
            {t("dbOperations.resultsCount", { count: results.length })}
          </span>
        </div>

        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs border-collapse font-mono">
            <thead>
              <tr className="bg-raised text-fg-muted font-semibold border-b border-line text-[11px]">
                <th className="py-2.5 px-4">{t("dbOperations.colTable")}</th>
                <th className="py-2.5 px-4">{t("dbOperations.colOperation")}</th>
                <th className="py-2.5 px-4">{t("dbOperations.colType")}</th>
                <th className="py-2.5 px-4">{t("dbOperations.colServerMsg")}</th>
                <th className="py-2.5 px-4 text-right">{t("dbOperations.colDuration")}</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line text-fg">
              {results.length === 0 ? (
                <tr>
                  <td colSpan={5} className="py-8 text-center text-fg-subtle font-sans">
                    {t("dbOperations.noOperationsYet")}
                  </td>
                </tr>
              ) : (
                results.map((res, idx) => {
                  const isOk = res.msg_text.toLowerCase().includes("ok") || res.msg_type === "status";
                  return (
                    <tr key={idx} className="hover:bg-hover transition-colors">
                      <td className="py-2.5 px-4 font-bold text-fg">{res.table}</td>
                      <td className="py-2.5 px-4 text-accent-text font-semibold">{res.operation}</td>
                      <td className="py-2.5 px-4">
                        <span
                          className={`px-2 py-0.5 rounded text-[11px] font-bold border ${
                            isOk
                              ? "border-line text-success"
                              : "border-line text-danger"
                          }`}
                        >
                          {res.msg_type}
                        </span>
                      </td>
                      <td className="py-2.5 px-4 text-fg">{res.msg_text}</td>
                      <td className="py-2.5 px-4 text-right text-fg-muted">
                        {res.duration_ms} ms
                      </td>
                    </tr>
                  );
                })
              )}
            </tbody>
          </table>
        </div>
      </div>

      <ConfirmModal
        isOpen={pendingOptimizeOp}
        title={t("dbOperations.safeModeOptimizeTitle")}
        message={t("dbOperations.safeModeOptimizeMsg", {
          statement: optimizeLabel,
          target: isAllTables
            ? t("dbOperations.allTablesTarget", { database })
            : `'${currentTable}'`,
        })}
        details={t("dbOperations.safeModeOptimizeDetails")}
        confirmText={t("dbOperations.optimizeConfirm")}
        variant="warning"
        onConfirm={() => {
          setPendingOptimizeOp(false);
          runOperation("OPTIMIZE");
        }}
        onClose={() => setPendingOptimizeOp(false)}
      />
    </div>
  );
};
