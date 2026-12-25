/** ECharts options of the histogram, scatter and violin charts. */

import type { EChartsCoreOption } from "echarts/core";
import type { TFunction } from "i18next";
import { axisStyle, baseOption, chartColors } from "../charts/EChart";
import { formatDecimal, uiLocale } from "../../i18n/format";
import {
  buildFrequencies,
  buildHistogram,
  buildViolins,
  correlation,
  groupRows,
  MAX_GROUPS,
  NULL_GROUP,
  OTHER_GROUP,
  outlierFences,
  readValue,
  type ExploreColumn,
  type ExploreColumnKind,
  correlatedColumns,
  correlationMatrix,
  MAX_CORRELATED,
  type ExploreSelection,
  type TimeUnit,
} from "../../utils/exploreChart";
import { autoUnit, buildTimeline, daysOfRows } from "../../utils/timeline";
import type { TimelineDay } from "../../types/dataProfile";

export interface ExploreResult {
  option: EChartsCoreOption | null;
  /** Why there is nothing to draw. */
  problem?: "needsNumber" | "needsTwo" | "needsDate" | "needsNumbers" | "empty";
  hiddenOutliers: number;
  /** Set when the most frequent labels are shown, out of more. */
  shownLabels?: number;
  correlation?: number | null;
  /** Rows added up in the chart over time. */
  datedRows?: number;
  /** Set when only the first columns fit in the correlation map. */
  comparedColumns?: number;
  /** Columns of each cell of the correlation map, by its position. */
  pairs?: [string, string][];
  /** Row of `data` of each point of the scatter plot, by series. */
  pointRows?: number[][];
}

interface ExploreInput {
  selection: ExploreSelection;
  columns: ExploreColumn[];
  data: { columns: string[]; rows: unknown[][] };
  hideOutliers: boolean;
  /** Columns that identify a row, shown first on its point. */
  keys?: string[];
  /** Shows the position of the row in the result. */
  numberRows?: boolean;
  /** Totals per day of the whole table; without them, `data` is added up. */
  days?: TimelineDay[];
  t: TFunction<"explore">;
}

/** Two decimals, and never "-0.00". */
export const formatCorrelation = (value: number | null) =>
  value === null ? "—" : formatDecimal(Math.round(value * 100) / 100 || 0, 2);

const DAY_MS = 86_400_000;
const ANIMATED_POINTS = 2_000;

function axisNumber(value: number, kind: ExploreColumnKind, withTime = false): string {
  if (kind === "date") return new Date(value).toISOString().slice(0, withTime ? 16 : 10).replace("T", " ");
  return new Intl.NumberFormat(uiLocale(), { maximumFractionDigits: Math.abs(value) < 1 ? 4 : 2 }).format(value);
}

const shortText = (value: unknown) => {
  const text = String(value ?? "");
  return text.length > 60 ? `${text.slice(0, 60)}…` : text;
};

const escapeHtml = (text: string) =>
  text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

