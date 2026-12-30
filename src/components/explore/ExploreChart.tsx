import { useMemo, useRef, useState, type ReactNode } from "react";
import type { ECharts } from "echarts/core";
import { useTranslation } from "react-i18next";
import { Loader2, RefreshCw } from "lucide-react";
import { EChart } from "../charts/EChart";
import { usePreferenceStore } from "../../stores/preferenceStore";
import type { TimelineDay } from "../../types/dataProfile";
import type { ExploreColumn, ExploreSelection, TimeUnit } from "../../utils/exploreChart";
import { iconBtn } from "../ui/styles";
import { ChartImageButtons } from "./ChartImageButtons";
import { buildExplore, formatCorrelation } from "./exploreOptions";
import { formatCount } from "./profileFormat";

interface ExploreChartProps {
  /** Chart type buttons. */
  kinds: ReactNode;
  columns: ExploreColumn[];
  selection: ExploreSelection;
  onChange: (change: Partial<ExploreSelection>) => void;
  data: { columns: string[]; rows: unknown[][] } | null;
  isLoading?: boolean;
  error?: string | null;
  /** Which rows are drawn, in words. */
  scope?: string;
  /** Totals per day of the whole table, for the chart over time. */
  days?: TimelineDay[];
  /** Shown while reading, next to the message. */
  action?: ReactNode;
  loadingText?: string;
  /** Reads the rows again; without it they are the loaded ones. */
  onRefresh?: () => void;
  /** Name of the table or query, for the image file. */
  name: string;
  /** Columns that identify a row, shown first on its point. */
  keys?: string[];
  numberRows?: boolean;
  /** Opens the row of a point of the scatter plot; `hint` says so. */
  onOpenRow?: { open: (row: number) => void; hint: string };
}

const UNITS: TimeUnit[] = ["auto", "day", "week", "month", "quarter", "year"];
const selectClass =
  "max-w-[11rem] bg-canvas border border-line text-fg rounded px-1.5 py-0.5 focus:outline-none";

