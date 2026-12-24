import React from "react";
import { useTranslation } from "react-i18next";
import { Check, Loader2, Minus, Square, X } from "lucide-react";

export interface GridFooterBarProps {
  isEditingAllowed: boolean;
  selectedRowCount: number;
  stagedChangeCount: number;
  isApplyingStaged: boolean;
  isBusy: boolean;
  canStop: boolean;
  onDeleteSelected: () => void;
  onApplyChanges: () => void;
  onDiscardChanges: () => void;
  onPreviewSql: () => void;
  onStop: () => void;
  /** Rows on screen and total. */
  status: React.ReactNode;
  /** Page navigation; absent for query results. */
  pager?: React.ReactNode;
}

const footerBtnBase =
  "inline-flex items-center justify-center w-6 h-6 rounded text-fg-muted hover:text-fg hover:bg-hover transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent disabled:opacity-30 disabled:pointer-events-none";

/**
 * Grid footer: rows on screen, Delete (-), Apply (✓), Discard (×), Stop (■) and
 * page navigation. Adding a record and reloading live in the toolbar.
 */
export const GridFooterBar: React.FC<GridFooterBarProps> = ({
  isEditingAllowed,
  selectedRowCount,
  stagedChangeCount,
  isApplyingStaged,
  isBusy,
  canStop,
  onDeleteSelected,
  onApplyChanges,
  onDiscardChanges,
  onPreviewSql,
  onStop,
  status,
  pager,
}) => {
  const { t } = useTranslation("dataGrid");

  const canDelete = isEditingAllowed && selectedRowCount > 0 && !isBusy && !isApplyingStaged;
  const hasStaged = stagedChangeCount > 0;
  const canCommitOrDiscard = hasStaged && !isApplyingStaged;

  const deleteTitle = selectedRowCount > 0
    ? t("footer.deleteRecord", { count: selectedRowCount })
    : t("footer.deleteRecordNoSelection");
  const applyTitle = hasStaged
    ? t("footer.applyChanges", { count: stagedChangeCount })
    : t("footer.applyChangesNone");
  const discardTitle = hasStaged ? t("footer.discardChanges") : t("footer.discardChangesNone");

  return (
    <div
      data-grid-footer
      role="toolbar"
      aria-label={t("footer.toolbarLabel")}
      className="flex flex-wrap items-center gap-x-3 gap-y-0.5 px-3 py-1 border-t border-line bg-surface shrink-0"
    >
      {status}

      {(isEditingAllowed || hasStaged) && (
        <div className="flex items-center gap-0.5">
          <button
            type="button"
            onClick={onDeleteSelected}
            disabled={!canDelete}
            title={deleteTitle}
            aria-label={deleteTitle}
            className={`${footerBtnBase} hover:text-danger`}
          >
            <Minus className="w-3.5 h-3.5" />
          </button>

          <span aria-hidden="true" className="w-px h-3.5 bg-line mx-1" />

          <button
            type="button"
            onClick={onApplyChanges}
            disabled={!canCommitOrDiscard}
            title={applyTitle}
            aria-label={applyTitle}
            className={`${footerBtnBase} ${hasStaged ? "text-success hover:text-success" : ""}`}
          >
            {isApplyingStaged ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin text-accent-text" />
            ) : (
              <Check className="w-3.5 h-3.5" />
            )}
          </button>

          <button
            type="button"
            onClick={onDiscardChanges}
            disabled={!canCommitOrDiscard}
            title={discardTitle}
            aria-label={discardTitle}
            className={`${footerBtnBase} hover:text-danger`}
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {canStop && (
        <button
          type="button"
          onClick={onStop}
          title={t("footer.stop")}
          aria-label={t("footer.stop")}
          className={`${footerBtnBase} text-danger hover:text-danger`}
        >
          <Square className="w-2.5 h-2.5 fill-current" />
        </button>
      )}

      {(selectedRowCount > 0 || hasStaged) && (
        <div className="flex items-center gap-2 text-[11px] font-mono text-fg-subtle tabular-nums pr-1">
          {selectedRowCount > 0 && (
            <span>{t("footer.selectedRows", { count: selectedRowCount })}</span>
          )}
          {hasStaged && (
            <button
              type="button"
              onClick={onPreviewSql}
              disabled={isApplyingStaged}
              title={t("stagedBar.previewSqlTooltip")}
              className="text-warning hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent rounded disabled:opacity-40"
            >
              {t("stagedBar.pendingCount", { count: stagedChangeCount })}
            </button>
          )}
        </div>
      )}

      {pager && <div className="ml-auto">{pager}</div>}
    </div>
  );
};