export function buildExplore(input: ExploreInput): ExploreResult {
  const { selection, columns, data, hideOutliers, keys = [], numberRows, t } = input;
  if (selection.kind === "timeline") return timelineChart(input);
  if (selection.kind === "correlation") return correlationMap(input);
  const kindOf = (name: string) => columns.find((c) => c.name === name)?.kind ?? "text";
  const valuesOf = (name: string) => {
    const index = data.columns.indexOf(name);
    return data.rows.map((row) => (index < 0 ? null : row[index]));
  };
  const label = (name: string) =>
    name === OTHER_GROUP ? t("chart.other") : name === NULL_GROUP ? t("chart.null") : name;
  const groups = selection.group ? groupRows(valuesOf(selection.group), MAX_GROUPS) : null;
  const base = baseOption();
  const axis = axisStyle();
  const named = { nameLocation: "middle" as const, nameTextStyle: { color: chartColors().muted, fontSize: 11 } };

  if (selection.kind === "scatter") {
    const [xKind, yKind] = [kindOf(selection.x), kindOf(selection.y)];
    if (!selection.x || !selection.y || xKind === "text" || yKind === "text") {
      return { option: null, problem: "needsTwo", hiddenOutliers: 0 };
    }
    const [xs, ys] = [valuesOf(selection.x), valuesOf(selection.y)];
    let points = xs.flatMap((x, i): [number, number, string, number][] => {
      const [px, py] = [readValue(x, xKind), readValue(ys[i], yKind)];
      return px === null || py === null ? [] : [[px, py, groups?.of[i] ?? "", i]];
    });
    if (!points.length) return { option: null, problem: "empty", hiddenOutliers: 0 };
    const all = points.length;
    if (hideOutliers) {
      const inside = [0, 1].map((axisIndex) => {
        const fences = outlierFences(points.map((p) => p[axisIndex] as number));
        return (p: [number, number, string, number]) =>
          !fences || ((p[axisIndex] as number) >= fences[0] && (p[axisIndex] as number) <= fences[1]);
      });
      points = points.filter((p) => inside.every((test) => test(p)));
    }
    const axisFor = (name: string, kind: ExploreColumnKind, gap: number) => ({
      type: "value",
      scale: true,
      name,
      nameGap: gap,
      ...named,
      ...axis,
      axisLabel: { ...axis.axisLabel, hideOverlap: true, formatter: (v: number) => axisNumber(v, kind) },
    });
    const names = groups?.names ?? [""];
    const drawn = names.map((name) => points.filter((p) => p[2] === name));
    const pointRows = drawn.map((series) => series.map((p) => p[3]));
    const keyColumns = keys.map((key) => [key, data.columns.indexOf(key)] as const).filter(([, index]) => index >= 0);
    return {
      pointRows,
      hiddenOutliers: all - points.length,
      correlation: correlation(points.map(([x, y]) => [x, y])),
      option: {
        ...base,
        animation: points.length < ANIMATED_POINTS,
        grid: { left: 24, right: 24, top: groups ? 32 : 28, bottom: 24, containLabel: true },
        legend: { ...(base.legend as object), show: Boolean(groups), type: "scroll" },
        tooltip: {
          ...(base.tooltip as object),
          trigger: "item",
          formatter: (p: { value: [number, number]; seriesName: string; seriesIndex: number; dataIndex: number }) => {
            const row = pointRows[p.seriesIndex]?.[p.dataIndex];
            return [
              ...(row === undefined
                ? []
                : keyColumns.map(([key, index]) => `<b>${escapeHtml(key)}: ${escapeHtml(shortText(data.rows[row][index]))}</b>`)),
              numberRows && row !== undefined ? t("chart.rowNumber", { row: row + 1 }) : "",
              groups ? `${escapeHtml(selection.group)}: ${escapeHtml(p.seriesName)}` : "",
              `${escapeHtml(selection.x)}: ${axisNumber(p.value[0], xKind, true)}`,
              `${escapeHtml(selection.y)}: ${axisNumber(p.value[1], yKind, true)}`,
            ]
              .filter(Boolean)
              .join("<br/>");
          },
        },
        xAxis: axisFor(selection.x, xKind, 28),
        yAxis: { ...axisFor(selection.y, yKind, 12), nameLocation: "end", nameTextStyle: { ...named.nameTextStyle, align: "left" } },
        series: names.map((name, i) => ({
          type: "scatter",
          name: label(name),
          data: drawn[i].map(([x, y]) => [x, y]),
          symbolSize: points.length > 5_000 ? 3 : 5,
          large: true,
          largeThreshold: ANIMATED_POINTS,
          // Points drawn in stages would be missing from the exported image.
          progressive: 0,
          itemStyle: { opacity: points.length > 5_000 ? 0.6 : 0.8 },
        })),
      },
    };
  }

  const kind = kindOf(selection.value);
  const raw = valuesOf(selection.value);

  if (kind === "text") {
    if (selection.kind === "violin") return { option: null, problem: "needsNumber", hiddenOutliers: 0 };
    const present = raw.filter((v) => v !== null && v !== undefined);
    if (!present.length) return { option: null, problem: "empty", hiddenOutliers: 0 };
    const { labels, counts, hidden } = buildFrequencies(present);
    return {
      hiddenOutliers: 0,
      shownLabels: hidden ? labels.length : undefined,
      option: {
        ...base,
        grid: { left: 8, right: 24, top: 8, bottom: 8, containLabel: true },
        legend: { show: false },
        tooltip: { ...(base.tooltip as object), trigger: "axis", axisPointer: { type: "shadow" } },
        xAxis: { type: "value", minInterval: 1, ...axis },
        yAxis: {
          type: "category",
          inverse: true,
          data: labels,
          ...axis,
          splitLine: { show: false },
          axisLabel: { ...axis.axisLabel, width: 160, overflow: "truncate" },
        },
        series: [{ type: "bar", name: t("chart.count"), data: counts, barMaxWidth: 22 }],
      },
    };
  }

  const read = raw.map((v) => readValue(v, kind));
  const present = read.filter((v): v is number => v !== null);
  if (!present.length) return { option: null, problem: "empty", hiddenOutliers: 0 };
  const fences = hideOutliers ? outlierFences(present) : null;
  const isShown = (v: number | null): v is number => v !== null && (!fences || (v >= fences[0] && v <= fences[1]));
  const names = groups?.names ?? [""];
  const series = new Map<string, number[]>(names.map((n) => [n, []]));
  read.forEach((v, i) => {
    if (isShown(v)) series.get(groups?.of[i] ?? "")?.push(v);
  });
  const values = names.map((n) => series.get(n) ?? []);
  const hiddenOutliers = present.length - values.reduce((sum, v) => sum + v.length, 0);

  if (selection.kind === "histogram") {
    const histogram = buildHistogram(values, kind);
    if (!histogram) return { option: null, problem: "empty", hiddenOutliers };
    const { edges, counts } = histogram;
    const withTime = kind === "date" && edges[1] - edges[0] < DAY_MS;
    const text = (v: number) => axisNumber(v, kind, withTime);
    return {
      hiddenOutliers,
      option: {
        ...base,
        grid: { left: 8, right: 24, top: groups ? 32 : 12, bottom: 24, containLabel: true },
        legend: { ...(base.legend as object), show: Boolean(groups), type: "scroll" },
        tooltip: {
          ...(base.tooltip as object),
          trigger: "axis",
          axisPointer: { type: "shadow" },
          formatter: (items: { dataIndex: number; value: number; marker: string; seriesName: string }[]) => {
            const i = items[0].dataIndex;
            const range = t("profile.rangeValue", { min: text(edges[i]), max: text(edges[i + 1]) });
            const lines = items
              .filter((item) => !groups || item.value > 0)
              .map((item) => `${item.marker}${escapeHtml(item.seriesName)}: ${item.value.toLocaleString(uiLocale())}`);
            return [`<b>${range}</b>`, ...lines].join("<br/>");
          },
        },
        xAxis: {
          type: "category",
          data: edges.slice(0, -1).map(text),
          name: selection.value,
          nameGap: 28,
          ...named,
          ...axis,
          splitLine: { show: false },
          axisLabel: { ...axis.axisLabel, hideOverlap: true },
        },
        yAxis: { type: "value", minInterval: 1, ...axis },
        series: names.map((name, i) => ({
          type: "bar",
          stack: "all",
          name: groups ? label(name) : t("chart.count"),
          data: counts[i],
          barCategoryGap: "4%",
        })),
      },
    };
  }

  const violins = buildViolins(values);
  const { palette, fg, surface } = chartColors();
  return {
    hiddenOutliers,
    option: {
      ...base,
      grid: { left: 24, right: 16, top: 24, bottom: 8, containLabel: true },
      legend: { show: false },
      tooltip: {
        ...(base.tooltip as object),
        trigger: "item",
        formatter: ({ dataIndex }: { dataIndex: number }) => {
          const violin = violins[dataIndex];
          if (!violin) return "";
          return [
            `<b>${escapeHtml(groups ? label(names[dataIndex]) : selection.value)}</b>`,
            `${t("chart.count")}: ${violin.count.toLocaleString(uiLocale())}`,
            `${t("chart.q3")}: ${axisNumber(violin.q3, kind)}`,
            `${t("chart.medianLabel")}: ${axisNumber(violin.median, kind)}`,
            `${t("chart.q1")}: ${axisNumber(violin.q1, kind)}`,
          ].join("<br/>");
        },
      },
      xAxis: {
        type: "category",
        data: names.map((n) => (groups ? label(n) : selection.value)),
        ...axis,
        splitLine: { show: false },
        axisLabel: { ...axis.axisLabel, width: 110, overflow: "truncate", interval: 0 },
      },
      yAxis: {
        type: "value",
        scale: true,
        name: groups ? selection.value : "",
        nameTextStyle: { ...named.nameTextStyle, align: "left" },
        ...axis,
        axisLabel: { ...axis.axisLabel, formatter: (v: number) => axisNumber(v, kind) },
      },
      series: [
        {
          type: "custom",
          // Index, and the limits that make the axis cover the whole curve.
          data: violins.map((v, i) => (v ? [i, v.curve[0][0], v.curve[v.curve.length - 1][0]] : [i, null, null])),
          encode: { x: 0, y: [1, 2] },
          renderItem: (
            params: { dataIndex: number },
            api: { coord: (p: [number, number]) => [number, number]; size: (p: [number, number]) => [number, number] },
          ) => {
            const violin = violins[params.dataIndex];
            if (!violin) return null;
            const at = params.dataIndex;
            const half = Math.min(api.size([1, 0])[0] * 0.42, 110);
            const color = palette[at % palette.length];
            const side = (sign: number) =>
              violin.curve.map(([v, d]) => {
                const [x, y] = api.coord([at, v]);
                return [x + sign * d * half, y];
              });
            const [center, yMedian] = api.coord([at, violin.median]);
            const [y1, y3] = [api.coord([at, violin.q1])[1], api.coord([at, violin.q3])[1]];
            return {
              type: "group",
              children: [
                {
                  type: "polygon",
                  shape: { points: [...side(1), ...side(-1).reverse()] },
                  style: { fill: color, fillOpacity: 0.35, stroke: color, lineWidth: 1.2 },
                },
                {
                  type: "rect",
                  shape: { x: center - 4, y: y3, width: 8, height: Math.max(1, y1 - y3) },
                  style: { fill: fg },
                },
                {
                  type: "circle",
                  shape: { cx: center, cy: yMedian, r: 3 },
                  style: { fill: surface, stroke: fg, lineWidth: 1.5 },
                },
              ],
            };
          },
        },
      ],
    },
  };
}

