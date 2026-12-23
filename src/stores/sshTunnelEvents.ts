import { listen } from "@tauri-apps/api/event";
import i18n from "../i18n";
import { dbService } from "../services/tauriDb";
import type { LostTransaction, SshTunnelState } from "../types/database";
import { tabTitle } from "../utils/tabTitle";
import { useConnectionStore } from "./connectionStore";
import { useManualTxStore } from "./manualTxStore";
import { useUIStore } from "./uiStore";

/** The SSH tunnel of the session went down, came back or could not be reopened. */
export function handleTunnelState(tunnel: SshTunnelState) {
  useConnectionStore.setState({ sshTunnel: tunnel });
  if (tunnel.state === "failed") {
    useUIStore.getState().showAlert({
      title: i18n.t("messages:sshTunnel.failedTitle"),
      message: i18n.t("messages:sshTunnel.failedMessage"),
      details: tunnel.reason ?? undefined,
      variant: "danger",
      icon: "alert",
    });
  }
}

/**
 * Tells which tabs lost their manual transaction, and only then lets them start a new one:
 * until acknowledged, the backend refuses to run anything else in them.
 */
export async function handleLostTransactions(lost: LostTransaction[]) {
  const { tabs, showAlert } = useUIStore.getState();
  const details = lost.map(({ tab_id, pending_statements, in_doubt }) => {
    const tab = tabs.find((candidate) => candidate.id === tab_id);
    return i18n.t(in_doubt ? "messages:sshTunnel.lostInDoubt" : "messages:sshTunnel.lostTab", {
      tab: tab ? tabTitle(tab) : tab_id,
      count: pending_statements,
    });
  });
  showAlert({
    title: i18n.t("messages:sshTunnel.lostTitle"),
    message: i18n.t("messages:sshTunnel.lostMessage"),
    details: details.join("\n"),
    variant: "warning",
  });
  for (const { tab_id } of lost) {
    try {
      useManualTxStore.getState().restart(tab_id, await dbService.manualTxAcknowledgeLoss(tab_id));
    } catch {
      // The tab was closed or left manual mode meanwhile: nothing to restart.
    }
  }
}

/** Follows the tunnel of the session; returns the function that stops it. */
export function startSshTunnelEvents(): () => void {
  const listeners = [
    listen<SshTunnelState>("ssh-tunnel-state", (event) => handleTunnelState(event.payload)),
    listen<LostTransaction[]>("manual-tx-lost", (event) => void handleLostTransactions(event.payload)),
  ];
  listeners.forEach((listener) =>
    listener.catch((error) => console.error("Could not follow the SSH tunnel:", error)),
  );
  return () => listeners.forEach((listener) => void listener.then((stop) => stop()).catch(() => {}));
}
