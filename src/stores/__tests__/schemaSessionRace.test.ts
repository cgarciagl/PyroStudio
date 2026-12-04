import { describe, it, expect, vi, beforeEach } from "vitest";

let resolveTables: (v: any[]) => void = () => {};
vi.mock("../../services/tauriDb", () => ({
  dbService: {
    listTables: vi.fn(() => new Promise((r) => (resolveTables = r))),
    listRoutines: vi.fn(async () => []),
    listTriggers: vi.fn(async () => []),
    listSequences: vi.fn(async () => []),
    listEvents: vi.fn(async () => []),
    getDatabaseCompletionSchema: vi.fn(async () => ({})),
  },
}));

import { useSchemaStore } from "../schemaStore";
import { bumpSchemaSession } from "../schemaSession";
import { dbService } from "../../services/tauriDb";
import { explainCache } from "../../services/explainCache";

describe("schemaStore session race (#31) and explain cache reset (#30)", () => {
  beforeEach(() => {
    useSchemaStore.getState().clearSchema();
    vi.mocked(dbService.listTables).mockClear();
  });

  it("discards a slow load that finishes after clearSchema", async () => {
    const p = useSchemaStore.getState().loadSchemaObjects("db");
    await Promise.resolve();
    useSchemaStore.getState().clearSchema();
    resolveTables([{ name: "old_server_table" }]);
    await p;
    expect(useSchemaStore.getState().tables["db"]).toBeUndefined();
  });

  it("a load in flight during connect() does not block the new session's load", async () => {
    const stale = useSchemaStore.getState().loadSchemaObjects("db");
    await Promise.resolve();
    const resolveStale = resolveTables;
    bumpSchemaSession(); // connect() / transport switch without clearSchema()

    const fresh = useSchemaStore.getState().loadSchemaObjects("db");
    expect(fresh).not.toBe(stale);
    await Promise.resolve();
    resolveTables([{ name: "new_server_table" }]);
    await fresh;
    resolveStale([{ name: "old_server_table" }]);
    await stale;

    const state = useSchemaStore.getState();
    expect(state.tables["db"]).toEqual([{ name: "new_server_table" }]);
    expect(state.isLoadingTables["db"]).toBe(false);
    expect(vi.mocked(dbService.listTables)).toHaveBeenCalledTimes(2);
  });

  it("clearSchema empties the explain cache", () => {
    explainCache.set("select 1", "db", {} as any);
    expect(explainCache.size()).toBe(1);
    useSchemaStore.getState().clearSchema();
    expect(explainCache.size()).toBe(0);
  });
});
