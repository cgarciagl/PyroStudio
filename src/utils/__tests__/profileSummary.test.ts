import { describe, expect, it } from "vitest";
import type { ColumnProfile, DataProfile } from "../../types/dataProfile";
import { suggestRulesForResult } from "../maskingInference";
import { profileSummary } from "../profileSummary";

const column = (change: Partial<ColumnProfile>): ColumnProfile => ({
  name: "c", data_type: "varchar(50)", kind: "text", nulls: 0, distinct: 3, approximate: false,
  min: null, max: null, mean: null, std_dev: null, p25: null, median: null, p75: null, p95: null,
  histogram: [], top_values: [], outliers: null, notes: [], ...change,
});
const summary = (...columns: ColumnProfile[]) => {
  const profile: DataProfile = { scope: "sample", rows: 100, estimated_rows: 5000, execution_time_ms: 1, columns };
  return profileSummary(profile, "clientes", Date.UTC(2026, 0, 1));
};
const top = (value: string, count = 50) => ({ value, count, truncated: false });

describe("profileSummary", () => {
  it("gives shares, quartiles and warnings, but not the extreme values", () => {
    const text = summary(
      column({ name: "total", kind: "number", nulls: 70, min: -5123, max: 987654, p25: 10, median: 20, p75: 30, p95: 90, mean: 21.23456 }),
      column({ name: "alta", kind: "date", min: "1890-01-01", max: "2099-12-31", p25: "2020-01-01", median: "2021-01-01", p75: "2022-01-01", p95: "2023-01-01" }),
    );
    expect(text).toContain("empty 70%");
    expect(text).toContain("quartiles 10 / 20 / 30");
    expect(text).toContain("average 21.23");
    expect(text).toContain("has negative values");
    expect(text).toContain("has dates before 1900");
    expect(text).toContain("has dates in the future");
    expect(text).not.toMatch(/5123|987654|1890|2099/);
  });

  it("sends labels only when they cannot identify anybody", () => {
    expect(summary(column({ name: "tienda", top_values: [top("Centro"), top("Norte")] }))).toContain('"Centro" 50%');
    for (const hidden of [
      column({ name: "correo", top_values: [top("ana@x.test")] }),
      column({ name: "contacto", top_values: [top("ana@x.test")] }),
      column({ name: "contacto", top_values: [top("55 1234 5678")] }),
      column({ name: "nombre", top_values: [top("Ana")] }),
      column({ name: "ciudad", top_values: [top("Ana", 2)] }),
      column({ name: "ciudad", distinct: 400, top_values: [top("Ana")] }),
      column({ name: "fecha_nacimiento", kind: "date", p25: "1990-01-01", median: "1990-01-01", p75: "1990-01-01", p95: "1990-01-01" }),
    ]) {
      expect(summary(hidden)).not.toMatch(/Ana|ana@|1234|1990/);
    }
  });
});

describe("suggestRulesForResult", () => {
  it("finds personal data by name, by value and by the tables of the query", () => {
    const rows = [["ana@x.test", "+52 55 1234 5678", "Ana", "2026-01-01 10:00", 5]];
    const names = ["a", "b", "nombre", "d", "e"];
    const found = (sql: string) => suggestRulesForResult("Consulta", sql, names, rows).map((r) => [r.column, r.strategy]);
    expect(found("SELECT * FROM clientes")).toEqual([["a", "email_synthetic"], ["b", "phone_digits"], ["nombre", "full_name"]]);
    expect(found("SELECT * FROM productos")).toHaveLength(2);
  });
});
