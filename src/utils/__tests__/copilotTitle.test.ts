import { describe, expect, it } from "vitest";
import { suggestCopilotTabTitle } from "../copilotTitle";

describe("suggestCopilotTabTitle", () => {
  it("prefers the AI-suggested title when present", () => {
    expect(
      suggestCopilotTabTitle({
        suggestedTitle: "Ventas mensuales por cliente",
        request: "Dame las ventas agrupadas por mes y cliente del último año",
        sql: "SELECT * FROM orders",
        database: "main",
      }),
    ).toBe("Ventas mensuales por cliente");
  });

  it("falls back to the user request and truncates cleanly at word boundary", () => {
    const title = suggestCopilotTabTitle({
      request: "muéstrame los clientes con más compras realizadas durante el último trimestre?",
      sql: "SELECT * FROM customers",
      database: "main",
    });
    expect(title.startsWith("Muéstrame los clientes")).toBe(true);
    expect(title.endsWith("…")).toBe(true);
    expect(title.length).toBeLessThanOrEqual(38);
  });

  it("builds a localized title with target table for optimized and fixed queries", () => {
    expect(
      suggestCopilotTabTitle({
        sql: "-- optimized\nSELECT id FROM `main`.`orders` WHERE status = 'paid'",
        kind: "optimize",
        database: "main",
        labels: { optimized: "Optimizada" },
      }),
    ).toBe("Optimizada · orders");

    expect(
      suggestCopilotTabTitle({
        sql: "UPDATE users SET active = 1 WHERE id = 5",
        kind: "fix",
        database: "main",
        labels: { fixed: "Fixed" },
      }),
    ).toBe("Fixed · users");
  });

  it("derives verb + table from SQL when neither title nor request exists", () => {
    expect(
      suggestCopilotTabTitle({
        sql: "/* query */ SELECT count(*) FROM invoices",
        database: "main",
      }),
    ).toBe("SELECT invoices");

    expect(
      suggestCopilotTabTitle({
        sql: "CREATE OR REPLACE VIEW v_active_users AS SELECT * FROM users",
        database: "main",
      }),
    ).toBe("VIEW v_active_users");
  });

  it("falls back to AI · database when nothing else is available", () => {
    expect(suggestCopilotTabTitle({ database: "main" })).toBe("AI · main");
  });
});
