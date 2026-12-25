import { describe, expect, it } from "vitest";
import type { PivotField } from "../../types/dataProfile";
import type { ExploreColumn } from "../exploreChart";
import {
  buildTable,
  buildTree,
  covers,
  dateKey,
  distinctCounts,
  EMPTY_LAYOUT,
  expandableRows,
  groupRows,
  pivotNeeds,
  placeField,
  removeField,
  suggestPivot,
  type PivotLayout,
  type PivotSort,
} from "../pivot";

const COLUMNS = ["status", "region", "date", "total"];
const ROWS = [
  ["paid", "North", "2025-01-10", "10.50"],
  ["paid", "North", "2026-02-10", 20],
  ["paid", "South", "2026-03-10 10:00:00", null],
  ["sent", "South", "2025-12-31", 5],
  [null, "South", null, 1],
];
const field = (column: string, unit?: PivotField["unit"]): PivotField => (unit ? { column, unit } : { column });
const STATUS: ExploreColumn = { name: "status", kind: "text" };
const DATE: ExploreColumn = { name: "date", kind: "date" };
const TOTAL: ExploreColumn = { name: "total", kind: "number" };

function table(layout: PivotLayout, sort: PivotSort | null = null, collapsed: string[] = []) {
  const needs = pivotNeeds(layout);
  const source = { ...needs, data: groupRows(COLUMNS, ROWS, needs) };
  return buildTable(buildTree(source, layout), sort, new Set(collapsed));
}
const lines = (t: ReturnType<typeof table>) => t.rows.map((r) => [...r.keys, ...r.cells()]);

