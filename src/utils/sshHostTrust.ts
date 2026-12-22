import i18n from "../i18n";
import { dbService } from "../services/tauriDb";
import { useUIStore } from "../stores/uiStore";
import type { ConnectionConfig, SshHostKey } from "../types/database";
import { errorText } from "./errors";

/** Added by the backend (`db/ssh.rs`) when the server is not in known_hosts. */
const UNKNOWN_HOST_CODE = "[ssh-unknown-host]";

const askToTrust = (key: SshHostKey): Promise<boolean> =>
  new Promise((resolve) => {
    useUIStore.getState().showConfirm({
      title: i18n.t("connection:sshHostTrust.title"),
      message: i18n.t("connection:sshHostTrust.message", { host: key.host }),
      details: `${key.key_type}\n${key.fingerprint}`,
      variant: "warning",
      icon: "alert",
      confirmText: i18n.t("connection:sshHostTrust.confirm"),
      onConfirm: () => resolve(true),
      onCancel: () => resolve(false),
    });
  });

/**
 * Runs a connection attempt. If it fails because the SSH server is new, shows
 * its fingerprint and, once accepted, saves it and tries again (only once).
 */
export async function withSshHostTrust<T>(config: ConnectionConfig, attempt: () => Promise<T>): Promise<T> {
  try {
    return await attempt();
  } catch (err) {
    const ssh = config.ssh_tunnel;
    if (!ssh?.enabled || !errorText(err).includes(UNKNOWN_HOST_CODE)) throw err;
    const key = await dbService.probeSshHostKey(ssh);
    if (!(await askToTrust(key))) throw new Error(i18n.t("connection:sshHostTrust.declined"));
    await dbService.trustSshHostKey(ssh, key.fingerprint);
    return await attempt();
  }
}
