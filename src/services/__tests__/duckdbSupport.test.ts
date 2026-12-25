import { beforeEach, describe, expect, it, vi } from "vitest";
import { dbService } from "../tauriDb";
import { DUCKDB_DDL, parseDuckDbType } from "../ddl/duckdbDdl";
import { PRIMARY_KEY_PRESETS, defaultLengthFor } from "../ddl/columnPresets";
import { formatSql } from "../sqlFormat";
import { SQL_LITERALS } from "../sqlLiterals";
import { DEFAULT_SQL_FORMAT } from "../../stores/preferenceStore";
import { createDatabaseSql, dropDatabaseSql } from "../../utils/databaseDdl";
import { sequenceNextValueSql } from "../../utils/sequenceSql";
import { buildExplainTree } from "../../utils/explainTreeParser";
import type { DesignedSchema } from "../../types/database";
import type { ColumnSpec } from "../ddl/types";

const column = (over: Partial<ColumnSpec>): ColumnSpec => ({
  name: "id",
  dataType: "BIGINT",
  length: "",
  nullable: false,
  ...over,
});

const schema: DesignedSchema = {
  tables: [
    {
      name: "clientes",
      columns: [
        {
          name: "id",
          column_type: "BIGINT",
          nullable: false,
          primary_key: true,
          auto_increment: true,
          default_value: null,
          comment: "",
        },
        {
          name: "nombre",
          column_type: "VARCHAR",
          nullable: true,
          primary_key: false,
          auto_increment: false,
          default_value: null,
          comment: "Nombre completo",
        },
      ],
      foreign_keys: [],
    },
  ],
};

const migration = {
  up: [{ sql: "ALTER TABLE x", kind: "alter" }],
  down: [],
  up_sql: "ALTER TABLE x;",
  down_sql: "",
  warnings: [],
  has_changes: true,
};

describe("DuckDB literals and statements", () => {
  it("quotes names and texts, and changes a single row without LIMIT", () => {
    const rules = SQL_LITERALS.duckdb;
    expect(rules.quoteIdentifier('a"b')).toBe('"a""b"');
    expect(rules.stringLiteral("C:\\x'y")).toBe("'C:\\x''y'");
    expect(rules.booleanLiteral?.(true)).toBe("TRUE");
    expect(rules.singleRowStatement?.("DELETE FROM t", "t", " WHERE a = 1")).toBe(
      "DELETE FROM t WHERE a = 1 AND rowid = (SELECT rowid FROM t WHERE a = 1 LIMIT 1)",
    );
  });

  it("creates and drops schemas, and reads sequences", () => {
    expect(createDatabaseSql("duckdb", "ventas")).toBe('CREATE SCHEMA "ventas";');
    expect(dropDatabaseSql("duckdb", "ventas")).toBe('DROP SCHEMA "ventas" CASCADE;');
    expect(sequenceNextValueSql("duckdb", "main", "folio")).toBe(`SELECT nextval('"main"."folio"') AS next_val;`);
  });

  it("formats its own syntax", () => {
    const sql = formatSql("from ventas select * exclude (id) qualify row_number() over () = 1", DEFAULT_SQL_FORMAT, "duckdb");
    expect(sql).toMatch(/EXCLUDE/i);
    expect(sql).toMatch(/QUALIFY/i);
  });
});

