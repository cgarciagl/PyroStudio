import { describe, expect, it, vi } from "vitest";
import { DB_TOOL_DEFS, balanceToolColumns, buildDbTools, groupDbTools } from "../dbTools";

describe("dbTools", () => {
  it("drops tools without an action and keeps catalogue order", () => {
    const er = vi.fn();
    const tools = buildDbTools({ reports: vi.fn(), erDiagram: er, dashboard: undefined });
    expect(tools.map((t) => t.id)).toEqual(["erDiagram", "reports"]);
    tools[0].run("shop");
    expect(er).toHaveBeenCalledWith("shop");
  });

  it("groups tools without empty groups", () => {
    const tools = buildDbTools({ health: vi.fn(), agent: vi.fn(), reports: vi.fn() });
    expect(groupDbTools(tools).map((g) => g.map((t) => t.id))).toEqual([["health"], ["agent", "reports"]]);
  });

  it("has unique ids and labels", () => {
    expect(new Set(DB_TOOL_DEFS.map((d) => d.id)).size).toBe(DB_TOOL_DEFS.length);
    expect(new Set(DB_TOOL_DEFS.map((d) => d.label)).size).toBe(DB_TOOL_DEFS.length);
  });

  it("balances the full catalogue into two non-empty columns without splitting groups", () => {
    const actions = Object.fromEntries(DB_TOOL_DEFS.map((d) => [d.id, vi.fn()]));
    const groups = groupDbTools(buildDbTools(actions));
    const [left, right] = balanceToolColumns(groups);

    expect(left.length).toBeGreaterThan(0);
    expect(right.length).toBeGreaterThan(0);

    const leftIds = left.flatMap((g) => g.map((t) => t.id));
    const rightIds = right.flatMap((g) => g.map((t) => t.id));
    const allIds = [...leftIds, ...rightIds];

    expect(allIds).toHaveLength(DB_TOOL_DEFS.length);
    expect(new Set(allIds).size).toBe(DB_TOOL_DEFS.length);

    // Every group stays intact in a single column.
    for (const group of [...left, ...right]) {
      const groupSet = new Set(group.map((t) => t.group));
      expect(groupSet.size).toBe(1);
    }
  });

  it("handles empty and single-group inputs in balanceToolColumns", () => {
    expect(balanceToolColumns([])).toEqual([[], []]);

    const single = groupDbTools(buildDbTools({ health: vi.fn() }));
    const [left, right] = balanceToolColumns(single);
    expect(left).toHaveLength(1);
    expect(right).toHaveLength(0);
  });
});
