/**
 * Pivot table: which columns go where, and the table that comes out of the groups
 * read from the server (or made from the rows of a query).
 */

import type { PivotData, PivotField, PivotGroup, PivotUnit } from "../types/dataProfile";
import { toNumber } from "./chartData";
import { looksLikeKey, toTime, type ExploreColumn } from "./exploreChart";

export type PivotZone = "rows" | "columns" | "values";
export type PivotOperation = "count" | "sum" | "avg" | "min" | "max";

export interface PivotMeasure {
  /** Empty counts the rows. */
  column: string;
  operation: PivotOperation;
}

export interface PivotLayout {
  rows: PivotField[];
  columns: PivotField[];
  values: PivotMeasure[];
}

export const EMPTY_LAYOUT: PivotLayout = { rows: [], columns: [], values: [] };
export const PIVOT_UNITS: PivotUnit[] = ["year", "quarter", "month", "day", "month_of_year", "weekday"];
export const COUNT_ROWS: PivotMeasure = { column: "", operation: "count" };
/** A wider table cannot be read (nor drawn quickly). */
export const MAX_PIVOT_COLUMNS = 200;

export const fieldId = (field: PivotField) => JSON.stringify([field.column, field.unit ?? null]);

/** What the table shows: without values it counts the rows. */
export const shownValues = (layout: PivotLayout) => (layout.values.length ? layout.values : [COUNT_ROWS]);

export const isEmptyLayout = (layout: PivotLayout) =>
  !layout.rows.length && !layout.columns.length && !layout.values.length;

/** What has to be read for a layout. */
export interface PivotNeeds {
  fields: PivotField[];
  measures: string[];
}

export function pivotNeeds(layout: PivotLayout): PivotNeeds {
  return {
    fields: [...layout.rows, ...layout.columns],
    measures: [...new Set(layout.values.map((v) => v.column).filter(Boolean))].sort(),
  };
}

/** Groups already read, with what they were read for. */
export interface PivotSource extends PivotNeeds {
  data: PivotData;
}

/** Whether a layout can be drawn from these groups without reading again. */
export function covers(source: PivotSource, needs: PivotNeeds): boolean {
  if (source.data.too_many) return sameNeeds(source, needs);
  const fields = new Set(source.fields.map(fieldId));
  return needs.fields.every((f) => fields.has(fieldId(f))) && needs.measures.every((m) => source.measures.includes(m));
}

function sameNeeds(a: PivotNeeds, b: PivotNeeds): boolean {
  const key = (needs: PivotNeeds) => JSON.stringify([needs.fields.map(fieldId).sort(), needs.measures]);
  return key(a) === key(b);
}

// ─── Editing the layout ──────────────────────────────────────────────────────

const isNumber = (column: ExploreColumn) => column.kind === "number" && !looksLikeKey(column.name);

/** Where a column goes when it is clicked instead of dragged. */
export const defaultZone = (column: ExploreColumn): PivotZone => (isNumber(column) ? "values" : "rows");

export interface PivotSpot {
  zone: PivotZone;
  index: number;
}

/** Moves a column to a zone, from another one or (without `from`) from the list. */
export function placeField(layout: PivotLayout, column: ExploreColumn, to: PivotSpot, from?: PivotSpot): PivotLayout {
  const next: PivotLayout = { rows: [...layout.rows], columns: [...layout.columns], values: [...layout.values] };
  let index = to.index;
  let moved: PivotField | PivotMeasure | undefined;
  if (from) {
    moved = next[from.zone].splice(from.index, 1)[0];
    if (from.zone === to.zone && from.index < to.index) index -= 1;
  }
  if (to.zone === "values") {
    const measure: PivotMeasure =
      moved && "operation" in moved
        ? moved
        : { column: column.name, operation: column.kind === "number" && !looksLikeKey(column.name) ? "sum" : "count" };
    next.values.splice(index, 0, freeMeasure(next.values, measure, column));
    return next;
  }
  const field: PivotField =
    moved && !("operation" in moved)
      ? { ...moved }
      : { column: column.name, ...(column.kind === "date" ? { unit: to.zone === "columns" ? "year" : "month" } : {}) };
  // A column groups the table once, except dates: years across and months down.
  const others = [...next.rows, ...next.columns];
  if (column.kind === "date") {
    const taken = (unit?: PivotUnit) => others.some((f) => f.column === field.column && f.unit === unit);
    if (taken(field.unit)) {
      const wanted: PivotUnit[] = taken("year") ? ["month_of_year", ...PIVOT_UNITS] : PIVOT_UNITS;
      const free = wanted.find((unit) => !taken(unit));
      if (!free) return layout;
      field.unit = free;
    }
  } else {
    for (const zone of ["rows", "columns"] as const) {
      const at = next[zone].findIndex((f) => f.column === field.column);
      if (at < 0) continue;
      next[zone].splice(at, 1);
      if (zone === to.zone && at < index) index -= 1;
    }
  }
  next[to.zone].splice(index, 0, field);
  return next;
}

