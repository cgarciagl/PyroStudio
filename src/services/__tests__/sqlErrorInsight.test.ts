import { describe, expect, it } from "vitest";
import type { DbEngine } from "../../types/database";
import { closestName, editDistance, explainSqlError } from "../sqlErrorInsight";

const lower = { clientes: ["id", "nombre", "correo"], pedidos: ["id", "cliente_id", "total"] };
const upper = { CLIENTES: ["ID", "NOMBRE", "CORREO"], PEDIDOS: ["ID", "CLIENTE_ID", "TOTAL"] };
const schemaOf = (engine: DbEngine) => (engine === "oracle" || engine === "firebird" ? upper : lower);

const COLUMN: [DbEngine, string][] = [
  ["mysql", "Error 1054 (42S22): Unknown column 'nombr' in 'field list'"],
  ["sqlite", "error returned from database: (code: 1) no such column: nombr"],
  ["postgres", 'error returned from database: column "nombr" does not exist'],
  ["duckdb", 'Binder Error: Referenced column "nombr" not found in FROM clause!\nCandidate bindings: "nombre"'],
  ["sqlserver", "Error 207: Invalid column name 'nombr'."],
  ["oracle", 'ORA-00904: "NOMBR": invalid identifier'],
  ["firebird", "[SQLSTATE 42S22 / -206] Dynamic SQL Error SQL error code = -206 Column unknown NOMBR At line 2, column 1"],
];

const TABLE: [DbEngine, string][] = [
  ["mysql", "Error 1146 (42S02): Table 'tienda.clintes' doesn't exist"],
  ["sqlite", "(code: 1) no such table: clintes"],
  ["postgres", 'relation "clintes" does not exist'],
  ["duckdb", 'Catalog Error: Table with name clintes does not exist!\nDid you mean "clientes"?'],
  ["sqlserver", "Invalid object name 'clintes'."],
  ["oracle", 'ORA-00942: table or view "TIENDA"."CLINTES" does not exist'],
  ["firebird", "Dynamic SQL Error SQL error code = -204 Table unknown CLINTES At line 1, column 15"],
];

