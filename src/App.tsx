import React, { useEffect, useState, useRef, useCallback } from "react";
import { keyedTitle, tabTitle } from "./utils/tabTitle";
import { defaultName as proposedName } from "./utils/defaultObjectNames";
import { useTranslation } from "react-i18next";
import i18n from "./i18n";
import { Header } from "./components/Header";
import { Sidebar } from "./components/Sidebar";
import { TabManager } from "./components/TabManager";
import { TableViewer } from "./components/TableViewer";
import { QueryEditorTab } from "./components/QueryEditorTab";
import { WelcomeView } from "./components/WelcomeView";
import { StatusFooter } from "./components/StatusFooter";
import { ConnectionModal } from "./components/ConnectionModal";
import { dbService } from "./services/tauriDb";
import { TabIdContext, tabsWithStagedChanges, usePendingChangesStore } from "./stores/pendingChangesStore";
import { pendingStatements } from "./stores/manualTxStore";
import { startSshTunnelEvents } from "./stores/sshTunnelEvents";
import { openBrowserQueries, startBrowserQueries } from "./services/browserQueries";
import { endSession, restoreSession, startSessionPersistence } from "./services/sessionRestore";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ConfirmModal } from "./components/ConfirmModal";
import { CommandPalette } from "./components/CommandPalette";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { Spinner } from "./components/ui/Modal";

// Lazy-loaded specialized tabs (loaded on demand when tab is opened)
const RoutineEditorTab = React.lazy(() => import("./components/RoutineEditorTab").then(m => ({ default: m.RoutineEditorTab })));
const TriggerEditorTab = React.lazy(() => import("./components/TriggerEditorTab").then(m => ({ default: m.TriggerEditorTab })));
const DashboardTab = React.lazy(() => import("./components/DashboardTab").then(m => ({ default: m.DashboardTab })));
const HealthMonitorTab = React.lazy(() => import("./components/HealthMonitorTab").then(m => ({ default: m.HealthMonitorTab })));
const SlowQueryAnalyzerTab = React.lazy(() => import("./components/SlowQueryAnalyzerTab").then(m => ({ default: m.SlowQueryAnalyzerTab })));
const IndexAdvisorTab = React.lazy(() => import("./components/IndexAdvisorTab").then(m => ({ default: m.IndexAdvisorTab })));
const SchemaDiffTab = React.lazy(() => import("./components/SchemaDiffTab").then(m => ({ default: m.SchemaDiffTab })));
const ErDiagramTab = React.lazy(() => import("./components/ErDiagramTab").then(m => ({ default: m.ErDiagramTab })));
const DataCompareTab = React.lazy(() => import("./components/DataCompareTab").then(m => ({ default: m.DataCompareTab })));
const DataTransferTab = React.lazy(() => import("./components/DataTransferTab").then(m => ({ default: m.DataTransferTab })));
const UserManagerTab = React.lazy(() => import("./components/UserManagerTab").then(m => ({ default: m.UserManagerTab })));
const LocksInspectorTab = React.lazy(() => import("./components/LocksInspectorTab").then(m => ({ default: m.LocksInspectorTab })));
const DatabaseOperationsTab = React.lazy(() => import("./components/DatabaseOperationsTab").then(m => ({ default: m.DatabaseOperationsTab })));
const DatabaseTablesOverviewTab = React.lazy(() => import("./components/DatabaseTablesOverviewTab").then(m => ({ default: m.DatabaseTablesOverviewTab })));
const DatabaseAgentTab = React.lazy(() => import("./components/DatabaseAgentTab").then(m => ({ default: m.DatabaseAgentTab })));
const ObjectBrowserTab = React.lazy(() => import("./components/ObjectBrowserTab").then(m => ({ default: m.ObjectBrowserTab })));

const LocalAnalysisTab = React.lazy(() => import("./components/LocalAnalysisTab").then(m => ({ default: m.LocalAnalysisTab })));
const BringRowsModal = React.lazy(() => import("./components/localAnalysis/BringRowsModal").then(m => ({ default: m.BringRowsModal })));

// Lazy-loaded dialogs & wizards (loaded on demand when triggered)
const OnboardingWizard = React.lazy(() => import("./components/OnboardingWizard").then(m => ({ default: m.OnboardingWizard })));
const CreateTableModal = React.lazy(() => import("./components/CreateTableModal").then(m => ({ default: m.CreateTableModal })));
const CreateDatabaseModal = React.lazy(() => import("./components/CreateDatabaseModal").then(m => ({ default: m.CreateDatabaseModal })));
const DuplicateTableModal = React.lazy(() => import("./components/DuplicateTableModal").then(m => ({ default: m.DuplicateTableModal })));
const RagnosDatasetModal = React.lazy(() => import("./components/RagnosDatasetModal").then(m => ({ default: m.RagnosDatasetModal })));
const RenameTableModal = React.lazy(() => import("./components/RenameTableModal").then(m => ({ default: m.RenameTableModal })));
const ExcelImportModal = React.lazy(() => import("./components/ExcelImportModal").then(m => ({ default: m.ExcelImportModal })));
const DataMaskingModal = React.lazy(() => import("./components/DataMaskingModal").then(m => ({ default: m.DataMaskingModal })));
const SqlExportModal = React.lazy(() => import("./components/SqlExportModal").then(m => ({ default: m.SqlExportModal })));
const BackupRestoreModal = React.lazy(() => import("./components/BackupRestoreModal").then(m => ({ default: m.BackupRestoreModal })));
const SmartSearchModal = React.lazy(() => import("./components/SmartSearchModal").then(m => ({ default: m.SmartSearchModal })));
const DatabaseReportsModal = React.lazy(() => import("./components/DatabaseReportsModal").then(m => ({ default: m.DatabaseReportsModal })));
const AuditLogModal = React.lazy(() => import("./components/AuditLogModal").then(m => ({ default: m.AuditLogModal })));
const AboutModal = React.lazy(() => import("./components/AboutModal").then(m => ({ default: m.AboutModal })));
const ShortcutsModal = React.lazy(() => import("./components/ShortcutsModal").then(m => ({ default: m.ShortcutsModal })));
const SettingsModal = React.lazy(() => import("./components/SettingsModal").then(m => ({ default: m.SettingsModal })));
const UpdateModal = React.lazy(() => import("./components/UpdateModal").then(m => ({ default: m.UpdateModal })));
const FavoritesModal = React.lazy(() => import("./components/FavoritesModal").then(m => ({ default: m.FavoritesModal })));
const QueryHistoryModal = React.lazy(() => import("./components/QueryHistoryModal").then(m => ({ default: m.QueryHistoryModal })));
const SnippetsModal = React.lazy(() => import("./components/SnippetsModal").then(m => ({ default: m.SnippetsModal })));
import { connectionStorage } from "./services/connectionStorage";
import { configFromProfile } from "./utils/connectionConfig";
import { recentWorkStorage } from "./services/recentWorkStorage";
import { useConnectionStore } from "./stores/connectionStore";
import { useManualTxStore } from "./stores/manualTxStore";
import { useSchemaStore } from "./stores/schemaStore";
import { useUIStore } from "./stores/uiStore";
import { showLocalAnalysis, unsavedTables, useLocalAnalysisStore } from "./stores/localAnalysisStore";
import { useWorkspaceStore } from "./stores/workspaceStore";
import { useEnvVariablesStore } from "./stores/envVariablesStore";
import { activeSavedConnectionId, connectionEngine, defaultServerDatabase, initialTreeDatabase, isFileEngine } from "./types/database";
import { useAiStore } from "./stores/aiStore";
import { useFeatureGate } from "./stores/capabilitiesStore";
import { activeSqlDialect, previewSelectSql } from "./services/sqlDialect";
import { dropDatabaseSql, managesSchemas } from "./utils/databaseDdl";
import { qualifiedTable } from "./services/sqlLiterals";
import { usePreferenceStore } from "./stores/preferenceStore";
import { fontZoomStep } from "./utils/fontZoom";
import { useUpdaterStore } from "./stores/updaterStore";
import { invoke } from "@tauri-apps/api/core";
import { formatGeneratedSql } from "./services/generatedSql";
import { useIsWideLayout } from "./components/ui/RightDock";
import { buildDbTools } from "./components/dbTools";
import { getObjectBrowserSelection } from "./components/objectBrowser";
import type {
  OpenTab,
  ConnectionConfig,
  ConnectionInfo,
  SavedConnection,
  ServerInfo,
  TableMetadata,
} from "./types/database";
import { uid } from "./utils/uid";
import { errorText } from "./utils/errors";

