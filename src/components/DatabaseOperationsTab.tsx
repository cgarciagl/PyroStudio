import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { CheckCircle2, Wrench } from "lucide-react";
import { dbService } from "../services/tauriDb";
import { useSchemaStore } from "../stores/schemaStore";
import { usePreferenceStore } from "../stores/preferenceStore";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import type { TableMetadata, TableOperationResult } from "../types/database";
import { ConfirmModal } from "./ConfirmModal";
import { Segmented, SettingGroup, SettingRow } from "./settings/controls";
import { Spinner } from "./ui/Modal";
import { secondaryBtn, selectClass } from "./ui/styles";
import { DatabaseScopeBar } from "./ui/DatabaseScopeBar";
import { errorText } from "../utils/errors";

type TableOperation = "ANALYZE" | "OPTIMIZE" | "CHECK" | "REPAIR" | "CHECKSUM" | "VACUUM" | "REINDEX";

interface OperationButton {
  op: TableOperation;
  /** The statement, as the server knows it. */
  label: string;
  titleKey:
    | "dbOperations.analyzeTitle"
    | "dbOperations.optimizeTitle"
    | "dbOperations.checkTitle"
    | "dbOperations.checksumTitle"
    | "dbOperations.vacuumTitle"
    | "dbOperations.reindexTitle";
  tooltipKey:
    | "dbOperations.analyzeTooltip"
    | "dbOperations.optimizeTooltip"
    | "dbOperations.checkTooltip"
    | "dbOperations.checksumTooltip"
    | "dbOperations.vacuumTooltip"
    | "dbOperations.vacuumFullTooltip"
    | "dbOperations.reindexTooltip";
}

// OPTIMIZE is the heavy rewrite on both engines (VACUUM FULL in PostgreSQL),
// so it keeps the safe-mode confirmation.
const MYSQL_OPERATIONS: OperationButton[] = [
  { op: "ANALYZE", label: "ANALYZE TABLE", titleKey: "dbOperations.analyzeTitle", tooltipKey: "dbOperations.analyzeTooltip" },
  { op: "OPTIMIZE", label: "OPTIMIZE TABLE", titleKey: "dbOperations.optimizeTitle", tooltipKey: "dbOperations.optimizeTooltip" },
  { op: "CHECK", label: "CHECK TABLE", titleKey: "dbOperations.checkTitle", tooltipKey: "dbOperations.checkTooltip" },
  { op: "CHECKSUM", label: "CHECKSUM", titleKey: "dbOperations.checksumTitle", tooltipKey: "dbOperations.checksumTooltip" },
];

const POSTGRES_OPERATIONS: OperationButton[] = [
  { op: "ANALYZE", label: "ANALYZE", titleKey: "dbOperations.analyzeTitle", tooltipKey: "dbOperations.analyzeTooltip" },
  { op: "VACUUM", label: "VACUUM", titleKey: "dbOperations.vacuumTitle", tooltipKey: "dbOperations.vacuumTooltip" },
  { op: "OPTIMIZE", label: "VACUUM FULL", titleKey: "dbOperations.optimizeTitle", tooltipKey: "dbOperations.vacuumFullTooltip" },
  { op: "REINDEX", label: "REINDEX", titleKey: "dbOperations.reindexTitle", tooltipKey: "dbOperations.reindexTooltip" },
];

const ORACLE_OPERATIONS: OperationButton[] = [
  { op: "ANALYZE", label: "GATHER STATS", titleKey: "dbOperations.analyzeTitle", tooltipKey: "dbOperations.analyzeTooltip" },
  { op: "REINDEX", label: "REBUILD INDEXES", titleKey: "dbOperations.reindexTitle", tooltipKey: "dbOperations.reindexTooltip" },
  { op: "OPTIMIZE", label: "SHRINK SPACE", titleKey: "dbOperations.optimizeTitle", tooltipKey: "dbOperations.optimizeTooltip" },
  { op: "CHECK", label: "VALIDATE", titleKey: "dbOperations.checkTitle", tooltipKey: "dbOperations.checkTooltip" },
];

// Firebird has no SQL for OPTIMIZE/VALIDATE (sweep and gfix need the services API).
const FIREBIRD_OPERATIONS: OperationButton[] = [
  { op: "ANALYZE", label: "SET STATISTICS", titleKey: "dbOperations.analyzeTitle", tooltipKey: "dbOperations.analyzeTooltip" },
  { op: "REINDEX", label: "REBUILD INDEXES", titleKey: "dbOperations.reindexTitle", tooltipKey: "dbOperations.reindexTooltip" },
];

