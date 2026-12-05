import { describe, expect, it } from "vitest";
import { isQueryStatement } from "../queryStatement";

describe("isQueryStatement", () => {
  it("accepts one query, after comments and with a trailing semicolon", () => {
    expect(isQueryStatement("SELECT 1;")).toBe(true);
    expect(isQueryStatement("-- note\n/* x */ with a as (select 1) select * from a")).toBe(true);
  });

  it("treats DML and several statements as changes", () => {
    expect(isQueryStatement("DELETE FROM t")).toBe(false);
    expect(isQueryStatement("SELECT 1; DROP TABLE t")).toBe(false);
    expect(isQueryStatement("")).toBe(false);
  });
});
