import { create } from "zustand";
import i18n from "../i18n";
import type { OpenTab, SavedConnection } from "../types/database";
import { useSchemaStore } from "./schemaStore";
import { pendingStatements } from "./manualTxStore";
import { applyStagedChanges, discardStagedChanges, stagedChanges } from "./pendingChangesStore";
import { uid } from "../utils/uid";
import { errorText } from "../utils/errors";
import { plainTitle, tabTitle } from "../utils/tabTitle";

export interface DialogOptions {
  title: string;
  message: string;
  details?: string;
  confirmText?: string;
  cancelText?: string;
  variant?: "danger" | "warning" | "primary" | "info";
  icon?: "trash" | "alert" | "info";
  hideCancel?: boolean;
  onConfirm?: () => void;
  onClose?: () => void;
  /** Optional third button (secondary style), e.g. «Aplicar y cerrar». */
  secondaryAction?: { text: string; onClick: () => void };
}

interface UIState {
  tabs: OpenTab[];
  activeTabId: string | null;
  recentlyClosedTabs: OpenTab[];
  profilesVersion: number;

  // Command Palette
  isCommandPaletteOpen: boolean;

  // Modals state
  isConnectModalOpen: boolean;
  selectedProfileForModal?: SavedConnection;
  connectModalStartNew: boolean;
  isCreateTableModalOpen: boolean;
  createTableDbName: string | null;
  isCreateDatabaseModalOpen: boolean;
  isImportModalOpen: boolean;
  importTarget: { database: string; table?: string } | null;
  isSqlExportModalOpen: boolean;
  sqlExportTarget: { database: string; table?: string } | null;
  /** Database of the masked-export modal (Roadmap V3 · Fase 3); null when closed. */
  dataMaskingDatabase: string | null;
  isBackupRestoreModalOpen: boolean;
  backupRestoreInitialTab: "backup" | "restore";
  backupRestoreTargetDatabase: string | null;
  isSettingsModalOpen: boolean;
  settingsModalInitialTab: "appearance" | "database" | "workspace" | "editor" | "ai" | "shortcuts" | "about";

  // Global Dialog (Alert / Confirm)
  activeDialog: DialogOptions | null;

  // Actions
  setActiveTabId: (id: string | null) => void;
  openTab: (tab: OpenTab) => void;
  closeTab: (id: string, force?: boolean) => void;
  closeOtherTabs: (id: string) => void;
  closeTabsToTheRight: (id: string) => void;
  closeTabsToTheLeft: (id: string) => void;
  closeTabsNotInDatabase: (database: string) => void;
  reopenLastClosedTab: () => void;
  togglePinTab: (id: string) => void;
  setTabModified: (id: string, isModified: boolean) => void;
  reorderTabs: (startIndex: number, endIndex: number) => void;
  duplicateTab: (id: string) => void;
  renameTab: (id: string, newTitle: string) => void;
  linkTabToSavedQuery: (id: string, savedQueryId: string, title: string) => void;
  updateTabQuery: (id: string, queryContent: string) => void;
  updateTabCursor: (id: string, cursorPos: number) => void;
  clearTabs: () => void;

  openCommandPalette: () => void;
  closeCommandPalette: () => void;
  toggleCommandPalette: () => void;

  isShortcutsModalOpen: boolean;
  isAuditLogOpen: boolean;
  isOnboardingOpen: boolean;
  openOnboarding: () => void;
  closeOnboarding: () => void;
  /** Bumped to ask App to open the demo database (from outside App). */
  demoRequestId: number;
  requestDemo: () => void;
  openAuditLog: () => void;
  closeAuditLog: () => void;
  openShortcutsModal: () => void;
  closeShortcutsModal: () => void;
  toggleShortcutsModal: () => void;

  isAboutModalOpen: boolean;
  openAboutModal: () => void;
  closeAboutModal: () => void;

  isFavoritesModalOpen: boolean;
  favoritesInitialSql: string | null;
  openFavoritesModal: (initialSql?: string) => void;
  closeFavoritesModal: () => void;