describe("pivot table", () => {
  it("adds up by rows and columns, with totals on both sides", () => {
    const result = table({
      rows: [field("status")],
      columns: [field("date", "year")],
      values: [{ column: "total", operation: "sum" }],
    });
    expect(result.columns.map((c) => c.keys)).toEqual([[2025], [2026], [null], null]);
    expect(lines(result)).toEqual([
      ["paid", 10.5, 20, null, 30.5],
      ["sent", 5, null, null, 5],
      [null, null, null, 1, 1],
    ]);
    expect(result.total).toEqual([15.5, 20, 1, 36.5]);
    expect(result.count).toBe(5);
    expect(result.decimals).toEqual([2]);
  });

  it("averages the rows, not the averages, and leaves out what has no value", () => {
    const result = table({
      rows: [field("status")],
      columns: [],
      values: ["avg", "count", "min", "max"].map((operation) => ({ column: "total", operation: operation as "avg" })),
    });
    expect(lines(result)[0]).toEqual(["paid", 15.25, 2, 10.5, 20]);
    expect(result.total).toEqual([9.125, 4, 1, 20]);
  });

  it("counts rows without values, and gives one line of totals without rows", () => {
    expect(lines(table({ ...EMPTY_LAYOUT, rows: [field("region")] }))).toEqual([["North", 2], ["South", 3]]);
    const result = table({ ...EMPTY_LAYOUT, values: [{ column: "total", operation: "sum" }] });
    expect([result.rows, result.total]).toEqual([[], [36.5]]);
  });

  it("has subtotals that collapse, and sorts inside each of them", () => {
    const layout: PivotLayout = {
      rows: [field("region"), field("status")],
      columns: [],
      values: [{ column: "total", operation: "sum" }],
    };
    expect(lines(table(layout, { column: 0, isDescending: true }))).toEqual([
      ["North", 30.5],
      ["North", "paid", 30.5],
      ["South", 6],
      ["South", "sent", 5],
      ["South", null, 1],
      ["South", "paid", null],
    ]);
    const needs = pivotNeeds(layout);
    const tree = buildTree({ ...needs, data: groupRows(COLUMNS, ROWS, needs) }, layout);
    const all = expandableRows(tree);
    expect(all).toHaveLength(2);
    expect(lines(table(layout, { column: -1, isDescending: true }, all))).toEqual([["South", 6], ["North", 30.5]]);
  });

  it("does not read again to change the operation, turn the table or remove a column", () => {
    const layout: PivotLayout = {
      rows: [field("status")],
      columns: [field("date", "year")],
      values: [{ column: "total", operation: "sum" }],
    };
    const needs = pivotNeeds(layout);
    const source = { ...needs, data: groupRows(COLUMNS, ROWS, needs) };
    const isCovered = (change: Partial<PivotLayout>) => covers(source, pivotNeeds({ ...layout, ...change }));
    expect(isCovered({ values: [{ column: "total", operation: "avg" }] })).toBe(true);
    expect(isCovered({ rows: layout.columns, columns: layout.rows })).toBe(true);
    expect(isCovered({ columns: [] })).toBe(true);
    expect(isCovered({ columns: [field("date", "month")] })).toBe(false);
    expect(isCovered({ rows: [field("region")] })).toBe(false);
    source.data.too_many = true;
    expect(isCovered({ columns: [] })).toBe(false);
  });

  it("writes dates as the server does", () => {
    const units = ["year", "quarter", "month", "day", "month_of_year", "weekday"] as const;
    // A Sunday.
    expect(units.map((u) => dateKey("2026-08-16 23:59:59", u))).toEqual([2026, 20263, 202608, 20260816, 8, 7]);
    expect(dateKey("never", "year")).toBeNull();
  });

  it("places columns: a label groups once, a date can be split, a value has several operations", () => {
    let layout = placeField(EMPTY_LAYOUT, STATUS, { zone: "rows", index: 0 });
    layout = placeField(layout, STATUS, { zone: "columns", index: 0 });
    expect([layout.rows, layout.columns]).toEqual([[], [field("status")]]);

    layout = placeField(EMPTY_LAYOUT, DATE, { zone: "columns", index: 0 });
    layout = placeField(layout, DATE, { zone: "rows", index: 0 });
    layout = placeField(layout, DATE, { zone: "rows", index: 1 });
    expect(layout.columns).toEqual([field("date", "year")]);
    expect(layout.rows).toEqual([field("date", "month"), field("date", "month_of_year")]);

    layout = placeField(EMPTY_LAYOUT, TOTAL, { zone: "values", index: 0 });
    layout = placeField(layout, TOTAL, { zone: "values", index: 1 });
    expect(layout.values.map((v) => v.operation)).toEqual(["sum", "avg"]);
  });

  it("moves inside an area and between areas without changing the layout it was given", () => {
    const start: PivotLayout = { rows: [field("a"), field("b"), field("date", "day")], columns: [], values: [] };
    const before = JSON.stringify(start);
    const a: ExploreColumn = { name: "a", kind: "text" };
    expect(placeField(start, a, { zone: "rows", index: 2 }, { zone: "rows", index: 0 }).rows.map((f) => f.column)).toEqual(["b", "a", "date"]);
    const moved = placeField(start, DATE, { zone: "columns", index: 0 }, { zone: "rows", index: 2 });
    expect(moved.columns).toEqual([field("date", "day")]);
    expect(placeField(start, a, { zone: "values", index: 0 }, { zone: "rows", index: 0 }).values).toEqual([{ column: "a", operation: "count" }]);
    expect(removeField(start, { zone: "rows", index: 1 }).rows).toHaveLength(2);
    expect(JSON.stringify(start)).toBe(before);
  });

  it("suggests a label with few values, the years and an amount", () => {
    const columns: ExploreColumn[] = [{ name: "id", kind: "number" }, { name: "name", kind: "text" }, STATUS, DATE, TOTAL];
    const counts = distinctCounts(["name", "status"], Array.from({ length: 60 }, (_, i) => [`n${i}`, i % 3]));
    const layout = suggestPivot(columns, (name) => counts.get(name) ?? 0)!;
    expect([layout.rows, layout.columns, layout.values]).toEqual([
      [field("status")], [field("date", "year")], [{ column: "total", operation: "sum" }],
    ]);
    expect(suggestPivot([{ name: "id", kind: "number" }])).toBeNull();
  });
});
