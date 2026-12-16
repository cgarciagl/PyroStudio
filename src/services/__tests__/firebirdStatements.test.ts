import { describe, expect, it } from "vitest";
import { extractFirebirdStatements, isFirebirdPsqlUnit } from "../firebirdStatements";
import { SQL_LITERALS, qualifiedTable } from "../sqlLiterals";

describe("nombres de tabla en Firebird", () => {
  it("no califica la tabla con el archivo de la base de datos", () => {
    expect(qualifiedTable(SQL_LITERALS.firebird, "RAGNOS.FDB", "OFFICES")).toBe('"OFFICES"');
    // Engines with schemas keep qualifying.
    expect(qualifiedTable(SQL_LITERALS.postgres, "public", "t")).toBe('"public"."t"');
  });
});

describe("extractFirebirdStatements", () => {
  it("splits plain statements", () => {
    const parts = extractFirebirdStatements(
      "SELECT 1 FROM RDB$DATABASE; SELECT 2 FROM RDB$DATABASE;",
    );
    expect(parts.map((p) => p.text)).toEqual([
      "SELECT 1 FROM RDB$DATABASE",
      "SELECT 2 FROM RDB$DATABASE",
    ]);
  });

  it("handles SET TERM for procedures and triggers", () => {
    const sql = `
CREATE TABLE T (ID INTEGER);
SET TERM ^ ;
CREATE OR ALTER PROCEDURE P_ADD (A INTEGER) RETURNS (B INTEGER) AS
BEGIN
  B = A + 1;
  SUSPEND;
END^
SET TERM ; ^
SELECT * FROM P_ADD(41);
`;
    const parts = extractFirebirdStatements(sql);
    expect(parts).toHaveLength(3);
    expect(parts[0].text).toBe("CREATE TABLE T (ID INTEGER)");
    expect(parts[1].text.startsWith("CREATE OR ALTER PROCEDURE P_ADD")).toBe(true);
    expect(parts[1].text.endsWith("END")).toBe(true);
    expect(parts[2].text).toBe("SELECT * FROM P_ADD(41)");
  });

  it("handles EXECUTE BLOCK without SET TERM", () => {
    const sql = `
EXECUTE BLOCK RETURNS (X INTEGER) AS
BEGIN
  X = 1;
  IF (X = 1) THEN
  BEGIN
    X = 2;
  END
  SUSPEND;
END;
SELECT 1 FROM RDB$DATABASE;
`;
    const parts = extractFirebirdStatements(sql);
    expect(parts).toHaveLength(2);
    expect(parts[0].text.startsWith("EXECUTE BLOCK")).toBe(true);
    expect(parts[0].text.endsWith("END")).toBe(true);
    expect(parts[1].text).toBe("SELECT 1 FROM RDB$DATABASE");
  });

  it("handles comments, quotes, double quotes, and Q-strings", () => {
    const sql = `
-- comment with ; inside
SELECT 'a;b''c', q'{hello; world}', Q'[semi;colon]', "col;name" /* ; */ FROM RDB$DATABASE;
SELECT q'!bang;test!' FROM RDB$DATABASE;
`;
    const parts = extractFirebirdStatements(sql);
    expect(parts).toHaveLength(2);
    expect(parts[0].text).toContain("q'{hello; world}'");
    expect(parts[1].text).toContain("q'!bang;test!'");
  });

  it("classifies PSQL units", () => {
    expect(isFirebirdPsqlUnit("EXECUTE BLOCK AS BEGIN END")).toBe(true);
    expect(isFirebirdPsqlUnit("CREATE OR ALTER PROCEDURE p AS BEGIN END")).toBe(true);
    expect(isFirebirdPsqlUnit("RECREATE TRIGGER t FOR x BEFORE INSERT AS BEGIN END")).toBe(true);
    expect(isFirebirdPsqlUnit("CREATE PACKAGE BODY pkg AS BEGIN END")).toBe(true);
    expect(isFirebirdPsqlUnit("SELECT * FROM RDB$DATABASE")).toBe(false);
  });
});
