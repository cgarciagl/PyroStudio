import { describe, expect, it } from "vitest";
import { sequenceNextValueSql, sequenceStateSql } from "../sequenceSql";

describe("SQL de secuencias por motor", () => {
  it.each([
    ["mysql", "SELECT NEXT VALUE FOR `tienda`.`folio` AS next_val;"],
    ["postgres", `SELECT nextval('"tienda"."folio"') AS next_val;`],
    ["oracle", `SELECT "tienda"."folio".NEXTVAL AS next_val FROM DUAL;`],
    ["sqlserver", "SELECT NEXT VALUE FOR [tienda].[folio] AS next_val;"],
    ["firebird", `SELECT NEXT VALUE FOR "folio" AS NEXT_VAL FROM RDB$DATABASE;`],
  ] as const)("pide el siguiente valor en %s", (engine, sql) => {
    expect(sequenceNextValueSql(engine, "tienda", "folio")).toBe(sql);
  });

  it("escapa los nombres dentro del literal de PostgreSQL", () => {
    expect(sequenceNextValueSql("postgres", "o'brien", 'a"b')).toBe(`SELECT nextval('"o''brien"."a""b"') AS next_val;`);
  });

  it("consultar el estado no avanza la secuencia", () => {
    for (const engine of ["mysql", "postgres", "oracle", "sqlserver", "firebird"] as const) {
      expect(sequenceStateSql(engine, "tienda", "folio")).not.toMatch(/NEXT ?VAL/i);
    }
  });
});