  isHistoryModalOpen: boolean;
  openHistoryModal: () => void;
  closeHistoryModal: () => void;

  isSnippetsModalOpen: boolean;
  openSnippetsModal: () => void;
  closeSnippetsModal: () => void;

  openConnectModal: (target?: SavedConnection | "new") => void;
  closeConnectModal: () => void;

  openCreateTableModal: (dbName: string) => void;
  closeCreateTableModal: () => void;

  openCreateDatabaseModal: () => void;
  closeCreateDatabaseModal: () => void;

  openImportModal: (target: { database: string; table?: string }) => void;
  closeImportModal: () => void;

  openSqlExportModal: (target: { database: string; table?: string }) => void;
  closeSqlExportModal: () => void;
  openDataMaskingModal: (database: string) => void;
  closeDataMaskingModal: () => void;

  openBackupRestoreModal: (options?: {
    tab?: "backup" | "restore";
    targetDatabase?: string;
  }) => void;
  closeBackupRestoreModal: () => void;

  openSettingsModal: (tab?: "appearance" | "database" | "workspace" | "editor" | "ai" | "shortcuts" | "about") => void;
  closeSettingsModal: () => void;

  showAlert: (options: {
    title: string;
    message: string;
    details?: string;
    variant?: "danger" | "warning" | "primary" | "info";
    icon?: "trash" | "alert" | "info";
    confirmText?: string;
    onConfirm?: () => void;
  }) => void;

  showConfirm: (options: {
    title: string;
    message: string;
    details?: string;
    variant?: "danger" | "warning" | "primary" | "info";
    icon?: "trash" | "alert" | "info";
    confirmText?: string;
    cancelText?: string;
    onConfirm: () => void;
    onCancel?: () => void;
    secondaryAction?: { text: string; onClick: () => void };
  }) => void;

  closeDialog: () => void;

  bumpProfilesVersion: () => void;
}

/**
 * Runs a bulk tab close, asking first if any of the closing tabs has staged grid
 * edits or an uncommitted manual transaction (same checks as `closeTab`).
 */
function confirmBulkClose(removedTabs: OpenTab[], showConfirm: UIState["showConfirm"], proceed: () => void) {
  const staged = removedTabs.reduce((n, t) => n + stagedChanges(t.id), 0);
  const uncommitted = removedTabs.reduce((n, t) => n + pendingStatements(t.id), 0);
  const close = () => {
    removedTabs.forEach((t) => discardStagedChanges(t.id));
    proceed();
  };
  if (staged === 0 && uncommitted === 0) {
    close();
    return;
  }
  const parts: string[] = [];
  if (staged > 0) parts.push(i18n.t("messages:tabs.stagedPart", { count: staged }));
  if (uncommitted > 0) parts.push(i18n.t("messages:tabs.uncommittedPart", { count: uncommitted }));
  showConfirm({
    title: i18n.t("messages:tabs.unsavedChangesTitle"),
    message: i18n.t("messages:tabs.bulkCloseMessage", { parts: parts.join(i18n.t("messages:tabs.andJoin")) }),
    variant: "warning",
    icon: "alert",
    confirmText: i18n.t("messages:tabs.discardAndClose"),
    onConfirm: close,
  });
}

