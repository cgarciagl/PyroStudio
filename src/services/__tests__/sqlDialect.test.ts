// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { SQL_DIALECTS, previewSelectSql, sampleAnalyzeSql } from "../sqlDialect";

describe("previewSelectSql", () => {
  it("uses FETCH FIRST for Oracle, which has no LIMIT", () => {
    expect(previewSelectSql(SQL_DIALECTS.oracle, '"PYRO"."CUSTOMERS"')).toBe(
      'SELECT * FROM "PYRO"."CUSTOMERS" FETCH FIRST 100 ROWS ONLY;',
    );
  });

  it("uses LIMIT for the other engines", () => {
    for (const engine of ["mysql", "postgres", "sqlite"] as const) {
      expect(previewSelectSql(SQL_DIALECTS[engine], "t", 5)).toBe("SELECT * FROM t LIMIT 5;");
    }
  });
});

describe("sampleAnalyzeSql", () => {
  it("offers SQL that each engine accepts", () => {
    expect(sampleAnalyzeSql("oracle", "PYRO")).toContain("FROM all_tables WHERE owner = 'PYRO'");
    expect(sampleAnalyzeSql("oracle", "PYRO")).not.toContain("LIMIT");
    expect(sampleAnalyzeSql("postgres", "public")).not.toContain("DATA_LENGTH");
    expect(sampleAnalyzeSql("sqlite", "main")).toContain("sqlite_master");
    expect(sampleAnalyzeSql("mysql", "o'x")).toContain("'o''x'");
  });
});
