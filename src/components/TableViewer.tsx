import React, { useEffect, useState } from "react";
import { keyedTitle } from "../utils/tabTitle";
import { useTranslation } from "react-i18next";
import { formatExportProgress } from "../utils/exportProgress";
import {
  Key,
  FileSpreadsheet,
  Upload,
  Loader2,
  Plus,
  RefreshCw,
  CheckCircle2,
  AlertCircle,
  FileCode2,
  Database,
  ChevronDown,
  FlaskConical,
  GitCompareArrows,
  NotebookPen,
} from "lucide-react";
import { useDdlBuilder } from "../services/ddl";
import { SQL_LITERALS, qualifiedTable } from "../services/sqlLiterals";
import { ghostBtn, menuItem, menuPanel, menuSeparator, tabClass } from "./ui/styles";
import type {
  ColumnMetadata,
  TableMetadata,
} from "../types/database";
import { dbService } from "../services/tauriDb";
import { useUIStore } from "../stores/uiStore";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { DataGridCanvas } from "./DataGridCanvas";
import { ConfirmModal } from "./ConfirmModal";
import { IndexAdvisorScriptModal } from "./IndexAdvisorScriptModal";
import { uid } from "../utils/uid";
import { errorText } from "../utils/errors";
import { formatBytes } from "../utils/formatBytes";
import { useTableMetadata, type InspectorTab } from "./tableViewer/useTableMetadata";
import { useTableExport } from "./tableViewer/useTableExport";
import { AdvisorPanel } from "./tableViewer/AdvisorPanel";
import { ForeignKeysPanel } from "./tableViewer/ForeignKeysPanel";
import { TriggersPanel } from "./tableViewer/TriggersPanel";
import { StatisticsPanel } from "./tableViewer/StatisticsPanel";
import { DdlPanel } from "./tableViewer/DdlPanel";
import { StructurePanel } from "./tableViewer/StructurePanel";
import { OptionsPanel } from "./tableViewer/OptionsPanel";
import { TableProfileView } from "./explore/TableProfileView";
import { formatGeneratedSql } from "../services/generatedSql";
import { formatDecimal, uiLocale } from "../i18n/format";

const PythonNotebookModal = React.lazy(() => import("./explore/PythonNotebookModal").then(m => ({ default: m.PythonNotebookModal })));
const TablePivotView = React.lazy(() => import("./explore/TablePivotView").then(m => ({ default: m.TablePivotView })));
const TableChartView = React.lazy(() => import("./explore/TableChartView").then(m => ({ default: m.TableChartView })));
const ExcelImportModal = React.lazy(() => import("./ExcelImportModal").then(m => ({ default: m.ExcelImportModal })));
const TestDataModal = React.lazy(() => import("./TestDataModal").then(m => ({ default: m.TestDataModal })));
const AddColumnModal = React.lazy(() => import("./AddColumnModal").then(m => ({ default: m.AddColumnModal })));
const EditColumnModal = React.lazy(() => import("./EditColumnModal").then(m => ({ default: m.EditColumnModal })));
const PrimaryKeyEditor = React.lazy(() => import("./PrimaryKeyEditor").then(m => ({ default: m.PrimaryKeyEditor })));
const DesignDropColumn = React.lazy(() => import("./DesignDropColumn").then(m => ({ default: m.DesignDropColumn })));
const ForeignKeyEditor = React.lazy(() => import("./ForeignKeyEditor").then(m => ({ default: m.ForeignKeyEditor })));
const IndexManagerTab = React.lazy(() => import("./IndexManagerTab").then(m => ({ default: m.IndexManagerTab })));

interface TableViewerProps {
  database: string;
  table: TableMetadata;
  onRefreshTable?: () => void;
  onTableDeleted?: (dbName: string, tableName: string) => void;
  onOpenCreateTrigger?: (dbName: string, tableName?: string) => void;
  /** WHERE condition applied to the data grid on load (foreign key jumps). */
  initialFilter?: string;
  /** Incremented by the host when the table is modified externally (e.g. TRUNCATE). */
  refreshToken?: number;
}


