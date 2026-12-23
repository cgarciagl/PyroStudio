import { create } from "zustand";
import type { ManualTxStatus } from "../types/database";

/** Uncommitted statements per editor tab in manual-commit mode. */
interface ManualTxState {
  pendingByTab: Record<string, number>;
  setPending: (tabId: string, pending: number) => void;
  clear: (tabId: string) => void;
  /** Fresh status of tabs whose transaction was lost with the SSH tunnel. */
  restartedByTab: Record<string, ManualTxStatus>;
  restart: (tabId: string, status: ManualTxStatus) => void;
}

export const useManualTxStore = create<ManualTxState>((set) => ({
  pendingByTab: {},
  setPending: (tabId, pending) =>
    set((s) => ({ pendingByTab: { ...s.pendingByTab, [tabId]: pending } })),
  clear: (tabId) =>
    set((s) => {
      const { [tabId]: _removed, ...rest } = s.pendingByTab;
      return { pendingByTab: rest };
    }),
  restartedByTab: {},
  restart: (tabId, status) => set((s) => ({ restartedByTab: { ...s.restartedByTab, [tabId]: status } })),
}));

/** Statements a tab would lose (roll back) if it were closed now. */
export function pendingStatements(tabId: string): number {
  return useManualTxStore.getState().pendingByTab[tabId] ?? 0;
}
