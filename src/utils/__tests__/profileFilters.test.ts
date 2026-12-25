import { describe, expect, it } from "vitest";
import type { ColumnProfile } from "../../types/dataProfile";
import { binFilter, nullFilter, outlierFilter, valueFilter } from "../profileFilters";

const column = (change: Partial<ColumnProfile> = {}): ColumnProfile => ({
  name: "total", data_type: "decimal", kind: "number", nulls: 0, distinct: 1, approximate: false,
  min: 0, max: 1, mean: null, std_dev: null, p25: null, median: null, p75: null, p95: null,
  histogram: [], top_values: [], outliers: null, notes: [], ...change,
});
const item = (value: string, truncated = false) => ({ value, truncated, count: 1 });

describe("profile filters", () => {
  it("only includes the upper limit where the bin does", () => {
    const bin = { from: 0, to: 10, includes_to: false, count: 1 };
    expect(binFilter("mysql", column(), bin)).toBe("`total` >= 0 AND `total` < 10");
    expect(binFilter("postgres", column(), { ...bin, includes_to: true })).toBe('"total" >= 0 AND "total" <= 10');
  });

  it("writes dates the way each engine reads them", () => {
    const bin = { from: "2026-01-01", to: "2026-02-01 12:00:00", includes_to: false, count: 1 };
    const date = column({ kind: "date" });
    expect(binFilter("oracle", date, bin)).toContain("DATE '2026-01-01'");
    expect(binFilter("oracle", date, bin)).toContain("TIMESTAMP '2026-02-01 12:00:00'");
    expect(binFilter("sqlserver", date, bin)).toContain("'20260101'");
    expect(binFilter("sqlserver", date, bin)).toContain("'2026-02-01T12:00:00'");
  });

  it("escapes text and skips values that were cut", () => {
    expect(valueFilter("postgres", column({ kind: "text" }), item("O'Neil"))).toBe(`"total" = 'O''Neil'`);
    expect(valueFilter("mysql", column({ kind: "text" }), item("long", true))).toBeNull();
    expect(valueFilter("mysql", column(), item("5"))).toBe("`total` = 5");
  });

  it("covers outliers on either side and nulls", () => {
    expect(outlierFilter("sqlite", column({ outliers: { below: 1, above: 9, count: 2 } }))).toBe('"total" < 1 OR "total" > 9');
    expect(outlierFilter("sqlite", column())).toBeNull();
    expect(nullFilter("mysql", column())).toBe("`total` IS NULL");
  });
});
