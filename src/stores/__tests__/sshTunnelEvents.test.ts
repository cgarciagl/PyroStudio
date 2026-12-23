import { beforeEach, describe, expect, it, vi } from "vitest";
import i18n from "../../i18n";

const { acknowledge } = vi.hoisted(() => ({ acknowledge: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("../../services/tauriDb", () => ({ dbService: { manualTxAcknowledgeLoss: acknowledge } }));

import { useConnectionStore } from "../connectionStore";
import { useManualTxStore } from "../manualTxStore";
import { handleLostTransactions, handleTunnelState } from "../sshTunnelEvents";
import { useUIStore } from "../uiStore";

const fresh = { pending_statements: 0, started_at_ms: 5 };

describe("SSH tunnel events", () => {
  beforeEach(() => {
    acknowledge.mockReset().mockResolvedValue(fresh);
    useManualTxStore.setState({ pendingByTab: {}, restartedByTab: {} });
    useUIStore.setState({ activeDialog: null, tabs: [{ id: "a", type: "query", title: "Sales" }] as never });
  });

  it("names the lost statements and says when a commit is in doubt", async () => {
    await handleLostTransactions([
      { tab_id: "a", pending_statements: 3, in_doubt: false },
      { tab_id: "b", pending_statements: 1, in_doubt: true },
    ]);
    const details = useUIStore.getState().activeDialog?.details?.split("\n");
    expect(details).toEqual([
      i18n.t("messages:sshTunnel.lostTab", { tab: "Sales", count: 3 }),
      i18n.t("messages:sshTunnel.lostInDoubt", { tab: "b", count: 1 }),
    ]);
    expect(useManualTxStore.getState().restartedByTab).toEqual({ a: fresh, b: fresh });
  });

  it("only acknowledges the loss once the notice is on screen", async () => {
    acknowledge.mockImplementation(async () => {
      expect(useUIStore.getState().activeDialog).not.toBeNull();
      return fresh;
    });
    await handleLostTransactions([{ tab_id: "a", pending_statements: 1, in_doubt: false }]);
    expect(acknowledge).toHaveBeenCalledWith("a");
  });

  it("interrupts the user only when the tunnel cannot be reopened", () => {
    handleTunnelState({ state: "reconnecting" });
    expect(useConnectionStore.getState().sshTunnel.state).toBe("reconnecting");
    expect(useUIStore.getState().activeDialog).toBeNull();
    handleTunnelState({ state: "failed", reason: "changed key" });
    expect(useUIStore.getState().activeDialog?.details).toBe("changed key");
    handleTunnelState({ state: "up" });
    expect(useConnectionStore.getState().sshTunnel.state).toBe("up");
  });
});
