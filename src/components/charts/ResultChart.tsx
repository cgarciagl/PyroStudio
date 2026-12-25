import React, { useMemo, useState, useRef } from "react";
import type { ECharts } from "echarts/core";
import { useTranslation } from "react-i18next";
import { EChart, axisStyle, baseOption } from "./EChart";
import { buildSeries, MAX_CHART_POINTS, numericColumns, suggestChart } from "../../utils/chartData";
import { inferColumns, suggestExplore, type ExploreKind, type ExploreSelection } from "../../utils/exploreChart";
import { ChartKindButtons, type ChartKind } from "../explore/ChartKindButtons";
import { ChartImageButtons } from "../explore/ChartImageButtons";
import { ExploreChart } from "../explore/ExploreChart";
import { withKind } from "../explore/TableChartView";

const KINDS: ChartKind[] = ["bar", "line", "pie", "histogram", "scatter", "violin", "timeline", "correlation"];
const EXPLORE_KINDS: ChartKind[] = ["histogram", "scatter", "violin", "timeline", "correlation"];

interface ResultChartProps {
  columns: string[];
  rows: unknown[][];
  /** Columns chosen in the grid or the profile; empty lets the chart choose. */
  picked?: string[];
  /** Suggested name of the exported image. */
  name?: string;
  /** Chart to open with, instead of the suggested one. */
  initial?: ExploreSelection | null;
  /** Primary key, when the query reads one table. */
  keys?: string[];
  /** Goes to a row of the result; receives the chart, to come back to it. */
  onOpenRow?: (row: number, chart: ExploreSelection) => void;
}

const NOTHING_PICKED: string[] = [];

/**
 * Quick chart for a query result: a label column with up to 3 measures, or the
 * histogram, scatter and violin of its rows.
 */
const ResultChart: React.FC<ResultChartProps> = ({ columns, rows, picked = NOTHING_PICKED, name = "", initial, keys, onOpenRow }) => {
  const { t } = useTranslation("tableViewer");
  const { t: tx } = useTranslation("explore");
  const suggestion = useMemo(() => suggestChart(columns, rows), [columns, rows]);
  const numeric = useMemo(() => numericColumns(columns, rows), [columns, rows]);
  const explored = useMemo(() => inferColumns(columns, rows), [columns, rows]);
  const [selection, setSelection] = useState(() => initial ?? suggestExplore(explored, picked));
  const data = useMemo(() => ({ columns, rows }), [columns, rows]);
  const [kind, setKind] = useState<ChartKind>(initial || picked.length ? selection.kind : "bar");
  const kinds = (
    <ChartKindButtons
      kinds={KINDS}
      active={kind}
      onChange={(next) => {
        setKind(next);
        if (EXPLORE_KINDS.includes(next)) setSelection((s) => withKind(s, next as ExploreKind, explored));
      }}
    />
  );
  const chartRef = useRef<ECharts | null>(null);
  const [labelIndex, setLabelIndex] = useState(suggestion?.labelIndex ?? 0);
  const [valueIndexes, setValueIndexes] = useState<number[]>(suggestion?.valueIndexes ?? []);

  const bars = useMemo(() => buildSeries(rows, labelIndex, valueIndexes), [rows, labelIndex, valueIndexes]);

  const option = useMemo(() => {
    const base = baseOption();
    if (kind === "pie") {
      const vi = valueIndexes[0];
      return {
        ...base,
        tooltip: { ...(base.tooltip as object), trigger: "item" },
        legend: { ...(base.legend as object), type: "scroll" },
        series: [
          {
            type: "pie",
            radius: ["45%", "72%"],
            top: 24,
            itemStyle: { borderColor: "transparent", borderWidth: 1 },
            label: { color: "inherit", fontSize: 11 },
            data: bars.labels.map((name, i) => ({ name, value: bars.series[0]?.[i] ?? 0 })),
            name: columns[vi],
          },
        ],
      };
    }
    const axis = axisStyle();
    return {
      ...base,
      tooltip: { ...(base.tooltip as object), trigger: "axis" },
      xAxis: { type: "category", data: bars.labels, ...axis, splitLine: { show: false } },
      yAxis: { type: "value", ...axis },
      series: valueIndexes.map((vi, s) => ({
        name: columns[vi],
        type: kind,
        data: bars.series[s],
        smooth: kind === "line",
        showSymbol: bars.labels.length < 60,
        barMaxWidth: 28,
      })),
    };
  }, [kind, bars, valueIndexes, columns]);

  if (EXPLORE_KINDS.includes(kind)) {
    return (
      <ExploreChart
        kinds={kinds}
        columns={explored}
        selection={selection}
        name={name}
        keys={keys}
        numberRows
        onOpenRow={onOpenRow && { open: (row) => onOpenRow(row, selection), hint: tx("chart.clickPointResult") }}
        onChange={(change) => {
          // A cell of the correlation map opens its scatter plot.
          if (change.kind) setKind(change.kind);
          setSelection((s) => ({ ...s, ...change }));
        }}
        data={data}
      />
    );
  }

  if (!suggestion) {
    return (
      <div className="h-full flex flex-col">
      <div className="px-3 py-1.5 text-[11px] border-b border-line">{kinds}</div>
      <div className="flex-1 flex items-center justify-center text-xs text-fg-muted p-6 text-center">
        {t("charts.noNumericCols")}
        <code className="mx-1 font-mono">SELECT categoria, COUNT(*) … GROUP BY categoria</code>.
      </div>
      </div>
    );
  }

  const toggleValue = (i: number) =>
    setValueIndexes((prev) =>
      prev.includes(i) ? (prev.length > 1 ? prev.filter((x) => x !== i) : prev) : [...prev, i].slice(-5),
    );

  return (
    <div className="h-full flex flex-col min-h-0">
      <div className="px-3 py-1.5 flex flex-wrap items-center gap-3 text-[11px] text-fg-muted border-b border-line">
        {kinds}
        <label className="flex items-center gap-1">
          {t("charts.axis")}
          <select
            value={labelIndex}
            onChange={(e) => setLabelIndex(Number(e.target.value))}
            className="bg-transparent text-fg rounded hover:bg-hover focus:outline-none"
          >
            {columns.map((c, i) => (
              <option key={c + i} value={i} className="bg-raised">
                {c}
              </option>
            ))}
          </select>
        </label>
        <div className="flex flex-wrap items-center gap-1">
          {t("charts.values")}
          {numeric
            .filter((i) => i !== labelIndex)
            .map((i) => (
              <button
                key={i}
                onClick={() => toggleValue(i)}
                className={`px-1.5 py-0.5 rounded font-mono ${
                  valueIndexes.includes(i) ? "bg-hover text-fg" : "hover:bg-hover hover:text-fg"
                }`}
              >
                {columns[i]}
              </button>
            ))}
        </div>
        {bars.truncated && <span>{t("charts.firstPoints", { count: MAX_CHART_POINTS })}</span>}
        <span className="ml-auto">
          <ChartImageButtons chartRef={chartRef} name={name} />
        </span>
      </div>
      <div className="flex-1 min-h-0 p-3">
        <EChart option={option} chartRef={chartRef} />
      </div>
    </div>
  );
};

export default ResultChart;
