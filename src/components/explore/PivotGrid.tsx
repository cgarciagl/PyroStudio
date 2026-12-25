import { useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { ArrowDown, ArrowUp, ChevronDown, ChevronRight } from "lucide-react";
import type { PivotLayout, PivotRow, PivotSort, PivotTable } from "../../utils/pivot";
import { shownValues } from "../../utils/pivot";
import { fieldLabel, formatFigure, keyLabel, measureLabel } from "./pivotFormat";

const ROW_HEIGHT = 26;
/** Rows drawn past the edges of the screen. */
const OVERSCAN = 12;
const CHAR_WIDTH = 7;
const INDENT = 16;

interface PivotGridProps {
  table: PivotTable;
  layout: PivotLayout;
  sort: PivotSort | null;
  onSort: (sort: PivotSort | null) => void;
  onToggle: (row: PivotRow) => void;
  /** Opens the rows behind a figure; `row` is null in the line of totals. */
  onOpen?: (row: PivotRow | null, column: number) => void;
}

const headClass = "sticky z-10 bg-surface border-b border-r border-line font-medium text-fg";

/** The pivot table: only the rows on screen are drawn. */
export function PivotGrid({ table, layout, sort, onSort, onToggle, onOpen }: PivotGridProps) {
  const { t } = useTranslation("explore");
  const box = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ first: 0, count: 40 });
  const values = shownValues(layout);
  const levels = layout.columns.length;
  // The names of the values need a line of their own when there are several.
  const headLines = levels + (values.length > 1 || !levels ? 1 : 0);

  const follow = () => {
    const el = box.current;
    if (!el) return;
    const first = Math.max(0, Math.floor(el.scrollTop / ROW_HEIGHT) - OVERSCAN);
    const count = Math.ceil((el.clientHeight || 800) / ROW_HEIGHT) + OVERSCAN * 2;
    setView((v) => (v.first === first && v.count === count ? v : { first, count }));
  };
  useLayoutEffect(() => {
    follow();
    if (!box.current || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(follow);
    observer.observe(box.current);
    return () => observer.disconnect();
  }, []);
  // Collapsing can leave the scroll past the end.
  useLayoutEffect(follow, [table]);

  const { columns, rows } = table;
  const labelOf = (row: PivotRow) => {
    const level = row.keys.length - 1;
    return keyLabel(row.keys[level], layout.rows[level]?.unit, t);
  };
  const headOf = (column: number, line: number): string => {
    const { keys, value } = columns[column];
    if (line >= levels) return measureLabel(values[value], t);
    if (!keys) return line === 0 ? t("pivot.total") : "";
    return keyLabel(keys[line], layout.columns[line].unit, t);
  };
  const widths = useMemo(
    () =>
      columns.map((column, i) => {
        const figure = formatFigure(table.largest[i], table.decimals[column.value]).length;
        const title = headOf(i, headLines - 1).length + 2;
        return Math.min(260, Math.max(84, Math.max(figure, title) * CHAR_WIDTH + 20));
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [table, layout, t],
  );
  const labelWidth = useMemo(() => {
    let widest = layout.rows.map((f) => fieldLabel(f, t)).join(" / ").length * CHAR_WIDTH + 40;
    for (const row of rows) {
      widest = Math.max(widest, labelOf(row).length * CHAR_WIDTH + row.keys.length * INDENT + 24);
      if (widest > 340) break;
    }
    return Math.min(340, Math.max(150, widest));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [table, layout, t]);

  const sortBy = (column: number) => {
    // Figures start with the largest one; labels, with the first.
    const startsDescending = column >= 0;
    if (sort?.column !== column) onSort({ column, isDescending: startsDescending });
    else if (sort.isDescending === startsDescending) onSort({ column, isDescending: !startsDescending });
    else onSort(null);
  };
  const sortIcon = (column: number) =>
    sort?.column === column &&
    (sort.isDescending ? <ArrowDown className="w-3 h-3 shrink-0" /> : <ArrowUp className="w-3 h-3 shrink-0" />);
  const ariaSort = (column: number) =>
    sort?.column !== column ? undefined : sort.isDescending ? "descending" : "ascending";

  const moveFocus = (e: KeyboardEvent<HTMLTableElement>) => {
    const cell = (e.target as HTMLElement).closest("td");
    const step = { ArrowLeft: [0, -1], ArrowRight: [0, 1], ArrowUp: [-1, 0], ArrowDown: [1, 0] }[e.key];
    if (cell && (e.key === "Enter" || e.key === " ")) {
      e.preventDefault();
      cell.click();
    }
    if (!cell || !step) return;
    e.preventDefault();
    const line = cell.parentElement as HTMLTableRowElement;
    const row = step[0] ? (step[0] < 0 ? line.previousElementSibling : line.nextElementSibling) : line;
    (row as HTMLTableRowElement | null)?.cells[cell.cellIndex + step[1]]?.focus();
  };

  const visible = rows.slice(view.first, view.first + view.count);
  const above = view.first * ROW_HEIGHT;
  const below = Math.max(0, (rows.length - view.first - visible.length) * ROW_HEIGHT);
  const figures = (row: PivotRow | null, cells: (number | null)[], extra: string, isFirst = false) =>
    cells.map((value, i) => {
      const isTotal = !columns[i].keys && levels > 0;
      const opens = onOpen && value !== null;
      return (
        <td
          key={i}
          // The arrows go on from the first figure.
          tabIndex={isFirst && i === 0 ? 0 : -1}
          onClick={opens ? () => onOpen(row, i) : undefined}
          className={`px-2 text-right tabular-nums whitespace-nowrap overflow-hidden text-ellipsis border-b border-r border-line focus:outline focus:outline-1 focus:-outline-offset-1 focus:outline-accent ${
            row && isTotal ? "font-medium" : ""
          } ${opens ? "cursor-pointer hover:bg-hover" : ""} ${extra}`}
        >
          {formatFigure(value, table.decimals[columns[i].value])}
        </td>
      );
    });

  return (
    <div ref={box} data-pivot-grid tabIndex={0} onScroll={follow} className="h-full overflow-auto focus:outline-none">
      <table
        onKeyDown={moveFocus}
        className="border-separate border-spacing-0 text-xs text-fg"
        style={{ tableLayout: "fixed", width: labelWidth + widths.reduce((a, b) => a + b, 0) }}
        aria-rowcount={rows.length + headLines + 1}
      >
        <colgroup>
          <col style={{ width: labelWidth }} />
          {widths.map((width, i) => (
            <col key={i} style={{ width }} />
          ))}
        </colgroup>
        <thead>
          {Array.from({ length: headLines }, (_, line) => {
            const isLast = line === headLines - 1;
            const cells: { column: number; span: number }[] = [];
            columns.forEach((column, i) => {
              const previous = columns[i - 1];
              const last = cells[cells.length - 1];
              const isSame =
                !isLast &&
                previous &&
                (column.keys === null
                  ? previous.keys === null
                  : previous.keys !== null &&
                    column.keys.slice(0, line + 1).every((key, k) => key === previous.keys![k]));
              if (isSame) last.span += 1;
              else cells.push({ column: i, span: 1 });
            });
            return (
              <tr key={line} style={{ height: ROW_HEIGHT }}>
                {line === 0 && (
                  <th
                    rowSpan={headLines}
                    scope="col"
                    aria-sort={ariaSort(-1)}
                    className={`${headClass} left-0 !z-20 px-2 text-left align-bottom`}
                    style={{ top: 0 }}
                  >
                    {layout.rows.length > 0 && (
                      <button
                        type="button"
                        onClick={() => sortBy(-1)}
                        className="max-w-full py-1 inline-flex items-center gap-1 hover:text-accent-text"
                      >
                        <span className="truncate">{layout.rows.map((f) => fieldLabel(f, t)).join(" / ")}</span>
                        {sortIcon(-1)}
                      </button>
                    )}
                  </th>
                )}
                {cells.map(({ column, span }) => (
                  <th
                    key={column}
                    colSpan={span}
                    scope={span > 1 ? "colgroup" : "col"}
                    aria-sort={isLast ? ariaSort(column) : undefined}
                    className={`${headClass} px-2 ${isLast ? "text-right" : "text-left"}`}
                    style={{ top: line * ROW_HEIGHT }}
                    title={headOf(column, line)}
                  >
                    {isLast ? (
                      <button
                        type="button"
                        onClick={() => sortBy(column)}
                        className="max-w-full inline-flex items-center gap-1 align-middle hover:text-accent-text"
                      >
                        {sortIcon(column)}
                        <span className="truncate">{headOf(column, line)}</span>
                      </button>
                    ) : (
                      <span className="block truncate">{headOf(column, line)}</span>
                    )}
                  </th>
                ))}
              </tr>
            );
          })}
        </thead>
        <tbody>
          {above > 0 && <tr aria-hidden style={{ height: above }} />}
          {visible.map((row, index) => {
            const label = labelOf(row);
            return (
              <tr key={row.id} style={{ height: ROW_HEIGHT }} className={row.isExpandable ? "font-medium" : "font-normal"}>
                <th
                  scope="row"
                  className={`sticky left-0 z-[5] bg-surface px-2 text-left border-b border-r border-line ${
                    row.isExpandable ? "font-medium" : "font-normal"
                  }`}
                >
                  <span className="flex items-center gap-1" style={{ paddingLeft: (row.keys.length - 1) * INDENT }}>
                    {row.isExpandable ? (
                      <button
                        type="button"
                        aria-expanded={!row.isCollapsed}
                        aria-label={t(row.isCollapsed ? "pivot.expand" : "pivot.collapse", { label })}
                        onClick={() => onToggle(row)}
                        className="-ml-1 p-0.5 rounded text-fg-muted hover:text-fg hover:bg-hover"
                      >
                        {row.isCollapsed ? <ChevronRight className="w-3 h-3" /> : <ChevronDown className="w-3 h-3" />}
                      </button>
                    ) : null}
                    <span className="truncate" title={label}>{label}</span>
                  </span>
                </th>
                {figures(row, row.cells(), "bg-canvas", index === 0)}
              </tr>
            );
          })}
          {below > 0 && <tr aria-hidden style={{ height: below }} />}
        </tbody>
        {/* The last line stays in sight. */}
        <tfoot>
          <tr style={{ height: ROW_HEIGHT }} className="font-semibold">
            <th
              scope="row"
              className="sticky left-0 bottom-0 z-20 bg-surface px-2 text-left border-t border-r border-line-strong"
            >
              {t("pivot.total")}
            </th>
            {figures(null, table.total, "sticky bottom-0 z-10 bg-surface border-t border-t-line-strong")}
          </tr>
        </tfoot>
      </table>
    </div>
  );
}