/** The same column can be measured several times, each with another operation. */
function freeMeasure(values: PivotMeasure[], measure: PivotMeasure, column: ExploreColumn): PivotMeasure {
  const taken = (operation: PivotOperation) =>
    values.some((v) => v.column === measure.column && v.operation === operation);
  return { ...measure, operation: operationsOf(column).find((o) => o === measure.operation && !taken(o)) ??
    operationsOf(column).find((o) => !taken(o)) ?? measure.operation };
}

export const operationsOf = (column: ExploreColumn | undefined): PivotOperation[] =>
  column?.kind === "number" ? ["sum", "avg", "min", "max", "count"] : ["count"];

export function removeField(layout: PivotLayout, from: PivotSpot): PivotLayout {
  return { ...layout, [from.zone]: (layout[from.zone] as unknown[]).filter((_, i) => i !== from.index) };
}

/** A first table that makes sense: a label down, the years across and an amount. */
export function suggestPivot(columns: ExploreColumn[], distinct?: (name: string) => number | null): PivotLayout | null {
  const amount = columns.find(isNumber);
  const date = columns.find((c) => c.kind === "date");
  const labels = columns.filter((c) => c.kind === "text" && !looksLikeKey(c.name));
  // Names, emails and notes would give a row for each row of the table.
  const isShort = (c: ExploreColumn) => {
    const count = distinct?.(c.name);
    return count == null || (count > 1 && count <= 50);
  };
  const label = labels.find(isShort);
  if (!label && !date) return null;
  return {
    rows: label ? [{ column: label.name }] : [{ column: date!.name, unit: "month_of_year" }],
    columns: date ? [{ column: date.name, unit: "year" }] : [],
    values: amount ? [{ column: amount.name, operation: "sum" }] : [],
  };
}

/** Different values of each column. */
export function distinctCounts(columns: string[], rows: unknown[][]): Map<string, number> {
  return new Map(columns.map((name, i) => [name, new Set(rows.map((row) => row[i])).size]));
}

// ─── Groups of rows that are already loaded ──────────────────────────────────

/** Same whole numbers as the server: 2026, 20264, 202612, 20261225, 12, or 1 (Monday) to 7. */
export function dateKey(value: unknown, unit: PivotUnit): number | null {
  const time = toTime(value);
  if (time === null) return null;
  const date = new Date(time);
  const [year, month] = [date.getUTCFullYear(), date.getUTCMonth() + 1];
  switch (unit) {
    case "year":
      return year;
    case "quarter":
      return year * 10 + Math.ceil(month / 3);
    case "month":
      return year * 100 + month;
    case "day":
      return year * 10000 + month * 100 + date.getUTCDate();
    case "month_of_year":
      return month;
    case "weekday":
      return ((date.getUTCDay() + 6) % 7) + 1;
  }
}

export function groupRows(columns: string[], rows: unknown[][], needs: PivotNeeds): PivotData {
  const fields = needs.fields.map((f) => ({ at: columns.indexOf(f.column), unit: f.unit }));
  const measures = needs.measures.map((name) => columns.indexOf(name));
  const groups = new Map<string, PivotGroup>();
  for (const row of rows) {
    const keys = fields.map(({ at, unit }) => (unit ? dateKey(row[at], unit) : (row[at] ?? null)));
    const id = JSON.stringify(keys);
    let group = groups.get(id);
    if (!group) {
      group = [keys, 0, measures.map(() => [0, null, null, null])];
      groups.set(id, group);
    }
    group[1] += 1;
    measures.forEach((at, i) => {
      const value = row[at];
      if (value === null || value === undefined) return;
      const number = toNumber(value);
      addFigures(group[2][i], [1, number, number, number]);
    });
  }
  return { groups: [...groups.values()], expressions: [], too_many: false, limit: rows.length, execution_time_ms: 0 };
}