describe("explainSqlError", () => {
  it.each(COLUMN)("%s: finds the misspelt column and what it should say", (engine, message) => {
    const insight = explainSqlError(message, engine, "SELECT id,\nnombr FROM clientes", schemaOf(engine));
    expect(insight).toMatchObject({
      kind: "unknownColumn",
      name: "nombr",
      location: { line: 2, text: "nombr FROM clientes", start: 0, end: 5 },
      fix: { replacement: "nombre", sql: "SELECT id,\nnombre FROM clientes" },
    });
  });

  it.each(TABLE)("%s: finds the misspelt table", (engine, message) => {
    const insight = explainSqlError(message, engine, "SELECT * FROM clintes", schemaOf(engine));
    expect(insight).toMatchObject({
      kind: "unknownTable",
      name: "clintes",
      fix: { replacement: "clientes", sql: "SELECT * FROM clientes" },
    });
  });

  it("looks only at the table behind the alias, and leaves other uses alone", () => {
    const sql = "SELECT p.nombr, c.nombr FROM pedidos p JOIN clientes AS c ON c.id = p.cliente_id";
    expect(explainSqlError("no such column: c.nombr", "sqlite", sql, lower)?.fix?.sql).toBe(
      "SELECT p.nombr, c.nombre FROM pedidos p JOIN clientes AS c ON c.id = p.cliente_id",
    );
    expect(explainSqlError("no such column: p.nombr", "sqlite", sql, lower)?.fix).toBeUndefined();
  });

  it("never touches strings or comments", () => {
    const sql = "SELECT 'nombr' /* nombr */, nombr FROM clientes -- nombr";
    expect(explainSqlError("no such column: nombr", "sqlite", sql, lower)?.fix?.sql).toBe(
      "SELECT 'nombr' /* nombr */, nombre FROM clientes -- nombr",
    );
  });

  it("quotes a suggested name that needs it", () => {
    const insight = explainSqlError('column "nombre" does not exist', "postgres", "SELECT Nombre FROM clientes", {
      clientes: ["Nombre"],
    });
    expect(insight?.fix?.sql).toBe('SELECT "Nombre" FROM clientes');
  });

  it("does not suggest names that are not alike", () => {
    const insight = explainSqlError("no such column: telefono", "sqlite", "SELECT telefono FROM clientes", lower);
    expect(insight?.kind).toBe("unknownColumn");
    expect(insight?.fix).toBeUndefined();
  });

  it.each<[DbEngine, string, string]>([
    ["mysql", "You have an error in your SQL syntax; check the manual that corresponds to your MariaDB server version for the right syntax to use near 'FRM clientes' at line 1", "FRM"],
    ["sqlite", 'near "FRM": syntax error', "FRM"],
    ["postgres", 'syntax error at or near "FRM"', "FRM"],
    ["sqlserver", "Incorrect syntax near 'FRM'.", "FRM"],
    ["firebird", "Token unknown - line 1, column 10 FRM", "FRM"],
  ])("%s: points at the token of a syntax error", (engine, message, name) => {
    const insight = explainSqlError(message, engine, "SELECT * FRM clientes");
    expect(insight).toMatchObject({ kind: "syntax", name, location: { line: 1, start: 9, end: 12 } });
  });

  it("suggests the keyword that was misspelt", () => {
    expect(explainSqlError('near "SELEC": syntax error', "sqlite", "SELEC * FROM t")?.fix?.sql).toBe("SELECT * FROM t");
    expect(explainSqlError('near "FROM": syntax error', "sqlite", "SELECT , FROM t")?.fix).toBeUndefined();
  });

  it("does not point anywhere when the token appears more than once", () => {
    const insight = explainSqlError('near ",": syntax error', "sqlite", "SELECT a,, b FROM t");
    expect(insight).toEqual({ kind: "syntax", name: "," });
  });

  it.each<[DbEngine, string, string, string | undefined]>([
    ["mysql", "Duplicate entry '1' for key 'PRIMARY'", "duplicate", "PRIMARY"],
    ["sqlite", "UNIQUE constraint failed: clientes.correo", "duplicate", "clientes.correo"],
    ["postgres", 'duplicate key value violates unique constraint "clientes_pkey"', "duplicate", "clientes_pkey"],
    ["sqlserver", "Violation of PRIMARY KEY constraint 'PK_c'. Cannot insert duplicate key in object 'dbo.c'.", "duplicate", "PK_c"],
    ["oracle", "ORA-00001: unique constraint (TIENDA.PK_C) violated", "duplicate", "TIENDA.PK_C"],
    ["firebird", 'violation of PRIMARY or UNIQUE KEY constraint "PK_C" on table "C"', "duplicate", "PK_C"],
    ["mysql", "Column 'nombre' cannot be null", "notNull", "nombre"],
    ["sqlite", "NOT NULL constraint failed: clientes.nombre", "notNull", "nombre"],
    ["postgres", 'null value in column "nombre" of relation "clientes" violates not-null constraint', "notNull", "nombre"],
    ["sqlserver", "Cannot insert the value NULL into column 'nombre', table 'x.dbo.c'; column does not allow nulls.", "notNull", "nombre"],
    ["oracle", 'ORA-01400: cannot insert NULL into ("T"."CLIENTES"."NOMBRE")', "notNull", "NOMBRE"],
    ["firebird", 'validation error for column "CLIENTES"."NOMBRE", value "*** null ***"', "notNull", "NOMBRE"],
    ["mysql", "Column 'id' in SELECT is ambiguous", "ambiguousColumn", "id"],
    ["sqlite", "ambiguous column name: id", "ambiguousColumn", "id"],
    ["postgres", 'column reference "id" is ambiguous', "ambiguousColumn", "id"],
    ["sqlserver", "Ambiguous column name 'id'.", "ambiguousColumn", "id"],
    ["oracle", "ORA-00918: ID: column ambiguously specified - appears in  and", "ambiguousColumn", "ID"],
    ["oracle", "ORA-00918: column ambiguously defined", "ambiguousColumn", undefined],
    ["firebird", "Dynamic SQL Error SQL error code = -204 Ambiguous field name between table PEDIDOS and table CLIENTES ID", "ambiguousColumn", "ID"],
    ["mysql", "check the manual that corresponds to your MariaDB server version for the right syntax to use near '' at line 1", "incomplete", undefined],
    ["firebird", "SQL error code = -104 Unexpected end of command - line 1, column 11", "incomplete", undefined],
    ["oracle", "ORA-00936: missing expression", "syntax", undefined],
    ["sqlserver", 'The INSERT statement conflicted with the FOREIGN KEY constraint "fk".', "parentMissing", undefined],
    ["oracle", "ORA-02292: integrity constraint (T.FK) violated - child record found", "childExists", undefined],
    ["mysql", "Cannot delete or update a parent row: a foreign key constraint fails (`t`.`pedidos`)", "childExists", undefined],
    ["firebird", 'violation of FOREIGN KEY constraint "FK" on table "P" Foreign key references are present for the record', "childExists", undefined],
    ["postgres", 'insert or update on table "pedidos" violates foreign key constraint "fk"', "parentMissing", undefined],
    ["postgres", 'update or delete on table "clientes" violates foreign key constraint "fk" on table "pedidos"', "childExists", undefined],
    ["sqlserver", "The DELETE statement conflicted with the REFERENCE constraint \"fk\".", "childExists", undefined],
    ["oracle", "ORA-02291: integrity constraint (T.FK) violated - parent key not found", "parentMissing", undefined],
    ["firebird", 'violation of FOREIGN KEY constraint "FK" on table "P" Foreign key reference target does not exist', "parentMissing", undefined],
    ["sqlite", "FOREIGN KEY constraint failed", "foreignKey", undefined],
    ["postgres", "permission denied for table clientes", "permission", undefined],
    ["postgres", "syntax error at end of input", "incomplete", undefined],
  ])("%s: recognises «%s»", (engine, message, kind, name) => {
    const insight = explainSqlError(message, engine, "SELECT 1");
    expect(insight?.kind).toBe(kind);
    expect(insight?.name).toBe(name);
  });

  it("stays quiet about errors it does not know", () => {
    expect(explainSqlError("Procedure unknown OFFICES", "firebird")).toBeNull();
    expect(explainSqlError("ORA-00904: whatever", "postgres")).toBeNull();
  });
});

describe("closestName", () => {
  it("accepts small typos, swapped letters included", () => {
    expect(editDistance("nmobre", "nombre")).toBe(1);
    expect(closestName("coreo", ["correo", "color"])).toBe("correo");
    expect(closestName("id", ["nombre", "total"])).toBeUndefined();
  });
});