export const useUIStore = create<UIState>((set, get) => ({
  tabs: [],
  activeTabId: null,
  recentlyClosedTabs: [],
  profilesVersion: 0,

  isCommandPaletteOpen: false,
  openCommandPalette: () => set({ isCommandPaletteOpen: true }),
  closeCommandPalette: () => set({ isCommandPaletteOpen: false }),
  toggleCommandPalette: () =>
    set((state) => ({ isCommandPaletteOpen: !state.isCommandPaletteOpen })),

  isShortcutsModalOpen: false,
  isAuditLogOpen: false,
  isOnboardingOpen: false,
  openOnboarding: () => set({ isOnboardingOpen: true }),
  closeOnboarding: () => set({ isOnboardingOpen: false }),
  demoRequestId: 0,
  requestDemo: () => set((s) => ({ demoRequestId: s.demoRequestId + 1 })),
  openAuditLog: () => set({ isAuditLogOpen: true }),
  closeAuditLog: () => set({ isAuditLogOpen: false }),
  openShortcutsModal: () => set({ isShortcutsModalOpen: true }),
  closeShortcutsModal: () => set({ isShortcutsModalOpen: false }),
  toggleShortcutsModal: () =>
    set((state) => ({ isShortcutsModalOpen: !state.isShortcutsModalOpen })),

  isAboutModalOpen: false,
  openAboutModal: () => set({ isAboutModalOpen: true }),
  closeAboutModal: () => set({ isAboutModalOpen: false }),

  isFavoritesModalOpen: false,
  favoritesInitialSql: null,
  openFavoritesModal: (initialSql) =>
    set({
      isFavoritesModalOpen: true,
      favoritesInitialSql: initialSql ?? null,
    }),
  closeFavoritesModal: () => set({ isFavoritesModalOpen: false, favoritesInitialSql: null }),

  isHistoryModalOpen: false,
  openHistoryModal: () => set({ isHistoryModalOpen: true }),
  closeHistoryModal: () => set({ isHistoryModalOpen: false }),

  isSnippetsModalOpen: false,
  openSnippetsModal: () => set({ isSnippetsModalOpen: true }),
  closeSnippetsModal: () => set({ isSnippetsModalOpen: false }),

  isConnectModalOpen: false,
  selectedProfileForModal: undefined,
  connectModalStartNew: false,
  isCreateTableModalOpen: false,
  createTableDbName: null,
  isCreateDatabaseModalOpen: false,
  isImportModalOpen: false,
  importTarget: null,
  isSqlExportModalOpen: false,
  sqlExportTarget: null,
  dataMaskingDatabase: null,
  isBackupRestoreModalOpen: false,
  backupRestoreInitialTab: "backup",
  backupRestoreTargetDatabase: null,
  isSettingsModalOpen: false,
  activeDialog: null,

  setActiveTabId: (id) => set({ activeTabId: id }),

  openTab: (tab) => {
    const { tabs } = get();
    const existing = tabs.find((t) => t.id === tab.id);
    if (!existing) {
      // If tab is pinned, insert after last pinned tab, else append
      if (tab.isPinned) {
        let lastPinnedIdx = -1;
        for (let i = tabs.length - 1; i >= 0; i--) {
          if (tabs[i].isPinned) {
            lastPinnedIdx = i;
            break;
          }
        }
        const insertIdx = lastPinnedIdx === -1 ? 0 : lastPinnedIdx + 1;
        const newTabs = [...tabs];
        newTabs.splice(insertIdx, 0, tab);
        set({ tabs: newTabs, activeTabId: tab.id });
      } else {
        set({ tabs: [...tabs, tab], activeTabId: tab.id });
      }
    } else {
      set({ activeTabId: tab.id });
    }
  },

  closeTab: (id, force = false) => {
    const { tabs, activeTabId, recentlyClosedTabs } = get();
    const targetIdx = tabs.findIndex((t) => t.id === id);
    if (targetIdx === -1) return;

    const uncommitted = pendingStatements(id);
    if (!force && uncommitted > 0) {
      get().showConfirm({
        title: i18n.t("messages:tabs.uncommittedTxTitle"),
        message: i18n.t("messages:tabs.uncommittedTxMessage", { count: uncommitted }),
        variant: "warning",
        icon: "alert",
        confirmText: i18n.t("messages:tabs.closeAndDiscard"),
        onConfirm: () => get().closeTab(id, true),
      });
      return;
    }

    const staged = stagedChanges(id);
    if (!force && staged > 0) {
      get().showConfirm({
        title: i18n.t("messages:tabs.unsavedChangesTitle"),
        message: i18n.t("messages:tabs.stagedTabMessage", { count: staged }),
        variant: "warning",
        icon: "alert",
        confirmText: i18n.t("messages:tabs.discardAndClose"),
        onConfirm: () => get().closeTab(id, true),
        secondaryAction: {
          text: i18n.t("messages:tabs.applyAndClose"),
          onClick: () => {
            applyStagedChanges(id)
              .then(() => get().closeTab(id, true))
              .catch((err) =>
                get().showAlert({
                  title: i18n.t("messages:tabs.applyFailedTitle"),
                  message: errorText(err),
                  details: i18n.t("messages:tabs.applyFailedDetails"),
                  variant: "danger",
                }),
              );
          },
        },
      });
      return;
    }
    discardStagedChanges(id);

    const closedTab = tabs[targetIdx];
    const newTabs = tabs.filter((t) => t.id !== id);

    let nextActiveId = activeTabId;
    if (activeTabId === id) {
      if (newTabs.length === 0) {
        nextActiveId = null;
      } else if (targetIdx < newTabs.length) {
        nextActiveId = newTabs[targetIdx].id;
      } else {
        nextActiveId = newTabs[newTabs.length - 1].id;
      }
    }

    set({
      tabs: newTabs,
      activeTabId: nextActiveId,
      recentlyClosedTabs: [closedTab, ...recentlyClosedTabs.slice(0, 19)],
    });
  },

  closeOtherTabs: (id) => {
    const { tabs, recentlyClosedTabs } = get();
    const keptTabs = tabs.filter((t) => t.id === id || t.isPinned);
    const removedTabs = tabs.filter((t) => t.id !== id && !t.isPinned);

    confirmBulkClose(removedTabs, get().showConfirm, () =>
      set({
        tabs: keptTabs,
        activeTabId: id,
        recentlyClosedTabs: [...removedTabs.reverse(), ...recentlyClosedTabs].slice(0, 20),
      }),
    );
  },

  closeTabsToTheRight: (id) => {
    const { tabs, activeTabId, recentlyClosedTabs } = get();
    const targetIdx = tabs.findIndex((t) => t.id === id);
    if (targetIdx === -1) return;

    const keptTabs: OpenTab[] = [];
    const removedTabs: OpenTab[] = [];

    tabs.forEach((t, idx) => {
      if (idx <= targetIdx || t.isPinned) {
        keptTabs.push(t);
      } else {
        removedTabs.push(t);
      }
    });

    const isCurrentActiveKept = keptTabs.some((t) => t.id === activeTabId);
    confirmBulkClose(removedTabs, get().showConfirm, () =>
      set({
        tabs: keptTabs,
        activeTabId: isCurrentActiveKept ? activeTabId : id,
        recentlyClosedTabs: [...removedTabs.reverse(), ...recentlyClosedTabs].slice(0, 20),
      }),
    );
  },

  closeTabsToTheLeft: (id) => {
    const { tabs, activeTabId, recentlyClosedTabs } = get();
    const targetIdx = tabs.findIndex((t) => t.id === id);
    if (targetIdx === -1) return;

    const keptTabs: OpenTab[] = [];
    const removedTabs: OpenTab[] = [];

    tabs.forEach((t, idx) => {
      if (idx >= targetIdx || t.isPinned) {
        keptTabs.push(t);
      } else {
        removedTabs.push(t);
      }
    });

    const isCurrentActiveKept = keptTabs.some((t) => t.id === activeTabId);
    confirmBulkClose(removedTabs, get().showConfirm, () =>
      set({
        tabs: keptTabs,
        activeTabId: isCurrentActiveKept ? activeTabId : id,
        recentlyClosedTabs: [...removedTabs.reverse(), ...recentlyClosedTabs].slice(0, 20),
      }),
    );
  },

  closeTabsNotInDatabase: (database) => {
    const { tabs, activeTabId, recentlyClosedTabs } = get();
    const keptTabs = tabs.filter((t) => t.database === database);
    if (keptTabs.length === tabs.length) return;
    const removedTabs = tabs.filter((t) => t.database !== database);
    const isCurrentActiveKept = keptTabs.some((t) => t.id === activeTabId);
    set({
      tabs: keptTabs,
      activeTabId: isCurrentActiveKept ? activeTabId : keptTabs[0]?.id ?? null,
      recentlyClosedTabs: [...removedTabs.reverse(), ...recentlyClosedTabs].slice(0, 20),
    });
  },

  reopenLastClosedTab: () => {
    const { recentlyClosedTabs } = get();
    // Only tabs of the active database can come back; the rest stay closed.
    const activeDb = useSchemaStore.getState().selectedDatabase;
    const idx = recentlyClosedTabs.findIndex((t) => !activeDb || t.database === activeDb);
    if (idx === -1) return;
    const tabToReopen = recentlyClosedTabs[idx];
    set({ recentlyClosedTabs: recentlyClosedTabs.filter((_, i) => i !== idx) });
    get().openTab(tabToReopen);
  },

  togglePinTab: (id) => {
    const { tabs } = get();
    const target = tabs.find((t) => t.id === id);
    if (!target) return;

    const isNowPinned = !target.isPinned;
    const updatedTabs = tabs.map((t) =>
      t.id === id ? { ...t, isPinned: isNowPinned } : t
    );

    // Group pinned tabs first while maintaining their respective orders
    const pinned = updatedTabs.filter((t) => t.isPinned);
    const unpinned = updatedTabs.filter((t) => !t.isPinned);

    set({ tabs: [...pinned, ...unpinned] });
  },

  setTabModified: (id, isModified) => {
    set((state) => ({
      tabs: state.tabs.map((t) =>
        t.id === id ? { ...t, isModified } : t
      ),
    }));
  },

  reorderTabs: (startIndex, endIndex) => {
    const { tabs } = get();
    if (
      startIndex < 0 ||
      startIndex >= tabs.length ||
      endIndex < 0 ||
      endIndex >= tabs.length ||
      startIndex === endIndex
    ) {
      return;
    }
    const newTabs = [...tabs];
    const [movedTab] = newTabs.splice(startIndex, 1);
    newTabs.splice(endIndex, 0, movedTab);
    set({ tabs: newTabs });
  },

  duplicateTab: (id) => {
    const { tabs } = get();
    const targetIdx = tabs.findIndex((t) => t.id === id);
    if (targetIdx === -1) return;
    const sourceTab = tabs[targetIdx];
    const newId = `${sourceTab.type}-${uid()}`;
    const duplicatedTab: OpenTab = {
      ...sourceTab,
      id: newId,
      ...plainTitle(i18n.t("objects:objectBrowser.copySuffix", { title: tabTitle(sourceTab) })),
      isPinned: false,
    };
    const newTabs = [...tabs];
    newTabs.splice(targetIdx + 1, 0, duplicatedTab);
    set({
      tabs: newTabs,
      activeTabId: newId,
    });
  },

  linkTabToSavedQuery: (id, savedQueryId, title) => {
    set((state) => ({
      tabs: state.tabs.map((t) => (t.id === id ? { ...t, savedQueryId, ...plainTitle(title), isModified: false } : t)),
    }));
  },

  renameTab: (id, newTitle) => {
    const trimmed = newTitle.trim();
    if (!trimmed) return;
    set((state) => ({
      tabs: state.tabs.map((t) => (t.id === id ? { ...t, ...plainTitle(trimmed) } : t)),
    }));
  },

  updateTabQuery: (id, queryContent) => {
    set((state) => ({
      tabs: state.tabs.map((t) =>
        t.id === id ? { ...t, queryContent } : t
      ),
    }));
  },

  updateTabCursor: (id, cursorPos) => {
    set((state) => ({
      tabs: state.tabs.map((t) => (t.id === id && t.cursorPos !== cursorPos ? { ...t, cursorPos } : t)),
    }));
  },

  clearTabs: () => {
    const { tabs, recentlyClosedTabs } = get();
    const unpinned = tabs.filter((t) => !t.isPinned);
    const pinned = tabs.filter((t) => t.isPinned);

    if (pinned.length > 0) {
      set({
        tabs: pinned,
        activeTabId: pinned[0]?.id ?? null,
        recentlyClosedTabs: [...unpinned.reverse(), ...recentlyClosedTabs].slice(0, 20),
      });
    } else {
      set({
        tabs: [],
        activeTabId: null,
        recentlyClosedTabs: [...unpinned.reverse(), ...recentlyClosedTabs].slice(0, 20),
      });
    }
  },

  openConnectModal: (target) =>
    set({
      isConnectModalOpen: true,
      selectedProfileForModal: target === "new" ? undefined : target,
      connectModalStartNew: target === "new",
    }),

  closeConnectModal: () =>
    set({
      isConnectModalOpen: false,
      selectedProfileForModal: undefined,
      connectModalStartNew: false,
    }),

  openCreateTableModal: (dbName) =>
    set({
      isCreateTableModalOpen: true,
      createTableDbName: dbName,
    }),

  closeCreateTableModal: () =>
    set({
      isCreateTableModalOpen: false,
      createTableDbName: null,
    }),

  openCreateDatabaseModal: () =>
    set({
      isCreateDatabaseModalOpen: true,
    }),

  closeCreateDatabaseModal: () =>
    set({
      isCreateDatabaseModalOpen: false,
    }),

  openImportModal: (target) =>
    set({
      isImportModalOpen: true,
      importTarget: target,
    }),

  closeImportModal: () =>
    set({
      isImportModalOpen: false,
      importTarget: null,
    }),

  openDataMaskingModal: (database) => set({ dataMaskingDatabase: database }),
  closeDataMaskingModal: () => set({ dataMaskingDatabase: null }),
  openSqlExportModal: (target) =>
    set({
      isSqlExportModalOpen: true,
      sqlExportTarget: target,
    }),

  closeSqlExportModal: () =>
    set({
      isSqlExportModalOpen: false,
      sqlExportTarget: null,
    }),

  openBackupRestoreModal: (options) =>
    set({
      isBackupRestoreModalOpen: true,
      backupRestoreInitialTab: options?.tab || "backup",
      backupRestoreTargetDatabase: options?.targetDatabase || null,
    }),

  closeBackupRestoreModal: () =>
    set({
      isBackupRestoreModalOpen: false,
      backupRestoreTargetDatabase: null,
    }),

  settingsModalInitialTab: "appearance",
  openSettingsModal: (tab) =>
    set({
      isSettingsModalOpen: true,
      settingsModalInitialTab: tab || "appearance",
    }),
  closeSettingsModal: () => set({ isSettingsModalOpen: false }),

  showAlert: ({ title, message, details, variant = "info", icon, confirmText = i18n.t("modals:confirm.understood"), onConfirm }) =>
    set({
      activeDialog: {
        title,
        message,
        details,
        variant,
        icon: icon || (variant === "danger" ? "trash" : variant === "warning" ? "alert" : "info"),
        confirmText,
        hideCancel: true,
        onConfirm,
      },
    }),

  showConfirm: ({
    title,
    message,
    details,
    variant = "danger",
    icon,
    confirmText,
    cancelText = i18n.t("modals:confirm.defaultCancel"),
    onConfirm,
    onCancel,
    secondaryAction,
  }) =>
    set({
      activeDialog: {
        title,
        message,
        details,
        variant,
        icon: icon || (variant === "danger" ? "trash" : variant === "warning" ? "alert" : "info"),
        confirmText: confirmText || (variant === "danger" ? i18n.t("modals:confirm.defaultDelete") : i18n.t("modals:confirm.defaultConfirm")),
        cancelText,
        hideCancel: false,
        onConfirm,
        onClose: onCancel,
        secondaryAction,
      },
    }),

  closeDialog: () => set({ activeDialog: null }),

  bumpProfilesVersion: () =>
    set((state) => ({ profilesVersion: state.profilesVersion + 1 })),
}));

