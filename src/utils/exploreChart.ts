/** Pure helpers of the histogram, scatter and violin charts. */

import { toNumber } from "./chartData";

export type ExploreKind = "histogram" | "scatter" | "violin" | "timeline" | "correlation";
export type TimeUnit = "auto" | "day" | "week" | "month" | "quarter" | "year";
export type ExploreColumnKind = "number" | "date" | "text";

export interface ExploreColumn {
  name: string;
  kind: ExploreColumnKind;
}

/** Column names picked for each axis; an empty name means "none". */
export interface ExploreSelection {
  kind: ExploreKind;
  value: string;
  x: string;
  y: string;
  group: string;
  /** Chart over time: its date, the column measured (empty counts rows) and how. */
  date: string;
  measure: string;
  unit: TimeUnit;
  operation: "sum" | "avg";
}

/** Groups drawn apart; the rest of the rows go together under `OTHER_GROUP`. */
export const MAX_GROUPS = 8;
export const OTHER_GROUP = "\u0000other";
export const NULL_GROUP = "\u0000null";
const HISTOGRAM_BINS = 30;
const MAX_CATEGORIES = 20;
const DENSITY_POINTS = 64;
/** Values used for each density curve: more do not change its shape. */
const DENSITY_SAMPLE = 2_000;
const DAY_MS = 86_400_000;

const DATE_TEXT = /^\d{4}-\d{2}-\d{2}(?:[ T]\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?)?/;

/** Milliseconds of an ISO date as written (its zone is ignored), or null. */
export function toTime(value: unknown): number | null {
  if (typeof value !== "string") return null;
  const match = DATE_TEXT.exec(value.trim());
  if (!match) return null;
  const text = match[0].replace(" ", "T");
  const time = Date.parse(text.length === 10 ? `${text}T00:00:00Z` : `${text}Z`);
  return Number.isNaN(time) ? null : time;
}

export function readValue(value: unknown, kind: ExploreColumnKind): number | null {
  if (kind === "text") return null;
  return kind === "date" ? toTime(value) : toNumber(value);
}

/** Kind of each column of a query result, from its first rows. */
export function inferColumns(columns: string[], rows: unknown[][]): ExploreColumn[] {
  const sample = rows.slice(0, 500);
  return columns.map((name, i) => {
    const values = sample.map((row) => row[i]).filter((v) => v !== null && v !== undefined && v !== "");
    const all = (test: (v: unknown) => boolean) => values.length > 0 && values.every(test);
    // Codes such as 00123 are labels, not amounts.
    const isCode = (v: unknown) => typeof v === "string" && /^-?0\d/.test(v.trim());
    if (all((v) => toNumber(v) !== null && !isCode(v))) return { name, kind: "number" };
    if (all((v) => toTime(v) !== null)) return { name, kind: "date" };
    return { name, kind: "text" };
  });
}

// "NUM" is what SQLite declares in CREATE TABLE … AS SELECT.
const NUMBER =
  /\b(binary_(float|double)|u?(tiny|small|medium|big|huge)?int(eger|[248]|64|128)?|(big|small)?serial[248]?|dec(imal|float)?|num(eric|ber)?|bignum|float[48]?|double|real|(small)?money|year)\b/i;
/**
 * Only the name of the type counts: the labels of `enum('interno','externo')`, the
 * fields of a DuckDB `STRUCT(…)`, ranges, lists and arrays are not numbers.
 */
