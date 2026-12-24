import React from "react";
import { useTranslation } from "react-i18next";
import { ChevronLeft, ChevronRight, ChevronsLeft, ChevronsRight, Loader2, Pin } from "lucide-react";
import { uiLocale } from "../../i18n/format";
import { PAGE_SIZE_OPTIONS } from "../../stores/preferenceStore";

export interface GridRowStatusProps {
  isExternal: boolean;
  infiniteScroll: boolean;
  loadedRows: number;
  totalRowsLabel: string;
  exactCountControl: React.ReactNode;
  isLoadingMore: boolean;
  hasMore: boolean;
  pageOffset: number;
  executionTimeMs?: number;
  isSearchActive: boolean;
  freezeColumnsCount: number;
}

/** Which rows are on screen and out of how many, for the grid footer. */
export const GridRowStatus: React.FC<GridRowStatusProps> = ({
  isExternal,
  infiniteScroll,
  loadedRows,
  totalRowsLabel,
  exactCountControl,
  isLoadingMore,
  hasMore,
  pageOffset,
  executionTimeMs,
  isSearchActive,
  freezeColumnsCount,
}) => {
  const { t } = useTranslation("dataGrid");
  const format = (n: number) => n.toLocaleString(uiLocale());
  const rows = isExternal
    ? t("pagination.loadedExternal", { count: loadedRows })
    : infiniteScroll
      ? t("pagination.loadedInfinite", { loaded: format(loadedRows), total: totalRowsLabel })
      : t("pagination.range", {
          start: format(loadedRows > 0 ? pageOffset + 1 : 0),
          end: format(loadedRows > 0 ? pageOffset + loadedRows : 0),
          total: totalRowsLabel,
        });
  return (
    <div data-grid-row-status className="flex items-center gap-2 text-[11px] text-fg-muted whitespace-nowrap tabular-nums">
      <span className="text-fg font-medium">{rows}</span>
      {!isExternal && exactCountControl}
      {!isExternal && isLoadingMore && (
        <span className="flex items-center text-accent-text gap-1">
          <Loader2 className="w-3 h-3 animate-spin" />
          <span>{t("pagination.loadingMore")}</span>
        </span>
      )}
      {!isExternal && infiniteScroll && !hasMore && loadedRows > 0 && !isLoadingMore && (
        <span className="text-fg-subtle">{t("pagination.allLoaded")}</span>
      )}
      {executionTimeMs !== undefined && <span className="text-fg-subtle">{executionTimeMs} ms</span>}
      {isSearchActive && <span className="text-warning">{t("toolbar.filteredBatch")}</span>}
      {freezeColumnsCount > 0 && (
        <span className="flex items-center gap-1">
          <Pin className="w-2.5 h-2.5" /> {freezeColumnsCount}
        </span>
      )}
    </div>
  );
};

export interface GridPaginationProps {
  infiniteScroll: boolean;
  totalRowsCount: number;
  isTotalEstimated?: boolean;
  isTotalUnknown?: boolean;
  isLoading: boolean;
  hasMore: boolean;
  pageOffset: number;
  pageSize: number;
  onPageSizeChange: (size: number) => void;
  onGoToOffset: (offset: number) => void;
  onSwitchToPages: () => void;
  onSwitchToInfinite: () => void;
}

/** Page size, page navigation and the switch to continuous scroll. */
export const GridPagination: React.FC<GridPaginationProps> = ({
  infiniteScroll,
  totalRowsCount,
  isTotalEstimated = false,
  isTotalUnknown = false,
  isLoading,
  hasMore,
  pageOffset,
  pageSize,
  onPageSizeChange,
  onGoToOffset,
  onSwitchToPages,
  onSwitchToInfinite,
}) => {
  const { t } = useTranslation("dataGrid");

  if (infiniteScroll) {
    return (
      <button
        type="button"
        onClick={onSwitchToPages}
        title={t("pagination.pagesBtnTooltip")}
        className="px-2 py-0.5 rounded text-[11px] text-fg-muted hover:text-fg hover:bg-hover transition-colors"
      >
        {t("pagination.pagesBtn")}
      </button>
    );
  }

  const currentPage = Math.floor(pageOffset / pageSize) + 1;
  const totalPages = Math.max(
    currentPage + (hasMore ? 1 : 0),
    Math.ceil(totalRowsCount / pageSize) || 1,
  );
  const pagesLabel = isTotalUnknown
    ? "?"
    : `${isTotalEstimated ? "≈" : ""}${totalPages.toLocaleString(uiLocale())}`;
  const lastPageOffset = Math.max(0, (totalPages - 1) * pageSize);
  const navBtn =
    "p-1 rounded text-fg-muted hover:text-fg hover:bg-hover disabled:opacity-40 disabled:pointer-events-none transition-colors";

  return (
    <div data-grid-pager className="flex items-center gap-1">
      <select
        value={pageSize}
        onChange={(e) => onPageSizeChange(parseInt(e.target.value, 10))}
        title={t("pagination.pageSizeTooltip")}
        aria-label={t("pagination.pageSizeTooltip")}
        className="px-1.5 py-0.5 bg-surface rounded text-fg-muted hover:text-fg text-[11px] focus:outline-none focus-visible:ring-1 focus-visible:ring-accent"
      >
        {PAGE_SIZE_OPTIONS.map((size) => (
          <option key={size} value={size}>
            {t("pagination.pageSizeOption", { count: size.toLocaleString(uiLocale()) as unknown as number })}
          </option>
        ))}
      </select>

      <button
        onClick={() => onGoToOffset(0)}
        disabled={pageOffset === 0 || isLoading}
        title={t("pagination.firstPage")}
        aria-label={t("pagination.firstPage")}
        className={navBtn}
      >
        <ChevronsLeft className="w-4 h-4" />
      </button>

      <button
        onClick={() => onGoToOffset(Math.max(0, pageOffset - pageSize))}
        disabled={pageOffset === 0 || isLoading}
        title={t("pagination.prevPage")}
        aria-label={t("pagination.prevPage")}
        className={navBtn}
      >
        <ChevronLeft className="w-4 h-4" />
      </button>

      <span className="text-fg-muted text-[11px] px-1 whitespace-nowrap tabular-nums">
        {t("pagination.pageOf", { page: currentPage.toLocaleString(uiLocale()), pages: pagesLabel })}
      </span>

      <button
        onClick={() => onGoToOffset(pageOffset + pageSize)}
        disabled={!hasMore || isLoading}
        title={t("pagination.nextPage")}
        aria-label={t("pagination.nextPage")}
        className={navBtn}
      >
        <ChevronRight className="w-4 h-4" />
      </button>

      <button
        onClick={() => onGoToOffset(lastPageOffset)}
        disabled={isTotalUnknown || !hasMore || pageOffset >= lastPageOffset || isLoading}
        title={t("pagination.lastPage")}
        aria-label={t("pagination.lastPage")}
        className={navBtn}
      >
        <ChevronsRight className="w-4 h-4" />
      </button>

      <button
        type="button"
        onClick={onSwitchToInfinite}
        title={t("pagination.infiniteBtnTooltip")}
        className="px-2 py-0.5 rounded text-[11px] text-fg-muted hover:text-fg hover:bg-hover transition-colors"
      >
        {t("pagination.infiniteBtn")}
      </button>
    </div>
  );
};
