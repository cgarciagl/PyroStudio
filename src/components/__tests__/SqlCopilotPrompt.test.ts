import { describe, it, expect, beforeEach } from "vitest";
import { buildGenerationPrompt } from "../SqlCopilotDrawer";
import {
  PROMPT_HISTORY_KEY,
  PROMPT_HISTORY_MAX,
  buildCreateViewDdl,
  buildSelectViewSql,
  clearToolCache,
  computeSqlDiff,
  filterPromptHistory,
  formatDuration,
  getCachedToolResult,
  getTabCopilotToolResult,
  loadPromptHistory,
  savePromptHistory,
  setCachedToolResult,
  setTabCopilotToolResult,
  togglePinPromptHistory,
  upsertPromptHistory,
  type PromptHistoryEntry,
} from "../copilotHistory";

describe("buildGenerationPrompt", () => {
  it("sends the request alone when there is no base SQL", () => {
    expect(buildGenerationPrompt("  ventas por mes  ")).toBe("ventas por mes");
    expect(buildGenerationPrompt("ventas por mes", "   ")).toBe("ventas por mes");
  });

  it("attaches the SQL to refine as the starting point", () => {
    const prompt = buildGenerationPrompt("ordena por total", "SELECT * FROM ventas;");
    expect(prompt.startsWith("ordena por total")).toBe(true);
    expect(prompt).toContain("punto de partida");
    expect(prompt.endsWith("SELECT * FROM ventas;")).toBe(true);
  });

  it("includes focused tables when provided", () => {
    const prompt = buildGenerationPrompt("total por cliente", undefined, ["clientes", "facturas"]);
    expect(prompt).toContain("clientes, facturas");
  });
});

