import { create } from "zustand";
import i18n from "../i18n";
import { withSshHostTrust } from "../utils/sshHostTrust";
import { dbService } from "../services/tauriDb";
import { usePreferenceStore } from "./preferenceStore";
import { useCapabilitiesStore } from "./capabilitiesStore";
import { useStagedChangesStore } from "./stagedChangesStore";
import { explainCache } from "../services/explainCache";
import { bumpSchemaSession } from "./schemaSession";
import { connectionEngine, type ConnectionConfig, type ConnectionStatus, type ServerInfo, type SshTunnelState } from "../types/database";

interface ConnectionState {
  connectionStatus: ConnectionStatus;
  isConnecting: boolean;
  isRefreshing: boolean;
  isSwitchingTransport: boolean;
  isSwitchingDatabase: boolean;
  /** Only meaningful while connected through an SSH tunnel. */
  sshTunnel: SshTunnelState;
  setConnectionStatus: (status: ConnectionStatus) => void;
  setIsConnecting: (isConnecting: boolean) => void;
  setIsRefreshing: (isRefreshing: boolean) => void;
  checkInitialStatus: () => Promise<ConnectionStatus>;
  testConnection: (config: ConnectionConfig) => Promise<ServerInfo>;
  connect: (config: ConnectionConfig) => Promise<ServerInfo>;
  disconnect: () => Promise<void>;
  /**
   * Reconnects the live session flipping the HTTP tunnel on/off (same server,
   * credentials and tunnel settings). The backend opens the new session before
   * closing the old one, so on failure the current connection keeps working.
   * Uncommitted manual transactions are rolled back by the backend.
   */
  switchHttpTunnel: () => Promise<ServerInfo>;
  /**
   * Switches the active PostgreSQL session to another database on the same
   * server. The backend opens the new pool before closing the old one, so on
   * failure the current session keeps working.
   */
  switchPostgresDatabase: (database: string) => Promise<ServerInfo>;
}

export const useConnectionStore = create<ConnectionState>((set, get) => ({
  connectionStatus: { is_connected: false },
  isConnecting: false,
  isRefreshing: false,
  isSwitchingTransport: false,
  isSwitchingDatabase: false,
  sshTunnel: { state: "up" },

  setConnectionStatus: (status) => set({ connectionStatus: status }),
  setIsConnecting: (isConnecting) => set({ isConnecting }),
  setIsRefreshing: (isRefreshing) => set({ isRefreshing }),

  checkInitialStatus: async () => {
    try {
      const status = await dbService.getConnectionStatus();
      if (status.is_connected) {
        await useCapabilitiesStore.getState().loadCapabilities(connectionEngine(status.config));
        set({ connectionStatus: status });
      }
      return status;
    } catch (err) {
      console.warn("Could not retrieve initial connection status:", err);
      return { is_connected: false };
    }
  },

  testConnection: async (config) => {
    return await withSshHostTrust(config, () => dbService.testConnection(config));
  },

  connect: async (config) => {
    set({ isConnecting: true });
    try {
      const serverInfo = await withSshHostTrust(config, () => dbService.connect(config));
      useStagedChangesStore.getState().clearAll();
      // New server: plans and in-flight schema loads of the previous one are stale.
      explainCache.clear();
      bumpSchemaSession();
      // Capabilities decide which panels exist (e.g. SQLite has no routines),
      // so they load before the session is shown. Failures are not fatal.
      await useCapabilitiesStore.getState().loadCapabilities(connectionEngine(config));
      set({
        connectionStatus: {
          is_connected: true,
          config,
          server_info: serverInfo,
        },
      });

      // Fase 3: Si una conexión está marcada como 'production', forzar Safe Mode
      if (config.environment === "production") {
        usePreferenceStore.getState().setSafeMode(true);
      }

      return serverInfo;
    } finally {
      set({ isConnecting: false });
    }
  },

  switchHttpTunnel: async () => {
    const { connectionStatus } = get();
    const cfg = connectionStatus.config;
    if (!connectionStatus.is_connected || !cfg?.tunnel?.url?.trim() || cfg.ssh_tunnel?.enabled) {
      throw new Error(i18n.t("errors:connection.noHttpTunnel"));
    }
    // A session restored at startup has the backend's ConnectionInfo shape (`username`).
    const user = cfg.user || ("username" in cfg ? cfg.username : "");
    const next: ConnectionConfig = { ...cfg, user, tunnel: { ...cfg.tunnel, enabled: !cfg.tunnel.enabled } };
    set({ isSwitchingTransport: true });
    try {
      const serverInfo = await dbService.connect(next);
      await useCapabilitiesStore.getState().loadCapabilities(connectionEngine(next));
      set({ connectionStatus: { is_connected: true, config: next, server_info: serverInfo } });
      return serverInfo;
    } finally {
      set({ isSwitchingTransport: false });
    }
  },

  switchPostgresDatabase: async (database) => {
    const { connectionStatus } = get();
    const cfg = connectionStatus.config;
    const engine = connectionEngine(cfg);
    if (!connectionStatus.is_connected || !cfg || (engine !== "postgres" && engine !== "sqlserver")) {
      throw new Error(i18n.t("errors:connection.postgresOnlySwitch"));
    }
    set({ isSwitchingDatabase: true });
    try {
      const serverInfo = await dbService.switchPostgresDatabase(database);
      useStagedChangesStore.getState().clearAll();
      explainCache.clear();
      bumpSchemaSession();
      set({
        connectionStatus: {
          ...connectionStatus,
          is_connected: true,
          config: { ...cfg, database },
          server_info: serverInfo,
        },
      });
      return serverInfo;
    } finally {
      set({ isSwitchingDatabase: false });
    }
  },

  disconnect: async () => {
    try {
      await dbService.disconnect();
    } catch (err) {
      console.error("Error disconnecting from database:", err);
    } finally {
      useStagedChangesStore.getState().clearAll();
      explainCache.clear();
      bumpSchemaSession();
      useCapabilitiesStore.getState().clearCapabilities();
      set({
        connectionStatus: { is_connected: false },
        sshTunnel: { state: "up" },
      });
    }
  },
}));