export const isNumericType = (type: string) =>
  NUMBER.test(type.replace(/\(.*$/s, "")) && !/[[\]]|\barray\b|^interval/i.test(type);
export const isDateType = (type: string) => /^(date|timestamp|smalldatetime)/i.test(type);

export const looksLikeKey = (name: string) => /(^|_)(id|uuid|guid)$|^id_|[a-z]Id$/i.test(name);

/**
 * A chart that makes sense without configuring anything. `picked` are the columns
 * the user asked for: one gives its histogram, two numbers a scatter plot, and a
 * number with a label a violin. Dates are drawn over time.
 */
export function suggestExplore(columns: ExploreColumn[], picked: string[] = []): ExploreSelection {
  const find = (names: string[]) => names.flatMap((n) => columns.find((c) => c.name === n) ?? []);
  const asked = find(picked);
  const measures = columns.filter((c) => c.kind === "number");
  const amounts = measures.filter((c) => !looksLikeKey(c.name));
  const ordered = [...amounts, ...measures.filter((c) => !amounts.includes(c))];
  const askedMeasures = asked.filter((c) => c.kind !== "text");
  const askedLabel = asked.find((c) => c.kind === "text");

  const first = askedMeasures[0] ?? asked[0] ?? ordered[0] ?? columns[0];
  const second = askedMeasures[1] ?? ordered.find((c) => c !== first) ?? first;
  const askedDate = asked.find((c) => c.kind === "date");
  const askedNumber = asked.find((c) => c.kind === "number");
  const kind: ExploreKind = askedDate && !askedLabel && askedMeasures.length <= 2 ? "timeline" :
    askedMeasures.length >= 2 ? "scatter" : askedMeasures.length === 1 && askedLabel ? "violin" : "histogram";
  const measure = first?.kind === "text" ? ordered[0] : first;
  return {
    kind,
    value: first?.name ?? "",
    x: measure?.name ?? "",
    y: (second === measure ? ordered.find((c) => c !== measure) : second)?.name ?? "",
    group: asked.length > 1 && askedLabel && askedLabel !== first ? askedLabel.name : "",
    date: (askedDate ?? columns.find((c) => c.kind === "date"))?.name ?? "",
    measure: askedDate ? (askedNumber?.name ?? "") : "",
    unit: "auto",
    operation: "sum",
  };
}

/** Columns compared by the correlation map: more would not be readable. */
export const MAX_CORRELATED = 12;

/** Amounts that can be compared with each other; keys say nothing. */
export function correlatedColumns(columns: ExploreColumn[]): { names: string[]; hidden: boolean } {
  const amounts = columns.filter((c) => c.kind === "number" && !looksLikeKey(c.name)).map((c) => c.name);
  return { names: amounts.slice(0, MAX_CORRELATED), hidden: amounts.length > MAX_CORRELATED };
}

/** Columns a chart needs, without repeating any. */
export function neededColumns(selection: ExploreSelection, columns: ExploreColumn[] = []): string[] {
  if (selection.kind === "correlation") return correlatedColumns(columns).names;
  if (selection.kind === "timeline") return [...new Set([selection.date, selection.measure].filter(Boolean))];
  const names =
    selection.kind === "scatter"
      ? [selection.x, selection.y, selection.group]
      : [selection.value, selection.group];
  return [...new Set(names.filter(Boolean))];
}

const labelOf = (value: unknown) => (value === null || value === undefined ? NULL_GROUP : String(value));

/** Name of the group of each row: the most frequent ones, then `OTHER_GROUP`. */
export function groupRows(values: unknown[], limit = MAX_GROUPS): { names: string[]; of: string[] } {
  const labels = values.map(labelOf);
  const counts = new Map<string, number>();
  for (const label of labels) counts.set(label, (counts.get(label) ?? 0) + 1);
  const ranked = [...counts].sort((a, b) => b[1] - a[1]).map(([name]) => name);
  if (ranked.length <= limit) return { names: ranked, of: labels };
  const kept = ranked.slice(0, limit - 1);
  const known = new Set(kept);
  return { names: [...kept, OTHER_GROUP], of: labels.map((l) => (known.has(l) ? l : OTHER_GROUP)) };
}

/** Linear interpolation, as the data profile computes it. */
export function quantile(sorted: ArrayLike<number>, q: number): number {
  const position = q * (sorted.length - 1);
  const below = sorted[Math.floor(position)];
  return below + (sorted[Math.ceil(position)] - below) * (position % 1);
}

/** Limits past which a value is an outlier (Tukey's outer fences), or null. */
export function outlierFences(values: number[]): [number, number] | null {
  if (values.length < 8) return null;
  const sorted = Float64Array.from(values).sort();
  const [q1, q3] = [quantile(sorted, 0.25), quantile(sorted, 0.75)];
  if (q3 <= q1) return null;
  const reach = 3 * (q3 - q1);
  const fences: [number, number] = [q1 - reach, q3 + reach];
  return sorted[0] < fences[0] || sorted[sorted.length - 1] > fences[1] ? fences : null;
}

export interface Histogram {
  /** Lower limit of each bin, plus the upper limit of the last one. */
  edges: number[];
  /** Counts of each series, in the order of `names`. */
  counts: number[][];
}

/** Largest "round" step (1, 2, 5 × 10ⁿ) that still gives about `bins` bins. */
function roundStep(range: number, bins: number): number {
  const raw = range / bins;
  const power = 10 ** Math.floor(Math.log10(raw));
  const unit = raw / power;
  return (unit <= 1 ? 1 : unit <= 2 ? 2 : unit <= 5 ? 5 : 10) * power;
}

export function buildHistogram(series: number[][], kind: "number" | "date"): Histogram | null {
  let min = Infinity;
  let max = -Infinity;
  let whole = true;
  for (const values of series) {
    for (const v of values) {
      if (v < min) min = v;
      if (v > max) max = v;
      if (whole && !Number.isInteger(kind === "date" ? v / DAY_MS : v)) whole = false;
    }
  }
  if (min > max) return null;
  const unit = kind === "date" ? DAY_MS : 1;
  let step = max > min ? (kind === "date" ? (max - min) / HISTOGRAM_BINS : roundStep(max - min, HISTOGRAM_BINS)) : unit;
  if (whole) step = Math.max(unit, Math.ceil(step / unit) * unit);
  const start = kind === "date" && !whole ? min : Math.floor(min / step) * step;
  const bins = Math.max(1, Math.floor((max - start) / step + 1e-9) + 1);
  const counts = series.map((values) => {
    const row = new Array<number>(bins).fill(0);
    for (const v of values) row[Math.min(bins - 1, Math.floor((v - start) / step + 1e-9))]++;
    return row;
  });
  return { edges: Array.from({ length: bins + 1 }, (_, i) => start + i * step), counts };
}

/** Frequency of each label, the most common first. */
export function buildFrequencies(values: unknown[]): { labels: string[]; counts: number[]; hidden: number } {
  const counts = new Map<string, number>();
  for (const v of values) counts.set(labelOf(v), (counts.get(labelOf(v)) ?? 0) + 1);
  const ranked = [...counts].sort((a, b) => b[1] - a[1]);
  const shown = ranked.slice(0, MAX_CATEGORIES);
  return { labels: shown.map(([l]) => l), counts: shown.map(([, c]) => c), hidden: ranked.length - shown.length };
}

export interface Violin {
  count: number;
  /** `[value, density]`, density from 0 to 1 (every violin has the same width). */
  curve: [number, number][];
  q1: number;
  median: number;
  q3: number;
}

/** Density of each group (Gaussian kernel, Silverman's bandwidth) and its quartiles. */
export function buildViolins(groups: number[][]): (Violin | null)[] {
  const violins = groups.map((values): Violin | null => {
    if (values.length === 0) return null;
    const sorted = Float64Array.from(values).sort();
    const [q1, median, q3] = [0.25, 0.5, 0.75].map((q) => quantile(sorted, q));
    const [min, max] = [sorted[0], sorted[sorted.length - 1]];
    if (min === max) return { count: values.length, curve: [[min, 1]], q1, median, q3 };
    // Evenly spaced order statistics keep the shape of the whole group.
    const size = Math.min(DENSITY_SAMPLE, sorted.length);
    const sample = Array.from({ length: size }, (_, i) =>
      size === sorted.length ? sorted[i] : quantile(sorted, (i + 0.5) / size),
    );
    const mean = sample.reduce((a, b) => a + b, 0) / size;
    const deviation = Math.sqrt(sample.reduce((a, b) => a + (b - mean) ** 2, 0) / size);
    const spread = q3 > q1 ? Math.min(deviation, (q3 - q1) / 1.34) : deviation;
    const bandwidth = Math.max(0.9 * spread * size ** -0.2, (max - min) / 200);
    const curve = Array.from({ length: DENSITY_POINTS }, (_, i): [number, number] => {
      const at = min + ((max - min) * i) / (DENSITY_POINTS - 1);
      let density = 0;
      for (const v of sample) density += Math.exp(-0.5 * ((at - v) / bandwidth) ** 2);
      return [at, density / (size * bandwidth)];
    });
    return { count: values.length, curve, q1, median, q3 };
  });
  return violins.map((violin) => {
    if (!violin) return null;
    const widest = Math.max(...violin.curve.map(([, d]) => d));
    return { ...violin, curve: violin.curve.map(([v, d]) => [v, d / widest]) };
  });
}

/** Pearson correlation, or null when it is not defined. */
export function correlation(points: [number, number][]): number | null {
  const n = points.length;
  if (n < 3) return null;
  let [mx, my] = [0, 0];
  for (const [x, y] of points) {
    mx += x / n;
    my += y / n;
  }
  let [xy, xx, yy] = [0, 0, 0];
  for (const [x, y] of points) {
    xy += (x - mx) * (y - my);
    xx += (x - mx) ** 2;
    yy += (y - my) ** 2;
  }
  return xx > 0 && yy > 0 ? xy / Math.sqrt(xx * yy) : null;
}

/** Correlation of every pair of columns, over the rows where both have a value. */
export function correlationMatrix(series: (number | null)[][]): (number | null)[][] {
  const matrix = series.map(() => new Array<number | null>(series.length).fill(null));
  for (let a = 0; a < series.length; a++) {
    for (let b = 0; b < a; b++) {
      const points: [number, number][] = [];
      series[a].forEach((x, i) => {
        const y = series[b][i];
        if (x !== null && y !== null) points.push([x, y]);
      });
      matrix[a][b] = matrix[b][a] = correlation(points);
    }
  }
  return matrix;
}