function periodLabel(start: number, unit: Exclude<TimeUnit, "auto">, t: TFunction<"explore">, full = false): string {
  const date = new Date(start);
  const day = date.toISOString().slice(0, 10);
  if (unit === "day") return day;
  if (unit === "week") return full ? t("chart.weekOf", { day }) : day;
  if (unit === "year") return String(date.getUTCFullYear());
  if (unit === "quarter") {
    return t("chart.quarterOf", { quarter: Math.floor(date.getUTCMonth() / 3) + 1, year: date.getUTCFullYear() });
  }
  return new Intl.DateTimeFormat(uiLocale(), { month: "short", year: "numeric", timeZone: "UTC" }).format(date);
}

function timelineChart({ selection, data, days: totals, t }: ExploreInput): ExploreResult {
  if (!selection.date) return { option: null, problem: "needsDate", hiddenOutliers: 0 };
  const valuesOf = (name: string) => data.rows.map((row) => row[data.columns.indexOf(name)]);
  const days =
    totals ?? daysOfRows(valuesOf(selection.date), selection.measure ? valuesOf(selection.measure) : null);
  if (!days.length) return { option: null, problem: "empty", hiddenOutliers: 0 };
  const unit = selection.unit === "auto" ? autoUnit(days) : selection.unit;
  const operation = selection.measure ? selection.operation : "count";
  const points = buildTimeline(days, unit, operation);
  const name =
    operation === "count"
      ? t("chart.countRows")
      : t(operation === "sum" ? "chart.sumOf" : "chart.avgOf", { column: selection.measure });
  const base = baseOption();
  const axis = axisStyle();
  return {
    hiddenOutliers: 0,
    datedRows: days.reduce((sum, d) => sum + d.rows, 0),
    option: {
      ...base,
      grid: { left: 8, right: 24, top: 32, bottom: 8, containLabel: true },
      legend: { show: false },
      tooltip: {
        ...(base.tooltip as object),
        trigger: "axis",
        formatter: (items: { dataIndex: number }[]) => {
          const point = points[items[0].dataIndex];
          return [
            `<b>${periodLabel(point.start, unit, t, true)}</b>`,
            `${escapeHtml(name)}: ${point.value === null ? "—" : axisNumber(point.value, "number")}`,
            ...(operation === "count" ? [] : [`${t("chart.count")}: ${point.rows.toLocaleString(uiLocale())}`]),
          ].join("<br/>");
        },
      },
      xAxis: {
        type: "category",
        data: points.map((p) => periodLabel(p.start, unit, t)),
        ...axis,
        splitLine: { show: false },
        axisLabel: { ...axis.axisLabel, hideOverlap: true },
      },
      yAxis: {
        type: "value",
        scale: operation === "avg",
        name,
        nameTextStyle: { color: chartColors().muted, fontSize: 11, align: "left" },
        ...axis,
        axisLabel: { ...axis.axisLabel, formatter: (v: number) => axisNumber(v, "number") },
      },
      series: [
        {
          type: "line",
          name,
          data: points.map((p) => p.value),
          showSymbol: points.length < 60,
          connectNulls: true,
          symbolSize: 5,
          lineStyle: { width: 1.8 },
        },
      ],
    },
  };
}

