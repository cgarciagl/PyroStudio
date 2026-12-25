import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  ArrowLeftRight,
  Check,
  ChevronsDownUp,
  ChevronsUpDown,
  Copy,
  FileSpreadsheet,
  Loader2,
  PanelRight,
  RefreshCw,
  Table2,
} from "lucide-react";
import type { PivotData } from "../../types/dataProfile";
import { dbService } from "../../services/tauriDb";
import { useUIStore } from "../../stores/uiStore";
import { formatDecimal } from "../../i18n/format";
import { errorText } from "../../utils/errors";
import { uid } from "../../utils/uid";
import type { ExploreColumn } from "../../utils/exploreChart";
import {
  buildTable,
  buildTree,
  columnCount,
  covers,
  EMPTY_LAYOUT,
  expandableRows,
  isEmptyLayout,
  MAX_PIVOT_COLUMNS,
  pivotNeeds,
  shownValues,
  type PivotLayout,
  type PivotNeeds,
  type PivotRow,
  type PivotSort,
  type PivotSource,
} from "../../utils/pivot";
import { ghostBtn, iconBtn, secondaryBtn } from "../ui/styles";
import { PivotFields } from "./PivotFields";
import { PivotGrid } from "./PivotGrid";
import { fieldLabel, measureLabel } from "./pivotFormat";
import { pivotSheet } from "./pivotSheet";
import { formatCount } from "./profileFormat";

/** Time to make another change before a table is read, in ms. */
const READ_DELAY = 250;

/** A figure of the table: what each field is worth there. */
export interface PivotCell {
  source: PivotSource;
  /** Position in the fields of `source`, and value. */
  keys: { field: number; key: unknown }[];
}

interface PivotViewProps {
  /** Table or query, to name the file. */
  name: string;
  columns: ExploreColumn[];
  /** Reads the groups; keep the same function while the data is the same. */
  read: (needs: PivotNeeds, operationId: string) => Promise<PivotData> | PivotData;
  /** The rows are read from the server: it takes time and can be cancelled. */
  isRemote?: boolean;
  /** Changes when the data did. */
  version?: unknown;
  /** A table to start with. */
  suggestion: PivotLayout | null;
  /** Which rows are added up, in words, when they are not all. */
  scope?: ReactNode;
  onOpenCell?: (cell: PivotCell) => void;
}

