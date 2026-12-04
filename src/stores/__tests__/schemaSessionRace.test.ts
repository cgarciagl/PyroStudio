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
import { explainCache } from "../../services/explainCache";

describe("schemaStore session race (#31) and explain cache reset (#30)", () => {
  beforeEach(() => useSchemaStore.getState().clearSchema());

  it("discards a slow load that finishes after clearSchema", async () => {
    const p = useSchemaStore.getState().loadSchemaObjects("db");
    await Promise.resolve();
    useSchemaStore.getState().clearSchema();
    resolveTables([{ name: "old_server_table" }]);
    await p;
    expect(useSchemaStore.getState().tables["db"]).toBeUndefined();
  });

  it("clearSchema empties the explain cache", () => {
    explainCache.set("select 1", "db", {} as any);
    expect(explainCache.size()).toBe(1);
    useSchemaStore.getState().clearSchema();
    expect(explainCache.size()).toBe(0);
  });
});
