import { beforeEach, describe, expect, it } from "vitest";
import { useStagedChangesStore } from "../stagedChangesStore";
import { SQL_LITERALS } from "../../services/sqlLiterals";
import { wholeRowKey } from "../../utils/rowKeys";

const state = () => useStagedChangesStore.getState();

describe("staged changes regression", () => {
  beforeEach(() => {
    state().clearTableChanges("test_db", "users");
    state().clearTableChanges("other_db", "users");
  });

  const update = (stagedValue: unknown, originalValue: unknown = "Ana") => ({
    database: "test_db",
    table: "users",
    rowIndex: 0,
    colIndex: 1,
    columnName: "name",
    originalValue,
    stagedValue,
    primaryKeys: [{ column: "id", value: 7 }],
  });

  it("stages a cell update and replaces a previous update for the same cell", () => {
    state().stageCellUpdate(update("Bea"));
    state().stageCellUpdate(update("Carla"));

    const changes = state().getTableChanges("test_db", "users");
    expect(changes).toHaveLength(1);
    expect(changes[0]).toMatchObject({ type: "cell_update", stagedValue: "Carla" });
    expect(state().hasPendingChanges("test_db", "users")).toBe(true);
  });

  it("removes a staged update when the original value is restored", () => {
    state().stageCellUpdate(update("Bea"));
    state().stageCellUpdate(update("Ana"));

    expect(state().getTableChanges("test_db", "users")).toEqual([]);
    expect(state().hasPendingChanges("test_db", "users")).toBe(false);
  });

  it("keeps staged changes isolated by database and table", () => {
    state().stageCellUpdate(update("Bea"));
    state().stageCellUpdate({ ...update("Luis"), database: "other_db" });

    expect(state().getTableChanges("test_db", "users")).toHaveLength(1);
    expect(state().getTableChanges("other_db", "users")).toHaveLength(1);
    expect(state().getTableChanges("test_db", "orders")).toEqual([]);
  });

  it("replaces row updates with a row deletion and generates keyed SQL", () => {
    state().stageCellUpdate(update("Bea"));
    state().stageRowDelete({
      database: "test_db",
      table: "users",
      rowIndex: 0,
      originalRow: [7, "Ana"],
      primaryKeys: [{ column: "id", value: 7 }],
    });

    const changes = state().getTableChanges("test_db", "users");
    expect(changes).toHaveLength(1);
    expect(changes[0].type).toBe("row_delete");
    const sql = state().generateSqlForTable("test_db", "users");
    expect(sql).toHaveLength(1);
    expect(sql[0]).toContain("DELETE FROM");
    expect(sql[0]).toContain("id");
    expect(sql[0]).toContain("7");
  });

  it("generates update and insert statements and clears pending changes", () => {
    state().stageCellUpdate(update("Bea"));
    state().stageRowInsert({
      tempId: "new-1",
      database: "test_db",
      table: "users",
      values: { name: "Cris", active: true },
    });

    const sql = state().generateSqlForTable("test_db", "users");
    expect(sql).toHaveLength(2);
    expect(sql[0]).toContain("UPDATE");
    expect(sql[1]).toContain("INSERT INTO");
    expect(state().hasPendingChanges("test_db", "users")).toBe(true);

    state().clearTableChanges("test_db", "users");
    expect(state().getTableChanges("test_db", "users")).toEqual([]);
    expect(state().hasPendingChanges("test_db", "users")).toBe(false);
  });

  it("preserves original primaryKeys and originalValue across repeated edits and deletes", () => {
    state().stageCellUpdate({
      database: "test_db",
      table: "users",
      rowIndex: 0,
      rowKey: "pk:[1]",
      colIndex: 0,
      columnName: "id",
      originalValue: 1,
      stagedValue: 2,
      primaryKeys: [{ column: "id", value: 1 }],
    });
    // Even if a second edit arrives with mutated PK/originalValue, original identity wins.
    state().stageCellUpdate({
      database: "test_db",
      table: "users",
      rowIndex: 0,
      rowKey: "pk:[1]",
      colIndex: 0,
      columnName: "id",
      originalValue: 2,
      stagedValue: 3,
      primaryKeys: [{ column: "id", value: 2 }],
    });
    const updateSql = state().generateSqlForTable("test_db", "users");
    expect(updateSql[0]).toContain("SET `id` = 3");
    expect(updateSql[0]).toContain("WHERE `id` = 1");

    // Reverting to original value (1) unstages the change.
    state().stageCellUpdate({
      database: "test_db",
      table: "users",
      rowIndex: 0,
      rowKey: "pk:[1]",
      colIndex: 0,
      columnName: "id",
      originalValue: 3,
      stagedValue: 1,
      primaryKeys: [{ column: "id", value: 3 }],
    });
    expect(state().getTableChanges("test_db", "users")).toEqual([]);
  });

  it("clears all tables with clearAll and refuses UPDATE/DELETE without primaryKeys", () => {
    state().stageCellUpdate(update("Bea"));
    state().clearAll();
    expect(state().changesByTable).toEqual({});

    state().stageRowDelete({
      database: "test_db",
      table: "users",
      rowIndex: 0,
      originalRow: [7, "Ana"],
      primaryKeys: [],
    });
    expect(() => state().generateSqlForTable("test_db", "users")).toThrow(/WHERE/);
  });

  it("compares Oracle LOBs of a whole-row key and leaves out types without =", () => {
    state().clearAll();
    state().stageCellUpdate({
      database: "PYRO",
      table: "T",
      rowIndex: 0,
      rowKey: "idx:0",
      colIndex: 0,
      columnName: "NAME",
      originalValue: "a",
      stagedValue: "b",
      primaryKeys: wholeRowKey(["NAME", "NOTES", "DATA"], ["a", "nota", "CAFE"], ["VARCHAR2", "CLOB", "BLOB"]),
    });
    const [sql] = state().generateSqlForTable("PYRO", "T", SQL_LITERALS.oracle);
    expect(sql).toBe(
      `UPDATE "PYRO"."T" SET "NAME" = 'b' WHERE "NAME" = 'a' AND DBMS_LOB.COMPARE("NOTES", TO_CLOB('nota')) = 0 AND ROWNUM = 1;`,
    );
  });

  it("batches multi-row single-PK deletes into IN (...) chunks of 500", () => {
    state().clearAll();
    const deletes = Array.from({ length: 2050 }, (_, i) => ({
      database: "test_db",
      table: "users",
      rowIndex: i,
      rowKey: `pk:[${i + 1}]`,
      originalRow: [i + 1, `u${i + 1}`],
      primaryKeys: [{ column: "id", value: i + 1 }],
      hasPrimaryKey: true,
    }));
    state().stageBatchRowDeletes(deletes);

    const sql = state().generateSqlForTable("test_db", "users");
    expect(sql).toHaveLength(5);
    expect(sql[0]).toMatch(/^DELETE FROM `test_db`\.`users` WHERE `id` IN \(1, 2, .*, 500\);$/);
    expect(sql[4]).toMatch(/^DELETE FROM `test_db`\.`users` WHERE `id` IN \(2001, .*, 2050\);$/);
  });

  it("batches composite-PK deletes using tuple IN syntax per engine", () => {
    state().clearAll();
    state().stageBatchRowDeletes([
      {
        database: "test_db",
        table: "memberships",
        rowIndex: 0,
        rowKey: "pk:[1,10]",
        originalRow: [1, 10],
        primaryKeys: [
          { column: "org_id", value: 1 },
          { column: "user_id", value: 10 },
        ],
        hasPrimaryKey: true,
      },
      {
        database: "test_db",
        table: "memberships",
        rowIndex: 1,
        rowKey: "pk:[1,20]",
        originalRow: [1, 20],
        primaryKeys: [
          { column: "org_id", value: 1 },
          { column: "user_id", value: 20 },
        ],
        hasPrimaryKey: true,
      },
    ]);

    expect(state().generateSqlForTable("test_db", "memberships", SQL_LITERALS.mysql)).toEqual([
      "DELETE FROM `test_db`.`memberships` WHERE (`org_id`, `user_id`) IN ((1, 10), (1, 20));",
    ]);
    expect(state().generateSqlForTable("main", "memberships", SQL_LITERALS.sqlite)).toEqual([]);
    expect(state().generateSqlForTable("test_db", "memberships", SQL_LITERALS.sqlite)).toEqual([
      `DELETE FROM "test_db"."memberships" WHERE ("org_id", "user_id") IN (VALUES (1, 10), (1, 20));`,
    ]);
  });

  it("keeps per-row LIMIT 1 deletes when table has no primary key", () => {
    state().clearAll();
    state().stageBatchRowDeletes([
      {
        database: "test_db",
        table: "logs",
        rowIndex: 0,
        originalRow: [1],
        primaryKeys: [{ column: "code", value: 1 }],
        hasPrimaryKey: false,
      },
      {
        database: "test_db",
        table: "logs",
        rowIndex: 1,
        originalRow: [2],
        primaryKeys: [{ column: "code", value: 2 }],
        hasPrimaryKey: false,
      },
    ]);

    expect(state().generateSqlForTable("test_db", "logs", SQL_LITERALS.mysql)).toEqual([
      "DELETE FROM `test_db`.`logs` WHERE `code` = 1 LIMIT 1;",
      "DELETE FROM `test_db`.`logs` WHERE `code` = 2 LIMIT 1;",
    ]);
  });
});