/** Pivot table: drag columns to rows, columns and values. */
export function PivotView({ name, columns, read, isRemote = false, version, suggestion, scope, onOpenCell }: PivotViewProps) {
  const { t } = useTranslation("explore");
  const [layout, setLayout] = useState<PivotLayout>(EMPTY_LAYOUT);
  const [sort, setSort] = useState<PivotSort | null>(null);
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const [isPanelOpen, setIsPanelOpen] = useState(true);
  const [attempt, setAttempt] = useState(0);
  const [loaded, setLoaded] = useState<{ source: PivotSource; version: unknown; attempt: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [isCancelled, setIsCancelled] = useState(false);
  const stop = useRef<(() => void) | null>(null);

  const needs = useMemo(() => pivotNeeds(layout), [layout]);
  const isEmpty = isEmptyLayout(layout);
  const isReady =
    !isEmpty &&
    loaded !== null &&
    loaded.version === version &&
    loaded.attempt === attempt &&
    covers(loaded.source, needs);
  const key = JSON.stringify(needs);

  useEffect(() => {
    if (isEmpty || isReady) return;
    const wanted: PivotNeeds = JSON.parse(key);
    const operationId = `pivot-${uid()}`;
    let active = true;
    let isRunning = false;
    setError(null);
    setIsCancelled(false);
    const run = async () => {
      isRunning = true;
      try {
        const data = await read(wanted, operationId);
        if (active) setLoaded({ source: { ...wanted, data }, version, attempt });
      } catch (err) {
        if (active) setError(errorText(err));
      } finally {
        isRunning = false;
      }
    };
    const timer = setTimeout(() => void run(), isRemote ? READ_DELAY : 0);
    const end = () => {
      active = false;
      clearTimeout(timer);
      if (isRunning && isRemote) void stopServer(operationId, () => isRunning);
    };
    stop.current = end;
    return end;
  }, [isEmpty, isReady, key, read, isRemote, version, attempt]);

  // While another table is read, the previous one stays in sight.
  const previous = useRef<{ source: PivotSource; layout: PivotLayout } | null>(null);
  if (isEmpty) previous.current = null;
  else if (isReady) previous.current = { source: loaded.source, layout };
  const shown = previous.current;
  const shownSource = shown?.source;
  const shownLayout = shown?.layout;
  const tree = useMemo(
    () =>
      shownSource && shownLayout && !shownSource.data.too_many ? buildTree(shownSource, shownLayout) : null,
    [shownSource, shownLayout],
  );
  const wide = tree ? columnCount(tree) : 0;
  const table = useMemo(
    () => (tree && columnCount(tree) <= MAX_PIVOT_COLUMNS ? buildTable(tree, sort, collapsed) : null),
    [tree, sort, collapsed],
  );
  const isReading = !isEmpty && !isReady && !error && !isCancelled;

  const change = (next: PivotLayout) => {
    // The columns are others, and so are the rows that were collapsed.
    if (JSON.stringify([next.columns, next.values]) !== JSON.stringify([layout.columns, layout.values])) setSort(null);
    if (JSON.stringify(next.rows) !== JSON.stringify(layout.rows)) setCollapsed(new Set());
    setLayout(next);
  };
  const toggle = (row: PivotRow) =>
    setCollapsed((current) => {
      const next = new Set(current);
      if (!next.delete(row.id)) next.add(row.id);
      return next;
    });
  const openCell = (row: PivotRow | null, column: number) => {
    if (!shown || !table) return;
    const place = (field: PivotLayout["rows"][number]) =>
      shown.source.fields.findIndex((f) => f.column === field.column && f.unit === field.unit);
    const across = table.columns[column].keys ?? [];
    const keys = [
      ...(row?.keys ?? []).map((k, i) => ({ field: place(shown.layout.rows[i]), key: k })),
      ...across.map((k, i) => ({ field: place(shown.layout.columns[i]), key: k })),
    ];
    onOpenCell?.({ source: shown.source, keys });
  };

  const example =
    suggestion &&
    t("pivot.exampleBy", {
      value: measureLabel(shownValues(suggestion)[0], t),
      fields: [...suggestion.rows, ...suggestion.columns]
        .map((f) => fieldLabel(f, t))
        .reduce((a, b) => t("pivot.both", { a, b })),
    });
  const elapsed = shown?.source.data.execution_time_ms ?? 0;

  const message = error ? (
    <span role="alert">
      {t("pivot.error")}: {error}
      <span className="block mt-3">
        <button type="button" className={secondaryBtn} onClick={() => setAttempt((n) => n + 1)}>{t("pivot.retry")}</button>
      </span>
    </span>
  ) : isCancelled ? (
    <span>
      {t("pivot.cancelled")}
      <span className="block mt-3">
        <button type="button" className={secondaryBtn} onClick={() => setAttempt((n) => n + 1)}>{t("pivot.retry")}</button>
      </span>
    </span>
  ) : isEmpty ? (
    <span className="max-w-sm">
      <Table2 className="w-6 h-6 mx-auto mb-3 text-fg-subtle" />
      <span className="block text-sm text-fg mb-1">{t("pivot.emptyTitle")}</span>
      {t("pivot.emptyHint")}
      {suggestion && (
        <span className="block mt-4">
          <button type="button" data-pivot-example className={secondaryBtn} onClick={() => change(suggestion)}>
            {t("pivot.example", { example })}
          </button>
        </span>
      )}
    </span>
  ) : isReady && loaded.source.data.too_many ? (
    t("pivot.tooMany", { limit: formatCount(loaded.source.data.limit) })
  ) : isReady && wide > MAX_PIVOT_COLUMNS ? (
    t("pivot.tooWide", { wide: formatCount(wide), limit: MAX_PIVOT_COLUMNS })
  ) : isReady && table && table.count === 0 ? (
    t("pivot.noRows")
  ) : null;

  const isTableShown = !message && table !== null && shown !== null;

  return (
    <div data-pivot className="h-full flex-1 min-h-0 flex flex-col bg-surface">
      <div className="px-3 py-1 min-h-[2.25rem] flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-fg-muted border-b border-line">
        {isReading ? (
          <span role="status" className="flex items-center gap-2 text-fg">
            <Loader2 className="w-3.5 h-3.5 animate-spin" />
            {t("pivot.reading")}
            {isRemote && (
              <button
                type="button"
                className={ghostBtn}
                onClick={() => {
                  stop.current?.();
                  setIsCancelled(true);
                }}
              >
                {t("pivot.cancel")}
              </button>
            )}
          </span>
        ) : (
          isTableShown && (
            <>
              <span className="text-fg">
                {scope ?? t("pivot.rowsRead", { rows: formatCount(table.count) })}
                {isRemote && ` · ${elapsed < 1000 ? `${elapsed} ms` : `${formatDecimal(elapsed / 1000)} s`}`}
              </span>
              {onOpenCell && <span>{t("pivot.clickCell")}</span>}
            </>
          )
        )}
        <span className="ml-auto flex items-center gap-1">
          {isTableShown && !isReading && (
            <PivotExport name={name} sheet={() => pivotSheet(table, shown.layout, t)} />
          )}
          {isTableShown && shown.layout.rows.length > 1 && tree && (
            <button
              type="button"
              className={iconBtn}
              title={t(collapsed.size ? "pivot.expandAll" : "pivot.collapseAll")}
              aria-label={t(collapsed.size ? "pivot.expandAll" : "pivot.collapseAll")}
              onClick={() => setCollapsed(new Set(collapsed.size ? [] : expandableRows(tree)))}
            >
              {collapsed.size ? <ChevronsUpDown className="w-3.5 h-3.5" /> : <ChevronsDownUp className="w-3.5 h-3.5" />}
            </button>
          )}
          {!isEmpty && (
            <>
              {isRemote && (
                <button
                  type="button"
                  className={iconBtn}
                  title={t("pivot.refresh")}
                  aria-label={t("pivot.refresh")}
                  onClick={() => setAttempt((n) => n + 1)}
                >
                  <RefreshCw className="w-3.5 h-3.5" />
                </button>
              )}
              <button
                type="button"
                className={ghostBtn}
                title={t("pivot.swapTitle")}
                onClick={() => change({ ...layout, rows: layout.columns, columns: layout.rows })}
              >
                <ArrowLeftRight className="w-3.5 h-3.5" /> {t("pivot.swap")}
              </button>
              <button type="button" className={ghostBtn} onClick={() => change(EMPTY_LAYOUT)}>{t("pivot.clear")}</button>
            </>
          )}
          <button
            type="button"
            className={iconBtn}
            aria-pressed={isPanelOpen}
            title={t(isPanelOpen ? "pivot.hideFields" : "pivot.showFields")}
            aria-label={t(isPanelOpen ? "pivot.hideFields" : "pivot.showFields")}
            onClick={() => setIsPanelOpen((open) => !open)}
          >
            <PanelRight className="w-3.5 h-3.5" />
          </button>
        </span>
      </div>
      <div className="flex-1 min-h-0 flex">
        <div className="flex-1 min-w-0 bg-canvas">
          {isTableShown ? (
            <div className={`h-full transition-opacity ${isReading ? "opacity-50 pointer-events-none" : ""}`}>
              <PivotGrid
                table={table}
                layout={shown.layout}
                sort={sort}
                onSort={setSort}
                onToggle={toggle}
                onOpen={onOpenCell && openCell}
              />
            </div>
          ) : (
            <div className="h-full flex items-center justify-center p-6 text-center text-xs text-fg-muted">{message}</div>
          )}
        </div>
        {isPanelOpen && (
          <div className="w-60 shrink-0 border-l border-line">
            <PivotFields columns={columns} layout={layout} onChange={change} />
          </div>
        )}
      </div>
    </div>
  );
}

/** Stops the query on the server too. It may be about to start: insists for a moment. */
async function stopServer(operationId: string, isRunning: () => boolean) {
  for (let i = 0; i < 10 && isRunning(); i++) {
    // An engine may not allow it (Oracle asks for a privilege): the query just ends.
    const isStopped = await dbService.cancelQuery(operationId).catch(() => true);
    if (isStopped) return;
    await new Promise((resolve) => setTimeout(resolve, 300));
  }
}

function PivotExport({ name, sheet }: { name: string; sheet: () => ReturnType<typeof pivotSheet> }) {
  const { t } = useTranslation("explore");
  const [done, setDone] = useState<{ text: string; isCopied: boolean } | null>(null);
  useEffect(() => {
    if (!done) return;
    const timer = setTimeout(() => setDone(null), 4000);
    return () => clearTimeout(timer);
  }, [done]);

  const run = async (action: () => Promise<typeof done>) => {
    try {
      setDone(await action());
    } catch (err) {
      useUIStore.getState().showAlert({
        title: t("pivot.exportError"),
        message: errorText(err),
        variant: "warning",
        icon: "alert",
      });
    }
  };
  const copy = async () => {
    const { columns, rows } = sheet();
    // Tabs and line breaks would open other cells in the spreadsheet.
    const text = [columns, ...rows]
      .map((row) => row.map((cell) => (cell === null ? "" : String(cell).replace(/[\t\r\n]+/g, " "))).join("\t"))
      .join("\n");
    await navigator.clipboard.writeText(text);
    return { text: t("pivot.copied"), isCopied: true };
  };
  const save = async () => {
    const path = await dbService.saveExcelDialog(`${name} ${t("pivot.tab")}`.trim());
    if (!path) return null;
    const { columns, rows } = sheet();
    const summary = await dbService.exportDataset(columns, rows, path);
    return { text: t("pivot.saved", { path: summary.file_path }), isCopied: false };
  };

  return (
    <>
      <span role="status" className="max-w-[16rem] truncate text-fg" title={done?.text}>{done?.text}</span>
      <button type="button" className={iconBtn} title={t("pivot.copy")} aria-label={t("pivot.copy")} onClick={() => void run(copy)}>
        {done?.isCopied ? <Check className="w-3.5 h-3.5 text-success" /> : <Copy className="w-3.5 h-3.5" />}
      </button>
      <button type="button" className={iconBtn} title={t("pivot.excel")} aria-label={t("pivot.excel")} onClick={() => void run(save)}>
        <FileSpreadsheet className="w-3.5 h-3.5" />
      </button>
    </>
  );
}