describe("DuckDB DDL", () => {
  it("creates tables with a sequence behind auto-numbered columns", () => {
    const sql = DUCKDB_DDL.createTable({
      database: "main",
      table: "clientes",
      comment: "Clientes",
      columns: [
        column({ primaryKey: true, autoIncrement: true }),
        column({ name: "correo", dataType: "VARCHAR", length: "50", nullable: true, unique: true }),
        column({ name: "saldo", dataType: "DECIMAL", length: "10,2", defaultValue: "0", comment: "Saldo" }),
      ],
    });
    expect(sql).toBe(
      [
        'CREATE SEQUENCE IF NOT EXISTS "main"."clientes_id_seq";',
        'CREATE TABLE "main"."clientes" (',
        `  "id" BIGINT DEFAULT nextval('"main"."clientes_id_seq"') NOT NULL,`,
        '  "correo" VARCHAR,',
        '  "saldo" DECIMAL(10,2) DEFAULT 0 NOT NULL,',
        '  PRIMARY KEY ("id"),',
        '  UNIQUE ("correo")',
        ");",
        `COMMENT ON TABLE "main"."clientes" IS 'Clientes';`,
        `COMMENT ON COLUMN "main"."clientes"."saldo" IS 'Saldo';`,
      ].join("\n"),
    );
  });

  it("reads the types of the catalog", () => {
    expect(parseDuckDbType("DECIMAL(10,2)")).toEqual({ base: "DECIMAL", length: "10,2" });
    expect(parseDuckDbType("TIMESTAMP WITH TIME ZONE")).toEqual({ base: "TIMESTAMPTZ", length: "" });
    expect(parseDuckDbType("STRUCT(calle VARCHAR, cp INTEGER)[]")).toEqual({
      base: "STRUCT(calle VARCHAR, cp INTEGER)[]",
      length: "",
    });
  });

  it("offers a UUID key and no text length", () => {
    const uuid = PRIMARY_KEY_PRESETS.find((p) => p.id === "uuid")!.createColumn("duckdb");
    expect(uuid).toMatchObject({ dataType: "UUID", defaultValue: "gen_random_uuid()" });
    expect(defaultLengthFor("VARCHAR", "duckdb")).toBe("");
    expect(defaultLengthFor("DECIMAL", "duckdb")).toBe("10,2");
  });
});

describe("DuckDB column changes", () => {
  let apply: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.spyOn(dbService, "getDesignSchema").mockResolvedValue(schema);
    vi.spyOn(dbService, "generateSchemaMigration").mockResolvedValue(migration as never);
    apply = vi.spyOn(dbService, "applySchemaMigration").mockResolvedValue(undefined as never);
  });

  it("goes through the designer and keeps the key", async () => {
    await DUCKDB_DDL.applyColumnChange(
      { database: "main", table: "clientes", column: "id", definition: column({ name: "clave", nullable: true }) },
      [],
    );
    const desired = apply.mock.calls[0][1] as DesignedSchema;
    expect(desired.tables[0].columns[0]).toMatchObject({
      name: "clave",
      original_name: "id",
      primary_key: true,
      nullable: false,
      auto_increment: false,
    });
    expect(desired.tables[0].columns[1].name).toBe("nombre");
  });

  it("adds a unique column and then its index", async () => {
    const createIndex = vi.spyOn(dbService, "createIndex").mockResolvedValue();
    await DUCKDB_DDL.applyAddColumn!({
      database: "main",
      table: "clientes",
      column: column({ name: "rfc", dataType: "VARCHAR", nullable: true, unique: true }),
    });
    const desired = apply.mock.calls[0][1] as DesignedSchema;
    expect(desired.tables[0].columns.map((c) => c.name)).toEqual(["id", "nombre", "rfc"]);
    expect(createIndex).toHaveBeenCalledWith(
      expect.objectContaining({ index_name: "clientes_rfc_key", index_type: "UNIQUE", columns: ["rfc"] }),
    );
  });
});

describe("DuckDB plans", () => {
  it("builds the tree from the nested operators", () => {
    const base = { possible_keys: [], ref_columns: [], flags: [], children: [] };
    const tree = buildExplainTree({
      jsonPlan: [{ name: "HASH_JOIN", children: [], extra_info: {} }],
      visualNodes: [
        {
          ...base,
          id: 1,
          select_type: "HASH_JOIN",
          table_name: "HASH_JOIN",
          access_type: "HASH_JOIN",
          estimated_rows: 10,
          children: [
            {
              ...base,
              id: 2,
              select_type: "SEQ_SCAN",
              table_name: "ventas",
              access_type: "Sequential Scan",
              estimated_rows: 100,
              attached_condition: "total>5",
            },
          ],
        },
      ],
    });
    expect(tree).toMatchObject({ name: "HASH_JOIN", operationType: "nested_loop", rowsExamined: 10 });
    expect(tree.tableName).toBeUndefined();
    expect(tree.children[0]).toMatchObject({
      tableName: "ventas",
      operationType: "table",
      accessType: "Sequential Scan",
      condition: "total>5",
    });
  });
});
