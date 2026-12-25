import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AnalysisSource } from "../../types/localAnalysis";

const service = vi.hoisted(() => ({
  pickAnalysisFiles: vi.fn(),
  addAnalysisFiles: vi.fn(),
  localAnalysisState: vi.fn(),
  queryAnalysis: vi.fn(),
  importToAnalysis: vi.fn(),
  canReadAnalysisFile: vi.fn(),
  refreshAnalysisFile: vi.fn(),
  refreshAnalysisSource: vi.fn(),
}));
vi.mock("../../services/tauriDb", () => ({ dbService: service }));

import { LOCAL_ANALYSIS_TAB_ID, previewSql, showLocalAnalysis, unsavedTables, useLocalAnalysisStore } from "../localAnalysisStore";
import { useUIStore } from "../uiStore";

const source = (name: string, live: boolean, kind: "file" | "table"): AnalysisSource => ({
  name,
  live,
  columns: [{ name: "id", data_type: "BIGINT" }],
  origin: {
    kind, takenAt: 1, rows: null, file: kind === "file" ? "/x/a.csv" : null, asText: false, connection: null,
    connectionKey: null, engine: null, database: null, table: null, query: null, columns: [], filter: null, zeroDates: [],
  },
});
const file = source("ventas", true, "file");
const table = source("clientes", false, "table");
const result = { columns: ["id"], rows: [[1]], affected_rows: 1, execution_time_ms: 1, message: "" };

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  useLocalAnalysisStore.setState({ path: null, sources: [], sql: "", task: null, result: null, error: null, bring: null });
  useUIStore.setState({ tabs: [], activeTabId: null, recentlyClosedTabs: [] });
  service.queryAnalysis.mockResolvedValue(result);
  service.localAnalysisState.mockResolvedValue({ path: null, sources: [file] });
});

describe("local analysis store", () => {
  it("shows the first rows of a file just opened, without replacing the user's SQL", async () => {
    service.pickAnalysisFiles.mockResolvedValue(["/x/ventas.csv"]);
    service.addAnalysisFiles.mockResolvedValue({ path: null, sources: [file] });
    await useLocalAnalysisStore.getState().addFiles();
    expect(useLocalAnalysisStore.getState().sql).toBe(previewSql("ventas"));
    expect(useLocalAnalysisStore.getState().result).toEqual(result);

    useLocalAnalysisStore.setState({ sources: [], sql: "SELECT 1" });
    await useLocalAnalysisStore.getState().addFiles();
    expect(useLocalAnalysisStore.getState().sql).toBe("SELECT 1");
    expect(service.queryAnalysis).toHaveBeenLastCalledWith(previewSql("ventas"));
  });

  it("does nothing when no file is chosen", async () => {
    service.pickAnalysisFiles.mockResolvedValue([]);
    await useLocalAnalysisStore.getState().addFiles();
    expect(service.addAnalysisFiles).not.toHaveBeenCalled();
    expect(useLocalAnalysisStore.getState().task).toBeNull();
  });

  it("opens the tab with the rows brought, and keeps the dialog open when it fails", async () => {
    useLocalAnalysisStore.getState().openBring({ table: "clientes" });
    service.importToAnalysis.mockRejectedValueOnce("denied");
    expect(await useLocalAnalysisStore.getState().importRows({ name: "clientes", database: "shop" })).toBe(false);
    expect(useLocalAnalysisStore.getState()).toMatchObject({ error: "denied", bring: { table: "clientes" }, task: null });
    expect(useUIStore.getState().tabs).toHaveLength(0);

    service.importToAnalysis.mockResolvedValueOnce({ name: "clientes", state: { path: null, sources: [table] } });
    expect(await useLocalAnalysisStore.getState().importRows({ name: "clientes", database: "shop" })).toBe(true);
    expect(useLocalAnalysisStore.getState().bring).toBeNull();
    expect(useUIStore.getState().activeTabId).toBe(LOCAL_ANALYSIS_TAB_ID);
  });

  it("asks for the file again when it can no longer be read", async () => {
    service.canReadAnalysisFile.mockResolvedValue(false);
    service.pickAnalysisFiles.mockResolvedValue(["/y/a.csv"]);
    service.refreshAnalysisFile.mockResolvedValue({ path: null, sources: [file] });
    await useLocalAnalysisStore.getState().refresh(file);
    expect(service.refreshAnalysisFile).toHaveBeenCalledWith("ventas", "/y/a.csv");
  });

  it("counts only the copied tables of an analysis that was not saved", () => {
    expect(unsavedTables({ path: null, sources: [file, table] })).toBe(1);
    expect(unsavedTables({ path: "/x/a.duckdb", sources: [table] })).toBe(0);
  });

  it("quotes the names that need it", () => {
    expect(previewSql("ventas_2026")).toContain("FROM ventas_2026\n");
    expect(previewSql('Año "1"')).toContain('FROM "Año ""1"""\n');
  });

  it("keeps a single tab, which survives changing connection", () => {
    showLocalAnalysis();
    showLocalAnalysis();
    useUIStore.getState().duplicateTab(LOCAL_ANALYSIS_TAB_ID);
    useUIStore.getState().openTab({ id: "q", title: "q", type: "query", database: "shop" });
    expect(useUIStore.getState().tabs).toHaveLength(2);
    useUIStore.getState().resetTabs();
    expect(useUIStore.getState().tabs.map((tab) => tab.id)).toEqual([LOCAL_ANALYSIS_TAB_ID]);
    expect(useUIStore.getState().activeTabId).toBeNull();
  });
});