/** One cell per pair of columns: orange when they grow together, blue when one falls. */
function correlationMap({ columns, data, hideOutliers, t }: ExploreInput): ExploreResult {
  const { names: candidates, hidden } = correlatedColumns(columns);
  // Yes/no columns arrive without numbers.
  const names = candidates.filter((name) => {
    const index = data.columns.indexOf(name);
    return data.rows.some((row) => readValue(row[index], "number") !== null);
  });
  if (names.length < 2) return { option: null, problem: "needsNumbers", hiddenOutliers: 0 };
  let hiddenOutliers = 0;
  const series = names.map((name) => {
    const index = data.columns.indexOf(name);
    const values = data.rows.map((row) => readValue(row[index], "number"));
    const known = values.filter((v): v is number => v !== null);
    // The rare answer of a yes/no column is not an outlier.
    const fences = hideOutliers && new Set(known).size > 2 ? outlierFences(known) : null;
    if (!fences) return values;
    return values.map((v) => {
      if (v === null || (v >= fences[0] && v <= fences[1])) return v;
      hiddenOutliers += 1;
      return null;
    });
  });
  const matrix = correlationMatrix(series);
  // Only half of the map: the other half would repeat it.
  const cells = names.flatMap((_, row) => names.slice(0, row).map((_, column) => [column, row - 1] as const));
  const { accent, fg, muted, line } = chartColors();
  const base = baseOption();
  const axis = axisStyle();
  const labels = { ...axis.axisLabel, width: 130, overflow: "truncate", interval: 0 };
  const lines = { ...axis, axisLine: { show: false }, splitLine: { show: false } };
  return {
    hiddenOutliers,
    comparedColumns: hidden ? MAX_CORRELATED : undefined,
    pairs: cells.map(([column, row]) => [names[column], names[row + 1]]),
    option: {
      ...base,
      grid: { left: 8, right: 24, top: 8, bottom: 8, containLabel: true },
      legend: { show: false },
      tooltip: {
        ...(base.tooltip as object),
        trigger: "item",
        formatter: ({ dataIndex }: { dataIndex: number }) => {
          const [column, row] = cells[dataIndex];
          const value = matrix[row + 1][column];
          const pair = t("chart.pair", { a: names[row + 1], b: names[column], interpolation: { escapeValue: true } });
          return `<b>${pair}</b><br/>${t("chart.correlationValue", { value: formatCorrelation(value) })}`;
        },
      },
      xAxis: {
        type: "category",
        data: names.slice(0, -1),
        ...lines,
        axisLabel: { ...labels, rotate: names.length > 7 ? 35 : 0 },
      },
      yAxis: { type: "category", inverse: true, data: names.slice(1), ...lines, axisLabel: labels },
      series: [
        {
          type: "custom",
          data: cells.map(([column, row]) => [column, row]),
          encode: { x: 0, y: 1 },
          cursor: "pointer",
          renderItem: (
            params: { dataIndex: number },
            api: { coord: (p: [number, number]) => [number, number]; size: (p: [number, number]) => [number, number] },
          ) => {
            const [column, row] = cells[params.dataIndex];
            const value = matrix[row + 1][column];
            const [x, y] = api.coord([column, row]);
            const [width, height] = api.size([1, 1]);
            const strength = Math.abs(value ?? 0);
            return {
              type: "group",
              children: [
                {
                  type: "rect",
                  shape: { x: x - width / 2 + 1, y: y - height / 2 + 1, width: width - 2, height: height - 2, r: 3 },
                  style: {
                    fill: value === null ? "transparent" : value >= 0 ? accent : "#38bdf8",
                    fillOpacity: 0.06 + strength * 0.64,
                    stroke: line,
                    lineWidth: 1,
                  },
                },
                {
                  type: "text",
                  style: {
                    text: formatCorrelation(value),
                    x,
                    y,
                    align: "center",
                    verticalAlign: "middle",
                    fill: strength > 0.25 ? fg : muted,
                    fontSize: 12,
                  },
                },
              ],
            };
          },
        },
      ],
    },
  };
}
