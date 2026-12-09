import { describe, it, expect } from "vitest";
import { buildGenerationPrompt } from "../SqlCopilotDrawer";
import {
  PROMPT_HISTORY_KEY,
  PROMPT_HISTORY_MAX,
  loadPromptHistory,
  savePromptHistory,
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

  it("caps stored entries at PROMPT_HISTORY_MAX", () => {
    let list: PromptHistoryEntry[] = [];
    for (let i = 0; i < PROMPT_HISTORY_MAX + 5; i++) {
      list = upsertPromptHistory(list, {
        id: `id-${i}`,
        request: `prompt ${i}`,
        timestamp: i,
      });
    }
    expect(list).toHaveLength(PROMPT_HISTORY_MAX);
    expect(list[0].request).toBe(`prompt ${PROMPT_HISTORY_MAX + 4}`);
  });
});
