import React, { useEffect, useState, useRef } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertCircle,
  AlertTriangle,
  CheckCircle2,
  Copy,
  Download,
  FileSpreadsheet,
  Loader2,
  Play,
  RefreshCw,
  Sparkles,
  Table,
  Zap,
  Link as LinkIcon,
  Check,
  FileCode,
} from "lucide-react";
import { dbService } from "../services/tauriDb";
import {
  exportIndexAdvisorCsv,
  downloadFile,
} from "../services/diagnosticExport";
import type { IndexAdvisorReport } from "../types/database";
import { useUIStore } from "../stores/uiStore";
import { useSchemaStore } from "../stores/schemaStore";
import { EmptyState } from "./ui/Modal";
import { IndexAdvisorScriptModal } from "./IndexAdvisorScriptModal";
import { secondaryBtn, primaryBtn, ghostBtn } from "./ui/styles";
import { DatabaseScopeBar } from "./ui/DatabaseScopeBar";
import { uid } from "../utils/uid";
import { errorText } from "../utils/errors";
import { formatGeneratedSql } from "../services/generatedSql";

interface IndexAdvisorTabProps {
  database: string;
  initialTableName?: string;
  onOpenQueryWithSql?: (sql: string) => void;
}

export const IndexAdvisorTab: React.FC<IndexAdvisorTabProps> = ({
  database,
  initialTableName,
  onOpenQueryWithSql,
}) => {
  const { t } = useTranslation("diagnostics");
  const [report, setReport] = useState<IndexAdvisorReport | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [typeFilter, setTypeFilter] = useState<"ALL" | "REDUNDANT" | "MISSING">("ALL");
  const [selectedTable, setSelectedTable] = useState<string>(initialTableName || "ALL");
  const [searchTerm, setSearchTerm] = useState("");
  const [copiedSql, setCopiedSql] = useState<string | null>(null);
  const [loadingStep, setLoadingStep] = useState(0);
  const [elapsedSeconds, setElapsedSeconds] = useState(0);
  const [showScript, setShowScript] = useState(false);

  const { openTab } = useUIStore();
  const { tables, loadSchemaObjects } = useSchemaStore();
  const dbTables = tables[database] || [];

  const timerRef = useRef<NodeJS.Timeout | null>(null);
  const stepTimerRef = useRef<NodeJS.Timeout | null>(null);

  // Load table list if not loaded
  useEffect(() => {
    if (dbTables.length === 0) {
      loadSchemaObjects(database);
    }
  }, [database, dbTables.length, loadSchemaObjects]);

  // Loading animation timer and step progression
  useEffect(() => {
    if (isLoading) {
      setElapsedSeconds(0);
      setLoadingStep(0);

      timerRef.current = setInterval(() => {
        setElapsedSeconds((prev) => +(prev + 0.1).toFixed(1));
      }, 100);

      stepTimerRef.current = setInterval(() => {
        setLoadingStep((prev) => (prev < 2 ? prev + 1 : prev));
      }, 600);
    } else {
      if (timerRef.current) clearInterval(timerRef.current);
      if (stepTimerRef.current) clearInterval(stepTimerRef.current);
    }

    return () => {
      if (timerRef.current) clearInterval(timerRef.current);
      if (stepTimerRef.current) clearInterval(stepTimerRef.current);
    };
  }, [isLoading]);

  const loadReport = async (tableToAnalyze?: string) => {
    setIsLoading(true);
    setError(null);
    const targetTable = tableToAnalyze !== undefined ? tableToAnalyze : selectedTable;

    try {
      let res: IndexAdvisorReport;
      if (targetTable && targetTable !== "ALL") {
        res = await dbService.analyzeTableIndexes(database, targetTable);
      } else {
        res = await dbService.analyzeDatabaseIndexes(database);
      }
      setReport(res);
    } catch (err: unknown) {
      console.error("Failed to analyze indexes:", err);
      setError(
        errorText(err, t("indexAdvisor.loadError")),
      );
    } finally {
      setIsLoading(false);
    }
  };

  useEffect(() => {
    loadReport(selectedTable);
  }, [database, selectedTable]);

  const handleCopySql = (sql: string) => {
    navigator.clipboard.writeText(sql);
    setCopiedSql(sql);
    setTimeout(() => setCopiedSql(null), 2000);
  };

  const handleOpenInEditor = (sql: string, tableName: string) => {
    const quotedDb = "`" + database.replace(/`/g, "``") + "`";
    const querySql = `${t("indexAdvisor.editorComment", { database, table: tableName })}USE ${quotedDb};\n${sql}\n`;
    openSqlInEditor(formatGeneratedSql(querySql), t("indexAdvisor.optimizeTabTitle", { table: tableName }));
  };

  const openSqlInEditor = (querySql: string, title: string) => {
    if (onOpenQueryWithSql) {
      onOpenQueryWithSql(querySql);
    } else {
      openTab({
        id: `query-${uid()}`,
        title,
        type: "query",
        database,
        queryContent: querySql,
      });
    }
  };

  if (isLoading) {
    const steps = [
      t("indexAdvisor.loading.step1"),
      t("indexAdvisor.loading.step2"),
      t("indexAdvisor.loading.step3"),
    ];

    return (
      <div className="flex-1 flex flex-col items-center justify-center p-8 bg-canvas text-center select-none">
        <div className="max-w-md w-full p-6 rounded-xl bg-surface border border-line shadow-modal space-y-5">
          <div className="relative mx-auto w-16 h-16 rounded-xl bg-accent-soft border border-accent/40 flex items-center justify-center">
            <Sparkles className="w-8 h-8 text-accent-text" />
            <div className="absolute -inset-1 rounded-xl bg-accent-soft animate-ping pointer-events-none" />
          </div>

          <div className="space-y-1">
            <h3 className="text-sm font-semibold text-fg font-mono">
              {t("indexAdvisor.loading.title")}
            </h3>
            <p className="text-[11px] text-fg-muted">{t("indexAdvisor.loading.databaseLabel")}</p>
            <p className="text-base font-semibold text-fg font-mono break-all">{database}</p>
            {selectedTable !== "ALL" && (
              <p className="text-xs text-fg-muted font-mono">{t("indexAdvisor.loading.tableLabel", { table: selectedTable })}</p>
            )}
          </div>

          {/* Dynamic Step Progress Indicator */}
          <div className="space-y-2 text-left">
            {steps.map((step, idx) => {
              const isDone = loadingStep > idx;
              const isCurrent = loadingStep === idx;
              return (
                <div
                  key={idx}
                  className={`flex items-center space-x-2.5 text-xs font-mono p-2 rounded-lg transition-all duration-300 ${
                    isCurrent
                      ? "bg-accent-soft text-accent-text border border-accent/30"
                      : isDone
                      ? "text-success"
                      : "text-fg-subtle"
                  }`}
                >
                  {isDone ? (
                    <CheckCircle2 className="w-3.5 h-3.5 text-success shrink-0" />
                  ) : isCurrent ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin text-fg-muted shrink-0" />
                  ) : (
                    <div className="w-3.5 h-3.5 rounded-full border border-line-strong shrink-0" />
                  )}
                  <span className="truncate">{step}</span>
                </div>
              );
            })}
          </div>

          <div className="flex items-center justify-between text-[11px] font-mono text-fg-subtle pt-2 border-t border-line">
            <span>{t("indexAdvisor.loading.inProgress")}</span>
            <span className="text-accent-text font-semibold">{elapsedSeconds}s</span>
          </div>
        </div>
      </div>
    );
  }

  if (error || !report) {
    return (
      <div className="flex-1 flex flex-col p-6 gap-4 bg-canvas">
        <DatabaseScopeBar database={database} tool={t("indexAdvisor.tool")} />
        <EmptyState
          icon={<AlertTriangle className="w-6 h-6 text-danger" />}
          title={t("indexAdvisor.errorTitle")}
          description={error || t("indexAdvisor.errorDesc")}
          action={
            <button onClick={() => loadReport(selectedTable)} className={secondaryBtn}>
              {t("indexAdvisor.retry")}
            </button>
          }
        />
      </div>
    );
  }

  const filteredRecs = report.recommendations.filter((rec) => {
    if (typeFilter === "REDUNDANT" && !rec.is_redundant) return false;
    if (typeFilter === "MISSING" && rec.is_redundant) return false;
    if (
      searchTerm &&
      !rec.table_name.toLowerCase().includes(searchTerm.toLowerCase()) &&
      !rec.recommendation.toLowerCase().includes(searchTerm.toLowerCase()) &&
      !rec.index_name.toLowerCase().includes(searchTerm.toLowerCase())
    ) {
      return false;
    }
    return true;
  });

  return (
    <div className="pyro-view pyro-index-advisor flex-1 flex flex-col p-6 bg-canvas overflow-y-auto space-y-6 select-none min-h-0" data-index-advisor>
      {/* Header: conexión y base de datos activas, siempre visibles */}
      <DatabaseScopeBar
        database={database}
        tool={t("indexAdvisor.tool")}
        scope={selectedTable === "ALL" ? t("indexAdvisor.allTablesScope") : t("indexAdvisor.tableScope", { table: selectedTable })}
      >
          {/* Table Scope Selector */}
          <div className="flex items-center space-x-1.5 bg-raised border border-line rounded-md px-2 py-1 text-xs">
            <Table className="w-3.5 h-3.5 text-fg-muted" />
            <select
              value={selectedTable}
              onChange={(e) => setSelectedTable(e.target.value)}
              className="bg-transparent text-fg font-mono text-xs focus:outline-none cursor-pointer"
            >
              <option value="ALL" className="bg-surface text-fg">
                {t("indexAdvisor.allTablesOption", { count: report.analyzed_tables_count })}
              </option>
              {dbTables.map((tItem) => (
                <option key={tItem.name} value={tItem.name} className="bg-surface text-fg">
                  {t("indexAdvisor.tableOption", { name: tItem.name })}
                </option>
              ))}
            </select>
          </div>

          <button
            onClick={() => setShowScript(true)}
            disabled={filteredRecs.length === 0}
            title={t("indexAdvisor.sqlScriptTitle")}
            className={primaryBtn}
          >
            <FileCode className="w-3.5 h-3.5" />
            <span>{t("indexAdvisor.sqlScriptBtn", { count: filteredRecs.length })}</span>
          </button>

          <button
            onClick={() => exportIndexAdvisorCsv(report)}
            title={t("indexAdvisor.exportCsvTitle")}
            className={ghostBtn}
          >
            <FileSpreadsheet className="w-3.5 h-3.5" />
            <span>CSV</span>
          </button>

          <button
            onClick={() =>
              downloadFile(
                JSON.stringify(report, null, 2),
                `index_advisor_${database}_${Date.now()}.json`,
                "application/json",
              )
            }
            title={t("indexAdvisor.exportJsonTitle")}
            className="p-1.5 text-fg-muted hover:text-fg bg-raised hover:bg-hover border border-line rounded-md transition-colors"
          >
            <Download className="w-4 h-4" />
          </button>

          <button
            onClick={() => loadReport(selectedTable)}
            title={t("indexAdvisor.reanalyzeTitle")}
            className="p-1.5 text-fg-muted hover:text-fg bg-raised hover:bg-hover border border-line rounded-md transition-colors"
          >
            <RefreshCw className="w-4 h-4 text-accent-text" />
          </button>
      </DatabaseScopeBar>

      {/* Advisor Disclaimer Banner */}
      <div data-index-safety className="p-3.5 rounded-xl bg-raised border border-line flex items-center justify-between text-xs text-fg shrink-0">
        <div className="flex items-center space-x-2.5">
          <AlertCircle className="w-4 h-4 text-accent-text shrink-0" />
          <span>
            <strong>{t("indexAdvisor.safetyNote")}</strong> {t("indexAdvisor.safetyDesc1")} <code className="px-1 py-0.5 rounded bg-elevated font-mono text-accent-text">ALTER TABLE</code> {t("indexAdvisor.safetyDesc2")}
          </span>
        </div>
      </div>

      {/* Overview Stat Cards */}
      <div data-index-summary className="grid grid-cols-1 sm:grid-cols-4 gap-4 shrink-0">
        <div className="p-4 rounded-xl bg-surface border border-line flex items-center justify-between">
          <div>
            <span className="text-xs text-fg-muted font-medium">{t("indexAdvisor.cards.analyzedTables")}</span>
            <h3 className="text-lg font-semibold text-fg font-mono mt-1">
              {report.analyzed_tables_count}
            </h3>
          </div>
          <div className="w-10 h-10 rounded-lg border border-line flex items-center justify-center text-fg-muted">
            <Table className="w-5 h-5" />
          </div>
        </div>

        <div className="p-4 rounded-xl bg-surface border border-line flex items-center justify-between">
          <div>
            <span className="text-xs text-fg-muted font-medium">{t("indexAdvisor.cards.redundant")}</span>
            <h3 className={`text-lg font-semibold font-mono mt-1 ${
              report.redundant_indexes_count > 0 ? "text-warning" : "text-success"
            }`}>
              {report.redundant_indexes_count}
            </h3>
          </div>
          <div className="w-10 h-10 rounded-lg border border-line flex items-center justify-center text-warning">
            <Zap className="w-5 h-5" />
          </div>
        </div>

        <div className="p-4 rounded-xl bg-surface border border-line flex items-center justify-between">
          <div>
            <span className="text-xs text-fg-muted font-medium">{t("indexAdvisor.cards.missingFk")}</span>
            <h3 className={`text-lg font-semibold font-mono mt-1 ${
              report.missing_indexes_count > 0 ? "text-accent-text" : "text-success"
            }`}>
              {report.missing_indexes_count}
            </h3>
          </div>
          <div className="w-10 h-10 rounded-lg bg-accent-soft border border-accent/30 flex items-center justify-center text-accent-text">
            <LinkIcon className="w-5 h-5" />
          </div>
        </div>

        <div className="p-4 rounded-xl bg-surface border border-line flex items-center justify-between">
          <div>
            <span className="text-xs text-fg-muted font-medium">{t("indexAdvisor.cards.total")}</span>
            <h3 className="text-lg font-semibold text-fg font-mono mt-1">
              {report.recommendations.length}
            </h3>
          </div>
          <div className="w-10 h-10 rounded-lg border border-line flex items-center justify-center text-success">
            <CheckCircle2 className="w-5 h-5" />
          </div>
        </div>
      </div>

      {/* Filter and Search Bar */}
      <div data-index-filters className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 shrink-0">
        <div className="flex items-center space-x-2">
          <button
            onClick={() => setTypeFilter("ALL")}
            className={`px-3 py-1.5 rounded-lg text-xs font-semibold font-mono transition-colors ${
              typeFilter === "ALL"
                ? "bg-accent-solid text-accent-fg"
                : "bg-raised text-fg-muted hover:text-fg"
            }`}
          >
            {t("indexAdvisor.filters.all", { count: report.recommendations.length })}
          </button>
          <button
            onClick={() => setTypeFilter("REDUNDANT")}
            className={`px-3 py-1.5 rounded-lg text-xs font-semibold font-mono transition-colors ${
              typeFilter === "REDUNDANT"
                ? "bg-accent-solid text-accent-fg"
                : "bg-raised text-fg-muted hover:text-fg"
            }`}
          >
            {t("indexAdvisor.filters.redundant", { count: report.redundant_indexes_count })}
          </button>
          <button
            onClick={() => setTypeFilter("MISSING")}
            className={`px-3 py-1.5 rounded-lg text-xs font-semibold font-mono transition-colors ${
              typeFilter === "MISSING"
                ? "bg-accent-solid text-accent-fg"
                : "bg-raised text-fg-muted hover:text-fg"
            }`}
          >
            {t("indexAdvisor.filters.missing", { count: report.missing_indexes_count })}
          </button>
        </div>

        <input
          type="text"
          placeholder={t("indexAdvisor.filters.searchPlaceholder")}
          value={searchTerm}
          onChange={(e) => setSearchTerm(e.target.value)}
          className="px-3 py-1.5 bg-raised border border-line rounded-lg text-xs text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent/50 w-64"
        />
      </div>

      {/* Recommendations Cards List */}
      <section data-index-recommendations className="min-w-0">
      {filteredRecs.length === 0 ? (
        <div className="flex-1 flex flex-col items-center justify-center p-12 bg-surface border border-line rounded-xl text-center space-y-3">
          <CheckCircle2 className="w-12 h-12 text-success" />
          <h3 className="text-sm font-semibold text-fg">{t("indexAdvisor.emptyTitle")}</h3>
          <p className="text-xs text-fg-muted max-w-md">
            {report.recommendations.length === 0
              ? t("indexAdvisor.emptyClean")
              : t("indexAdvisor.emptyFiltered")}
          </p>
        </div>
      ) : (
        <div className="space-y-4">
          {filteredRecs.map((rec, idx) => (
            <div
              key={idx}
              className="p-5 rounded-xl bg-surface border border-line space-y-4 shadow-lg hover:border-line-strong transition-all"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center space-x-2.5">
                  <span
                    className={`px-2.5 py-0.5 rounded text-[11px] font-bold font-mono ${
                      rec.is_redundant
                        ? "text-warning border border-line"
                        : "text-info border border-line"
                    }`}
                  >
                    {rec.is_redundant ? t("indexAdvisor.rec.redundant") : t("indexAdvisor.rec.missing")}
                  </span>
                  <span className="font-mono text-sm font-bold text-fg">
                    {rec.table_name}.{rec.index_name}
                  </span>
                </div>

                <div className="flex items-center space-x-2">
                  <button
                    onClick={() => handleCopySql(rec.sql_proposal)}
                    className="flex items-center space-x-1.5 px-3 py-1 bg-raised hover:bg-hover border border-line rounded text-fg hover:text-fg transition-colors text-xs font-mono"
                  >
                    {copiedSql === rec.sql_proposal ? (
                      <>
                        <Check className="w-3.5 h-3.5 text-success" />
                        <span className="text-success">{t("indexAdvisor.rec.copied")}</span>
                      </>
                    ) : (
                      <>
                        <Copy className="w-3.5 h-3.5" />
                        <span>{t("indexAdvisor.rec.copySql")}</span>
                      </>
                    )}
                  </button>

                  <button
                    onClick={() => handleOpenInEditor(rec.sql_proposal, rec.table_name)}
                    className="flex items-center space-x-1.5 px-3 py-1 bg-accent-soft hover:bg-hover border border-accent/40 rounded text-accent-text font-semibold transition-colors text-xs font-mono"
                  >
                    <Play className="w-3.5 h-3.5" />
                    <span>{t("indexAdvisor.rec.openInQuery")}</span>
                  </button>
                </div>
              </div>

              <div className="text-xs text-fg space-y-1">
                <p className="font-semibold text-fg">{rec.recommendation}</p>
                <p className="text-fg-muted leading-relaxed">{rec.reason}</p>
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs font-mono">
                <div className="p-2.5 rounded-lg bg-surface border border-line">
                  <strong className="text-success">{t("indexAdvisor.rec.estimatedBenefit")}</strong>{" "}
                  <span className="text-fg">{rec.estimated_benefit}</span>
                </div>
                <div className="p-2.5 rounded-lg bg-surface border border-line">
                  <strong className="text-warning">{t("indexAdvisor.rec.potentialCost")}</strong>{" "}
                  <span className="text-fg">{rec.potential_cost}</span>
                </div>
              </div>

              <div className="space-y-1">
                <span className="text-[11px] font-bold text-fg-subtle font-mono">
                  {t("indexAdvisor.rec.sqlProposal")}
                </span>
                <div className="p-3 bg-canvas border border-line rounded-lg font-mono text-xs text-accent-text overflow-x-auto">
                  <code>{rec.sql_proposal}</code>
                </div>
              </div>
            </div>
          ))}
        </div>
      )}
      </section>

      <IndexAdvisorScriptModal
        isOpen={showScript}
        onClose={() => setShowScript(false)}
        report={report}
        recommendations={filteredRecs}
        scopeLabel={selectedTable === "ALL" ? undefined : t("indexAdvisor.tableScope", { table: selectedTable })}
        onOpenInEditor={(sql) => openSqlInEditor(formatGeneratedSql(sql), t("indexAdvisor.indexesTabTitle", { database }))}
      />
    </div>
  );
};
