import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Archive, Calendar, FileCheck, History as HistoryIcon, RotateCcw, type LucideIcon } from "lucide-react";
import { Modal } from "./ui/Modal";
import { useBackupRestore } from "./backupRestore/useBackupRestore";
import { BackupTab } from "./backupRestore/BackupTab";
import { RestoreTab } from "./backupRestore/RestoreTab";
import { VerifyTab } from "./backupRestore/VerifyTab";
import { ProfilesTab } from "./backupRestore/ProfilesTab";
import { HistoryTab } from "./backupRestore/HistoryTab";
import { BackupRestoreFooter } from "./backupRestore/BackupRestoreFooter";
import { FirebirdGbakPanel } from "./backupRestore/FirebirdGbakPanel";
import type { TabMode } from "./backupRestore/types";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { modalFooter } from "./ui/styles";

/** Backup, restore, scheduled profiles, history and verification: one section each, as in Settings. */
export const BackupRestoreModal: React.FC = () => {
  const { t } = useTranslation("backup");
  const state = useBackupRestore();
  const isFirebird = useCapabilitiesStore((store) => store.capabilities?.engine === "firebird");
  const [firebirdBusy, setFirebirdBusy] = useState(false);
  const [firebirdFooter, setFirebirdFooter] = useState<HTMLDivElement | null>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const {
    activeTab,
    backupDb,
    closeBackupRestoreModal,
    editingProfile,
    hasScheduledBackups,
    hasServerBackups,
    isBackupRestoreModalOpen,
    isBusy: sharedBusy,
    isDuckDb,
    isOracle,
    isPostgres,
    isSqlServer,
    isSqlite,
    loadHistory,
    loadProfiles,
    profiles,
    setActiveTab,
    setEditingProfile,
  } = state;
  const isBusy = sharedBusy || firebirdBusy;

  // Results, progress and errors appear at the top: bring them into view.
  useEffect(() => {
    contentRef.current?.scrollTo?.({ top: 0 });
  }, [
    activeTab,
    editingProfile?.id,
    state.backupError,
    state.backupSummary,
    state.dirBackupSummary,
    state.binlogBackupSummary,
    state.isRestoring,
    state.restoreError,
    state.verifyError,
    state.verifyResult,
    state.profileActionError,
  ]);

  if (!isBackupRestoreModalOpen) return null;

  const sections: [TabMode, LucideIcon][] = [
    ["backup", Archive],
    ["restore", RotateCcw],
    ...(hasScheduledBackups && !isFirebird
      ? ([["profiles", Calendar], ["history", HistoryIcon]] as [TabMode, LucideIcon][])
      : []),
    ...(hasServerBackups ? ([["verify", FileCheck]] as [TabMode, LucideIcon][]) : []),
  ];
  const goTo = (tab: TabMode) => {
    setActiveTab(tab);
    setEditingProfile(null);
    if (tab === "profiles") void loadProfiles();
    if (tab === "history") void loadHistory();
  };
  const engineName = isSqlite
    ? "SQLite"
    : isDuckDb
      ? "DuckDB"
    : isFirebird
      ? "Firebird"
      : isPostgres
        ? "PostgreSQL"
        : isOracle
          ? "Oracle"
          : isSqlServer
            ? "SQL Server"
            : "MariaDB / MySQL";
  const heading =
    activeTab === "profiles" && editingProfile
      ? t(profiles.some((p) => p.id === editingProfile.id) ? "profilesTab.editTitle" : "profilesTab.newTitle")
      : t(`modal.tabs.${activeTab}`);

  return (
    <Modal
      isOpen={true}
      // Never closed mid-operation (#57): the backend keeps running and its
      // progress/result listeners would be gone.
      onClose={() => {
        if (!isBusy) closeBackupRestoreModal();
      }}
      closeOnBackdrop={!isBusy}
      closeOnEscape={!isBusy}
      title={t("modal.title")}
      subtitle={engineName}
      size="lg"
      className="h-[min(720px,90vh)]"
      bodyClassName="pyro-operation-modal flex flex-col flex-1 min-h-0 overflow-hidden"
    >
      <div className="pyro-backup-layout flex flex-1 min-h-0">
        <nav
          className="pyro-settings-side pyro-settings-nav pyro-backup-nav w-56 shrink-0 overflow-y-auto border-r border-line p-2.5"
          aria-label={t("modal.navAria")}
        >
          {sections.map(([id, Icon]) => (
            <button
              key={id}
              type="button"
              data-section={id}
              aria-current={activeTab === id ? "page" : undefined}
              disabled={isBusy}
              onClick={() => goTo(id)}
              className={`w-full flex items-center gap-2.5 px-2.5 py-1.5 rounded-md text-xs text-left border-l-2 transition-colors disabled:opacity-60 ${
                activeTab === id
                  ? "border-accent text-fg font-medium"
                  : "border-transparent text-fg-muted hover:text-fg hover:bg-hover"
              }`}
            >
              <Icon className="w-4 h-4 shrink-0" />
              {t(`modal.tabs.${id}`)}
            </button>
          ))}
        </nav>

        <div ref={contentRef} className="flex-1 min-w-0 overflow-y-auto px-6 py-4" data-backup-content>
          <h3 className="text-[15px] font-semibold text-fg mb-3">{heading}</h3>
          {isFirebird && (activeTab === "backup" || activeTab === "restore") && (
            <FirebirdGbakPanel
              tab={activeTab}
              database={backupDb}
              onBusyChange={setFirebirdBusy}
              footer={firebirdFooter}
              onClose={closeBackupRestoreModal}
            />
          )}
          {!isFirebird && activeTab === "backup" && <BackupTab state={state} />}
          {!isFirebird && activeTab === "restore" && <RestoreTab state={state} />}
          {activeTab === "verify" && <VerifyTab state={state} />}
          {activeTab === "profiles" && <ProfilesTab state={state} />}
          {activeTab === "history" && <HistoryTab state={state} />}
        </div>
      </div>

      {isFirebird ? (
        <div className={modalFooter} ref={setFirebirdFooter} />
      ) : (
        <BackupRestoreFooter state={state} />
      )}
    </Modal>
  );
};