function addFigures(total: (number | null)[], more: (number | null)[]) {
  const [count, sum, min, max] = more;
  total[0] = (total[0] ?? 0) + (count ?? 0);
  if (sum !== null) total[1] = (total[1] ?? 0) + sum;
  if (min !== null) total[2] = total[2] === null ? min : Math.min(total[2], min);
  if (max !== null) total[3] = total[3] === null ? max : Math.max(total[3], max);
}

// ─── The table ───────────────────────────────────────────────────────────────

/** Totals of a cell: its rows and the figures of each measure read. */
type Total = [rows: number, measures: (number | null)[][]];

export interface PivotColumn {
  /** Values of the column fields; `null` in the column of totals. */
  keys: unknown[] | null;
  /** Position in the values of the layout. */
  value: number;
}

export interface PivotRow {
  id: string;
  /** Values of the row fields, from the outermost one. */
  keys: unknown[];
  isExpandable: boolean;
  isCollapsed: boolean;
  /** Figures in the order of the columns; computed for the rows on screen only. */
  cells: () => (number | null)[];
}

export interface PivotSort {
  /** Position in `columns`; -1 sorts by the label of the rows. */
  column: number;
  isDescending: boolean;
}

export interface PivotTable {
  columns: PivotColumn[];
  rows: PivotRow[];
  total: (number | null)[];
  /** Rows of the table behind all these figures. */
  count: number;
  /** Decimals that every figure of each value needs. */
  decimals: number[];
  /** Largest figure of each column, to give it a steady width. */
  largest: number[];
}

interface Node {
  keys: unknown[];
  children: Map<string, Node>;
  totals: Map<string, Total>;
}

const TOTAL_ID = "total";
const idOf = (keys: unknown[]) => JSON.stringify(keys);

/** Numbers by size, text as in a dictionary (item 2 before item 10), no value at the end. */
export function compareKeys(a: unknown, b: unknown): number {
  const [noA, noB] = [a === null || a === undefined, b === null || b === undefined];
  if (noA || noB) return Number(noA) - Number(noB);
  const [x, y] = [toNumber(a), toNumber(b)];
  if (x !== null && y !== null && x !== y) return x - y;
  return collator.compare(String(a), String(b));
}
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "variant" });

function compareKeyLists(a: unknown[], b: unknown[]): number {
  for (let i = 0; i < a.length; i++) {
    const order = compareKeys(a[i], b[i]);
    if (order) return order;
  }
  return 0;
}

const newNode = (keys: unknown[]): Node => ({ keys, children: new Map(), totals: new Map() });

/** The groups added up at every level, ready to draw with any sorting. */
export interface PivotTree {
  root: Node;
  columnKeys: unknown[][];
  /** Position in the measures read of each value of the layout; -1 counts rows. */
  measureOf: number[];
  values: PivotMeasure[];
  depth: number;
}

export function buildTree(source: PivotSource, layout: PivotLayout): PivotTree {
  const place = (field: PivotField) => source.fields.findIndex((f) => fieldId(f) === fieldId(field));
  const down = layout.rows.map(place);
  const across = layout.columns.map(place);
  const root = newNode([]);
  const columnKeys = new Map<string, unknown[]>();
  for (const [keys, rows, measures] of source.data.groups) {
    const columnKey = across.map((i) => keys[i]);
    const columnId = idOf(columnKey);
    if (across.length && !columnKeys.has(columnId)) columnKeys.set(columnId, columnKey);
    let node = root;
    for (let level = 0; ; level++) {
      add(node, TOTAL_ID, rows, measures);
      if (across.length) add(node, columnId, rows, measures);
      if (level === down.length) break;
      const key = keys[down[level]];
      const id = idOf([key]);
      let child = node.children.get(id);
      if (!child) node.children.set(id, (child = newNode([...node.keys, key])));
      node = child;
    }
  }
  const values = shownValues(layout);
  return {
    root,
    columnKeys: [...columnKeys.values()].sort(compareKeyLists),
    measureOf: values.map((v) => (v.column ? source.measures.indexOf(v.column) : -1)),
    values,
    depth: down.length,
  };
}

