import { describe, expect, it } from "vitest";
import { extractSqlVariables, interpolateSqlVariables } from "../SqlVariablesModal";

describe("SQL variables", () => {
  it("finds the placeholders of a query", () => {
    expect(extractSqlVariables("SELECT * FROM t WHERE id=:id AND (a IN (:uno,:dos)) -- :no")).toEqual(["id", "uno", "dos"]);
  });

  it("leaves casts, slices and struct keys alone", () => {
    const sql = "SELECT i::INTEGER, (a + 1)::VARCHAR, lista[1:n], {'calle':nombre} FROM t WHERE id = :id";
    expect(extractSqlVariables(sql)).toEqual(["id"]);
    expect(interpolateSqlVariables(sql, { id: "7", INTEGER: "x", n: "y", nombre: "z" })).toBe(sql.replace(":id", "'7'"));
  });
});