/** Histogram, scatter or violin of the chosen columns, ready without configuring anything. */
export function ExploreChart({
  kinds,
  columns,
  selection,
  onChange,
  data,
  isLoading = false,
  error,
  scope,
  days,
  action,
  loadingText,
  onRefresh,
  name,
  keys,
  numberRows,
  onOpenRow,
}: ExploreChartProps) {
  const { t } = useTranslation("explore");
  const theme = usePreferenceStore((s) => s.theme);
  const [hideOutliers, setHideOutliers] = useState(true);
  const result = useMemo(
    () => (data ? buildExplore({ selection, columns, data, hideOutliers, days, keys, numberRows, t }) : null),
    // The colors of the option come from the theme.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [data, selection, columns, hideOutliers, days, keys, numberRows, t, theme],
  );
  const measures = columns.filter((c) => c.kind !== "text");
  const chartRef = useRef<ECharts | null>(null);
  const isScatter = selection.kind === "scatter";
  const isTimeline = selection.kind === "timeline";
  const isMap = selection.kind === "correlation";
  const dates = columns.filter((c) => c.kind === "date");
  const pairs = result?.pairs;
  const pointRows = result?.pointRows;
  const isText = !isScatter && !isMap && columns.find((c) => c.name === selection.value)?.kind === "text";
  const hasGroup = !isTimeline && !isMap && !isText;

  return (
    <div data-explore-chart className="h-full flex-1 flex flex-col min-h-0">
      <div className="px-3 py-1.5 flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[11px] text-fg-muted border-b border-line">
        {kinds}
        {isTimeline ? (
          <>
            <ColumnSelect
              label={t("chart.date")}
              value={selection.date}
              // SQLite may declare its dates as text or numbers.
              columns={dates.length ? dates : columns}
              onChange={(date) => onChange({ date })}
            />
            <ColumnSelect
              label={t("chart.measured")}
              value={selection.measure}
              columns={columns.filter((c) => c.kind === "number")}
              none={t("chart.countRows")}
              onChange={(measure) => onChange({ measure })}
            />
            {selection.measure && (
              <label className="flex items-center gap-1.5">
                {t("chart.operation")}
                <select
                  value={selection.operation}
                  onChange={(e) => onChange({ operation: e.target.value as "sum" | "avg" })}
                  className={selectClass}
                >
                  <option value="sum">{t("chart.sum")}</option>
                  <option value="avg">{t("chart.avg")}</option>
                </select>
              </label>
            )}
            <label className="flex items-center gap-1.5">
              {t("chart.unit")}
              <select
                value={selection.unit}
                onChange={(e) => onChange({ unit: e.target.value as TimeUnit })}
                className={selectClass}
              >
                {UNITS.map((unit) => (
                  <option key={unit} value={unit}>{t(`chart.unit_${unit}` as "chart.unit_auto")}</option>
                ))}
              </select>
            </label>
          </>
        ) : isMap ? null : isScatter ? (
          <>
            <ColumnSelect label={t("chart.x")} value={selection.x} columns={measures} onChange={(x) => onChange({ x })} />
            <ColumnSelect label={t("chart.y")} value={selection.y} columns={measures} onChange={(y) => onChange({ y })} />
          </>
        ) : (
          <ColumnSelect
            label={t("chart.value")}
            value={selection.value}
            columns={selection.kind === "violin" ? measures : columns}
            onChange={(value) => onChange({ value })}
          />
        )}
        {hasGroup && (
          <ColumnSelect
            label={isScatter ? t("chart.colorBy") : t("chart.compareBy")}
            value={selection.group}
            columns={columns}
            none={t("chart.none")}
            onChange={(group) => onChange({ group })}
          />
        )}
        {(hasGroup || isMap) && (
          <label className="flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              className="accent-accent"
              checked={hideOutliers}
              onChange={(e) => setHideOutliers(e.target.checked)}
            />
            {result?.hiddenOutliers
              ? t("chart.hidden", { count: result.hiddenOutliers })
              : t("chart.hideOutliers")}
          </label>
        )}
        <span className="ml-auto flex items-center gap-3">
          {result?.correlation != null && (
            <span className="text-fg">{t("chart.correlationValue", { value: formatCorrelation(result.correlation) })}</span>
          )}
          {result?.shownLabels && <span>{t("chart.hiddenLabels", { shown: result.shownLabels })}</span>}
          {pointRows && onOpenRow && <span>{onOpenRow.hint}</span>}
          {pairs && <span>{t("chart.clickPair")}</span>}
          {result?.comparedColumns && <span>{t("chart.firstColumns", { count: result.comparedColumns })}</span>}
          {isLoading && data && <Loader2 className="w-3.5 h-3.5 animate-spin" aria-label={t("chart.loading")} />}
          <span>
            {result?.datedRows !== undefined
              ? [t("chart.allRowsUsed", { rows: formatCount(result.datedRows) }), scope].filter(Boolean).join(" · ")
              : (scope ?? (data ? t("chart.rowsUsed", { rows: formatCount(data.rows.length) }) : ""))}
          </span>
          {onRefresh && (data || error) && !isLoading && (
            <button
              type="button"
              className={iconBtn}
              onClick={onRefresh}
              title={t("pivot.refresh")}
              aria-label={t("pivot.refresh")}
            >
              <RefreshCw className="w-3.5 h-3.5" />
            </button>
          )}
          {result?.option && !error && (
            <ChartImageButtons chartRef={chartRef} name={`${name} ${t(`chart.${selection.kind}`)}`} />
          )}
        </span>
      </div>
      <div className="flex-1 min-h-0 p-3">
        {error ? (
          <Message role="alert">{t("chart.error")}: {error}</Message>
        ) : !result ? (
          <Message role={action ? undefined : "status"}>
            {loadingText ?? t("chart.loading")}
            {action && <span className="block mt-3">{action}</span>}
          </Message>
        ) : result.option ? (
          <EChart
            option={result.option}
            chartRef={chartRef}
            onItemClick={
              pairs || (pointRows && onOpenRow)
                ? (index, series) => {
                    const pair = pairs?.[index];
                    if (pair) onChange({ kind: "scatter", x: pair[0], y: pair[1], group: "" });
                    const row = pointRows?.[series]?.[index];
                    if (row !== undefined) onOpenRow?.open(row);
                  }
                : undefined
            }
          />
        ) : (
          <Message>{t(`chart.${result.problem ?? "empty"}`)}</Message>
        )}
      </div>
    </div>
  );
}

function Message({ children, role }: { children: ReactNode; role?: string }) {
  return (
    <div role={role} className="h-full flex items-center justify-center p-6 text-center text-xs text-fg-muted">
      <span>{children}</span>
    </div>
  );
}

function ColumnSelect({
  label,
  value,
  columns,
  none,
  onChange,
}: {
  label: string;
  value: string;
  columns: ExploreColumn[];
  none?: string;
  onChange: (name: string) => void;
}) {
  const isListed = columns.some((c) => c.name === value);
  return (
    <label className="flex items-center gap-1.5">
      {label}
      <select
        value={isListed ? value : ""}
        onChange={(e) => onChange(e.target.value)}
        className={selectClass}
      >
        {(none || !isListed) && <option value="">{none ?? "—"}</option>}
        {columns.map((c) => (
          <option key={c.name} value={c.name}>{c.name}</option>
        ))}
      </select>
    </label>
  );
}
