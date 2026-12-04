import { describe, expect, it, vi, beforeEach } from "vitest";

const state = vi.hoisted(() => ({
  current: "A",
  files: {
    A: { snippets: [{ id: "a", prefix: "a", name: "A", body: "SELECT 'A'" }], contentHash: "hA" },
    B: { snippets: [{ id: "b", prefix: "b", name: "B", body: "SELECT 'B'" }], contentHash: "hB" },
  } as Record<string, { snippets: unknown[]; contentHash: string }>,
}));
const invoke = vi.hoisted(() =>
  vi.fn(async (cmd: string, args?: { expectedHash?: string }) => {
    const file = state.files[state.current];
    if (cmd === "workspace_get_snippets") return file;
    if (cmd === "workspace_save_snippets") {
      if (args?.expectedHash !== file.contentHash) throw { code: "WS_CONFLICT", message: "conflict" };
      return file;
    }
    throw new Error(`unexpected ${String(cmd)}`);
  }),
);
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { snippetsStorage } from "../snippetsStorage";
import { useWorkspaceStore } from "../../stores/workspaceStore";

const open = (id: string) => {
  state.current = id;
  useWorkspaceStore.setState({
    status: { availability: "available", workspaceId: id, name: id, path: `/ws/${id}`, formatVersion: 1, error: null } as any,
  });
};

describe("snippets cache per workspace (#52)", () => {
  beforeEach(() => {
    invoke.mockClear();
  });

  it("does not reuse another workspace's snippets or content hash", async () => {
    open("A");
    expect((await snippetsStorage.load())[0]).toMatchObject({ id: "a" });

    open("B");
    expect(snippetsStorage.cached()).toBeUndefined();
    expect((await snippetsStorage.load())[0]).toMatchObject({ id: "b" });

    // Saving uses B's hash: no false WS_CONFLICT and no A data written into B.
    await snippetsStorage.update((s) => s);
    const save = invoke.mock.calls.find(([cmd]) => cmd === "workspace_save_snippets");
    expect(save?.[1]).toMatchObject({ expectedHash: "hB", snippets: [{ id: "b" }] });
  });
});
