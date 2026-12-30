import { describe, expect, it } from "vitest";
import {
  buildFrequencies,
  buildHistogram,
  buildViolins,
  isNumericType,
  correlation,
  groupRows,
  inferColumns,
  MAX_GROUPS,
  neededColumns,
  NULL_GROUP,
  OTHER_GROUP,
  outlierFences,
  suggestExplore,
  toTime,
  type ExploreColumn,
} from "../exploreChart";

const columns: ExploreColumn[] = [
  { name: "id", kind: "number" },
  { name: "total", kind: "number" },
  { name: "discount", kind: "number" },
  { name: "status", kind: "text" },
  { name: "created", kind: "date" },
];

describe("inferColumns", () => {
  it("tells numbers, dates and labels apart", () => {
    const rows = [
      [1, "12.50", "00123", "2026-01-31", "x", null],
      [2, "7", "00456", "2026-02-01 10:30:00", "3", null],
    ];
    expect(inferColumns(["a", "b", "c", "d", "e", "f"], rows).map((c) => c.kind)).toEqual([
      "number", "number", "text", "date", "text", "text",
    ]);
  });

  it("rejects impossible dates", () => {
    expect(toTime("2026-13-40")).toBeNull();
    expect(toTime("2026-01-02T00:00:00-06:00")).toBe(Date.UTC(2026, 0, 2));
  });
});

describe("suggestExplore", () => {
  it("starts with the histogram of an amount, not of the key", () => {
    expect(suggestExplore(columns)).toMatchObject({ kind: "histogram", value: "total", x: "total", y: "discount" });
  });

  it("picks the chart from the chosen columns", () => {
    expect(suggestExplore(columns, ["discount"])).toMatchObject({ kind: "histogram", value: "discount" });
    expect(suggestExplore(columns, ["total", "discount"])).toMatchObject({ kind: "scatter", x: "total", y: "discount" });
    expect(suggestExplore(columns, ["status", "total"])).toMatchObject({ kind: "violin", value: "total", group: "status" });
  });

  it("works with no numbers and with no columns", () => {
    expect(suggestExplore([{ name: "status", kind: "text" }])).toMatchObject({ kind: "histogram", value: "status", x: "" });
    expect(neededColumns(suggestExplore([]))).toEqual([]);
  });
});

describe("histogram", () => {
  it("uses round steps and counts every value once", () => {
    const values = Array.from({ length: 1000 }, (_, i) => i / 10);
    const { edges, counts } = buildHistogram([values], "number")!;
    expect(edges[1] - edges[0]).toBe(5);
    expect(counts[0].reduce((a, b) => a + b, 0)).toBe(1000);
  });

  it("gives whole numbers and single values a bin of their own", () => {
    expect(buildHistogram([[1, 2, 2, 3]], "number")).toEqual({ edges: [1, 2, 3, 4], counts: [[1, 2, 1]] });
    expect(buildHistogram([[5, 5]], "number")).toEqual({ edges: [5, 6], counts: [[2]] });
    expect(buildHistogram([[]], "number")).toBeNull();
  });

  it("hides extreme values only when there are any", () => {
    const normal = Array.from({ length: 100 }, (_, i) => i);
    expect(outlierFences(normal)).toBeNull();
    expect(outlierFences([...normal, 1e6])![1]).toBeLessThan(1000);
  });
});

describe("groups", () => {
  it("keeps the most frequent groups and joins the rest", () => {
    const values = Array.from({ length: 200 }, (_, i) => `g${Math.floor(Math.sqrt(i))}`);
    const { names, of } = groupRows(values);
    expect(names).toHaveLength(MAX_GROUPS);
    expect(names[MAX_GROUPS - 1]).toBe(OTHER_GROUP);
    expect(of).toHaveLength(200);
    expect(groupRows(["a", null]).names).toEqual(["a", NULL_GROUP]);
  });

  it("counts labels, the most common first", () => {
    expect(buildFrequencies(["b", "a", "b"])).toEqual({ labels: ["b", "a"], counts: [2, 1], hidden: 0 });
  });
});

describe("violins and correlation", () => {
  it("draws the density around the median", () => {
    const values = Array.from({ length: 5000 }, (_, i) => Math.sin(i) * 10);
    const [violin, empty, single] = buildViolins([values, [], [4]]);
    expect(violin!.median).toBeCloseTo(0, 0);
    expect(Math.max(...violin!.curve.map(([, d]) => d))).toBe(1);
    expect(empty).toBeNull();
    expect(single!.curve).toEqual([[4, 1]]);
  });

  it("computes the correlation", () => {
    expect(correlation([[1, 2], [2, 4], [3, 6]])).toBeCloseTo(1);
    expect(correlation([[1, 1], [2, 1], [3, 1]])).toBeNull();
  });
});

describe("numeric types", () => {
  it.each([
    "int(11) unsigned", "TINYINT(1)", "decimal(12,2)", "double precision", "NUMBER(10)", "BINARY_DOUBLE", "UNSIGNED BIG INT",
    "smallmoney", "int4", "float8", "bigserial", "NUM", "year(4)", "UBIGINT", "HUGEINT", "DECFLOAT(34)", "INT64",
  ])("%s is a number", (type) => expect(isNumericType(type)).toBe(true));

  // Adding up an enum would add the positions of its labels.
  it.each([
    "enum('interno','externo')", "set('real','double')", "interest_level", "real_estate", "decision", "int4range", "integer[]",
    "STRUCT(a INTEGER, b DOUBLE)", "MAP(VARCHAR, INTEGER)", "INTEGER[3]", "INTEGER ARRAY", "point", "interval", "INTERVAL YEAR TO MONTH", "varchar(20)",
  ])("%s is not a number", (type) => expect(isNumericType(type)).toBe(false));
});
