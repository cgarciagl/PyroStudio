import { describe, expect, it } from "vitest";
import { indexPreviewSql } from "../IndexManagerTab";

describe("Oracle index preview", () => {
  it("writes BITMAP and function-based indexes as the backend does", () => {
    expect(indexPreviewSql("oracle", "HR", "EMP", "EMP_IX", "BITMAP", ["DEPT"], "")).toBe(
      'CREATE BITMAP INDEX "HR"."EMP_IX" ON "HR"."EMP" ("DEPT");',
    );
    expect(indexPreviewSql("oracle", "HR", "EMP", "EMP_IX", "INDEX", ["DEPT", 'UPPER("NAME")'], "")).toBe(
      'CREATE INDEX "HR"."EMP_IX" ON "HR"."EMP" ("DEPT", UPPER("NAME"));',
    );
  });
});