/** The value while `isActive`; out of it, the last one that was seen. */
function useWhile<T>(isActive: boolean, value: T): T {
  const [seen, setSeen] = useState(value);
  if (isActive && seen !== value) setSeen(value);
  return isActive ? value : seen;
}

export const TableViewer: React.FC<TableViewerProps> = ({
  database,
  table,
  onRefreshTable,
  onTableDeleted: _onTableDeleted,
  onOpenCreateTrigger,
  initialFilter,
  refreshToken = 0,
}) => {
  const { t } = useTranslation(["tableViewer", "explore"]);
  const { openSqlExportModal, openTab } = useUIStore();
  const [activeTab, setActiveTab] = useState<InspectorTab>("data");
  const [isImportModalOpen, setIsImportModalOpen] = useState(false);
  const [isTestDataOpen, setIsTestDataOpen] = useState(false);
  // Bumped to reload the data grid (generated/imported rows, structure changes).
  const [gridVersion, setGridVersion] = useState(0);
  const reloadGrid = () => setGridVersion((v) => v + 1);
  // Bumped when the rows or the columns changed, for the views that add them up.
  const [dataVersion, setDataVersion] = useState(0);
  const reloadData = () => {
    reloadGrid();
    setDataVersion((v) => v + 1);
  };
  // Condition of the grid: a foreign key jump, or the rows behind a figure of the profile.
  const [gridFilter, setGridFilter] = useState(initialFilter);
  // Kept mounted once opened, so going to the rows and back does not read them again.
  const [isProfileOpen, setIsProfileOpen] = useState(false);
  // Columns to chart; `id` restarts the chart when others are asked for.
  const [chartRequest, setChartRequest] = useState<{ id: number; columns: string[] } | null>(null);
  const [isPivotOpen, setIsPivotOpen] = useState(false);
  // A view out of sight waits to be seen: reading a large table again takes time.
  const version = `${dataVersion}-${refreshToken}`;
  const profileVersion = useWhile(activeTab === "profile", version);
  const chartVersion = useWhile(activeTab === "chart", version);
  const pivotVersion = useWhile(activeTab === "pivot", version);
  const [isPythonOpen, setIsPythonOpen] = useState(false);
  const [isAddColumnOpen, setIsAddColumnOpen] = useState(false);
  // SQLite cannot add a primary key with ALTER TABLE, so the 1-click offer is MySQL-only.
  const engine = useDdlBuilder().engine;
  const canOfferPrimaryKey = engine !== "sqlite";
  const [isPkEditorOpen, setIsPkEditorOpen] = useState(false);
  // SQLite and DuckDB drops go through the designer engine (rebuild when DROP COLUMN cannot).
  const [designColumnToDrop, setDesignColumnToDrop] = useState<string | null>(null);
  const [fkAction, setFkAction] = useState<{ kind: "add" } | { kind: "drop"; name: string } | null>(null);
  const [addColumnPreset, setAddColumnPreset] = useState<"auto_increment_pk" | "none">("none");
  const [editingColumn, setEditingColumn] = useState<ColumnMetadata | null>(null);
  const [showAdvisorScript, setShowAdvisorScript] = useState(false);
  const [columnToDelete, setColumnToDelete] = useState<string | null>(null);
  const [actionStatus, setActionStatus] = useState<{ success?: boolean; message?: string } | null>(null);

  /** Transient status line in the header (success or error). */
  const flashStatus = (success: boolean, message: string, ms = success ? 4000 : 6000) => {
    setActionStatus({ success, message });
    setTimeout(() => setActionStatus(null), ms);
  };
  const showLoadError = (what: string, err: unknown) => flashStatus(false, `${what}: ${errorText(err)}`);

  const {
    columns,
    primaryKeyColumns,
    isLoadingCols,
    inspectorDetails,
    isLoadingInspector,
    advisorReport: tableAdvisorReport,
    isLoadingAdvisor: isLoadingTableAdvisor,
    fetchColumns,
    fetchInspectorDetails,
    fetchAdvisorReport,
    afterSchemaChange: refreshMetadata,
    invalidateIndexes,
  } = useTableMetadata(database, table.name, activeTab, showLoadError);
  // Added, renamed or dropped columns: what was chosen may no longer exist.
  const columnNames = columns.map((c) => c.name).join("\n");

  const { isExporting, exportProgress, exportSummary, exportTable } = useTableExport(
    database,
    table.name,
    table.rows_count,
    (message) => flashStatus(false, message),
  );

  /** After any structural change: metadata, cached advice and the data grid. */
  const afterSchemaChange = () => {
    refreshMetadata();
    reloadData();
    onRefreshTable?.();
  };

  const openAddColumn = (preset: "auto_increment_pk" | "none") => {
    setAddColumnPreset(preset);
    setIsAddColumnOpen(true);
  };
  const openAddPrimaryKey = () => openAddColumn("auto_increment_pk");

  const handleDeleteColumn = (columnName: string) => {
    if (engine === "sqlite" || engine === "duckdb") setDesignColumnToDrop(columnName);
    else setColumnToDelete(columnName);
  };

  const executeDeleteColumn = async () => {
    if (!columnToDelete) return;
    const colName = columnToDelete;
    setColumnToDelete(null);
    try {
      const rules = SQL_LITERALS[engine];
      // Firebird writes `DROP <column>`, without the COLUMN keyword.
      const dropKeyword = engine === "firebird" ? "DROP" : "DROP COLUMN";
      await dbService.executeConfirmedQuery(
        `ALTER TABLE ${qualifiedTable(rules, database, table.name)} ${dropKeyword} ${rules.quoteIdentifier(colName)};`,
        database,
      );
      flashStatus(true, t("viewer.dropColumnSuccess", { col: colName }));
      afterSchemaChange();
    } catch (err: unknown) {
      flashStatus(false, errorText(err, t("viewer.dropColumnError")));
    }
  };

  const openTabPanel = (tab: InspectorTab) => {
    if (tab === "profile") setIsProfileOpen(true);
    if (tab === "pivot") setIsPivotOpen(true);
    if (tab === "chart") setChartRequest((current) => current ?? { id: 0, columns: [] });
    setActiveTab(tab);
  };
  const chartTheseColumns = (names: string[]) => {
    setChartRequest((current) => ({ id: (current?.id ?? 0) + 1, columns: names }));
    setActiveTab("chart");
  };
  const showRows = (filter: string) => {
    setGridFilter(filter);
    reloadGrid();
    setActiveTab("data");
  };

  const [openMenu, setOpenMenu] = useState<"transfer" | "more" | null>(null);

  useEffect(() => {
    if (!openMenu) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpenMenu(null);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [openMenu]);

  const primaryTabs: { id: InspectorTab; label: string }[] = [
    { id: "data", label: t("viewer.tabs.data") },
    { id: "profile", label: t("explore:profile.tab") },
    { id: "chart", label: t("explore:chart.tab") },
    { id: "pivot", label: t("explore:pivot.tab") },
    { id: "structure", label: t("viewer.tabs.structure", { count: columns.length }) },
    { id: "indexes", label: t("viewer.tabs.indexes") },
    {
      id: "foreign_keys",
      label: inspectorDetails ? t("viewer.tabs.foreignKeysCount", { count: inspectorDetails.foreign_keys.length }) : t("viewer.tabs.foreignKeys"),
    },
    { id: "ddl", label: t("viewer.tabs.ddl") },
  ];
  const advisorCount = tableAdvisorReport?.recommendations?.length ?? 0;
  const supportsFeature = useCapabilitiesStore((state) => state.supportsFeature);
  const secondaryTabs: { id: InspectorTab; label: string }[] = [
    {
      id: "triggers",
      label: inspectorDetails ? t("viewer.tabs.triggersCount", { count: inspectorDetails.triggers.length }) : t("viewer.tabs.triggers"),
    },
    { id: "statistics", label: t("viewer.tabs.statistics") },
    // Engine, charset, AUTO_INCREMENT, row format…: MariaDB/MySQL base tables only.
    ...(engine !== "sqlite" && engine !== "duckdb" && table.table_type !== "VIEW"
      ? [{ id: "options" as const, label: t("viewer.tabs.options") }]
      : []),
    ...(supportsFeature("indexAdvisor")
      ? [{ id: "advisor" as const, label: advisorCount ? t("viewer.tabs.advisorCount", { count: advisorCount }) : t("viewer.tabs.advisor") }]
      : []),
  ];
  const activeSecondary = secondaryTabs.find((t) => t.id === activeTab);

  return (
    <div
    className={`pyro-view flex-1 flex flex-col h-full overflow-hidden transition-colors bg-surface text-fg`}
    >
      {/* One row on wide windows, two on narrow ones: database and table, its views
          (secondary ones under "Más") and import/export */}
      <div
        data-view-toolbar
        data-inspector-toolbar
        className="relative z-40 px-4 pt-1.5 xl:pt-0 border-b flex flex-wrap xl:flex-nowrap items-center gap-x-3 text-xs select-none bg-surface border-line"
      >
        <span
          data-active-db
          data-empty={!database ? "true" : undefined}
          className="flex items-center gap-1.5 min-w-0 max-w-[14rem] xl:max-w-[10rem] shrink-0 text-xs"
          title={database ? `${t("viewer.activeDbTooltip")}: ${database}` : t("viewer.activeDbTooltip")}
        >
          <Database className="w-3.5 h-3.5 shrink-0" />
          <span className="truncate font-mono">{database}</span>
        </span>

        <h1
          className="flex-1 xl:flex-initial text-sm font-semibold font-mono truncate min-w-[5rem] xl:max-w-[16rem] text-fg"
          title={[
            database ? `${database}.${table.name}` : table.name,
            table.rows_count !== null && table.rows_count !== undefined
              ? t("viewer.rowsApprox", { count: table.rows_count.toLocaleString(uiLocale()) })
              : null,
            table.data_length ? formatBytes(table.data_length) : null,
            table.table_type,
            table.engine,
            table.collation,
          ]
            .filter(Boolean)
            .join(" · ")}
        >
          {table.name}
        </h1>

        <div data-inspector-tabs className="order-last basis-full xl:order-none xl:basis-0 grow flex items-center gap-1 min-w-0">
          <div className="flex items-center gap-1 xl:max-2xl:gap-0 overflow-x-auto scrollbar-none min-w-0">
          {primaryTabs.map((t) => (
            <button key={t.id} onClick={() => openTabPanel(t.id)} className={tabClass(activeTab === t.id)}>
              {t.label}
            </button>
          ))}
          {activeSecondary && (
            <button className={tabClass(true)}>{activeSecondary.label}</button>
          )}
          </div>
          {/* Outside the scroll container so the dropdown is not clipped */}
          <div className="relative shrink-0">
            <button
              onClick={() => setOpenMenu(openMenu === "more" ? null : "more")}
              className={`${tabClass(false)} flex items-center gap-1`}
            >
              {t("viewer.moreTabs")} <ChevronDown className="w-3 h-3 opacity-60" />
            </button>
            {openMenu === "more" && (
              <>
                <div className="fixed inset-0 z-40" onClick={() => setOpenMenu(null)} />
                <div className={`${menuPanel} left-0 right-auto`}>
                  {secondaryTabs.map((t) => (
                    <button
                      key={t.id}
                      className={menuItem}
                      onClick={() => {
                        setOpenMenu(null);
                        setActiveTab(t.id);
                        if (t.id === "advisor") fetchAdvisorReport();
                      }}
                    >
                      {t.label}
                    </button>
                  ))}
                </div>
              </>
            )}
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {/* Transient status: one neutral line, color only on the icon */}
          {isExporting && exportProgress ? (
            <span role="status" aria-live="polite" className="flex items-center gap-1.5 text-[11px] text-fg-muted font-mono">
              <Loader2 className="w-3.5 h-3.5 animate-spin text-fg-muted" />
              {formatExportProgress(exportProgress, table.rows_count)}
            </span>
          ) : exportSummary ? (
            <span className="flex items-center gap-1.5 text-[11px] text-fg-muted font-mono">
              <CheckCircle2 className="w-3.5 h-3.5 text-success" />
              {t("viewer.exportedSummary", { rows: exportSummary.total_rows.toLocaleString(uiLocale()), kb: formatDecimal((exportSummary.file_size_bytes / 1024), 1) })}
            </span>
          ) : actionStatus ? (
            <span className="flex items-center gap-1.5 text-[11px] text-fg-muted font-mono max-w-xs truncate" title={actionStatus.message}>
              {actionStatus.success ? (
                <CheckCircle2 className="w-3.5 h-3.5 shrink-0 text-success" />
              ) : (
                <AlertCircle className="w-3.5 h-3.5 shrink-0 text-danger" />
              )}
              <span className="truncate">{actionStatus.message}</span>
            </span>
          ) : null}

          <div className="relative">
            <button
              onClick={() => setOpenMenu(openMenu === "transfer" ? null : "transfer")}
              disabled={isExporting}
              className={ghostBtn}
            >
              <span>{t("viewer.transferMenu")}</span>
              <ChevronDown className="w-3.5 h-3.5 opacity-60" />
            </button>
            {openMenu === "transfer" && (
              <>
                <div className="fixed inset-0 z-40" onClick={() => setOpenMenu(null)} />
                <div className={menuPanel}>
                  <button className={menuItem} onClick={() => { setOpenMenu(null); exportTable(); }}>
                    <FileSpreadsheet className="w-3.5 h-3.5 opacity-70" /> {t("viewer.exportExcelCsv")}
                  </button>
                  <button className={menuItem} onClick={() => { setOpenMenu(null); openSqlExportModal({ database, table: table.name }); }}>
                    <FileCode2 className="w-3.5 h-3.5 opacity-70" /> {t("viewer.exportSql")}
                  </button>
                  <button className={menuItem} onClick={() => { setOpenMenu(null); setIsPythonOpen(true); }}>
                    <NotebookPen className="w-3.5 h-3.5 opacity-70" /> {t("explore:python.open")}
                  </button>
                  <div className={menuSeparator} />
                  <button className={menuItem} onClick={() => { setOpenMenu(null); setIsImportModalOpen(true); }}>
                    <Upload className="w-3.5 h-3.5 opacity-70" /> {t("viewer.importData")}
                  </button>
                  <button className={menuItem} onClick={() => { setOpenMenu(null); setIsTestDataOpen(true); }}>
                    <FlaskConical className="w-3.5 h-3.5 opacity-70" /> {t("viewer.generateTestData")}
                  </button>
                  <button
                    className={menuItem}
                    onClick={() => {
                      setOpenMenu(null);
                      openTab({
                        id: `data-diff-${uid()}`,
                        ...keyedTitle("tableViewer:viewer.compareDataTitle", { table: table.name }),
                        type: "data_diff",
                        database,
                        tableName: table.name,
                      });
                    }}
                  >
                    <GitCompareArrows className="w-3.5 h-3.5 opacity-70" /> {t("viewer.compareData")}
                  </button>
                </div>
              </>
            )}
          </div>
        </div>
      </div>

      {activeTab === "structure" && (
        <div data-inspector-actions className="px-4 py-1 border-b border-line bg-surface flex flex-wrap items-center justify-end gap-1.5 text-xs select-none">
          {primaryKeyColumns.length === 0 && canOfferPrimaryKey && (
            <button
              onClick={openAddPrimaryKey}
              className={ghostBtn}
              title={t("viewer.addAutoPkTitle")}
            >
              <Key className="w-3.5 h-3.5 text-warning" />
              <span>{t("viewer.addAutoPkLabel")}</span>
            </button>
          )}
          <button
            onClick={() => openAddColumn("none")}
            className={ghostBtn}
          >
            <Plus className="w-3.5 h-3.5" /> {t("viewer.addColumn")}
          </button>
          <button
            onClick={() => setIsPkEditorOpen(true)}
            className={ghostBtn}
            title={t("viewer.pkTitle")}
          >
            <Key className="w-3.5 h-3.5 text-warning" /> {t("viewer.pkLabel")}
          </button>
          <button
            onClick={() => {
              fetchColumns();
              fetchInspectorDetails();
            }}
            title={t("viewer.refreshDetailsTitle")}
            className={ghostBtn}
          >
            <RefreshCw className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {activeTab === "advisor" && (
        <div data-inspector-actions className="px-4 py-1 border-b border-line bg-surface flex items-center justify-end text-xs select-none">
          <button onClick={fetchAdvisorReport} disabled={isLoadingTableAdvisor} className={ghostBtn}>
            <RefreshCw className={`w-3.5 h-3.5 ${isLoadingTableAdvisor ? "animate-spin" : ""}`} /> {t("viewer.reanalyze")}
          </button>
          <button
            onClick={() => setShowAdvisorScript(true)}
            disabled={isLoadingTableAdvisor || advisorCount === 0}
            title={t("viewer.advisorScriptTitle")}
            className={ghostBtn}
          >
            <FileCode2 className="w-3.5 h-3.5" /> {t("viewer.advisorScriptBtn", { count: advisorCount })}
          </button>
        </div>
      )}

      {isProfileOpen && (
        <div className={activeTab === "profile" ? "flex-1 min-h-0 flex flex-col" : "hidden"}>
          <TableProfileView
            key={profileVersion}
            database={database}
            table={table.name}
            engine={engine}
            onShowRows={showRows}
            onChart={(column) => chartTheseColumns([column])}
            onOpenPython={() => setIsPythonOpen(true)}
          />
        </div>
      )}
      {chartRequest && columns.length > 0 && (
        <div className={activeTab === "chart" ? "flex-1 min-h-0 flex flex-col" : "hidden"}>
          <React.Suspense fallback={null}>
            <TableChartView
              key={`${chartRequest.id}-${columnNames}`}
              database={database}
              table={table.name}
              columns={columns}
              version={chartVersion}
              picked={chartRequest.columns}
              engine={engine}
              onShowRows={showRows}
            />
          </React.Suspense>
        </div>
      )}
      {isPivotOpen && columns.length > 0 && (
        <div className={activeTab === "pivot" ? "flex-1 min-h-0 flex flex-col" : "hidden"}>
          <React.Suspense fallback={null}>
            <TablePivotView
              key={columnNames}
              database={database}
              table={table.name}
              columns={columns}
              engine={engine}
              version={pivotVersion}
              onShowRows={showRows}
            />
          </React.Suspense>
        </div>
      )}
      {isPythonOpen && (
        <React.Suspense fallback={null}>
          <PythonNotebookModal
            origin={{ database, name: table.name, table: table.name, columns }}
            onClose={() => setIsPythonOpen(false)}
          />
        </React.Suspense>
      )}

      {/* Main Content Pane */}
      {activeTab === "profile" || activeTab === "chart" || activeTab === "pivot" ? null : activeTab === "data" ? (
        <div className="flex-1 min-h-0 relative overflow-hidden">
          <DataGridCanvas
            key={`${gridVersion}-${refreshToken}`}
            database={database}
            table={table.name}
            primaryKeyColumns={primaryKeyColumns}
            initialServerFilter={gridFilter}
            onChartColumns={chartTheseColumns}
            onAfterRefresh={onRefreshTable}
          />
        </div>
      ) : (
        <div data-inspector-content className="flex-1 overflow-auto p-6">
          {activeTab === "advisor" ? (
            <AdvisorPanel
              database={database}
              tableName={table.name}
              engine={engine}
              isLoading={isLoadingTableAdvisor}
              report={tableAdvisorReport}
              indexCount={inspectorDetails?.indexes?.length}
              onShowScript={() => setShowAdvisorScript(true)}
            />
          ) : activeTab === "indexes" ? (
            <IndexManagerTab
              database={database}
              table={table.name}
              columns={columns}
              onChanged={invalidateIndexes}
            />
          ) : activeTab === "foreign_keys" ? (
            <ForeignKeysPanel
              tableName={table.name}
              isLoading={isLoadingInspector}
              foreignKeys={inspectorDetails?.foreign_keys ?? []}
              onAdd={() => setFkAction({ kind: "add" })}
              onDrop={(name) => setFkAction({ kind: "drop", name })}
            />
          ) : activeTab === "triggers" ? (
            <TriggersPanel
              tableName={table.name}
              isLoading={isLoadingInspector}
              triggers={inspectorDetails?.triggers ?? []}
              onCreateTrigger={onOpenCreateTrigger ? () => onOpenCreateTrigger(database, table.name) : undefined}
            />
          ) : activeTab === "statistics" ? (
            <StatisticsPanel isLoading={isLoadingInspector} statistics={inspectorDetails?.statistics} />
          ) : activeTab === "options" ? (
            <OptionsPanel
              database={database}
              table={table.name}
              onApplied={(message) => {
                flashStatus(true, message);
                afterSchemaChange();
              }}
              onError={(message) => flashStatus(false, message)}
            />
          ) : activeTab === "ddl" ? (
            <DdlPanel isLoading={isLoadingInspector} ddl={inspectorDetails?.ddl} />
          ) : activeTab === "structure" ? (
            <StructurePanel
              columns={columns}
              isLoading={isLoadingCols}
              primaryKeyColumns={primaryKeyColumns}
              canOfferPrimaryKey={canOfferPrimaryKey}
              onAddPrimaryKey={openAddPrimaryKey}
              onEditColumn={setEditingColumn}
              onDeleteColumn={handleDeleteColumn}
            />
          ) : null}
        </div>
      )}

      <React.Suspense fallback={null}>
        {/* Add Column Modal */}
        {isPkEditorOpen && (
          <PrimaryKeyEditor
            database={database}
            table={table.name}
            engine={engine}
            onClose={() => setIsPkEditorOpen(false)}
            onChanged={afterSchemaChange}
          />
        )}

        {designColumnToDrop && (
          <DesignDropColumn
            database={database}
            table={table.name}
            column={designColumnToDrop}
            onClose={() => setDesignColumnToDrop(null)}
            onChanged={afterSchemaChange}
          />
        )}

        {fkAction && (
          <ForeignKeyEditor
            database={database}
            table={table.name}
            action={fkAction}
            onClose={() => setFkAction(null)}
            onChanged={afterSchemaChange}
          />
        )}

        {isAddColumnOpen && (
          <AddColumnModal
            isOpen={isAddColumnOpen}
            onClose={() => {
              setIsAddColumnOpen(false);
              setAddColumnPreset("none");
            }}
            database={database}
            table={table.name}
            existingColumns={columns}
            initialPreset={addColumnPreset}
            onColumnAdded={afterSchemaChange}
          />
        )}

        <TestDataModal
          isOpen={isTestDataOpen}
          onClose={() => setIsTestDataOpen(false)}
          database={database}
          table={table.name}
          onGenerated={() => {
            reloadData();
            onRefreshTable?.();
          }}
        />

        {/* Edit Column Modal */}
        {editingColumn && (
          <EditColumnModal
            isOpen={!!editingColumn}
            onClose={() => setEditingColumn(null)}
            database={database}
            table={table.name}
            column={editingColumn}
            onColumnUpdated={afterSchemaChange}
          />
        )}

        {/* Excel Import Stepper Wizard */}
        <ExcelImportModal
          isOpen={isImportModalOpen}
          onClose={() => setIsImportModalOpen(false)}
          database={database}
          table={table.name}
          dbColumns={columns}
          onImportComplete={() => {
            // Imported rows: the open data grid must reload too.
            reloadData();
            fetchInspectorDetails();
            onRefreshTable?.();
          }}
        />
      </React.Suspense>

      {tableAdvisorReport && (
        <IndexAdvisorScriptModal
          isOpen={showAdvisorScript}
          onClose={() => setShowAdvisorScript(false)}
          report={tableAdvisorReport}
          scopeLabel={t("viewer.advisorScopeLabel", { table: table.name })}
          onOpenInEditor={(sql) =>
            openTab({
              id: `query-${uid()}`,
              ...keyedTitle("tableViewer:viewer.indexesTabTitle", { table: table.name }),
              type: "query",
              database,
              queryContent: formatGeneratedSql(sql),
            })
          }
        />
      )}

      <ConfirmModal
        isOpen={!!columnToDelete}
        title={t("viewer.dropColumnConfirmTitle")}
        message={t("viewer.dropColumnConfirmMsg", { col: columnToDelete, table: table.name })}
        details={t("viewer.dropColumnConfirmDetails")}
        confirmText={t("viewer.dropColumnConfirmBtn")}
        variant="danger"
        onConfirm={executeDeleteColumn}
        onClose={() => setColumnToDelete(null)}
      />
    </div>
  );
};