// Same operations the backend runs for SQL Server (operations.rs).
const SQLSERVER_OPERATIONS: OperationButton[] = [
  { op: "ANALYZE", label: "UPDATE STATISTICS", titleKey: "dbOperations.analyzeTitle", tooltipKey: "dbOperations.analyzeTooltip" },
  { op: "OPTIMIZE", label: "REBUILD INDEXES", titleKey: "dbOperations.reindexTitle", tooltipKey: "dbOperations.reindexTooltip" },
  { op: "CHECK", label: "DBCC CHECKTABLE", titleKey: "dbOperations.checkTitle", tooltipKey: "dbOperations.checkTooltip" },
];

const FLUSH_OPERATIONS = [
  { type: "TABLES", descriptionKey: "dbOperations.flushTablesDesc" },
  { type: "PRIVILEGES", descriptionKey: "dbOperations.flushPrivilegesDesc" },
  { type: "STATUS", descriptionKey: "dbOperations.flushStatusDesc" },
] as const;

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
  const isSqlServer = engine === "sqlserver";
  const operations = isPostgres
    ? POSTGRES_OPERATIONS
    : isOracle
      ? ORACLE_OPERATIONS
      : isFirebird
        ? FIREBIRD_OPERATIONS
        : isSqlServer
          ? SQLSERVER_OPERATIONS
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
  const [running, setRunning] = useState<string | null>(null);
  const isRunning = running !== null;
  const [results, setResults] = useState<TableOperationResult[]>([]);
  const [flushMessage, setFlushMessage] = useState<string | null>(null);
  const [pendingOptimizeOp, setPendingOptimizeOp] = useState<boolean>(false);

  const runOperation = async (op: TableOperation) => {
    setRunning(op);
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
    setRunning(null);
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
    setRunning(flushType);
    try {
      const msg = await dbService.executeMaintenanceFlush(flushType);
      setFlushMessage(msg);
      setTimeout(() => setFlushMessage(null), 5000);
    } catch (err: unknown) {
      setFlushMessage(
        t("dbOperations.flushErrorPrefix", { msg: errorText(err, t("dbOperations.flushFailed")) }),
      );
    } finally {
      setRunning(null);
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

      <div data-operations-controls className="grid grid-cols-1 lg:grid-cols-2 gap-5 items-start">
        <div className="space-y-5 min-w-0">
          <SettingGroup title={t("dbOperations.targetTable")}>
            <SettingRow
              title={t("dbOperations.applyTo")}
              below={
                !isAllTables && (
                  <select
                    value={currentTable}
                    onChange={(e) => setSelectedTable(e.target.value)}
                    aria-label={t("dbOperations.colTable")}
                    className={`${selectClass} font-mono`}
                  >
                    {dbTables.map((t) => (
                      <option key={t.name} value={t.name}>
                        {t.name}
                      </option>
                    ))}
                  </select>
                )
              }
            >
              <Segmented
                label={t("dbOperations.applyTo")}
                value={isAllTables}
                options={[
                  { value: false, label: t("dbOperations.oneTable") },
                  { value: true, label: t("dbOperations.allTablesLabel", { count: dbTables.length }) },
                ]}
                onChange={setIsAllTables}
              />
            </SettingRow>
          </SettingGroup>

          {/* MariaDB / MySQL only */}
          {!isPostgres && !isOracle && !isFirebird && !isSqlServer && (
            <SettingGroup title={t("dbOperations.serverGroup")} description={t("dbOperations.serverGroupDesc")}>
              {FLUSH_OPERATIONS.map(({ type, descriptionKey }) => (
                <SettingRow key={type} title={t(descriptionKey)}>
                  <button type="button" onClick={() => handleFlush(type)} disabled={isRunning} className={`${secondaryBtn} font-mono`}>
                    {running === type && <Spinner className="w-3.5 h-3.5" />}
                    FLUSH {type}
                  </button>
                </SettingRow>
              ))}
            </SettingGroup>
          )}
        </div>

        <SettingGroup title={t("dbOperations.maintenanceActions")}>
          {operations.map(({ op, label, titleKey, tooltipKey }) => (
            <SettingRow key={op} title={t(titleKey)} description={t(tooltipKey)}>
              <button
                type="button"
                onClick={() => handleExecuteOperation(op)}
                disabled={isRunning || (!isAllTables && !currentTable)}
                className={`${secondaryBtn} font-mono`}
              >
                {running === op && <Spinner className="w-3.5 h-3.5" />}
                {label}
              </button>
            </SettingRow>
          ))}
        </SettingGroup>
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
