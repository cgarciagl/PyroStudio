// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach } from "vitest";
import { act } from "react";
import { renderHook } from "../../../test/renderHook";
import { useConnectionForm } from "../useConnectionForm";
import { connectionStorage } from "../../../services/connectionStorage";
import type { ConnectionConfig, SavedConnection } from "../../../types/database";

vi.mock("../../../services/tauriDb", () => ({
  dbService: {
    getVaultStatus: vi.fn(async () => ({ storage: "keyring" })),
    hasCredential: vi.fn(async () => false),
    saveCredential: vi.fn(async () => {}),
    deleteCredential: vi.fn(async () => {}),
    testConnection: vi.fn(async () => ({})),
    openSqliteFileDialog: vi.fn(async () => null),
    createSqliteFileDialog: vi.fn(async () => null),
    createSqliteDatabase: vi.fn(async () => {}),
  },
}));

vi.mock("../../../services/connectionStorage", () => ({
  connectionStorage: {
    getSavedConnections: vi.fn(() => []),
    getLastActiveProfileId: vi.fn(() => null),
    hasMissingCredential: vi.fn(async () => false),
    markConnected: vi.fn(),
    persistConnection: vi.fn(async () => {}),
    removeConnection: vi.fn(async () => {}),
    duplicateConnectionAsync: vi.fn(async () => null),
  },
}));

vi.mock("../../../stores/connectionStore", () => ({
  useConnectionStore: vi.fn(() => ({
    connect: vi.fn(async () => {}),
    activeConnectionId: null,
    isConnected: false,
    connectionInfo: null,
  })),
}));

vi.mock("../../../stores/uiStore", () => ({
  useUIStore: vi.fn(() => ({
    isConnectionModalOpen: true,
    closeConnectionModal: vi.fn(),
    showAlert: vi.fn(),
    showConfirm: vi.fn(),
  })),
}));

vi.mock("../../../stores/workspaceStore", () => ({
  useWorkspaceStore: vi.fn((sel?: (s: { mode: string }) => unknown) =>
    sel ? sel({ mode: "local" }) : { mode: "local" }
  ),
}));

const directTlsSshProfile: SavedConnection = {
  id: "conn-direct-tls-ssh",
  name: "Prod TLS+SSH",
  engine: "mysql",
  host: "db.prod.local",
  port: 3306,
  user: "admin",
  database: "sales",
  environment: "production",
  createdAt: 1000,
  tls: {
    enabled: true,
    ca_cert_path: "/etc/ssl/ca.pem",
    verify_certificate: true,
    allow_insecure_tls: false,
  },
  ssh_tunnel: {
    enabled: true,
    ssh_host: "bastion.prod.local",
    ssh_port: 2222,
    ssh_user: "ops",
    remote_host: "10.0.0.15",
    remote_port: 3306,
    authentication: "private_key",
    private_key_path: "/home/ops/.ssh/id_ed25519",
  },
};