/** Tabs about the whole server, or about several databases: the explorer does not follow them. */
const SERVER_TABS: ReadonlySet<OpenTab["type"]> = new Set(["users", "locks", "data_transfer"]);

export const App: React.FC = () => {
  const { t } = useTranslation("shell");
  const { t: tTable } = useTranslation("tableViewer");
  const gate = useFeatureGate();
  // Connection store
  const {
    connectionStatus,
    isConnecting,
    isRefreshing,
    setIsRefreshing,
    checkInitialStatus,
    testConnection,
    connect,
    disconnect,
    switchPostgresDatabase,
  } = useConnectionStore();

  // Schema store
  const {
    databases,
    selectedDatabase,
    tables,
    isDbListLoading,
    setSelectedDatabase,
    loadDatabases,
    loadSchemaObjects,
    dropTable,
    clearSchema,
  } = useSchemaStore();

  // UI store
  const {
    tabs,
    activeTabId,
    profilesVersion,
    isConnectModalOpen,
    isOnboardingOpen,
    closeOnboarding,
    selectedProfileForModal,
    connectModalStartNew,
    isCreateTableModalOpen,
    createTableDbName,
    isImportModalOpen,
    importTarget,
    isSqlExportModalOpen,
    sqlExportTarget,
    dataMaskingDatabase,
    openTab,
    closeTab,
    closeOtherTabs,
    closeTabsToTheRight,
    closeTabsToTheLeft,
    reorderTabs,
    duplicateTab,
    renameTab,
    setActiveTabId,
    updateTabQuery,
    updateTabCursor,
    clearTabs,
    resetTabs,
    openConnectModal,
    closeConnectModal,
    openCreateTableModal,
    closeCreateTableModal,
    isCreateDatabaseModalOpen,
    openCreateDatabaseModal,
    closeCreateDatabaseModal,
    openImportModal,
    closeImportModal,
    openSqlExportModal,
    closeSqlExportModal,
    openBackupRestoreModal,
    bumpProfilesVersion,
    activeDialog,
    showAlert,
    showConfirm,
    closeDialog,
    toggleCommandPalette,
    isShortcutsModalOpen,
    isAboutModalOpen,
    closeAboutModal,
    isAuditLogOpen,
    closeAuditLog,
    closeShortcutsModal,
    toggleShortcutsModal,
    isSettingsModalOpen,
    openSettingsModal,
    closeSettingsModal,
    isFavoritesModalOpen,
    favoritesInitialSql,
    closeFavoritesModal,
    isHistoryModalOpen,
    openHistoryModal,
    closeHistoryModal,
    isSnippetsModalOpen,
    closeSnippetsModal,
  } = useUIStore();

  // AI store
  const {
    isSmartSearchOpen,
    isReportsModalOpen,
    openAiSettings,
    closeSmartSearch,
    toggleSmartSearch,
    openReportsModal,
    closeReportsModal,
  } = useAiStore();

  // Ctrl/Cmd + / - / 0 anywhere else zooms the whole interface (remembered). The SQL
  // editors and data grids handle the same keys first (preventDefault) for their own font.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return;
      const step = fontZoomStep(e);
      if (step === null) return;
      e.preventDefault();
      usePreferenceStore.getState().zoomUi(step);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // Resizable & Collapsible Sidebar state
  // Split view: a second tab shown to the right of the active one (wide screens only).
  const isWideLayout = useIsWideLayout();
  const [splitTabId, setSplitTabId] = useState<string | null>(null);
  const isSplitView =
    isWideLayout && !!splitTabId && splitTabId !== activeTabId && tabs.some((t) => t.id === splitTabId);
  useEffect(() => {
    if (splitTabId && !tabs.some((t) => t.id === splitTabId)) setSplitTabId(null);
  }, [tabs, splitTabId]);
  const handleSelectTab = useCallback(
    (id: string) => {
      // Selecting the right-hand tab swaps both panes instead of collapsing the split.
      if (id === splitTabId && activeTabId) setSplitTabId(activeTabId);
      setActiveTabId(id);
    },
    [splitTabId, activeTabId, setActiveTabId],
  );

  const [sidebarWidth, setSidebarWidth] = useState<number>(() => {
    try {
      const saved = localStorage.getItem("pyro_sidebar_width");
      if (saved) {
        const parsed = parseInt(saved, 10);
        if (!isNaN(parsed) && parsed >= 180 && parsed <= 550) return parsed;
      }
    } catch {}
    return 260;
  });

  const [isSidebarCollapsed, setIsSidebarCollapsed] = useState<boolean>(() => {
    try {
      return localStorage.getItem("pyro_sidebar_collapsed") === "true";
    } catch {}
    return false;
  });

  const dialogConfirmedRef = useRef(false);
  const isDraggingSidebarSplitterRef = useRef(false);
  const startDragXRef = useRef(0);
  const startSidebarWidthRef = useRef(sidebarWidth);

  const handleSidebarSplitterMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      isDraggingSidebarSplitterRef.current = true;
      startDragXRef.current = e.clientX;
      startSidebarWidthRef.current = sidebarWidth;

      const onMouseMove = (moveEvent: MouseEvent) => {
        if (!isDraggingSidebarSplitterRef.current) return;
        const deltaX = moveEvent.clientX - startDragXRef.current;
        const newWidth = Math.max(180, Math.min(550, startSidebarWidthRef.current + deltaX));
        setSidebarWidth(newWidth);
        try {
          localStorage.setItem("pyro_sidebar_width", String(newWidth));
        } catch {}
      };

      const onMouseUp = () => {
        isDraggingSidebarSplitterRef.current = false;
        window.removeEventListener("mousemove", onMouseMove);
        window.removeEventListener("mouseup", onMouseUp);
        document.body.style.cursor = "";
        document.body.style.userSelect = "";
      };

      document.body.style.cursor = "col-resize";
      document.body.style.userSelect = "none";
      window.addEventListener("mousemove", onMouseMove);
      window.addEventListener("mouseup", onMouseUp);
    },
    [sidebarWidth],
  );

  // Global Keyboard shortcuts (F1: Shortcuts Help, Ctrl+K / Ctrl+Shift+P: Schema Smart Search, Ctrl+P / Ctrl+Shift+K: Command Palette, Ctrl+B: Toggle Sidebar, Ctrl+,: Settings)
  useEffect(() => {
    const handleGlobalKeyDown = (e: KeyboardEvent) => {
      if (e.key === "F1") {
        e.preventDefault();
        toggleShortcutsModal();
      } else if ((e.ctrlKey || e.metaKey) && e.key === ",") {
        e.preventDefault();
        openSettingsModal();
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "b") {
        e.preventDefault();
        setIsSidebarCollapsed((prev: boolean) => {
          const next = !prev;
          try {
            localStorage.setItem("pyro_sidebar_collapsed", String(next));
          } catch {}
          return next;
        });
      } else if (
        (e.ctrlKey || e.metaKey) &&
        ((!e.shiftKey && e.key.toLowerCase() === "k") ||
          (e.shiftKey && e.key.toLowerCase() === "p"))
      ) {
        e.preventDefault();
        if (connectionStatus.is_connected) {
          toggleSmartSearch();
        }
      } else if (
        (e.ctrlKey || e.metaKey) &&
        ((e.shiftKey && e.key.toLowerCase() === "k") ||
          (!e.shiftKey && e.key.toLowerCase() === "p"))
      ) {
        e.preventDefault();
        toggleCommandPalette();
      } else if (
        (e.ctrlKey || e.metaKey) &&
        e.shiftKey &&
        e.key.toLowerCase() === "a"
      ) {
        e.preventDefault();
        openAiSettings();
      } else if (
        !e.defaultPrevented &&
        (e.ctrlKey || e.metaKey) &&
        !e.shiftKey &&
        e.key.toLowerCase() === "h"
      ) {
        e.preventDefault();
        openHistoryModal();
      }
    };
    window.addEventListener("keydown", handleGlobalKeyDown);
    return () => window.removeEventListener("keydown", handleGlobalKeyDown);
  }, [connectionStatus.is_connected, toggleSmartSearch, openAiSettings, openSettingsModal, toggleCommandPalette, toggleShortcutsModal, openHistoryModal]);

  // Load the configured workspace (if any) and pick up external edits when the
  // window regains focus (e.g. files synced from another computer).
  useEffect(() => {
    const workspace = useWorkspaceStore.getState();
    workspace.init().then(() => {
      bumpProfilesVersion();
      // First run: no workspace configured and the introduction was never shown.
      if (!useWorkspaceStore.getState().isFolderMode() && !usePreferenceStore.getState().onboardingCompleted) {
        useUIStore.getState().openOnboarding();
      }
    });
    let lastReload = Date.now();
    const onFocus = () => {
      if (!useWorkspaceStore.getState().isFolderMode() || Date.now() - lastReload < 3000) return;
      lastReload = Date.now();
      useWorkspaceStore.getState().reload();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, []);

  // Environment variables (7.2) follow the active workspace.
  const workspaceKey = useWorkspaceStore((s) => `${s.status?.workspaceId ?? "local"}:${s.loadState}:${s.version}`);
  useEffect(() => {
    useEnvVariablesStore.getState().load().catch(() => {});
  }, [workspaceKey]);

  // Rust log level follows the preference (Fase 8.2).
  const logLevel = usePreferenceStore((s) => s.logLevel);
  useEffect(() => {
    invoke("set_log_level", { level: logLevel }).catch(() => {});
  }, [logLevel]);

  // Session restore (Fase 2): tabs are saved per connection while connected.
  useEffect(() => startSessionPersistence(), []);

  // The backend reopens the SSH tunnel by itself; the UI says so.
  useEffect(() => startSshTunnelEvents(), []);

  // Queries sent by the browser extension open in a tab, without running.
  useEffect(() => startBrowserQueries(), []);

  // Periodic background check for new releases (at most once every 24h).
  useEffect(() => {
    const timer = window.setTimeout(() => {
      void useUpdaterStore.getState().maybeCheckUpdatesOnStartup();
    }, 4000);
    return () => window.clearTimeout(timer);
  }, []);

  const reopenSavedTabs = (config: ConnectionConfig | ConnectionInfo | undefined, initialDb?: string) => {
    const restored = restoreSession(config);
    // Without a database in the profile, the explorer follows the restored tabs.
    if (!initialDb && restored.database && !useSchemaStore.getState().selectedDatabase) {
      const { databases } = useSchemaStore.getState();
      if (databases.length === 0 || databases.some((db) => db.name === restored.database)) {
        setSelectedDatabase(restored.database);
        void loadSchemaObjects(restored.database);
      }
    }
    openBrowserQueries();
    if (restored.drafts > 0) {
      useUIStore.getState().showAlert({
        title: i18n.t("shell:app.sessionRestoredTitle"),
        message: i18n.t("shell:app.sessionRestoredMessage", { tabs: restored.tabs, drafts: restored.drafts }),
        variant: "info",
        icon: "info",
      });
    }
  };

  // Closing the window with staged grid edits or an open manual transaction asks first.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    const appWindow = (() => {
      try {
        return getCurrentWindow();
      } catch {
        return null; // Not running inside Tauri (tests, plain browser).
      }
    })();
    appWindow
      ?.onCloseRequested((event) => {
        const { tabs } = useUIStore.getState();
        const staged = tabsWithStagedChanges().length;
        const openTx = tabs.filter((tab) => pendingStatements(tab.id) > 0).length;
        const localTables = unsavedTables(useLocalAnalysisStore.getState());
        if (staged === 0 && openTx === 0 && localTables === 0) return;
        event.preventDefault();
        const reasons = [
          staged > 0 ? i18n.t("shell:app.closeReasonStaged", { count: staged }) : "",
          openTx > 0 ? i18n.t("shell:app.closeReasonOpenTx", { count: openTx }) : "",
          localTables > 0 ? i18n.t("shell:app.closeReasonAnalysis", { count: localTables }) : "",
        ].filter(Boolean);
        useUIStore.getState().showConfirm({
          title: i18n.t("shell:app.closeConfirmTitle"),
          message: i18n.t("shell:app.closeConfirmMessage", { reasons: reasons.join(i18n.t("shell:app.closeReasonJoin")) }),
          variant: "warning",
          icon: "alert",
          confirmText: i18n.t("shell:app.closeConfirmButton"),
          onConfirm: () => void appWindow.destroy(),
        });
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Initial check of connection status on mount
  useEffect(() => {
    let isMounted = true;
    checkInitialStatus().then((status) => {
      if (isMounted && status.is_connected) {
        const initialDb = initialTreeDatabase(status.config, status.server_info);
        void loadDatabases(initialDb).then(() => {
          if (isMounted) reopenSavedTabs(status.config, initialDb);
        });
      }
    });
    return () => {
      isMounted = false;
    };
  }, [checkInitialStatus, loadDatabases]);

  // The explorer shows the database of the tab in use. Only a change of tab moves it, so
  // choosing another database keeps the open tab on screen.
  useEffect(() => {
    const tab = useUIStore.getState().tabs.find((candidate) => candidate.id === activeTabId);
    if (!tab?.database || SERVER_TABS.has(tab.type)) return;
    const schema = useSchemaStore.getState();
    if (tab.database === schema.selectedDatabase || !schema.databases.some((db) => db.name === tab.database)) return;
    schema.setSelectedDatabase(tab.database);
    void schema.loadSchemaObjects(tab.database);
  }, [activeTabId]);

  /** Uncommitted work that leaving the current session would lose, as a message; null when there is none. */
  const pendingWork = (): string | null => {
    const sum = (counts: number[]) => counts.reduce((a, b) => a + b, 0);
    const statements = sum(Object.values(useManualTxStore.getState().pendingByTab));
    if (statements > 0) return i18n.t("connection:messages.pendingTxMessage", { count: statements });
    const edits = sum(Object.values(usePendingChangesStore.getState().stagedByTab).map((staged) => staged.count));
    return edits > 0 ? i18n.t("shell:app.switchPendingEdits", { count: edits }) : null;
  };

  /** Empties the workspace of the session just left; its tabs were saved by `endSession`. */
  const clearWorkspace = () => {
    usePendingChangesStore.getState().clearAll();
    clearSchema();
    resetTabs();
  };

  const handleConnect = async (config: ConnectionConfig) => {
    // Already connected: the current session is only left once the new one works.
    const previous = connectionStatus.is_connected ? connectionStatus.config : undefined;
    if (previous) {
      const pending = pendingWork();
      if (pending) throw new Error(pending);
      endSession();
    }
    try {
      const serverInfo = await connect(config);
      closeConnectModal();
      if (previous) clearWorkspace();
      setSelectedDatabase(null);
      const initialDb = initialTreeDatabase(config, serverInfo);
      await loadDatabases(initialDb);
      reopenSavedTabs(config, initialDb);

      // Record in Recent Work
      recentWorkStorage.saveLastConnection({
        profileId: config.savedConnectionId || `conn-${uid()}`,
        profileName: config.savedConnectionName || config.host,
        environment: config.environment || "local",
        engine: connectionEngine(config),
        filePath: config.file_path,
        // The "main" schema of a file says nothing about the file: keep it out of recent databases.
        database: isFileEngine(connectionEngine(config)) ? undefined : initialDb,
        host: config.host,
        port: config.port,
        user: config.user,
        connectedAt: Date.now(),
      });
    } catch (err) {
      console.error("Connection failed:", err);
      // Still on the previous connection: keep saving its tabs.
      if (previous) restoreSession(previous);
      openBrowserQueries();
      throw err;
    }
  };

  /** Opens another saved connection from the explorer, leaving the current one. */
  const handleSwitchConnection = (profile: SavedConnection) => {
    const pending = pendingWork();
    if (pending) {
      showAlert({ title: t("app.switchPendingTitle"), message: pending, variant: "warning" });
      return;
    }
    const open = async () => {
      try {
        await handleConnect(configFromProfile(profile));
        connectionStorage.markConnected(profile.id);
        bumpProfilesVersion();
      } catch (err) {
        showConfirm({
          title: t("app.switchConnectionErrorTitle", { name: profile.name }),
          message: i18n.t("connection:messages.switchKeepAlive", { error: errorText(err) }),
          variant: "warning",
          icon: "alert",
          confirmText: t("welcome.editConnection"),
          onConfirm: () => openConnectModal(profile),
        });
      }
    };
    if (profile.environment === "production" && usePreferenceStore.getState().confirmProductionActions) {
      showConfirm({
        title: t("welcome.prodConfirmTitle"),
        message: t("welcome.prodConfirmMessage", { name: profile.name }),
        details: t("welcome.prodConfirmDetails"),
        confirmText: t("welcome.prodConfirmButton"),
        variant: "danger",
        icon: "alert",
        onConfirm: () => void open(),
      });
      return;
    }
    void open();
  };

  /** Creates (or reuses) the optional demo database and connects to it. */
  const openDemo = async () => {
    const filePath = await dbService.createDemoDatabase();
    await handleConnect({
      engine: "sqlite",
      file_path: filePath,
      host: "localhost",
      port: 0,
      user: "",
      environment: "local",
      savedConnectionName: t("app.demoName"),
    });
  };

  // Command palette entry ("Abrir base de demostración").
  const demoRequestId = useUIStore((s) => s.demoRequestId);
  useEffect(() => {
    if (demoRequestId === 0) return;
    openDemo().catch((err) =>
      useUIStore.getState().showAlert({
        title: i18n.t("shell:app.demoErrorTitle"),
        message: errorText(err),
        variant: "danger",
      }),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [demoRequestId]);

  const handleDisconnect = async () => {
    endSession();
    await disconnect();
    clearWorkspace();
  };

  const handleRefresh = async () => {
    setIsRefreshing(true);
    try {
      await loadDatabases();
      if (selectedDatabase) {
        await loadSchemaObjects(selectedDatabase, true);
      }
    } finally {
      setIsRefreshing(false);
    }
  };

  // Another database of the same PostgreSQL or SQL Server is another pool, so its tabs
  // cannot stay: each database keeps its own and gets them back.
  const handleSwitchPostgresDatabase = async (targetDb: string) => {
    const previous = connectionStatus.config;
    if (targetDb === (previous?.database?.trim() || defaultServerDatabase(connectionEngine(previous)))) return;
    const pending = pendingWork();
    if (pending) {
      showAlert({ title: t("app.switchPendingTitle"), message: pending, variant: "warning" });
      return;
    }
    endSession();
    // Only the switch itself can fail here; reloading the tree reports its own errors.
    let serverInfo: ServerInfo;
    try {
      serverInfo = await switchPostgresDatabase(targetDb);
    } catch (err) {
      restoreSession(previous);
      showAlert({
        title: t("app.switchPgDbErrorTitle", { db: targetDb }),
        message: errorText(err),
        variant: "danger",
      });
      return;
    }
    clearWorkspace();
    const config = useConnectionStore.getState().connectionStatus.config;
    const initialSchema = initialTreeDatabase(config, serverInfo);
    await loadDatabases(initialSchema);
    reopenSavedTabs(config, initialSchema);
  };

  // Every tab carries its own database, so the open ones stay as they are.
  const handleSelectDatabase = (dbName: string) => {
    setSelectedDatabase(dbName);
    void loadSchemaObjects(dbName);
  };

  const handleOpenCreateTable = (dbName?: string) => {
    openCreateTableModal(resolveDb(dbName));
  };

  const handleOpenImportExcel = (dbName: string, tableName?: string) => {
    openImportModal({ database: dbName, table: tableName });
  };

  const handleTableCreated = async (dbName: string, tableName: string) => {
    await loadSchemaObjects(dbName, true);
    await loadDatabases();
    handleSelectTable(dbName, {
      name: tableName,
      table_type: "BASE TABLE",
      engine: "InnoDB",
    });
  };

  const [tableToRename, setTableToRename] = useState<{ database: string; table: string } | null>(null);
  const [ragnosTarget, setRagnosTarget] = useState<{ database: string; table: string } | null>(null);
  const [tableToDuplicate, setTableToDuplicate] = useState<{ database: string; table: string } | null>(null);

  const handleDropTable = async (dbName: string, tableName: string) => {
    try {
      await dropTable(dbName, tableName);
      const tabId = `table-${dbName}-${tableName}`;
      closeTab(tabId);
    } catch (err) {
      console.error("Failed to drop table:", err);
      showAlert({
        title: t("app.dropTableErrorTitle"),
        message: t("app.dropTableErrorMessage", { table: tableName, db: dbName }),
        details: errorText(err),
        variant: "danger",
        icon: "trash",
      });
    }
  };

  const [tableRefreshTokens, setTableRefreshTokens] = useState<Record<string, number>>({});

  /** Empties a table after an explicit, destructive confirmation (TRUNCATE has no rollback). */
  const handleTruncateTable = (dbName: string, tableName: string) => {
    const { engine } = activeSqlDialect();
    showConfirm({
      title: tTable("contextMenu.truncateConfirmTitle"),
      message: tTable("contextMenu.truncateConfirmMessage", { table: tableName, db: dbName }),
      details: tTable(
        engine === "sqlite"
          ? "contextMenu.truncateConfirmDetailsSqlite"
          : engine === "duckdb"
            ? "contextMenu.truncateConfirmDetailsDuckdb"
            : "contextMenu.truncateConfirmDetails",
      ),
      confirmText: tTable("contextMenu.truncateConfirmButton"),
      variant: "danger",
      icon: "trash",
      onConfirm: async () => {
        try {
          await dbService.truncateTable(dbName, tableName);
          await loadSchemaObjects(dbName, true);
          const tableKey = `${dbName}.${tableName}`;
          setTableRefreshTokens((prev) => ({ ...prev, [tableKey]: (prev[tableKey] ?? 0) + 1 }));
          showAlert({
            title: tTable("contextMenu.truncateConfirmTitle"),
            message: tTable("contextMenu.truncateSuccess", { table: tableName }),
            variant: "info",
            icon: "info",
          });
        } catch (err) {
          showAlert({
            title: tTable("contextMenu.truncateErrorTitle"),
            message: tTable("contextMenu.truncateErrorMessage", { table: tableName, db: dbName }),
            details: errorText(err),
            variant: "danger",
            icon: "trash",
          });
        }
      },
    });
  };

  /** Drops a database (on PostgreSQL/Oracle, a schema/user with CASCADE) after a destructive confirmation. */
  const handleDropDatabase = (dbName: string) => {
    const engine = activeSqlDialect().engine;
    const isSchemaEngine = managesSchemas(engine);
    showConfirm({
      title: t(isSchemaEngine ? "app.dropSchemaTitle" : "app.dropDatabaseTitle"),
      message: t(isSchemaEngine ? "app.dropSchemaMessage" : "app.dropDatabaseMessage", { db: dbName }),
      details: dropDatabaseSql(engine, dbName),
      confirmText: t(isSchemaEngine ? "app.dropSchemaConfirm" : "app.dropDatabaseConfirm"),
      variant: "danger",
      icon: "trash",
      onConfirm: async () => {
        try {
          await dbService.executeConfirmedQuery(dropDatabaseSql(engine, dbName));
          useUIStore
            .getState()
            .tabs.filter((tab) => tab.database === dbName)
            .forEach((tab) => closeTab(tab.id));
          if (useSchemaStore.getState().selectedDatabase === dbName) setSelectedDatabase(null);
          await loadDatabases();
        } catch (err) {
          showAlert({
            title: t(isSchemaEngine ? "app.dropSchemaTitle" : "app.dropDatabaseTitle"),
            message: t("app.dropDatabaseError", { db: dbName }),
            details: errorText(err),
            variant: "danger",
            icon: "trash",
          });
        }
      },
    });
  };

  const handleSelectTable = (dbName: string, table: TableMetadata) => {
    const tabId = `table-${dbName}-${table.name}`;
    openTab({
      id: tabId,
      title: table.name,
      type: "table",
      database: dbName,
      tableName: table.name,
    });
    setSelectedDatabase(dbName);
    recentWorkStorage.recordTableOpened(dbName, table.name);
  };

  const handleSelectRoutine = (
    dbName: string,
    routineName: string,
    routineType: "PROCEDURE" | "FUNCTION" | "PACKAGE",
  ) => {
    const tabId = `routine-${dbName}-${routineName}`;
    openTab({
      id: tabId,
      title: routineName,
      type: "routine",
      database: dbName,
      routineName,
      routineType,
    });
    setSelectedDatabase(dbName);
  };

  const handleSelectTrigger = (dbName: string, triggerName: string, triggerTable?: string) => {
    const tabId = triggerTable
      ? `trigger-${dbName}-${triggerTable}-${triggerName}`
      : `trigger-${dbName}-${triggerName}`;
    openTab({
      id: tabId,
      title: triggerName,
      type: "trigger",
      database: dbName,
      triggerName,
      triggerTable,
    });
    setSelectedDatabase(dbName);
  };

  const handleOpenCreateRoutine = (
    dbName: string,
    routineType: "PROCEDURE" | "FUNCTION" | "PACKAGE",
  ) => {
    const defaultName =
      routineType === "PROCEDURE"
        ? proposedName("procedure")
        : routineType === "PACKAGE"
          ? proposedName("package")
          : proposedName("function");
    const tabId = `routine-${dbName}-${uid()}`;
    openTab({
      id: tabId,
      title: defaultName,
      type: "routine",
      database: dbName,
      routineName: defaultName,
      routineType,
    });
  };

  const handleOpenCreateTrigger = (dbName: string, tableName?: string) => {
    const defaultName = tableName
      ? `trg_${tableName}_before_insert`
      : proposedName("trigger");
    const tabId = `trigger-${dbName}-${uid()}`;
    openTab({
      id: tabId,
      title: defaultName,
      type: "trigger",
      database: dbName,
      tableName: tableName,
      triggerName: defaultName,
    });
  };

  const handleNewQueryTab = (initialSql?: string, dbName?: string) => {
    // The table selected in the explorer is the one shown by the active tab.
    const focusedTab = tabs.find((tab) => tab.id === activeTabId);
    // In an object browser tab, the table selected in its list.
    const focusedTableName =
      focusedTab?.tableName ||
      (focusedTab?.type === "objects" ? getObjectBrowserSelection(focusedTab.id) : null);
    // Unless the explorer has moved on to another database.
    const targetDb = dbName || selectedDatabase || focusedTab?.database;
    const focusedTable =
      focusedTableName && focusedTab?.database && targetDb === focusedTab.database
        ? { db: focusedTab.database, table: focusedTableName }
        : null;
    const currentDb =
      dbName ||
      focusedTable?.db ||
      selectedDatabase ||
      (databases.length > 0 ? databases[0].name : "information_schema");
    const queryCount = tabs.filter((tab) => tab.type === "query").length + 1;
    const tabId = `query-${uid()}`;
    const initialTbl =
      focusedTable?.table ||
      (tables[currentDb] && tables[currentDb].length > 0
        ? tables[currentDb][0].name
        : "");
    const dialect = activeSqlDialect();
    // The starter query is generated here, so show it already formatted.
    const defaultSql =
      initialSql ||
      formatGeneratedSql(
        initialTbl
          ? previewSelectSql(dialect, qualifiedTable(dialect, currentDb, initialTbl))
          : dialect.sessionInfoQuery,
      );

    openTab({
      id: tabId,
      ...keyedTitle("shell:app.queryTabTitle", { n: queryCount }),
      type: "query",
      database: currentDb,
      queryContent: defaultSql,
    });
  };

  /** Database an action targets: the given one, else the selected one, else the first available. */
  const resolveDb = (dbName?: string) => dbName || selectedDatabase || databases[0]?.name || "test";

  /** Opens (or focuses) a per-database tab and makes that database the active one. */
  const openDbTab = (
    type: OpenTab["type"],
    labelKey: string,
    dbName?: string,
    extra: Partial<OpenTab> & { idPrefix?: string; idSuffix?: string } = {},
  ) => {
    const targetDb = resolveDb(dbName);
    const { idPrefix = type, idSuffix = "", ...rest } = extra;
    openTab({
      id: `${idPrefix}-${targetDb}${idSuffix}`,
      ...keyedTitle(labelKey, undefined, ` (${targetDb})`),
      type,
      database: targetDb,
      ...rest,
    });
    setSelectedDatabase(targetDb);
  };

  // P3 Diagnostic & Administration Tab Handlers
  const handleOpenDashboard = (dbName?: string) => openDbTab("dashboard", "shell:app.tabTitles.dashboard", dbName);
  const handleOpenHealth = (dbName?: string) => openDbTab("health", "shell:app.tabTitles.health", dbName);
  const handleOpenIndexAdvisor = (dbName?: string) => openDbTab("advisor", "shell:app.tabTitles.indexAdvisor", dbName);
  const handleOpenOperations = (dbName?: string) => openDbTab("operations", "shell:app.tabTitles.operations", dbName);
  const handleOpenErDiagram = (dbName?: string) => openDbTab("er", "shell:app.tabTitles.er", dbName);
  const handleOpenTablesOverview = (dbName?: string) => openDbTab("tables_overview", "shell:app.tabTitles.tables", dbName, { idPrefix: "tables-overview" });
  const handleOpenAgent = (dbName?: string) => openDbTab("agent", "shell:app.tabTitles.agent", dbName);
  // Accounts are server-wide: a single tab, opened with the database used to add scopes.
  const handleOpenUsers = (dbName?: string) =>
    openTab({ id: "users", ...keyedTitle("shell:app.tabTitles.users"), type: "users", database: resolveDb(dbName) });
  const handleOpenLocks = (dbName?: string) =>
    openTab({ id: "locks", ...keyedTitle("shell:app.tabTitles.locks"), type: "locks", database: resolveDb(dbName) });

  const handleOpenSlowQuery = (
    dbName?: string,
    initialSql?: string,
    initialView?: "custom" | "server_log",
  ) =>
    openDbTab("slow_query", "shell:app.tabTitles.slowQuery", dbName, {
      idPrefix: "slow-query",
      idSuffix: `-${uid()}`,
      queryContent: initialSql || "",
      initialView,
    });

  const handleOpenSchemaDiff = (sourceDb?: string, targetDb?: string) => {
    const sDb = resolveDb(sourceDb);
    const tDb =
      targetDb ||
      (databases.length > 1
        ? // Preferir otra base de usuario; los esquemas del sistema solo como último recurso.
          databases.find(
            (d) =>
              d.name !== sDb &&
              !["information_schema", "mysql", "performance_schema", "sys"].includes(d.name.toLowerCase()),
          )?.name ||
          databases.find((d) => d.name !== sDb)?.name ||
          sDb
        : sDb);
    const tabId = `diff-${sDb}-vs-${tDb}-${uid()}`;
    openTab({
      id: tabId,
      ...keyedTitle("shell:app.tabTitles.schemaDiff", { source: sDb, target: tDb }),
      type: "diff",
      database: sDb,
      targetDatabase: tDb,
    });
  };

  const handleOpenDataCompare = (dbName?: string, tableName?: string) => {
    openTab({
      id: `data-diff-${uid()}`,
      ...(tableName
        ? keyedTitle("shell:app.tabTitles.dataCompareTable", { table: tableName })
        : keyedTitle("shell:app.tabTitles.dataCompare")),
      type: "data_diff",
      database: resolveDb(dbName),
      tableName,
    });
  };

  const handleOpenDataTransfer = (dbName?: string) => {
    openTab({
      id: `data-transfer-${uid()}`,
      ...keyedTitle("shell:app.tabTitles.dataTransfer"),
      type: "data_transfer",
      database: resolveDb(dbName),
    });
  };

  const handleOpenReports = (dbName?: string) => {
    if (dbName) setSelectedDatabase(dbName);
    openReportsModal();
  };

  // Database-scoped tools shared by the header menu and the sidebar. Gated tools the
  // engine does not support are left out.
  const dbTools = buildDbTools({
    dashboard: gate("dashboard", handleOpenDashboard),
    health: gate("healthMonitor", handleOpenHealth),
    locks: gate("locksInspector", handleOpenLocks),
    slowQuery: gate("slowQueryAnalyzer", (db: string) => handleOpenSlowQuery(db)),
    indexAdvisor: gate("indexAdvisor", handleOpenIndexAdvisor),
    operations: gate("tableMaintenance", handleOpenOperations),
    schemaDiff: gate("schemaDiff", (db: string) => handleOpenSchemaDiff(db)),
    erDiagram: handleOpenErDiagram,
    tablesOverview: gate("tableStorageDetails", handleOpenTablesOverview),
    dataCompare: (db) => handleOpenDataCompare(db),
    dataTransfer: (db) => handleOpenDataTransfer(db),
    backupRestore: (db) => openBackupRestoreModal({ targetDatabase: db, tab: "backup" }),
    sqlExport: gate("sqlDump", (db: string) => openSqlExportModal({ database: db })),
    dataMasking: gate("sqlDump", (db: string) => useUIStore.getState().openDataMaskingModal(db)),
    localAnalysis: showLocalAnalysis,
    users: gate("users", handleOpenUsers),
    agent: gate("databaseAgent", handleOpenAgent),
    reports: gate("databaseReports", handleOpenReports),
  });

  const activeTab = tabs.find((t) => t.id === activeTabId);
  const bringTarget = useLocalAnalysisStore((state) => state.bring);

  return (
    <div
      className="pyro-workbench flex flex-col h-screen w-screen overflow-hidden transition-colors bg-canvas text-fg"
    >
      {/* Top Application Header */}
      <Header
        connectionStatus={connectionStatus}
        onDisconnect={handleDisconnect}
        onRefresh={handleRefresh}
        onToggleSidebar={() =>
          setIsSidebarCollapsed((prev: boolean) => {
            const next = !prev;
            try {
              localStorage.setItem("pyro_sidebar_collapsed", String(next));
            } catch {}
            return next;
          })
        }
        isSidebarCollapsed={isSidebarCollapsed}
        onNewQuery={connectionStatus.is_connected ? () => handleNewQueryTab() : undefined}
        dbTools={dbTools}
        activeDatabase={selectedDatabase}
        isRefreshing={isRefreshing}
      />

      {/* Main Workspace (Sidebar + Tabs & Content) */}
      <div className="flex-1 flex overflow-hidden">
        {/* Hierarchical Sidebar */}
        {connectionStatus.is_connected && !isSidebarCollapsed && (
          <>
            <div style={{ width: `${sidebarWidth}px` }} className="shrink-0 h-full">
              <Sidebar
                width={sidebarWidth}
                onCollapse={() => {
                  setIsSidebarCollapsed(true);
                  try {
                    localStorage.setItem("pyro_sidebar_collapsed", "true");
                  } catch {}
                }}
                databases={databases}
                selectedDatabase={selectedDatabase}
                onSelectDatabase={handleSelectDatabase}
                onSwitchPostgresDatabase={handleSwitchPostgresDatabase}
                onSwitchConnection={handleSwitchConnection}
                onRefresh={handleRefresh}
                isRefreshing={isRefreshing}
                onDisconnect={handleDisconnect}
                onSelectTable={handleSelectTable}
                onSelectRoutine={handleSelectRoutine}
                onSelectTrigger={handleSelectTrigger}
                onNewQueryTab={handleNewQueryTab}
                onOpenCreateDatabase={gate("databaseManagement", openCreateDatabaseModal)}
                onDropDatabase={gate("databaseManagement", handleDropDatabase)}
                onOpenCreateTable={handleOpenCreateTable}
                onOpenImportExcel={(db, tbl) =>
                  openImportModal({ database: db, table: tbl })
                }
                onOpenSqlExport={gate("sqlDump", (db: string, tbl?: string) =>
                  openSqlExportModal({ database: db, table: tbl }),
                )}
                onDropTable={handleDropTable}
                onRenameTable={(database, table) => setTableToRename({ database, table })}
                onDuplicateTable={(database, table) => setTableToDuplicate({ database, table })}
                onGenerateRagnos={(database, table) => setRagnosTarget({ database, table })}
                onTruncateTable={handleTruncateTable}
                onOpenCreateRoutine={gate("routines", handleOpenCreateRoutine)}
                onOpenCreateTrigger={handleOpenCreateTrigger}
                dbTools={dbTools}
                activeTable={
                  activeTab?.tableName
                    ? `${activeTab.database}.${activeTab.tableName}`
                    : undefined
                }
                activeRoutine={
                  activeTab?.routineName
                    ? `${activeTab.database}.${activeTab.routineName}`
                    : undefined
                }
                activeTrigger={
                  activeTab?.triggerName
                    ? activeTab.triggerTable
                      ? `${activeTab.database}.${activeTab.triggerTable}.${activeTab.triggerName}`
                      : `${activeTab.database}.${activeTab.triggerName}`
                    : undefined
                }
                isDbListLoading={isDbListLoading}
              />
            </div>
            {/* Splitter Drag Handle */}
            <div
              onMouseDown={handleSidebarSplitterMouseDown}
              title={t("app.splitterTitle")}
              className={`w-1 hover:w-1.5 active:w-1.5 cursor-col-resize transition-all select-none shrink-0 z-20 bg-line hover:bg-accent/50 active:bg-accent`}
            />
          </>
        )}

        {/* Center Canvas */}
        <div
          className={`flex-1 flex flex-col overflow-hidden transition-colors bg-canvas`}
        >
          {/* Tab Bar */}
          {tabs.length > 0 && (
            <TabManager
              tabs={tabs}
              activeTabId={activeTabId}
              onSelectTab={handleSelectTab}
              splitTabId={isSplitView ? splitTabId : null}
              onSplitTab={isWideLayout ? setSplitTabId : undefined}
              onCloseTab={closeTab}
              onCloseOtherTabs={closeOtherTabs}
              onCloseTabsToRight={closeTabsToTheRight}
              onCloseTabsToLeft={closeTabsToTheLeft}
              onCloseAllTabs={clearTabs}
              onReorderTabs={reorderTabs}
              onDuplicateTab={duplicateTab}
              onRenameTab={renameTab}
              onNewQueryTab={connectionStatus.is_connected ? () => handleNewQueryTab() : undefined}
              onShowHome={!connectionStatus.is_connected && activeTab ? () => setActiveTabId(null) : undefined}
            />
          )}

          {/* Tab Content or Welcome Screen */}
          <main className={`flex-1 overflow-hidden relative flex ${isSplitView ? "flex-row" : "flex-col"}`}>
            {/* The local analysis stays open while the connections are on screen. */}
            {!activeTab && (
              <WelcomeView
                onOpenConnectModal={(p) => openConnectModal(p)}
                isConnected={connectionStatus.is_connected}
                databasesCount={databases.length}
                onQuickConnect={handleConnect}
                profilesVersion={profilesVersion}
                onNewQuery={() => handleNewQueryTab()}
              />
            )}
            {tabs.map((tab) => {
                const isActive = tab.id === activeTabId;
                const isSplit = isSplitView && tab.id === splitTabId;
                const tabTableMeta =
                  tab.type === "table" && tab.tableName
                    ? (tables[tab.database] || []).find(
                        (tbl) => tbl.name === tab.tableName,
                      ) || {
                        name: tab.tableName,
                        table_type: "BASE TABLE",
                      }
                    : null;

                return (
                  <div
                    key={tab.id}
                    className={`h-full flex flex-col ${
                      isSplitView ? "flex-1 basis-0 min-w-0" : "w-full"
                    } ${isActive ? "order-1" : isSplit ? "order-2 border-l border-line" : "hidden"}`}
                  >
                    <TabIdContext.Provider value={tab.id}>
                    <ErrorBoundary
                      fallbackTitle={t("app.tabErrorTitle", { title: tabTitle(tab) })}
                      onClose={() => closeTab(tab.id)}
                    >
                      <React.Suspense fallback={<div className="flex h-full w-full items-center justify-center p-8"><Spinner className="w-6 h-6" /></div>}>
                        {tab.type === "query" && (
                          <QueryEditorTab
                            tabId={tab.id}
                            savedQueryId={tab.savedQueryId}
                            pendingFolder={tab.pendingFolder}
                            database={tab.database}
                            initialQuery={tab.queryContent}
                            autoRun={tab.autoRun}
                            onQueryChange={(newQuery) =>
                              updateTabQuery(tab.id, newQuery)
                            }
                            initialCursor={tab.cursorPos}
                            onCursorChange={(pos) => updateTabCursor(tab.id, pos)}
                          />
                        )}
                        {tab.type === "table" && tabTableMeta && (
                          <TableViewer
                            database={tab.database}
                            table={tabTableMeta}
                            initialFilter={tab.initialFilter}
                            refreshToken={tableRefreshTokens[`${tab.database}.${tabTableMeta.name}`]}
                            onRefreshTable={() => loadSchemaObjects(tab.database, true)}
                            onTableDeleted={handleDropTable}
                            onOpenCreateTrigger={handleOpenCreateTrigger}
                          />
                        )}
                        {tab.type === "objects" && tab.objectKind && (
                          <ObjectBrowserTab
                            database={tab.database}
                            kind={tab.objectKind}
                            connectionId={activeSavedConnectionId(connectionStatus.config)}
                            onOpenTable={handleSelectTable}
                            onCreateTable={handleOpenCreateTable}
                            onDropTable={handleDropTable}
                            onOpenRoutine={handleSelectRoutine}
                            onCreateRoutine={handleOpenCreateRoutine}
                            tableMenu={{
                              onNewQuery: handleNewQueryTab,
                              onCreateTrigger: handleOpenCreateTrigger,
                              onImport: (db, tbl) => openImportModal({ database: db, table: tbl }),
                              onExport: gate("sqlDump", (db: string, tbl?: string) =>
                                openSqlExportModal({ database: db, table: tbl }),
                              ),
                              onRename: (database, table) => setTableToRename({ database, table }),
                              onDuplicate: (database, table) => setTableToDuplicate({ database, table }),
                              onGenerateRagnos: (database, table) => setRagnosTarget({ database, table }),
                              onTruncate: handleTruncateTable,
                            }}
                          />
                        )}
                        {tab.type === "tables_overview" && (
                          <DatabaseTablesOverviewTab
                            database={tab.database}
                            onOpenTableData={(tblName) =>
                              handleSelectTable(tab.database, {
                                name: tblName,
                                table_type: "BASE TABLE",
                              })
                            }
                            onOpenCreateTable={handleOpenCreateTable}
                            onOpenImportExcel={handleOpenImportExcel}
                            onOpenSqlExport={(db, tbl) =>
                              openSqlExportModal({ database: db, table: tbl })
                            }
                            onOpenOperations={() => handleOpenOperations(tab.database)}
                          />
                        )}
                        {tab.type === "routine" && tab.routineName && (
                          <RoutineEditorTab
                            database={tab.database}
                            routineName={tab.routineName}
                            routineType={tab.routineType || "PROCEDURE"}
                            onRoutineDeleted={() => {
                              closeTab(tab.id);
                              loadSchemaObjects(tab.database);
                            }}
                          />
                        )}
                        {tab.type === "trigger" && tab.triggerName && (
                          <TriggerEditorTab
                            database={tab.database}
                            triggerName={tab.triggerName}
                            triggerTable={tab.triggerTable}
                            initialTableName={tab.tableName}
                            onTriggerDeleted={() => {
                              closeTab(tab.id);
                              loadSchemaObjects(tab.database);
                            }}
                          />
                        )}
                        {tab.type === "dashboard" && (
                          <DashboardTab
                            database={tab.database}
                            onOpenSlowQuery={(view) =>
                              handleOpenSlowQuery(tab.database, undefined, view)
                            }
                            onOpenTablesOverview={() => handleOpenTablesOverview(tab.database)}
                            onOpenLocks={() => handleOpenLocks(tab.database)}
                          />
                        )}
                        {tab.type === "users" && <UserManagerTab database={tab.database} />}
                        {tab.type === "locks" && <LocksInspectorTab database={tab.database} />}
                        {tab.type === "health" && (
                          <HealthMonitorTab
                            database={tab.database}
                            onOpenSlowQuery={() => handleOpenSlowQuery(tab.database)}
                            onOpenAdvisor={() => handleOpenIndexAdvisor(tab.database)}
                            onOpenOperations={() => handleOpenOperations(tab.database)}
                          />
                        )}
                        {tab.type === "slow_query" && (
                          <SlowQueryAnalyzerTab
                            database={tab.database}
                            initialSql={tab.queryContent}
                            initialView={tab.initialView}
                          />
                        )}
                        {tab.type === "advisor" && (
                          <IndexAdvisorTab
                            database={tab.database}
                            onOpenQueryWithSql={(sql) =>
                              handleNewQueryTab(sql, tab.database)
                            }
                          />
                        )}
                        {tab.type === "er" && <ErDiagramTab database={tab.database} />}
                        {tab.type === "data_diff" && (
                          <DataCompareTab database={tab.database} tableName={tab.tableName} />
                        )}
                        {tab.type === "data_transfer" && (
                          <DataTransferTab initialSourceDb={tab.database} />
                        )}
                        {tab.type === "diff" && (
                          <SchemaDiffTab
                            initialSourceDb={tab.database}
                            initialTargetDb={tab.targetDatabase}
                            databases={databases}
                            onExecuteMigration={(sql, target) =>
                              handleNewQueryTab(sql, target || tab.targetDatabase || tab.database)
                            }
                          />
                        )}
                        {tab.type === "operations" && (
                          <DatabaseOperationsTab
                            database={tab.database}
                            tables={tables[tab.database] || []}
                            onRefreshDatabase={() => loadSchemaObjects(tab.database, true)}
                          />
                        )}
                        {tab.type === "local_analysis" && <LocalAnalysisTab />}
                        {tab.type === "agent" && (
                          <DatabaseAgentTab
                            database={tab.database}
                            onOpenQuery={(sql) => handleNewQueryTab(sql, tab.database)}
                          />
                        )}
                      </React.Suspense>
                    </ErrorBoundary>
                    </TabIdContext.Provider>
                  </div>
                );
              })}
          </main>
        </div>
      </div>

      {/* Status Footer */}
      <StatusFooter
        connectionStatus={connectionStatus}
        activeDatabase={selectedDatabase || undefined}
        activeTable={
          activeTab?.tableName || activeTab?.routineName || activeTab?.triggerName
        }
      />

      {/* Connection Dialog Modal (Static for instant opening) */}
      <ConnectionModal
        isOpen={isConnectModalOpen}
        onClose={closeConnectModal}
        onConnect={handleConnect}
        onTest={testConnection}
        isConnecting={isConnecting}
        initialProfile={selectedProfileForModal}
        startNew={connectModalStartNew}
        onProfilesUpdated={bumpProfilesVersion}
      />

      {/* Global Command Palette (Static for instant keyboard shortcut) */}
      <CommandPalette />

      <React.Suspense fallback={null}>
        <OnboardingWizard
          isOpen={isOnboardingOpen}
          onClose={() => {
            closeOnboarding();
            usePreferenceStore.getState().setOnboardingCompleted(true);
          }}
          onNewConnection={() => openConnectModal("new")}
          onOpenDemo={openDemo}
        />

        {/* Create Table Wizard Modal */}
        {isCreateTableModalOpen && createTableDbName && (
          <CreateTableModal
            isOpen={isCreateTableModalOpen}
            onClose={closeCreateTableModal}
            database={createTableDbName}
            onTableCreated={handleTableCreated}
          />
        )}

        <RenameTableModal
          target={tableToRename}
          onClose={() => setTableToRename(null)}
          onRenamed={async (database, oldName) => {
            closeTab(`table-${database}-${oldName}`);
            await loadSchemaObjects(database, true);
          }}
        />

        {bringTarget && <BringRowsModal target={bringTarget} />}

        {ragnosTarget && (
          <RagnosDatasetModal target={ragnosTarget} onClose={() => setRagnosTarget(null)} />
        )}

        <DuplicateTableModal
          target={tableToDuplicate}
          existingNames={tableToDuplicate ? (tables[tableToDuplicate.database] || []).map((t) => t.name) : []}
          onClose={() => setTableToDuplicate(null)}
          onDuplicated={async (database) => {
            await loadSchemaObjects(database, true);
          }}
        />

        {/* Create Database Wizard Modal */}
        <CreateDatabaseModal
          isOpen={isCreateDatabaseModalOpen}
          onClose={closeCreateDatabaseModal}
          onDatabaseCreated={async (newDbName) => {
            await loadDatabases();
            setSelectedDatabase(newDbName);
            await loadSchemaObjects(newDbName, true);
          }}
        />

        {/* Excel Import Modal */}
        {isImportModalOpen && importTarget && (
          <ExcelImportModal
            isOpen={isImportModalOpen}
            onClose={closeImportModal}
            database={importTarget.database}
            table={importTarget.table}
            onImportComplete={async () => {
              await loadSchemaObjects(importTarget.database, true);
              await loadDatabases();
            }}
          />
        )}

        {/* SQL Dump Export Modal */}
        {isSqlExportModalOpen && sqlExportTarget && (
          <SqlExportModal
            isOpen={isSqlExportModalOpen}
            onClose={closeSqlExportModal}
            database={sqlExportTarget.database}
            table={sqlExportTarget.table}
          />
        )}

        {/* Masked export (Roadmap V3 · Fase 3) */}
        {dataMaskingDatabase && (
          <DataMaskingModal
            isOpen
            onClose={() => useUIStore.getState().closeDataMaskingModal()}
            database={dataMaskingDatabase}
          />
        )}

        {/* Backup and Restore Database Modal */}
        <BackupRestoreModal />

        {/* Smart Search Modal */}
        <SmartSearchModal
          isOpen={isSmartSearchOpen}
          onClose={closeSmartSearch}
          database={resolveDb()}
          onOpenTable={(tbl) =>
            handleSelectTable(resolveDb(), {
              name: tbl,
              table_type: "BASE TABLE",
            })
          }
          onOpenQuery={(sql) => handleNewQueryTab(sql, selectedDatabase || undefined)}
        />

        {/* Database Reports Modal */}
        <DatabaseReportsModal
          isOpen={isReportsModalOpen}
          onClose={closeReportsModal}
          database={resolveDb()}
        />

        <AuditLogModal
          isOpen={isAuditLogOpen}
          onClose={closeAuditLog}
        />

        <AboutModal isOpen={isAboutModalOpen} onClose={closeAboutModal} />

        {/* Shortcuts & Productivity Help Modal */}
        <ShortcutsModal
          isOpen={isShortcutsModalOpen}
          onClose={closeShortcutsModal}
        />

        {/* Settings & User Preferences Modal */}
        <SettingsModal
          isOpen={isSettingsModalOpen}
          onClose={closeSettingsModal}
        />

        {/* Global Saved Queries Modal */}
        <FavoritesModal
          isOpen={isFavoritesModalOpen}
          onClose={closeFavoritesModal}
          initialQueryToSave={favoritesInitialSql ?? undefined}
          defaultConnectionId={activeSavedConnectionId(connectionStatus.config)}
          defaultDatabase={selectedDatabase || undefined}
        />

        {/* Global Query History Modal */}
        <QueryHistoryModal
          isOpen={isHistoryModalOpen}
          onClose={closeHistoryModal}
          currentDatabase={selectedDatabase || undefined}
        />

        {/* Global Snippets Modal */}
        <SnippetsModal
          isOpen={isSnippetsModalOpen}
          onClose={closeSnippetsModal}
        />

        {/* Auto-Update Notification & Progress Modal */}
        <UpdateModal />
      </React.Suspense>

      {/* Global Alert / Confirm Modal */}
      {activeDialog && (
        <ConfirmModal
          isOpen={true}
          title={activeDialog.title}
          message={activeDialog.message}
          details={activeDialog.details}
          confirmText={activeDialog.confirmText}
          cancelText={activeDialog.cancelText}
          variant={activeDialog.variant}
          icon={activeDialog.icon}
          hideCancel={activeDialog.hideCancel}
          defaultAction={activeDialog.defaultAction}
          secondaryAction={
            activeDialog.secondaryAction && {
              text: activeDialog.secondaryAction.text,
              danger: activeDialog.secondaryAction.danger,
              onClick: () => {
                closeDialog();
                activeDialog.secondaryAction?.onClick();
              },
            }
          }
          onConfirm={() => {
            // ConfirmModal invokes onClose right after onConfirm; mark it so
            // the cancel callback does not fire and chained dialogs survive.
            dialogConfirmedRef.current = true;
            closeDialog();
            try {
              activeDialog.onConfirm?.();
            } finally {
              // If onConfirm throws, ConfirmModal never calls onClose: reset here
              // too, or the next dialog's Cancel would be swallowed. Deferred so the
              // synchronous onClose that follows a normal confirm still sees the flag.
              queueMicrotask(() => {
                dialogConfirmedRef.current = false;
              });
            }
          }}
          onClose={() => {
            if (dialogConfirmedRef.current) {
              dialogConfirmedRef.current = false;
              return;
            }
            if (activeDialog.onClose) {
              activeDialog.onClose();
            }
            closeDialog();
          }}
        />
      )}
    </div>
  );
};

export default App;
