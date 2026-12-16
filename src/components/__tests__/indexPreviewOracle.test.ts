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

describe("SQLite, SQL Server and Firebird index preview", () => {
  it("uses each engine's quoting and the statement the backend runs", () => {
    expect(indexPreviewSql("sqlite", "main", "line", "line_ix", "UNIQUE", ["a", "b"], "")).toBe(
      'CREATE UNIQUE INDEX "main"."line_ix" ON "line" ("a", "b");',
    );
    expect(indexPreviewSql("sqlserver", "dbo", "Orders", "IX_Orders", "INDEX", ["CustomerId"], "")).toBe(
      "CREATE NONCLUSTERED INDEX [IX_Orders] ON [dbo].[Orders] ([CustomerId]);",
    );
    expect(indexPreviewSql("sqlserver", "dbo", "Orders", "IX_Orders", "UNIQUE CLUSTERED", ["Id"], "")).toBe(
      "CREATE UNIQUE CLUSTERED INDEX [IX_Orders] ON [dbo].[Orders] ([Id]);",
    );
    // Firebird has no schemas: the database file never qualifies the table.
    expect(indexPreviewSql("firebird", "RAGNOS.FDB", "OFFICES", "IX_CITY", "INDEX", ["CITY"], "")).toBe(
      'CREATE INDEX "IX_CITY" ON "OFFICES" ("CITY");',
    );
  });
});
