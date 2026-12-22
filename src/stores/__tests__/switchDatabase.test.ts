import { beforeEach, describe, expect, it, vi } from "vitest";

const switchMock = vi.fn();

vi.mock("../../services/tauriDb", () => ({
  dbService: { switchPostgresDatabase: (...args: unknown[]) => switchMock(...args) },
}));

import { useConnectionStore } from "../connectionStore";
import { defaultServerDatabase, type ConnectionConfig, type DbEngine } from "../../types/database";

const connectTo = (engine: DbEngine) =>
  useConnectionStore.getState().setConnectionStatus({
    is_connected: true,
    config: { engine, host: "127.0.0.1", port: 1, user: "u" } as ConnectionConfig,
  });

describe("switching the session database", () => {
  beforeEach(() => {
    switchMock.mockReset();
    switchMock.mockResolvedValue({ version: "x", ping_ms: 1 });
  });

  it.each(["postgres", "sqlserver"] as const)("works on %s", async (engine) => {
    connectTo(engine);
    await useConnectionStore.getState().switchPostgresDatabase("sales");
    expect(switchMock).toHaveBeenCalledWith("sales");
    expect(useConnectionStore.getState().connectionStatus.config?.database).toBe("sales");
  });

  it("is refused on engines without it", async () => {
    connectTo("mysql");
    await expect(useConnectionStore.getState().switchPostgresDatabase("sales")).rejects.toThrow();
    expect(switchMock).not.toHaveBeenCalled();
  });

  it("names the server's own default database", () => {
    expect(defaultServerDatabase("sqlserver")).toBe("master");
    expect(defaultServerDatabase("postgres")).toBe("postgres");
  });
});
