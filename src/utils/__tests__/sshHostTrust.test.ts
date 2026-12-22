import { beforeEach, describe, expect, it, vi } from "vitest";
import { dbService } from "../../services/tauriDb";
import { useUIStore } from "../../stores/uiStore";
import type { ConnectionConfig } from "../../types/database";
import { withSshHostTrust } from "../sshHostTrust";

const config = {
  host: "db",
  port: 3306,
  user: "root",
  ssh_tunnel: { enabled: true, ssh_host: "gw", ssh_port: 22, ssh_user: "me" },
} as unknown as ConnectionConfig;
const key = { host: "gw", key_type: "ssh-ed25519", fingerprint: "SHA256:abc" };
const unknownHost = "Servidor desconocido [ssh-unknown-host]";

describe("withSshHostTrust", () => {
  const trust = vi.spyOn(dbService, "trustSshHostKey");
  const probe = vi.spyOn(dbService, "probeSshHostKey");
  const answer = (accept: boolean) =>
    vi.spyOn(useUIStore.getState(), "showConfirm").mockImplementation((options) => {
      expect(options.details).toContain(key.fingerprint);
      if (accept) options.onConfirm();
      else options.onCancel?.();
    });

  beforeEach(() => {
    trust.mockReset().mockResolvedValue();
    probe.mockReset().mockResolvedValue(key);
  });

  it("saves the accepted fingerprint and connects again", async () => {
    answer(true);
    const attempt = vi.fn().mockRejectedValueOnce(unknownHost).mockResolvedValueOnce("ok");
    await expect(withSshHostTrust(config, attempt)).resolves.toBe("ok");
    expect(trust).toHaveBeenCalledWith(config.ssh_tunnel, key.fingerprint);
  });

  it("does not trust or retry when the user declines", async () => {
    answer(false);
    const attempt = vi.fn().mockRejectedValue(unknownHost);
    await expect(withSshHostTrust(config, attempt)).rejects.toThrow();
    expect(trust).not.toHaveBeenCalled();
    expect(attempt).toHaveBeenCalledTimes(1);
  });

  it("passes any other error through without asking", async () => {
    const attempt = vi.fn().mockRejectedValue("Permission denied");
    await expect(withSshHostTrust(config, attempt)).rejects.toBe("Permission denied");
    expect(probe).not.toHaveBeenCalled();
  });
});
