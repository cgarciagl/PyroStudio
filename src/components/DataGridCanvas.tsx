import React, { useCallback, useMemo, useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import {
  CompactSelection,
  GridCellKind,
  GridColumn,
  EditableGridCell,
  GridSelection,
} from "@glideapps/glide-data-grid";
import "@glideapps/glide-data-grid/dist/index.css";
import type {
  TableDataResult,
  QueryExecutionResult,
} from "../types/database";
import { useConnectionStore } from "../stores/connectionStore";
import { gridMetricsFor, usePreferenceStore } from "../stores/preferenceStore";
import { CellInspectorDrawer } from "./CellInspectorDrawer";
import { useDockWidth, useIsWideLayout } from "./ui/RightDock";
import {
  type PasteValidationResult,
} from "../utils/pasteParser";

import { copySelectionToClipboard, type SmartCopyFormat } from "./dataGrid/copyFormats";
import { useTableKeys } from "./dataGrid/useTableKeys";
import { useColumnLayout } from "./dataGrid/useColumnLayout";
import { useGridEditing } from "./dataGrid/useGridEditing";
import { emptyGridSelection } from "./dataGrid/selection";
import { useCellContent } from "./dataGrid/useCellContent";
import { useForeignKeyNavigation } from "./dataGrid/useForeignKeyNavigation";
import { dispatchGridKeyDown, isEditableTarget } from "./dataGrid/keyboard";
import { buildGridTheme } from "./dataGrid/gridTheme";
import { useHeaderActions } from "./dataGrid/useHeaderActions";
import { NoPrimaryKeyNotice } from "./dataGrid/NoPrimaryKeyNotice";
import { GridToolbarActions } from "./dataGrid/GridToolbarActions";
import { GridFooterBar } from "./dataGrid/GridFooterBar";
import { GridOverlays } from "./dataGrid/GridOverlays";
import { GridViewport } from "./dataGrid/GridViewport";
import { ExactCountControl } from "./dataGrid/ExactCountControl";
import { useLastPointerPosition } from "./dataGrid/useLastPointerPosition";
import { GridPagination, GridRowStatus } from "./dataGrid/GridPagination";
import { SaveStatusBadge } from "./dataGrid/SaveStatusBadge";
import {
  buildGridColumns,
  filterRowsByRules,
  normalizeExternalData,
  searchRows,
  sortRowsByRules,
  sortRowsClient,
} from "./dataGrid/gridRows";
import { rowKeyOf } from "./dataGrid/rowIdentity";
import { useDismissOnOutsideClick } from "./dataGrid/useDismissOnOutsideClick";
import { useStagedTableChanges } from "./dataGrid/useStagedTableChanges";
import { useTableDataLoader } from "./dataGrid/useTableDataLoader";
import { useSqlLiteralRules } from "../services/sqlLiterals";
import {
  VisualFilterBuilder,
  type FilterRule,
  type SortRule,
} from "./VisualFilterBuilder";
import { uid } from "../utils/uid";
import { fontZoomStep } from "../utils/fontZoom";
import { uiLocale } from "../i18n/format";

export { getStoredLayout, saveStoredLayout, type TableGridLayout } from "./dataGrid/layout";
export { formatCellDisplay, MAX_CANVAS_TEXT_LENGTH } from "./dataGrid/cellFormat";


export interface DataGridCanvasProps {
  database: string;
  table?: string;
  primaryKeyColumns?: string[];
  primaryKeyColumn?: string;

  // External data mode (e.g. for QueryEditorTab)
  externalData?: TableDataResult | QueryExecutionResult | null;
  onRefresh?: () => void;
  /** Optional loading indicator for external data mode (e.g. query running). */
  isExternalLoading?: boolean;
  /** Optional cancel callback for external data mode (e.g. KILL QUERY). */
  onCancel?: () => void;
  /** Optional callback triggered alongside toolbar refresh (e.g. refresh table metadata/stats). */
  onAfterRefresh?: () => void;
  isReadonly?: boolean;
  extraToolbarActions?: React.ReactNode;
  /** WHERE condition active on the first load (foreign key jumps). */
  initialServerFilter?: string;
  /** Opens a chart of these columns (column header menu). */
  onChartColumns?: (columns: string[]) => void;
  /** Row selected and brought into view at first (a point of a chart). */
  focusRow?: number | null;
}

/** The selected columns when the menu was opened on one of them; otherwise that one. */
export function columnsToChart(
  menu: { col: number; colName: string } | null,
  selection: GridSelection | undefined,
  columnNames: string[],
): string[] {
  if (!menu) return [];
  const selected = selection?.columns.toArray() ?? [];
  if (selected.length < 2 || !selected.includes(menu.col)) return [menu.colName];
  return selected.map((col) => columnNames[col]).filter(Boolean);
}

export const DataGridCanvas: React.FC<DataGridCanvasProps> = ({
  database,
  table = "",
  primaryKeyColumns,
  primaryKeyColumn,
  externalData,
  onRefresh,
  isExternalLoading = false,
  onCancel,
  onAfterRefresh,
  isReadonly = false,
  extraToolbarActions,
  initialServerFilter,
  onChartColumns,
  focusRow = null,
}) => {
  const { t } = useTranslation("dataGrid");
  const {
    defaultPageSize,
    noPrimaryKeyMode,
    theme,
    gridDensity,
    gridFontSize,
    infiniteScroll,
    setInfiniteScroll,
  } = usePreferenceStore();
  const densityMetrics = useMemo(
    () => gridMetricsFor(gridDensity, gridFontSize),
    [gridDensity, gridFontSize],
  );

  const activeFont =
    "ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace";

  const [pageSize, setPageSize] = useState<number>(() => defaultPageSize || 100);
  const [pageOffset, setPageOffset] = useState<number>(0);
  const [searchTerm, setSearchTerm] = useState<string>("");
  const [sortColumn, setSortColumn] = useState<string | null>(null);
  const [sortDirection, setSortDirection] = useState<"ASC" | "DESC" | null>(null);
  const [serverFilter, setServerFilter] = useState<string>(initialServerFilter ?? "");
  const [isServerFilterActive, setIsServerFilterActive] = useState<boolean>(
    Boolean(initialServerFilter),
  );
  const {
    dataResult,
    setDataResult,
    isCountingRows,
    isLoading,
    hasMore,
    isLoadingMore,
    countExactRows,
    loadData,
    cancelLoad,
    handleVisibleRegionChanged,
  } = useTableDataLoader({
    database,
    table,
    externalData,
    onRefresh,
    infiniteScroll,
    sortColumn,
    sortDirection,
    serverFilter,
    isServerFilterActive,
  });
  const [isFilterBuilderOpen, setIsFilterBuilderOpen] = useState<boolean>(false);
  const [filterRules, setFilterRules] = useState<FilterRule[]>([]);
  const [sortRules, setSortRules] = useState<SortRule[]>([]);
  // Sort applied from the visual filter builder (#47): in table mode it becomes the
  // grid's sort (ORDER BY list) so later pages and scroll chunks keep it; in query
  // mode the rules are evaluated in memory.
  const builderSortRef = useRef<string | null>(null);
  // Rendered row count for hooks declared before `displayRows` is computed.
  const displayRowCountRef = useRef(0);
  const getDisplayRowCount = useCallback(() => displayRowCountRef.current, []);
  const [clientSortRules, setClientSortRules] = useState<SortRule[]>([]);

  // Initialize a default rule when the visual filter builder is opened if none exists
  useEffect(() => {
    if (
      isFilterBuilderOpen &&
      filterRules.length === 0 &&
      dataResult?.columns &&
      dataResult.columns.length > 0
    ) {
      setFilterRules([
        {
          id: `rule_${uid()}`,
          enabled: true,
          column: dataResult.columns[0],
          operator: "=",
          value: "",
          connector: "AND",
        },
      ]);
    }
  }, [isFilterBuilderOpen, filterRules.length, dataResult?.columns]);
  const [selectedRowIndex, setSelectedRowIndex] = useState<number | null>(null);
  const [selectedCell, setSelectedCell] = useState<{ col: number; row: number } | null>(null);
  const [gridSelection, setGridSelection] = useState<GridSelection | undefined>(emptyGridSelection);
  const clearSelection = useCallback(() => {
    setSelectedRowIndex(null);
    setSelectedCell(null);
    setGridSelection(emptyGridSelection());
  }, []);
  const [isEditModalOpen, setIsEditModalOpen] = useState(false);
  const [isNewRecordModalOpen, setIsNewRecordModalOpen] = useState(false);
  const [isPreviewSqlOpen, setIsPreviewSqlOpen] = useState(false);
  const [isInspectorOpen, setIsInspectorOpen] = useState(false);
  const isWideLayout = useIsWideLayout();
  const [inspectorWidth, setInspectorWidth] = useDockWidth("pyro_inspector_width", 460);
  const [isRecordPanelOpen, setIsRecordPanelOpen] = useState(false);
  const [isCopyMenuOpen, setIsCopyMenuOpen] = useState(false);
  const [isFillModalOpen, setIsFillModalOpen] = useState(false);
  const [isApplyingStaged, setIsApplyingStaged] = useState(false);
  const [saveStatus, setSaveStatus] = useState<{
    success?: boolean;
    message?: string;
  } | null>(null);
  const [pendingPasteValidation, setPendingPasteValidation] =
    useState<PasteValidationResult | null>(null);
  const [cellContextMenu, setCellContextMenu] = useState<{
    x: number;
    y: number;
    col: number;
    row: number;
  } | null>(null);
  const [isCopySubmenuOpen, setIsCopySubmenuOpen] = useState(false);
  const lastMousePosRef = useLastPointerPosition();

  const [headerMenu, setHeaderMenu] = useState<{
    col: number;
    colName: string;
    x: number;
    y: number;
  } | null>(null);

  // Synchronize external data (e.g. from QueryEditorTab)
  useEffect(() => {
    if (externalData) {
      setDataResult(normalizeExternalData(externalData));
      setPageOffset(0);
      clearSelection();
    }
  }, [externalData, clearSelection]);

  useEffect(() => {
    if (focusRow === null) return;
    setSelectedRowIndex(focusRow);
    setSelectedCell({ col: 0, row: focusRow });
    setGridSelection({ ...emptyGridSelection(), rows: CompactSelection.fromSingleSelection(focusRow) });
  }, [focusRow, externalData]);

  // Close context menus on outside click or scroll
  const closeMenus = useCallback(() => {
    setCellContextMenu(null);
    setIsCopySubmenuOpen(false);
    setHeaderMenu(null);
  }, []);
  useDismissOnOutsideClick(Boolean(cellContextMenu || headerMenu), closeMenus);

  const {
    stagedChangeCount,
    stagedUpdatesMap,
    stagedDeletedRows,
    stageCellUpdate,
    stageBatchCellUpdates,
    stageBatchRowDeletes,
    clearTableChanges,
    generateSqlForTable,
  } = useStagedTableChanges(database, table);
  const dialect = useSqlLiteralRules();

  // Sync pageSize when defaultPageSize changes in preferences
  useEffect(() => {
    if (defaultPageSize && defaultPageSize !== pageSize) {
      setPageSize(defaultPageSize);
      setPageOffset(0);
    }
  }, [defaultPageSize]);

  // Page size or scroll mode changed (here or in the preferences): reload the first
  // page keeping the active sort and filter. Previously this went through the reset
  // effect below, which loaded twice and silently dropped the sort and the filter.
  const loadModeRef = useRef({ pageSize, infiniteScroll });
  useEffect(() => {
    const prev = loadModeRef.current;
    loadModeRef.current = { pageSize, infiniteScroll };
    if (prev.pageSize === pageSize && prev.infiniteScroll === infiniteScroll) return;
    if (externalData || !table) return;
    setPageOffset(0);
    clearSelection();
    loadData(
      0,
      infiniteScroll ? 500 : pageSize,
      sortColumn,
      sortDirection,
      isServerFilterActive ? serverFilter : null,
      true,
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pageSize, infiniteScroll]);

  const { foreignKeys, referencingConstraints, fkByColumn, activePkColumns, enumByColumn } = useTableKeys(
    database,
    table,
    primaryKeyColumns,
    primaryKeyColumn,
  );

  const hasPrimaryKey = activePkColumns.length > 0;
  // Read-only connections are enforced by the backend; the grid mirrors it.
  const connectionReadOnly = useConnectionStore((s) =>
    Boolean(s.connectionStatus.config?.read_only),
  );
  const isEditingAllowed =
    !isReadonly &&
    !connectionReadOnly &&
    (Boolean(table) && (hasPrimaryKey || noPrimaryKeyMode === "use_all_columns"));


  const handleClearServerFilter = useCallback(() => {
    setServerFilter("");
    setIsServerFilterActive(false);
    setFilterRules([]);
    setSortRules([]);
    setClientSortRules([]);
    setPageOffset(0);
    clearSelection();
    // A sort that came from the builder goes away with it; a header sort stays.
    const fromBuilder = sortColumn !== null && sortColumn === builderSortRef.current;
    builderSortRef.current = null;
    if (fromBuilder) {
      setSortColumn(null);
      setSortDirection(null);
    }
    loadData(0, pageSize, fromBuilder ? null : sortColumn, fromBuilder ? null : sortDirection, null);
  }, [pageSize, sortColumn, sortDirection, loadData]);

  const {
    effectiveColumnNames,
    getRawColIndex,
    customWidths,
    freezeColumnsCount,
    handleColumnResize,
    handleColumnMoved,
    autoSizeColumn,
    resetColumnWidths,
    toggleFreezeColumn,
  } = useColumnLayout(database, table, dataResult);

  const {
    handleSelectColumn,
    handleHeaderClicked,
    handleSortFromMenu,
    handleAutoSizeColumn,
    handleResetColumnWidths,
    handleToggleFreezeColumn,
    handleFilterByColumn,
    handleCopyColumnName,
    handleHeaderMenuClick,
    handleHeaderContextMenu,
  } = useHeaderActions({
    autoSizeColumn,
    dataResult,
    getDisplayRowCount,
    effectiveColumnNames,
    externalData,
    infiniteScroll,
    isServerFilterActive,
    lastMousePosRef,
    loadData,
    pageSize,
    resetColumnWidths,
    serverFilter,
    setCellContextMenu,
    setFilterRules,
    setGridSelection,
    setHeaderMenu,
    setIsFilterBuilderOpen,
    setPageOffset,
    setSaveStatus,
    setSelectedCell,
    setSelectedRowIndex,
    setSortColumn,
    setSortDirection,
    sortColumn,
    sortDirection,
    toggleFreezeColumn,
  });

  const prevTargetTableRef = useRef<string | null>(null);
  useEffect(() => {
    if (externalData) return;
    const currentKey = `${database}.${table}`;
    const isSameInitialTable =
      prevTargetTableRef.current === null || prevTargetTableRef.current === currentKey;
    prevTargetTableRef.current = currentKey;
    const nextFilter = isSameInitialTable ? (initialServerFilter ?? "") : "";
    const hasFilter = nextFilter.trim().length > 0;
    setPageOffset(0);
    clearSelection();
    setSortColumn(null);
    setSortDirection(null);
    builderSortRef.current = null;
    setClientSortRules([]);
    setServerFilter(nextFilter);
    setIsServerFilterActive(hasFilter);
    if (table) {
      loadData(0, infiniteScroll ? 500 : pageSize, null, null, hasFilter ? nextFilter : null, true);
    }
    // pageSize / infiniteScroll are handled by the effect above (keeps sort and filter).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [database, table, externalData]);

  // Columns definition for Glide Data Grid with smart width calculation, sort indicators & FK indicators
  const columns: GridColumn[] = useMemo(
    () =>
      buildGridColumns({
        dataResult,
        effectiveColumnNames,
        activePkColumns,
        fkByColumn,
        customWidths,
        sortColumn,
        sortDirection,
      }),
    [dataResult, effectiveColumnNames, activePkColumns, fkByColumn, customWidths, sortColumn, sortDirection],
  );

  // Client-side sorting for external data
  const sortedRows = useMemo(() => {
    if (!dataResult) return [];
    if (!externalData) return dataResult.rows;
    if (!sortColumn || !sortDirection) {
      // Query mode: the builder's ORDER BY rules, unless a header sort replaced them.
      return clientSortRules.length > 0
        ? sortRowsByRules(dataResult.rows, dataResult.columns, clientSortRules)
        : dataResult.rows;
    }

    const rawIdx = dataResult.columns.indexOf(sortColumn);
    if (rawIdx === -1) return dataResult.rows;
    return sortRowsClient(dataResult.rows, rawIdx, sortDirection);
  }, [dataResult, externalData, sortColumn, sortDirection, clientSortRules]);

  // Filtered rows for client-side search in current batch and externalData filter rules
  const displayRows = useMemo(() => {
    if (!dataResult) return [];
    let baseRows = sortedRows;

    // In externalData mode (query results), evaluate visual filter rules in memory
    if (externalData && isServerFilterActive && filterRules.length > 0 && dataResult.columns) {
      baseRows = filterRowsByRules(baseRows, dataResult.columns, filterRules);
    }
    return searchRows(baseRows, searchTerm);
  }, [dataResult, sortedRows, searchTerm, externalData, isServerFilterActive, filterRules]);
  displayRowCountRef.current = displayRows.length;

  // Search and sorting reorder the visible rows: a selection by position would now
  // point at another record (inspector, record panel, Delete, fill…).
  const firstOrderRender = useRef(true);
  useEffect(() => {
    if (firstOrderRender.current) {
      firstOrderRender.current = false;
      return;
    }
    clearSelection();
  }, [searchTerm, sortColumn, sortDirection, clearSelection]);

  const isLight =
    theme === "light" ||
    (theme === "system" &&
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-color-scheme: light)").matches);

  // Glide Data Grid cell supplier callback with Staged Changes Visual Highlight
  const getCellContent = useCellContent({
    activeFont,
    fontSize: gridFontSize,
    dataResult,
    displayRows,
    effectiveColumnNames,
    getRawColIndex,
    isEditingAllowed,
    isLight,
    stagedDeletedRows,
    stagedUpdatesMap,
    activePkColumns,
    enumByColumn,
  });

  // Overlay pending staged cell updates for read-only consumers (modals, detail panel, copy)
  // while keeping displayRows pristine for primary-key and original-value tracking.
  const effectiveDisplayRows = useMemo(() => {
    if (!dataResult || stagedUpdatesMap.size === 0) return displayRows;
    return displayRows.map((rowData) => {
      const rk = rowKeyOf(rowData, dataResult.columns, activePkColumns);
      let copy: any[] | null = null;
      for (let c = 0; c < dataResult.columns.length; c++) {
        const staged = stagedUpdatesMap.get(`${dataResult.columns[c]}:${rk}`);
        if (staged) {
          if (!copy) copy = [...rowData];
          copy[c] = staged.stagedValue;
        }
      }
      return copy ?? rowData;
    });
  }, [displayRows, dataResult, activePkColumns, stagedUpdatesMap]);

  const {
    onCellEdited,
    getSelectedCells,
    getSelectedDataMatrix,
    hasSelectionRange,
    handleApplyValueToSelection,
    handleSetCellNull,
    handlePaste,
    handleConfirmPaste,
    handleDelete,
    handleCellContextMenu,
    getSelectedRowIndices,
    handleStageDeleteRow,
    handleSaveRow,
    handleCreateRecord,
    handleApplyStagedChanges,
    handleDiscardStagedChanges,
  } = useGridEditing({
    database,
    table,
    dataResult,
    setDataResult,
    displayRows,
    effectiveDisplayRows,
    effectiveColumnNames,
    getRawColIndex,
    activePkColumns,
    hasPrimaryKey,
    isEditingAllowed,
    noPrimaryKeyMode,
    dialect,
    gridSelection,
    setGridSelection,
    selectedCell,
    setSelectedCell,
    selectedRowIndex,
    setSelectedRowIndex,
    pendingPasteValidation,
    setPendingPasteValidation,
    setCellContextMenu,
    setIsApplyingStaged,
    setIsCopySubmenuOpen,
    setIsNewRecordModalOpen,
    setSaveStatus,
    lastMousePosRef,
    loadData,
    onRefresh,
    pageOffset,
    pageSize,
    stagedChangeCount,
    stageCellUpdate,
    stageBatchCellUpdates,
    stageBatchRowDeletes,
    clearTableChanges,
    generateSqlForTable,
  });
  const { getRowValueByName, handleForeignKeyJump, handleReferencingJump } = useForeignKeyNavigation({
    database,
    dialect,
    dataResult,
    displayRows,
    effectiveColumnNames,
    getRawColIndex,
    foreignKeys,
    fkByColumn,
  });

  const handleSmartCopy = (format: SmartCopyFormat) => {
    if (!dataResult) return;
    setIsCopyMenuOpen(false);
    const { columns: targetCols, rows: targetRows } = getSelectedDataMatrix();
    copySelectionToClipboard(
      format,
      targetCols,
      targetRows,
      { database, table: table || "query_result", dialect },
      setSaveStatus,
    );
  };

  const gridContainerRef = useRef<HTMLDivElement | null>(null);
  const hasBlockingOverlay = Boolean(
    isPreviewSqlOpen ||
    isEditModalOpen ||
    isNewRecordModalOpen ||
    isFillModalOpen ||
    pendingPasteValidation ||
    cellContextMenu ||
    headerMenu ||
    isCopyMenuOpen,
  );

  // Intercept Escape in capture phase before Glide Data Grid's canvas handles
  // `keys.clear` (which calls stopPropagation and swallows Escape).
  const handleContainerKeyDownCapture = (e: React.KeyboardEvent) => {
    if (e.key !== "Escape") return;
    if (stagedChangeCount === 0 || isApplyingStaged || hasBlockingOverlay) return;
    if (isEditableTarget(e.target as HTMLElement | null)) return;
    e.preventDefault();
    e.stopPropagation();
    handleDiscardStagedChanges();
  };

  // Fallback when StagedChangesActionBar is visible and focus is on document.body.
  useEffect(() => {
    if (stagedChangeCount === 0 || isApplyingStaged || hasBlockingOverlay) return;
    const onWindowKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const el = gridContainerRef.current;
      if (!el || el.offsetParent === null) return;
      const target = e.target as HTMLElement | null;
      if (isEditableTarget(target)) return;
      if (target && target !== document.body && !el.contains(target)) return;
      e.preventDefault();
      e.stopPropagation();
      handleDiscardStagedChanges();
    };
    window.addEventListener("keydown", onWindowKeyDown);
    return () => window.removeEventListener("keydown", onWindowKeyDown);
  }, [stagedChangeCount, isApplyingStaged, hasBlockingOverlay, handleDiscardStagedChanges]);

  const handleContainerKeyDown = (e: React.KeyboardEvent) => {
    // Ctrl/Cmd + / - / 0: grid font zoom (remembered), outside cell editing.
    const zoom = fontZoomStep(e);
    if (zoom !== null && !isEditableTarget(e.target as HTMLElement | null)) {
      e.preventDefault();
      usePreferenceStore.getState().zoomGridFont(zoom);
      return;
    }
    dispatchGridKeyDown(
      e,
      {
        stagedChangeCount: isApplyingStaged || hasBlockingOverlay ? 0 : stagedChangeCount,
        hasSelectedCell: Boolean(selectedCell),
        gridSelection,
      },
      {
        apply: handleApplyStagedChanges,
        discard: handleDiscardStagedChanges,
        copyTsv: () => handleSmartCopy("tsv"),
        inspect: () => setIsInspectorOpen(true),
        setNull: handleSetCellNull,
      },
    );
  };

  // Pyro Theme for Glide Data Grid Canvas (Light / Dark)
  const pyroTheme = useMemo(
    () => buildGridTheme(isLight, activeFont, densityMetrics.padY, gridFontSize),
    [isLight, activeFont, densityMetrics, gridFontSize],
  );

  const totalRowsCount = dataResult?.total_rows ?? displayRows.length;
  const isTotalEstimated = Boolean(dataResult?.total_rows_estimated);
  const isTotalUnknown = dataResult?.total_rows == null && hasMore;
  const totalRowsLabel = isTotalUnknown
    ? "?"
    : `${isTotalEstimated ? "≈" : ""}${totalRowsCount.toLocaleString(uiLocale())}`;
  const exactCountControl =
    !externalData && table && (isTotalEstimated || isTotalUnknown) ? (
      <ExactCountControl
        isCounting={isCountingRows}
        onCount={() => void countExactRows(isServerFilterActive ? serverFilter : null)}
      />
    ) : null;
  const activeFilterSql = isServerFilterActive ? serverFilter : null;
  const handleGoToOffset = (offset: number) => {
    setPageOffset(offset);
    clearSelection();
    loadData(offset, pageSize, sortColumn, sortDirection, activeFilterSql, false);
  };
  // The reload happens in the page-size / scroll-mode effect.
  const handlePageSizeChange = (newSize: number) => setPageSize(newSize);
  const handleSwitchToPages = () => setInfiniteScroll(false);
  const handleSwitchToInfinite = () => setInfiniteScroll(true);

  const activeSelectionRows = useMemo(() => getSelectedRowIndices(null), [getSelectedRowIndices]);
  const selectedRowCount =
    activeSelectionRows.length > 0 ? activeSelectionRows.length : getSelectedRowIndices().length;
  const isBusy = isLoading || isLoadingMore || Boolean(isExternalLoading);
  const canStop = externalData ? Boolean(isExternalLoading && onCancel) : isLoading || isLoadingMore;

  const handleFooterDelete = useCallback(() => {
    handleStageDeleteRow(activeSelectionRows.length > 0 ? null : undefined);
  }, [handleStageDeleteRow, activeSelectionRows.length]);

  const handleFooterStop = useCallback(() => {
    if (externalData) {
      onCancel?.();
    } else {
      cancelLoad();
    }
  }, [externalData, onCancel, cancelLoad]);

  const activeInspectorValue = useMemo(() => {
    if (!selectedCell || !dataResult || !displayRows[selectedCell.row]) return null;
    const rawColIdx = getRawColIndex(selectedCell.col);
    const colName = effectiveColumnNames[selectedCell.col] || dataResult.columns[rawColIdx];
    const rowData = displayRows[selectedCell.row];
    const staged = stagedUpdatesMap.get(`${colName}:${rowKeyOf(rowData, dataResult.columns, activePkColumns)}`);
    return staged ? staged.stagedValue : (rawColIdx !== -1 ? displayRows[selectedCell.row][rawColIdx] : null);
  }, [selectedCell, dataResult, displayRows, effectiveColumnNames, getRawColIndex, stagedUpdatesMap, activePkColumns]);

  const showInspector = Boolean(isInspectorOpen && selectedCell && dataResult);
  const isInspectorDocked = showInspector && isWideLayout;
  // The record panel shares the dock with the inspector, which takes precedence.
  const isRecordPanelDocked = isRecordPanelOpen && isWideLayout && !isInspectorDocked && Boolean(dataResult);
  const isDockOpen = isInspectorDocked || isRecordPanelDocked;

  const inspector = selectedCell && dataResult && (
    <CellInspectorDrawer
      isOpen={isInspectorOpen}
      onClose={() => setIsInspectorOpen(false)}
      database={database}
      table={table}
      columnName={effectiveColumnNames[selectedCell.col] || dataResult.columns[getRawColIndex(selectedCell.col)] || t("cellInspector.columnFallback")}
      columnType={dataResult.column_types?.[getRawColIndex(selectedCell.col)]}
      initialValue={activeInspectorValue}
      onSaveToStaged={(newVal) => {
        onCellEdited([selectedCell.col, selectedCell.row], {
          kind: GridCellKind.Text,
          data: newVal === null ? "NULL" : String(newVal),
        } as EditableGridCell);
      }}
      isReadonly={!isEditingAllowed}
      docked={isInspectorDocked}
    />
  );

  return (
    <div
      ref={gridContainerRef}
      className="pyro-data-grid flex flex-col h-full w-full bg-surface relative select-none"
      style={isDockOpen ? { paddingRight: inspectorWidth } : undefined}
      onKeyDownCapture={handleContainerKeyDownCapture}
      onKeyDown={handleContainerKeyDown}
      tabIndex={0}
    >
      {/* Top Toolbar */}
      <div
      data-grid-toolbar className={`flex items-center justify-between px-3 py-1.5 border-b shrink-0 gap-2 bg-surface border-line`}
      >
        <GridToolbarActions
          dataResult={dataResult}
          extraToolbarActions={extraToolbarActions}
          filterRules={filterRules}
          getSelectedDataMatrix={getSelectedDataMatrix}
          handleClearServerFilter={handleClearServerFilter}
          handleSmartCopy={handleSmartCopy}
          hasSelectionRange={hasSelectionRange}
          isCopyMenuOpen={isCopyMenuOpen}
          isEditingAllowed={isEditingAllowed}
          isFilterBuilderOpen={isFilterBuilderOpen}
          isLoading={isLoading}
          isRecordPanelOpen={isRecordPanelOpen}
          isServerFilterActive={isServerFilterActive}
          isWideLayout={isWideLayout}
          loadData={(offset, size) => {
            loadData(offset, size);
            onAfterRefresh?.();
          }}
          pageOffset={pageOffset}
          pageSize={pageSize}
          searchTerm={searchTerm}
          serverFilter={serverFilter}
          setIsCopyMenuOpen={setIsCopyMenuOpen}
          setIsFilterBuilderOpen={setIsFilterBuilderOpen}
          setIsNewRecordModalOpen={setIsNewRecordModalOpen}
          setIsRecordPanelOpen={setIsRecordPanelOpen}
          setSearchTerm={setSearchTerm}
        />

        {/* Live editing status banner */}
        {saveStatus && <SaveStatusBadge saveStatus={saveStatus} />}
      </div>

      {/* Visual Filter Builder Panel */}
      {isFilterBuilderOpen && (
        <VisualFilterBuilder
          columns={dataResult?.columns ?? []}
          rules={filterRules}
          onChangeRules={setFilterRules}
          sortRules={sortRules}
          onChangeSortRules={setSortRules}
          onApply={(whereSql, sortSql) => {
            setServerFilter(whereSql);
            setIsServerFilterActive(Boolean(whereSql));
            setPageOffset(0);
            clearSelection();
            if (externalData) {
              const activeSorts = sortRules.filter((rule) => rule.column.trim());
              setClientSortRules(activeSorts);
              if (activeSorts.length > 0) {
                setSortColumn(null);
                setSortDirection(null);
              }
            } else {
              // Keep the builder's ORDER BY as the grid sort so paging and infinite
              // scroll (which read sortColumn/sortDirection) do not revert it.
              const previousIsBuilder = sortColumn !== null && sortColumn === builderSortRef.current;
              const orderBy = sortSql || (previousIsBuilder ? null : sortColumn);
              const orderDir = sortSql || !orderBy ? null : sortDirection;
              builderSortRef.current = sortSql || null;
              setSortColumn(orderBy);
              setSortDirection(orderDir);
              loadData(0, infiniteScroll ? 500 : pageSize, orderBy, orderDir, whereSql || null, true);
            }
          }}
          onReset={() => {
            handleClearServerFilter();
          }}
          onClose={() => setIsFilterBuilderOpen(false)}
        />
      )}

      {/* No Primary Key Notice Banner (only shown if a table is selected) */}
      {!hasPrimaryKey && Boolean(table) && !isLoading && dataResult && (
        <NoPrimaryKeyNotice noPrimaryKeyMode={noPrimaryKeyMode} />
      )}

      <GridViewport
        isReadonly={isReadonly}
        isLoading={isLoading}
        dataResult={dataResult}
        columns={columns}
        displayRows={displayRows}
        getCellContent={getCellContent}
        onCellEdited={onCellEdited}
        handleColumnResize={handleColumnResize}
        handleColumnMoved={handleColumnMoved}
        freezeColumnsCount={freezeColumnsCount}
        handleHeaderClicked={handleHeaderClicked}
        handleHeaderMenuClick={handleHeaderMenuClick}
        handleHeaderContextMenu={handleHeaderContextMenu}
        handleCellContextMenu={handleCellContextMenu}
        handleVisibleRegionChanged={handleVisibleRegionChanged}
        setSelectedRowIndex={setSelectedRowIndex}
        setSelectedCell={setSelectedCell}
        effectiveColumnNames={effectiveColumnNames}
        fkByColumn={fkByColumn}
        handleForeignKeyJump={handleForeignKeyJump}
        gridSelection={gridSelection}
        focusRow={focusRow}
        setGridSelection={setGridSelection}
        handlePaste={handlePaste}
        handleDelete={handleDelete}
        pyroTheme={pyroTheme}
        rowHeight={densityMetrics.row}
        headerHeight={densityMetrics.header}
        searchTerm={searchTerm}
        externalData={externalData}
        setSearchTerm={setSearchTerm}
        stagedChangeCount={stagedChangeCount}
        setIsPreviewSqlOpen={setIsPreviewSqlOpen}
        handleApplyStagedChanges={handleApplyStagedChanges}
        handleDiscardStagedChanges={handleDiscardStagedChanges}
        isApplyingStaged={isApplyingStaged}
      />

      <GridFooterBar
        isEditingAllowed={isEditingAllowed}
        selectedRowCount={selectedRowCount}
        stagedChangeCount={stagedChangeCount}
        isApplyingStaged={isApplyingStaged}
        isBusy={isBusy}
        canStop={canStop}
        onDeleteSelected={handleFooterDelete}
        onApplyChanges={handleApplyStagedChanges}
        onDiscardChanges={handleDiscardStagedChanges}
        onPreviewSql={() => setIsPreviewSqlOpen(true)}
        onStop={handleFooterStop}
        status={
          dataResult && (
            <GridRowStatus
              isExternal={Boolean(externalData)}
              infiniteScroll={infiniteScroll}
              loadedRows={displayRows.length}
              totalRowsLabel={totalRowsLabel}
              exactCountControl={exactCountControl}
              isLoadingMore={isLoadingMore}
              hasMore={hasMore}
              pageOffset={pageOffset}
              executionTimeMs={externalData ? undefined : dataResult.execution_time_ms}
              isSearchActive={Boolean(searchTerm)}
              freezeColumnsCount={freezeColumnsCount}
            />
          )
        }
        pager={
          !externalData && (
            <GridPagination
              infiniteScroll={infiniteScroll}
              totalRowsCount={totalRowsCount}
              isTotalEstimated={isTotalEstimated}
              isTotalUnknown={isTotalUnknown}
              isLoading={isLoading}
              hasMore={hasMore}
              pageOffset={pageOffset}
              pageSize={pageSize}
              onPageSizeChange={handlePageSizeChange}
              onGoToOffset={handleGoToOffset}
              onSwitchToPages={handleSwitchToPages}
              onSwitchToInfinite={handleSwitchToInfinite}
            />
          )
        }
      />

      <GridOverlays
        isInspectorDocked={isInspectorDocked}
        inspectorWidth={inspectorWidth}
        setInspectorWidth={setInspectorWidth}
        inspector={inspector}
        isRecordPanelDocked={isRecordPanelDocked}
        selectedRowIndex={selectedRowIndex}
        setIsRecordPanelOpen={setIsRecordPanelOpen}
        isEditingAllowed={isEditingAllowed}
        setIsEditModalOpen={setIsEditModalOpen}
        effectiveColumnNames={effectiveColumnNames}
        getRawColIndex={getRawColIndex}
        setSelectedCell={setSelectedCell}
        setIsInspectorOpen={setIsInspectorOpen}
        modalsProps={{
          activePkColumns,
          dataResult,
          database,
          dialect,
          displayRows: effectiveDisplayRows,
          generateSqlForTable,
          getSelectedCells,
          handleApplyStagedChanges,
          handleApplyValueToSelection,
          handleConfirmPaste,
          handleCreateRecord,
          handleSaveRow,
          isApplyingStaged,
          isEditModalOpen,
          isFillModalOpen,
          isNewRecordModalOpen,
          isPreviewSqlOpen,
          pendingPasteValidation,
          selectedRowIndex,
          setIsEditModalOpen,
          setIsFillModalOpen,
          setIsNewRecordModalOpen,
          setIsPreviewSqlOpen,
          setPendingPasteValidation,
          table,
        }}
        cellContextMenuProps={{
          cellContextMenu,
          setCellContextMenu,
          getSelectedCells,
          dataResult,
          handleSetCellNull,
          isEditingAllowed,
          setIsFillModalOpen,
          setIsInspectorOpen,
          effectiveColumnNames,
          fkByColumn,
          referencingConstraints,
          getRowValueByName,
          handleForeignKeyJump,
          handleReferencingJump,
          getSelectedDataMatrix,
          setSaveStatus,
          getRawColIndex,
          displayRows: effectiveDisplayRows,
          isCopySubmenuOpen,
          setIsCopySubmenuOpen,
          handleSmartCopy,
          handleSelectColumn,
          setIsNewRecordModalOpen,
          setIsEditModalOpen,
          getSelectedRowIndices,
          handleStageDeleteRow,
        }}
        headerMenuProps={{
          headerMenu,
          setHeaderMenu,
          handleSelectColumn,
          handleSortFromMenu,
          sortColumn,
          handleAutoSizeColumn,
          customWidths,
          handleResetColumnWidths,
          handleToggleFreezeColumn,
          freezeColumnsCount,
          handleCopyColumnName,
          externalData,
          handleFilterByColumn,
          chartColumns: columnsToChart(headerMenu, gridSelection, effectiveColumnNames),
          onChartColumns,
        }}
      />
    </div>
  );
};
