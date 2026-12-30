import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useConnectionStore } from "../../stores/connectionStore";
import { useSchemaStore } from "../../stores/schemaStore";
import { useUIStore } from "../../stores/uiStore";
import type { ConnectionInfo } from "../../types/database";
import { openBrowserQueries, startBrowserQueries } from "../browserQueries";
import { endSession, restoreSession } from "../sessionRestore";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

const config = { engine: "mysql", host: "db", port: 3306, user: "ana" } as ConnectionInfo;
const SQL = "DELETE FROM alumnos -- prueba\nWHERE id = 7;";
let arrive: () => void;

/** The browser sends `queries` and the window is told. */
async function send(...queries: string[]) {
  vi.mocked(invoke).mockResolvedValueOnce(queries);
  arrive();
  await vi.waitFor(() => expect(vi.mocked(invoke).mock.results.slice(-1)[0]?.type).toBe("return"));
  await Promise.resolve();
}

function connectAndRestore() {
  useConnectionStore.setState({ connectionStatus: { is_connected: true, config } });
  restoreSession(config);
  openBrowserQueries();
}

describe("queries sent from the browser", () => {
  let stop: () => void;

  beforeEach(async () => {
    localStorage.clear();
    vi.mocked(invoke).mockReset().mockResolvedValue([]);
    vi.mocked(listen).mockImplementation(async (_event, handler) => {
      arrive = () => (handler as () => void)();
      return () => {};
    });
    useUIStore.setState({ tabs: [], activeTabId: null, activeDialog: null });
    useConnectionStore.setState({ connectionStatus: { is_connected: false }, isConnecting: false });
    useSchemaStore.setState({ selectedDatabase: "escuela" });
    stop = startBrowserQueries();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));
  });

  afterEach(() => {
    stop();
    endSession();
  });

  it("opens each one in its own tab, unchanged and without running it", async () => {
    connectAndRestore();
    await send(SQL, "SELECT 2");
    const { tabs, activeDialog } = useUIStore.getState();
    expect(tabs.map((tab) => tab.queryContent)).toEqual([SQL, "SELECT 2"]);
    expect(tabs[0]).toMatchObject({ type: "query", database: "escuela", title: "Consulta del navegador" });
    expect(tabs.some((tab) => tab.autoRun)).toBe(false);
    expect(activeDialog).toBeNull();
  });

  it("waits for a connection and says so, then opens it once", async () => {
    await send(SQL);
    expect(useUIStore.getState().tabs).toEqual([]);
    expect(useUIStore.getState().activeDialog?.title).toBe("Llegó una consulta del navegador");
    connectAndRestore();
    openBrowserQueries();
    expect(useUIStore.getState().tabs.map((tab) => tab.queryContent)).toEqual([SQL]);
  });

  it("does not interrupt while connecting", async () => {
    useConnectionStore.setState({ isConnecting: true });
    await send(SQL);
    expect(useUIStore.getState().activeDialog).toBeNull();
    connectAndRestore();
    expect(useUIStore.getState().tabs).toHaveLength(1);
  });
});
