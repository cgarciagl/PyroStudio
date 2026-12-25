/** ECharts options of the histogram, scatter and violin charts. */

import type { EChartsCoreOption } from "echarts/core";
import type { TFunction } from "i18next";
import { axisStyle, baseOption, chartColors } from "../charts/EChart";
import { uiLocale } from "../../i18n/format";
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
  type ExploreSelection,
} from "../../utils/exploreChart";

export interface ExploreResult {
  option: EChartsCoreOption | null;
  /** Why there is nothing to draw. */
  problem?: "needsNumber" | "needsTwo" | "empty";
  hiddenOutliers: number;
  /** Set when the most frequent labels are shown, out of more. */
  shownLabels?: number;
  correlation?: number | null;
}

interface ExploreInput {
  selection: ExploreSelection;
  columns: ExploreColumn[];
  data: { columns: string[]; rows: unknown[][] };
  hideOutliers: boolean;
  t: TFunction<"explore">;
}

const DAY_MS = 86_400_000;
const ANIMATED_POINTS = 2_000;

function axisNumber(value: number, kind: ExploreColumnKind, withTime = false): string {
  if (kind === "date") return new Date(value).toISOString().slice(0, withTime ? 16 : 10).replace("T", " ");
  return new Intl.NumberFormat(uiLocale(), { maximumFractionDigits: Math.abs(value) < 1 ? 4 : 2 }).format(value);
}

const escapeHtml = (text: string) =>
  text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

export function buildExplore({ selection, columns, data, hideOutliers, t }: ExploreInput): ExploreResult {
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
    let points = xs.flatMap((x, i): [number, number, string][] => {
      const [px, py] = [readValue(x, xKind), readValue(ys[i], yKind)];
      return px === null || py === null ? [] : [[px, py, groups?.of[i] ?? ""]];
    });
    if (!points.length) return { option: null, problem: "empty", hiddenOutliers: 0 };
    const all = points.length;
    if (hideOutliers) {
      const inside = [0, 1].map((axisIndex) => {
        const fences = outlierFences(points.map((p) => p[axisIndex] as number));
        return (p: [number, number, string]) =>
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
    return {
      hiddenOutliers: all - points.length,
      correlation: correlation(points.map(([x, y]) => [x, y])),
      option: {
        ...base,
        animation: points.length < ANIMATED_POINTS,
        grid: { left: 24, right: 24, top: groups ? 32 : 12, bottom: 24, containLabel: true },
        legend: { ...(base.legend as object), show: Boolean(groups), type: "scroll" },
        tooltip: {
          ...(base.tooltip as object),
          trigger: "item",
          formatter: (p: { value: [number, number]; seriesName: string }) =>
            [
              groups ? `<b>${escapeHtml(p.seriesName)}</b>` : "",
              `${escapeHtml(selection.x)}: ${axisNumber(p.value[0], xKind, true)}`,
              `${escapeHtml(selection.y)}: ${axisNumber(p.value[1], yKind, true)}`,
            ]
              .filter(Boolean)
              .join("<br/>"),
        },
        xAxis: axisFor(selection.x, xKind, 28),
        yAxis: { ...axisFor(selection.y, yKind, 12), nameLocation: "end", nameTextStyle: { ...named.nameTextStyle, align: "left" } },
        series: (groups?.names ?? [""]).map((name) => ({
          type: "scatter",
          name: label(name),
          data: points.filter((p) => p[2] === name).map(([x, y]) => [x, y]),
          symbolSize: points.length > 5_000 ? 3 : 5,
          large: true,
          largeThreshold: ANIMATED_POINTS,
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
