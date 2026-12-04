import { describe, it, expect } from "vitest";
import { estimateColumnWidth, mergeColumnOrder } from "../layout";

describe("mergeColumnOrder", () => {
  it("keeps saved order, drops vanished columns and appends new ones", () => {
    expect(mergeColumnOrder(["b", "x", "a"], ["a", "b", "c"])).toEqual(["b", "a", "c"]);
  });
});

describe("estimateColumnWidth", () => {
  it("uses at least the minimum width", () => {
    expect(estimateColumnWidth("id", undefined, [], 0)).toBe(90);
  });
  it("grows with header and values, capped at 650", () => {
    expect(estimateColumnWidth("name", "varchar(255)", [], 0)).toBe(Math.round((4 + 15) * 9 + 60));
    expect(estimateColumnWidth("c", undefined, [["x".repeat(10_000)]], 0)).toBe(650);
  });
  it("ignores null values", () => {
    expect(estimateColumnWidth("c", undefined, [[null], [undefined]], 0)).toBe(90);
  });
});

describe("duplicate column names (JOIN results)", () => {
  it("mergeColumnOrder preserves duplicates", () => {
    expect(mergeColumnOrder([], ["id", "id", "n"])).toEqual(["id", "id", "n"]);
    expect(mergeColumnOrder(["id", "n", "id"], ["id", "id", "n"])).toEqual(["id", "n", "id"]);
  });
  it("resolveRawColIndex maps the n-th duplicate to the n-th raw column", async () => {
    const { resolveRawColIndex } = await import("../selection");
    const cols = ["id", "id", "n"];
    expect(resolveRawColIndex(0, cols, cols)).toBe(0);
    expect(resolveRawColIndex(1, cols, cols)).toBe(1);
    expect(resolveRawColIndex(2, cols, cols)).toBe(2);
  });
});
