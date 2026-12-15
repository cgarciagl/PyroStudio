import { describe, expect, it } from "vitest";
import { extractSqlServerStatements } from "../sqlServerStatements";

describe("extractSqlServerStatements", () => {
  it("splits basic GO batches case-insensitively", () => {
    const script = "SELECT 1;\nGO\nSELECT 2;\ngo\nSELECT 3;";
    expect(extractSqlServerStatements(script).map((s) => s.text)).toEqual([
      "SELECT 1;",
      "SELECT 2;",
      "SELECT 3;",
    ]);
  });

  it("keeps semicolons inside a T-SQL batch", () => {
    const script =
      "DECLARE @x INT = 1;\nSELECT @x + 1;\nGO\nCREATE PROCEDURE dbo.p AS BEGIN SELECT 1; SELECT 2; END";
    const segments = extractSqlServerStatements(script);
    expect(segments).toHaveLength(2);
    expect(segments[0].text).toContain("DECLARE @x");
    expect(segments[1].text.startsWith("CREATE PROCEDURE")).toBe(true);
  });

  it("ignores GO inside strings, nested block comments, line comments, and brackets", () => {
    const script = [
      "SELECT N'line 1",
      "GO",
      "line 2';",
      "/* outer",
      "   /* nested */",
      "GO",
      "*/",
      "-- GO",
      "SELECT [GO] FROM dbo.t;",
      "GO -- end of batch",
      "SELECT 42;",
    ].join("\n");
    const segments = extractSqlServerStatements(script);
    expect(segments).toHaveLength(2);
    expect(segments[0].text).toContain("SELECT [GO]");
    expect(segments[1].text).toBe("SELECT 42;");
  });

  it("supports GO repeat count", () => {
    const script = "INSERT INTO dbo.t VALUES (1);\nGO 3\nSELECT COUNT(*) FROM dbo.t;";
    expect(extractSqlServerStatements(script).map((s) => s.text)).toEqual([
      "INSERT INTO dbo.t VALUES (1);",
      "INSERT INTO dbo.t VALUES (1);",
      "INSERT INTO dbo.t VALUES (1);",
      "SELECT COUNT(*) FROM dbo.t;",
    ]);
  });

  it("does not split on identifiers starting with GO", () => {
    const script = "GOTO label_end;\nSELECT 1;\nlabel_end:\nSELECT 2;";
    expect(extractSqlServerStatements(script)).toHaveLength(1);
  });

  it("skips empty and comment-only batches", () => {
    const script = "-- header comment\nGO\n/* only comment */\nGO\nSELECT 1;\nGO\n";
    expect(extractSqlServerStatements(script).map((s) => s.text)).toEqual(["SELECT 1;"]);
  });
});