describe("copilotHistory", () => {
  const makeStorage = (initial: Record<string, string> = {}) => {
    const map = new Map(Object.entries(initial));
    return {
      getItem: (k: string) => map.get(k) ?? null,
      setItem: (k: string, v: string) => {
        map.set(k, v);
      },
    };
  };

  beforeEach(() => {
    clearToolCache();
  });

  it("migrates legacy string[] prompt history without losing items", () => {
    const storage = makeStorage({
      [PROMPT_HISTORY_KEY]: JSON.stringify(["top 10 clientes", "ventas por mes"]),
    });
    const loaded = loadPromptHistory(storage);
    expect(loaded).toHaveLength(2);
    expect(loaded[0].request).toBe("top 10 clientes");
    expect(loaded[0].result).toBeUndefined();
    expect(loaded[1].request).toBe("ventas por mes");
  });

  it("persists and reloads prompts along with their AI responses", () => {
    const storage = makeStorage();
    const entry: PromptHistoryEntry = {
      id: "e1",
      request: "ventas por mes",
      database: "tienda",
      timestamp: 1700000000000,
      result: {
        prompt: "ventas por mes",
        generated_sql: "SELECT MONTH(fecha), SUM(total) FROM ventas GROUP BY 1;",
        explanation: "Agrupa las ventas por mes.",
        tables_used: ["ventas"],
      },
    };
    savePromptHistory([entry], storage);
    const loaded = loadPromptHistory(storage);
    expect(loaded).toEqual([entry]);
  });

  it("preserves a previously cached response if a retry starts without a new result yet", () => {
    const cached: PromptHistoryEntry = {
      id: "old",
      request: "ventas por mes",
      database: "tienda",
      timestamp: 1000,
      result: {
        prompt: "ventas por mes",
        generated_sql: "SELECT * FROM ventas;",
        explanation: "Lista ventas.",
        tables_used: ["ventas"],
      },
    };
    const retried = upsertPromptHistory([cached], {
      id: "new",
      request: "ventas por mes",
      database: "tienda",
      timestamp: 2000,
    });
    expect(retried).toHaveLength(1);
    expect(retried[0].id).toBe("new");
    expect(retried[0].result).toEqual(cached.result);
  });

  it("caps stored entries at PROMPT_HISTORY_MAX while keeping pinned entries", () => {
    let list: PromptHistoryEntry[] = [
      { id: "pin-1", request: "consulta clave", database: "tienda", timestamp: 1, pinned: true },
    ];
    for (let i = 0; i < PROMPT_HISTORY_MAX + 5; i++) {
      list = upsertPromptHistory(list, {
        id: `id-${i}`,
        request: `prompt ${i}`,
        timestamp: i + 10,
      });
    }
    expect(list).toHaveLength(PROMPT_HISTORY_MAX);
    expect(list[0].id).toBe("pin-1");
    expect(list[1].request).toBe(`prompt ${PROMPT_HISTORY_MAX + 4}`);
  });

  it("filters strictly to the active database by default and allows optional cross-DB search", () => {
    const entries: PromptHistoryEntry[] = [
      {
        id: "1",
        request: "ventas por mes",
        database: "tienda",
        timestamp: 1,
        result: {
          prompt: "ventas por mes",
          generated_sql: "SELECT * FROM pedidos;",
          explanation: "",
          tables_used: ["pedidos"],
        },
      },
      {
        id: "2",
        request: "usuarios activos",
        database: "crm",
        timestamp: 2,
      },
    ];

    expect(filterPromptHistory(entries, { database: "tienda" }).map((e) => e.id)).toEqual(["1"]);
    expect(filterPromptHistory(entries, { database: "tienda", query: "pedidos" }).map((e) => e.id)).toEqual(["1"]);
    expect(filterPromptHistory(entries, { database: "tienda", query: "usuarios" })).toEqual([]);
    expect(
      filterPromptHistory(entries, { database: "tienda", includeOtherDatabases: true, query: "usuarios" }).map((e) => e.id),
    ).toEqual(["2"]);
  });

  it("toggles pin state and moves pinned entries to the top", () => {
    const entries: PromptHistoryEntry[] = [
      { id: "a", request: "primera", timestamp: 1 },
      { id: "b", request: "segunda", timestamp: 2 },
    ];
    const pinned = togglePinPromptHistory(entries, "b");
    expect(pinned[0].id).toBe("b");
    expect(pinned[0].pinned).toBe(true);
    const unpinned = togglePinPromptHistory(pinned, "b");
    expect(unpinned.find((e) => e.id === "b")?.pinned).toBeUndefined();
  });

  it("caches editor tool results by database, action, and SQL", () => {
    const res = {
      sql: "SELECT 1",
      summary: "ok",
      tables_involved: [],
      potential_issues: [],
      performance_notes: [],
      full_markdown: "# ok",
    };
    expect(getCachedToolResult("tienda", "explain", "SELECT 1")).toBeNull();
    setCachedToolResult("tienda", "explain", "SELECT 1", res);
    expect(getCachedToolResult("tienda", "explain", "  SELECT 1  ")).toEqual(res);
    expect(getCachedToolResult("otra", "explain", "SELECT 1")).toBeNull();
  });

  it("persists last tool results per tab independently of SQL edits", () => {
    const opt = {
      original_sql: "SELECT * FROM orders",
      suggested_sql: "SELECT id FROM orders",
      why: "Avoid SELECT *",
      expected_improvement: "Less I/O",
      risks: "None",
      suggested_indexes: [],
      full_markdown: "## Opt",
    };
    expect(getTabCopilotToolResult("tab-1:tienda", "optimize")).toBeNull();
    setTabCopilotToolResult("tab-1:tienda", "optimize", opt);
    expect(getTabCopilotToolResult("tab-1:tienda", "optimize")).toEqual(opt);
    expect(getTabCopilotToolResult("tab-2:tienda", "optimize")).toBeNull();
  });

  it("builds dialect-aware CREATE VIEW DDL and SELECT queries", () => {
    expect(buildCreateViewDdl("mysql", "tienda", "v_ventas", "SELECT 1;", true)).toBe(
      "CREATE OR REPLACE VIEW `tienda`.`v_ventas` AS\nSELECT 1;",
    );
    expect(buildCreateViewDdl("postgres", "public", "v_ventas", "SELECT 1;", true)).toBe(
      'CREATE OR REPLACE VIEW "public"."v_ventas" AS\nSELECT 1;',
    );
    expect(buildCreateViewDdl("sqlite", "main", "v_ventas", "SELECT 1;", true)).toBe(
      'DROP VIEW IF EXISTS "v_ventas";\nCREATE VIEW "v_ventas" AS\nSELECT 1;',
    );
    expect(buildSelectViewSql("oracle", "v_ventas")).toBe(
      'SELECT * FROM "v_ventas" FETCH FIRST 100 ROWS ONLY;',
    );
    expect(buildSelectViewSql("mysql", "v_ventas")).toBe("SELECT * FROM `v_ventas` LIMIT 100;");
  });

  it("computes line-by-line SQL diffs and formats durations", () => {
    const diff = computeSqlDiff("SELECT a\nFROM t;", "SELECT a, b\nFROM t;");
    expect(diff).toEqual([
      { kind: "removed", text: "SELECT a" },
      { kind: "added", text: "SELECT a, b" },
      { kind: "same", text: "FROM t;" },
    ]);
    expect(formatDuration(450)).toBe("450 ms");
    // Intl rounds half away from zero (toFixed gave 1.4 from the binary float).
    expect(formatDuration(1450)).toBe("1.5 s");
  });
});
