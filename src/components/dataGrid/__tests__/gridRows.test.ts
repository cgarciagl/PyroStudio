import { describe, it, expect } from "vitest";
import { buildGridColumns, filterRowsByRules, searchRows, sortRowsByRules, sortRowsClient } from "../gridRows";
import type { TableDataResult } from "../../../types/database";

const data = {
  columns: ["id", "name", "owner_id"],
  column_types: ["int", "varchar", "int"],
  rows: [
    [2, "Bob", null],
    [10, "ana", 1],
    [1, null, 2],
  ],
  total_rows: 3,
  limit: 100,
  offset: 0,
  execution_time_ms: 1,
} as unknown as TableDataResult;

describe("buildGridColumns", () => {
  it("adds key prefixes, types, sort indicator and custom widths", () => {
    const fk = new Map([["owner_id", { column_name: "owner_id" } as any]]);
    const cols = buildGridColumns({
      dataResult: data,
      effectiveColumnNames: ["name", "id", "owner_id"],
      activePkColumns: ["id"],
      fkByColumn: fk,
      customWidths: { name: 222 },
      sortColumn: "id",
      sortDirection: "DESC",
    });
    expect(cols.map((c) => c.title)).toEqual(["name (varchar)", "🔑 id (int) ▼", "🔗 owner_id (int)"]);
    expect((cols[0] as any).width).toBe(222);
    expect((cols[1] as any).width).toBeGreaterThanOrEqual(140);
  });
  it("gives duplicate JOIN columns distinct ids and reads their widths by id (#23)", () => {
    const joined = { columns: ["id", "id"], column_types: ["int", "int"], rows: [[1, 2]] } as any;
    const cols = buildGridColumns({
      dataResult: joined,
      effectiveColumnNames: ["id", "id"],
      activePkColumns: [],
      fkByColumn: new Map(),
      customWidths: { id: 120, "id#2": 260 },
      sortColumn: null,
      sortDirection: null,
    });
    expect(cols.map((c) => (c as any).id)).toEqual(["id", "id#2"]);
    expect(cols.map((c) => (c as any).width)).toEqual([120, 260]);
  });
  it("returns nothing without data", () => {
    expect(
      buildGridColumns({
        dataResult: null,
        effectiveColumnNames: [],
        activePkColumns: [],
        fkByColumn: new Map(),
        customWidths: {},
        sortColumn: null,
        sortDirection: null,
      }),
    ).toEqual([]);
  });
});

describe("sortRowsClient", () => {
  it("sorts numbers and strings with NULLs always last", () => {
    expect(sortRowsClient(data.rows, 0, "ASC").map((r) => r[0])).toEqual([1, 2, 10]);
    expect(sortRowsClient(data.rows, 1, "ASC").map((r) => r[1])).toEqual(["ana", "Bob", null]);
    expect(sortRowsClient(data.rows, 1, "DESC").map((r) => r[1])).toEqual(["Bob", "ana", null]);
  });
  it("does not mutate the input", () => {
    const copy = data.rows.map((r) => [...r]);
    sortRowsClient(data.rows, 0, "ASC");
    expect(data.rows).toEqual(copy);
  });
});

describe("searchRows", () => {
  it("matches any cell case-insensitively and ignores blank terms", () => {
    expect(searchRows(data.rows, "BOB")).toEqual([data.rows[0]]);
    expect(searchRows(data.rows, "  ")).toBe(data.rows);
  });
});

describe("filterRowsByRules", () => {
  it("ignores disabled rules and unknown columns", () => {
    const rules = [
      { id: "a", enabled: false, column: "id", operator: "=", value: "2", connector: "AND" },
      { id: "b", enabled: true, column: "missing", operator: "=", value: "x", connector: "AND" },
    ] as any;
    expect(filterRowsByRules(data.rows, data.columns, rules)).toEqual(data.rows);
  });
  it("applies enabled rules", () => {
    const rules = [{ id: "a", enabled: true, column: "id", operator: "=", value: "2", connector: "AND" }] as any;
    expect(filterRowsByRules(data.rows, data.columns, rules)).toEqual([data.rows[0]]);
  });
});

import { normalizeExternalData } from "../gridRows";

describe("normalizeExternalData", () => {
  it("fills defaults from the row count", () => {
    expect(normalizeExternalData({ columns: ["a"], rows: [[1], [2]] })).toEqual({
      columns: ["a"],
      column_types: [],
      rows: [[1], [2]],
      total_rows: 2,
      limit: 2,
      offset: 0,
      execution_time_ms: 0,
    });
  });
  it("keeps explicit totals and timing", () => {
    const r = normalizeExternalData({ columns: [], rows: [], total_rows: 9, limit: 5, offset: 3, execution_time_ms: 4 });
    expect([r.total_rows, r.limit, r.offset, r.execution_time_ms]).toEqual([9, 5, 3, 4]);
  });
});

describe("sortRowsByRules (#47)", () => {
  it("sorts query results by every builder rule in order", () => {
    const rows = [
      ["b", 1],
      ["a", 2],
      ["b", 3],
      ["a", 1],
    ];
    const sorted = sortRowsByRules(rows, ["g", "n"], [
      { column: "g", direction: "ASC" },
      { column: "n", direction: "DESC" },
    ]);
    expect(sorted).toEqual([
      ["a", 2],
      ["a", 1],
      ["b", 3],
      ["b", 1],
    ]);
    expect(sortRowsByRules(rows, ["g", "n"], [{ column: "missing", direction: "ASC" }])).toBe(rows);
  });
});