function add(node: Node, column: string, rows: number, measures: (number | null)[][]) {
  let total = node.totals.get(column);
  if (!total) node.totals.set(column, (total = [0, measures.map(() => [0, null, null, null])]));
  total[0] += rows;
  measures.forEach((figures, i) => addFigures(total[1][i], figures));
}

function figure(total: Total | undefined, measure: number, operation: PivotOperation): number | null {
  if (!total) return null;
  if (measure < 0) return total[0];
  const [count, sum, min, max] = total[1][measure];
  switch (operation) {
    case "count":
      return count;
    case "sum":
      return sum;
    case "avg":
      return sum === null || !count ? null : sum / count;
    case "min":
      return min;
    case "max":
      return max;
  }
}

/** Number of columns of figures a table would have. */
export const columnCount = (tree: PivotTree) =>
  (tree.columnKeys.length + 1) * tree.values.length;

export function buildTable(tree: PivotTree, sort: PivotSort | null, collapsed: ReadonlySet<string>): PivotTable {
  const { root, columnKeys, measureOf, values, depth } = tree;
  const columns: PivotColumn[] = [...columnKeys, null].flatMap((keys) => values.map((_, value) => ({ keys, value })));
  const ids = columns.map(({ keys }) => (keys ? idOf(keys) : TOTAL_ID));
  const cell = (node: Node, i: number) =>
    figure(node.totals.get(ids[i]), measureOf[columns[i].value], values[columns[i].value].operation);
  const cellsOf = (node: Node) => columns.map((_, i) => cell(node, i));

  const direction = sort?.isDescending ? -1 : 1;
  const byLabel = !sort || sort.column < 0 || sort.column >= columns.length;
  const inOrder = (node: Node) => {
    const children = [...node.children.values()];
    const last = node.keys.length;
    const label = (a: Node, b: Node) => compareKeys(a.keys[last], b.keys[last]);
    if (byLabel) return children.sort((a, b) => direction * label(a, b));
    const sorted = children.map((child) => ({ child, value: cell(child, sort.column) }));
    sorted.sort((a, b) => {
      // Rows without a figure always go last.
      if (a.value === null || b.value === null) return Number(a.value === null) - Number(b.value === null);
      return direction * (a.value - b.value) || label(a.child, b.child);
    });
    return sorted.map(({ child }) => child);
  };

  const rows: PivotRow[] = [];
  const visit = (node: Node) => {
    for (const child of inOrder(node)) {
      const id = idOf(child.keys);
      const isExpandable = child.keys.length < depth;
      const isCollapsed = isExpandable && collapsed.has(id);
      rows.push({ id, keys: child.keys, isExpandable, isCollapsed, cells: () => cellsOf(child) });
      measure(child);
      if (isExpandable && !isCollapsed) visit(child);
    }
  };
  const decimals = values.map(() => 0);
  const largest = columns.map(() => 0);
  const firstColumn = new Map(ids.map((id, i) => [id, i - columns[i].value]));
  // Only the figures there are: a wide table is mostly empty.
  const measure = (node: Node) => {
    for (const id of node.totals.keys()) {
      values.forEach((_, value) => {
        const i = firstColumn.get(id)! + value;
        const found = cell(node, i);
        if (found === null) return;
        decimals[value] = Math.max(decimals[value], decimalsOf(found));
        // A sign takes the place of a digit.
        if (Math.abs(found) * (found < 0 ? 10 : 1) > Math.abs(largest[i]) * (largest[i] < 0 ? 10 : 1)) largest[i] = found;
      });
    }
  };
  measure(root);
  visit(root);
  return { columns, rows, total: cellsOf(root), count: root.totals.get(TOTAL_ID)?.[0] ?? 0, decimals, largest };
}

/** 0 for whole numbers (also after adding up decimals), 2 for the rest, 4 below one. */
function decimalsOf(value: number): number {
  if (Math.abs(value - Math.round(value)) <= Math.abs(value) * 1e-12) return 0;
  return Math.abs(value) < 0.01 ? 4 : 2;
}

/** Every row that can be collapsed. */
export function expandableRows(tree: PivotTree): string[] {
  const ids: string[] = [];
  const visit = (node: Node) => {
    for (const child of node.children.values()) {
      if (child.keys.length >= tree.depth) return;
      ids.push(idOf(child.keys));
      visit(child);
    }
  };
  visit(tree.root);
  return ids;
}
