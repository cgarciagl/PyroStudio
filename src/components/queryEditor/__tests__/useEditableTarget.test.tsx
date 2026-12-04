// @vitest-environment jsdom
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { renderHook } from "../../../test/renderHook";

vi.mock("../../../services/tauriDb", () => ({
  dbService: { getTablePrimaryKey: vi.fn(async () => ({ columns: ["id"] })) },
}));

import { useEditableTarget } from "../useEditableTarget";
import type { QueryExecutionResult } from "../../../types/database";

const res = () => ({ columns: ["id", "name"], rows: [[1, "a"]] }) as unknown as QueryExecutionResult;

type Props = { sql: string; result: QueryExecutionResult | null };
const params = (p: Props) => ({ database: "db", readOnly: false, noPrimaryKeyMode: "block", ...p });

describe("useEditableTarget overrides (#25)", () => {
  it("keeps overrides when the same SQL is re-run (refresh after Apply) and resets on another query", () => {
    const sql = "SELECT * FROM v_users";
    const { result, rerender } = renderHook((p: Props) => useEditableTarget(params(p)), {
      initialProps: { sql, result: res() } as Props,
    });
    act(() => {
      result.current.setTargetTableOverride("users");
      result.current.setTargetPkOverride("id");
    });

    // Refresh: executing (no result) and then a new result object for the same SQL.
    rerender({ sql: "editor text", result: null });
    rerender({ sql, result: res() });
    expect(result.current.targetTableOverride).toBe("users");
    expect(result.current.targetPkOverride).toBe("id");

    // A different query starts clean.
    rerender({ sql: "SELECT * FROM orders", result: res() });
    expect(result.current.targetTableOverride).toBe("");
    expect(result.current.targetPkOverride).toBe("");
  });
});