describe("useConnectionForm — TLS/SSH state preservation", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("preserves TLS and SSH settings when selecting a non-HTTP-tunnel profile and clears them on resetFormToNew", async () => {
    const { result } = renderHook(() =>
      useConnectionForm({
        isOpen: true,
        onConnect: vi.fn(async () => {}),
        onTest: vi.fn(async () => ({}) as never),
      })
    );

    await act(async () => {
      await result.current.selectProfile(directTlsSshProfile);
    });

    expect(result.current.tlsEnabled).toBe(true);
    expect(result.current.tlsCaCertPath).toBe("/etc/ssl/ca.pem");
    expect(result.current.tlsVerifyCertificate).toBe(true);
    expect(result.current.allowInsecureTls).toBe(false);
    expect(result.current.useSshTunnel).toBe(true);
    expect(result.current.sshHost).toBe("bastion.prod.local");
    expect(result.current.sshPort).toBe(2222);
    expect(result.current.sshUser).toBe("ops");
    // Over SSH the form shows the address that the tunnel forwards to.
    expect(result.current.host).toBe("10.0.0.15");
    expect(result.current.port).toBe(3306);
    expect(result.current.sshAuthentication).toBe("private_key");
    expect(result.current.sshPrivateKeyPath).toBe("/home/ops/.ssh/id_ed25519");

    act(() => {
      result.current.resetFormToNew();
    });

    expect(result.current.tlsEnabled).toBe(false);
    expect(result.current.tlsCaCertPath).toBe("");
    expect(result.current.useSshTunnel).toBe(false);
    expect(result.current.sshHost).toBe("");
    expect(result.current.sshPort).toBe(22);
    expect(result.current.sshUser).toBe("");
    expect(result.current.sshAuthentication).toBe("agent");
    expect(result.current.sshPrivateKeyPath).toBe("");
  });

  it("opens in new-connection mode when startNew is true even if saved profiles exist", async () => {
    vi.mocked(connectionStorage.getSavedConnections).mockReturnValue([directTlsSshProfile]);
    vi.mocked(connectionStorage.getLastActiveProfileId).mockReturnValue(directTlsSshProfile.id);

    const { result } = renderHook(() =>
      useConnectionForm({
        isOpen: true,
        startNew: true,
        onConnect: vi.fn(async () => {}),
        onTest: vi.fn(async () => ({}) as never),
      })
    );

    expect(result.current.isEditingExisting).toBe(false);
    expect(result.current.selectedProfileId).not.toBe(directTlsSshProfile.id);
    expect(result.current.host).toBe("127.0.0.1");
    expect(result.current.database).toBe("");
  });

  it("selects the last active profile by default when startNew is not set", async () => {
    vi.mocked(connectionStorage.getSavedConnections).mockReturnValue([directTlsSshProfile]);
    vi.mocked(connectionStorage.getLastActiveProfileId).mockReturnValue(directTlsSshProfile.id);

    const { result } = renderHook(() =>
      useConnectionForm({
        isOpen: true,
        onConnect: vi.fn(async () => {}),
        onTest: vi.fn(async () => ({}) as never),
      })
    );

    await act(async () => {});

    expect(result.current.isEditingExisting).toBe(true);
    expect(result.current.selectedProfileId).toBe(directTlsSshProfile.id);
    expect(result.current.host).toBe("10.0.0.15");
  });

  it("the SSH tunnel forwards to the host and port typed in the form", async () => {
    vi.mocked(connectionStorage.getSavedConnections).mockReturnValue([directTlsSshProfile]);
    vi.mocked(connectionStorage.getLastActiveProfileId).mockReturnValue(directTlsSshProfile.id);
    const onConnect = vi.fn(async (_config: ConnectionConfig) => {});
    const { result } = renderHook(() => useConnectionForm({ isOpen: true, onConnect, onTest: vi.fn(async () => ({}) as never) }));
    await act(async () => {});
    act(() => {
      result.current.setHost("db.internal");
      result.current.setPort(3310);
    });
    await act(async () => result.current.handleSubmit({ preventDefault() {} } as never));

    const config = onConnect.mock.calls[0][0];
    expect(config).toMatchObject({ host: "db.internal", port: 3310 });
    expect(config.ssh_tunnel).toMatchObject({ remote_host: "db.internal", remote_port: 3310 });
  });

  it("solo cuenta como reciente una conexión que funcionó", async () => {
    vi.mocked(connectionStorage.getSavedConnections).mockReturnValue([directTlsSshProfile]);
    vi.mocked(connectionStorage.getLastActiveProfileId).mockReturnValue(directTlsSshProfile.id);
    vi.mocked(connectionStorage.markConnected).mockClear();
    const onConnect = vi.fn(async () => {});
    onConnect.mockRejectedValueOnce(new Error("sin respuesta"));
    const { result } = renderHook(() => useConnectionForm({ isOpen: true, onConnect, onTest: vi.fn(async () => ({}) as never) }));
    await act(async () => {});
    const submit = () => act(async () => result.current.handleSubmit({ preventDefault() {} } as never));

    await submit();
    expect(result.current.testResult?.success).toBe(false);
    expect(connectionStorage.markConnected).not.toHaveBeenCalled();

    await submit();
    expect(connectionStorage.markConnected).toHaveBeenCalledWith(directTlsSshProfile.id);
  });
});
