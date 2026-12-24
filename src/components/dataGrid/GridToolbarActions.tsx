import React from "react";
import { useTranslation } from "react-i18next";
import { Filter, PanelRight, Plus, RefreshCw, Search, X } from "lucide-react";
import type { TableDataResult } from "../../types/database";
import { iconBtn } from "../ui/styles";
import type { FilterRule } from "../VisualFilterBuilder";
import { SmartCopyMenu } from "./SmartCopyMenu";
import type { SmartCopyFormat } from "./copyFormats";

export interface GridToolbarActionsProps {
  dataResult: TableDataResult | null;
  extraToolbarActions: React.ReactNode;
  filterRules: FilterRule[];
  getSelectedDataMatrix: () => { columns: string[]; rows: any[][] };
  handleClearServerFilter: () => void;
  handleSmartCopy: (format: SmartCopyFormat) => void;
  hasSelectionRange: boolean;
  isCopyMenuOpen: boolean;
  isEditingAllowed: boolean;
  isFilterBuilderOpen: boolean;
  isLoading: boolean;
  isRecordPanelOpen: boolean;
  isServerFilterActive: boolean;
  isWideLayout: boolean;
  loadData: (offset: number, limit: number) => void;
  pageOffset: number;
  pageSize: number;
  searchTerm: string;
  serverFilter: string;
  setIsCopyMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  setIsFilterBuilderOpen: React.Dispatch<React.SetStateAction<boolean>>;
  setIsNewRecordModalOpen: (open: boolean) => void;
  setIsRecordPanelOpen: React.Dispatch<React.SetStateAction<boolean>>;
  setSearchTerm: (term: string) => void;
}

/** Grid toolbar: search, filters, new record, copy, record detail and reload. */
export const GridToolbarActions: React.FC<GridToolbarActionsProps> = ({
  dataResult,
  extraToolbarActions,
  filterRules,
  getSelectedDataMatrix,
  handleClearServerFilter,
  handleSmartCopy,
  hasSelectionRange,
  isCopyMenuOpen,
  isEditingAllowed,
  isFilterBuilderOpen,
  isLoading,
  isRecordPanelOpen,
  isServerFilterActive,
  isWideLayout,
  loadData,
  pageOffset,
  pageSize,
  searchTerm,
  serverFilter,
  setIsCopyMenuOpen,
  setIsFilterBuilderOpen,
  setIsNewRecordModalOpen,
  setIsRecordPanelOpen,
  setSearchTerm,
}) => {
  const { t } = useTranslation("dataGrid");

  return (
  <div className="flex items-center space-x-2 flex-1 min-w-0">
    {/* Search Input (Local batch) */}
    <div className="relative flex-1 min-w-[110px] max-w-xs" title={t("toolbar.searchTooltip")}>
      <Search className="w-3.5 h-3.5 text-fg-subtle absolute left-2.5 top-1/2 -translate-y-1/2" />
      <input
        type="text"
        placeholder={t("toolbar.searchPlaceholder")}
        value={searchTerm}
        onChange={(e) => setSearchTerm(e.target.value)}
        className="w-full pl-8 pr-3 py-1 bg-surface border border-line rounded text-fg placeholder:text-fg-subtle text-xs font-mono focus:outline-none focus:border-accent transition-colors"
      />
    </div>

    {/* Visual Filter Button */}
    <button
      type="button"
      onClick={() => setIsFilterBuilderOpen((prev) => !prev)}
      title={t("toolbar.filterTooltip")}
      className={`shrink-0 flex items-center space-x-1.5 px-2.5 py-1 text-xs font-medium rounded-md transition-all border ${
        isFilterBuilderOpen
          ? "bg-accent/25 text-accent-text border-accent/60 font-semibold shadow-xs"
          : isServerFilterActive
          ? "text-accent-text border-accent/40"
          : "border-transparent text-fg-muted hover:text-fg hover:bg-hover"
      }`}
    >
      <Filter className={`w-3.5 h-3.5 ${isServerFilterActive ? "text-accent-text" : "text-fg-muted"}`} />
      <span>{t("toolbar.filterBtn")}</span>
      {isServerFilterActive && (
        <span className="px-1.5 py-0.2 rounded-full text-[11px] font-mono font-bold bg-accent-solid text-accent-fg">
          {filterRules.filter((r) => r.enabled).length || 1}
        </span>
      )}
    </button>

    {/* Quick Active Filter Pill */}
    {isServerFilterActive && serverFilter && (
      <div
        className={`flex items-center space-x-1 px-2 py-0.5 rounded text-[11px] font-mono border max-w-[200px] 2xl:max-w-sm shrink min-w-[60px] truncate bg-accent-soft border-accent/30 text-accent-text`}
        title={t("toolbar.activeFilterTooltip", { filter: serverFilter })}
      >
        <span className="truncate cursor-pointer" onClick={() => setIsFilterBuilderOpen(true)}>
          {serverFilter}
        </span>
        <button
          type="button"
          onClick={handleClearServerFilter}
          className="text-fg-muted hover:text-danger transition-colors"
          title={t("toolbar.clearFilterTooltip")}
        >
          <X className="w-3 h-3" />
        </button>
      </div>
    )}

    {/* Create New Record Button */}
    {isEditingAllowed && (
      <button
        onClick={() => setIsNewRecordModalOpen(true)}
        title={t("toolbar.newRecordTooltip")}
        className="shrink-0 flex items-center space-x-1.5 px-2.5 py-1 rounded text-xs text-fg hover:text-fg hover:bg-hover transition-colors"
      >
        <Plus className="w-3.5 h-3.5 text-fg-muted" />
        <span>{t("toolbar.newRecord")}</span>
      </button>
    )}

    {/* Smart Multi-Format Copy Dropdown (Only visible when a range of cells, rows, or columns is selected) */}
    {hasSelectionRange && (
      <SmartCopyMenu
        isOpen={isCopyMenuOpen}
        onToggle={() => setIsCopyMenuOpen((prev) => !prev)}
        getRowCount={() => getSelectedDataMatrix().rows.length}
        onCopy={handleSmartCopy}
      />
    )}

    {/* Extra toolbar actions */}
    {extraToolbarActions}

    {/* Refresh button */}
    <button
      type="button"
      onClick={() => loadData(pageOffset, pageSize)}
      disabled={isLoading}
      title={t("toolbar.refreshTooltip")}
      aria-label={t("toolbar.refreshTooltip")}
      className="flex items-center space-x-1.5 px-2 py-1 rounded text-xs text-fg-muted hover:text-fg hover:bg-hover disabled:opacity-50 transition-colors shrink-0 ml-auto"
    >
      <RefreshCw className={`w-3.5 h-3.5 ${isLoading ? "animate-spin text-accent-text" : ""}`} />
      <span className="hidden lg:inline">{t("toolbar.refreshBtn")}</span>
    </button>

    {isWideLayout && dataResult && (
      <button
        onClick={() => setIsRecordPanelOpen((v) => !v)}
        className={`${iconBtn} ${isRecordPanelOpen ? "text-accent-text" : ""}`}
        title={isRecordPanelOpen ? t("toolbar.hideRecordDetail") : t("toolbar.showRecordDetail")}
      >
        <PanelRight className="w-3.5 h-3.5" />
      </button>
    )}
  </div>
  );
};
