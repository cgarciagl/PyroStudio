import { describe, it, expect, beforeEach, vi } from "vitest";

const connectMock = vi.fn();
const disconnectMock = vi.fn();
const getCapabilitiesMock = vi.fn(async () => ({}));

vi.mock("../../services/tauriDb", () => ({
  dbService: {
    connect: (...args: unknown[]) => connectMock(...args),
    disconnect: (...args: unknown[]) => disconnectMock(...args),
    getServerCapabilities: () => getCapabilitiesMock(),
    testConnection: vi.fn(),
    getConnectionStatus: vi.fn(),
  },
}));

import { useConnectionStore } from "../connectionStore";
import { useStagedChangesStore } from "../stagedChangesStore";
import type { ConnectionConfig } from "../../types/database";

const sampleConfig: ConnectionConfig = {
  engine: "mysql",
  host: "127.0.0.1",
  port: 3306,
  user: "root",
  environment: "production",
};

describe("connectionStore staged changes isolation", () => {
  beforeEach(() => {
    connectMock.mockReset();
    disconnectMock.mockReset();
    useStagedChangesStore.getState().clearAll();
    useStagedChangesStore.getState().stageCellUpdate({
      database: "app_db",
      table: "users",
      rowIndex: 0,
      rowKey: "pk:[1]",
      colIndex: 1,
      columnName: "name",
      originalValue: "Ana",
      stagedValue: "Bea",
      primaryKeys: [{ column: "id", value: 1 }],
    });
  });

  it("preserves staged changes when connect() fails", async () => {
    connectMock.mockRejectedValue(new Error("Access denied"));
    await expect(useConnectionStore.getState().connect(sampleConfig)).rejects.toThrow(
      "Access denied",
    );
    expect(useStagedChangesStore.getState().hasPendingChanges("app_db", "users")).toBe(true);
  });

  it("clears staged changes when connect() succeeds so Staging edits never leak to Production", async () => {
    connectMock.mockResolvedValue({ version: "8.0.36" });
    await useConnectionStore.getState().connect(sampleConfig);
    expect(useStagedChangesStore.getState().hasPendingChanges("app_db", "users")).toBe(false);
    expect(useStagedChangesStore.getState().changesByTable).toEqual({});
  });

  it("clears staged changes on disconnect()", async () => {
    disconnectMock.mockResolvedValue(undefined);
    await useConnectionStore.getState().disconnect();
    expect(useStagedChangesStore.getState().hasPendingChanges("app_db", "users")).toBe(false);
  });
});
