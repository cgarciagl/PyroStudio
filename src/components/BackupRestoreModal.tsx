import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Archive,
  RotateCcw,
  FileCheck,
  Calendar,
  History as HistoryIcon,
} from "lucide-react";
import { Modal, } from "./ui/Modal";
import { useBackupRestore } from "./backupRestore/useBackupRestore";
import { BackupTab } from "./backupRestore/BackupTab";
import { RestoreTab } from "./backupRestore/RestoreTab";
import { VerifyTab } from "./backupRestore/VerifyTab";
import { ProfilesTab } from "./backupRestore/ProfilesTab";
import { HistoryTab } from "./backupRestore/HistoryTab";
import { BackupRestoreFooter } from "./backupRestore/BackupRestoreFooter";
import { FirebirdGbakPanel } from "./backupRestore/FirebirdGbakPanel";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { secondaryBtn } from "./ui/styles";


export const BackupRestoreModal: React.FC = () => {
  const { t } = useTranslation("backup");
  const state = useBackupRestore();
  const isFirebird = useCapabilitiesStore((store) => store.capabilities?.engine === "firebird");
  const [firebirdBusy, setFirebirdBusy] = useState(false);
  const {
    activeTab,
    closeBackupRestoreModal,
    isBackupRestoreModalOpen,
    isBusy: sharedBusy,
    isSqlite,
    isPostgres,
    isOracle,
    isSqlServer,
    hasServerBackups,
    hasScheduledBackups,
    loadHistory,
    loadProfiles,
    setActiveTab,
    setEditingProfile,
    backupDb,
  } = state;
  const isBusy = sharedBusy || firebirdBusy;
  if (!isBackupRestoreModalOpen) return null;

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
      title={<><span>{t("modal.title")}</span> <span className="text-[11px] font-medium px-2 py-0.5 rounded bg-accent-soft text-accent-text border border-accent/30">{isSqlite ? "SQLite" : isFirebird ? "Firebird" : isPostgres ? "PostgreSQL" : isOracle ? "Oracle" : isSqlServer ? "SQL Server" : "MariaDB / MySQL"}</span></>}
      subtitle={<>{isSqlite ? t("modal.subtitleSqlite") : isFirebird ? t("modal.subtitleFirebird") : t("modal.subtitleMysql")}</>}
      icon={<Archive className="w-5 h-5" />}
      size="lg"
      bodyClassName="pyro-operation-modal flex flex-col overflow-hidden"
    >
      <div className="flex border-b border-line bg-raised px-6 overflow-x-auto">
        <button
          type="button"
          onClick={() => {
            setActiveTab("backup");
            setEditingProfile(null);
          }}
          disabled={isBusy}
          className={`flex items-center space-x-2 py-3 px-4 text-xs font-semibold border-b-2 transition-all shrink-0 ${
            activeTab === "backup"
              ? "border-accent text-accent-text bg-accent-soft"
              : "border-transparent text-fg-muted hover:text-fg hover:bg-hover"
          }`}
        >
          <Archive className="w-4 h-4" />
          <span>{t("modal.tabs.backup")}</span>
        </button>

        <button
          type="button"
          onClick={() => {
            setActiveTab("restore");
            setEditingProfile(null);
          }}
          disabled={isBusy}
          className={`flex items-center space-x-2 py-3 px-4 text-xs font-semibold border-b-2 transition-all shrink-0 ${
            activeTab === "restore"
              ? "border-accent text-accent-text bg-accent-soft"
              : "border-transparent text-fg-muted hover:text-fg hover:bg-hover"
          }`}
        >
          <RotateCcw className="w-4 h-4" />
          <span>{t("modal.tabs.restore")}</span>
        </button>

        {hasScheduledBackups && !isFirebird && (
          <>
            <button
              type="button"
              onClick={() => {
                setActiveTab("profiles");
                setEditingProfile(null);
                void loadProfiles();
              }}
              disabled={isBusy}
              className={`flex items-center space-x-2 py-3 px-4 text-xs font-semibold border-b-2 transition-all shrink-0 ${
                activeTab === "profiles"
                  ? "border-accent text-accent-text bg-accent-soft"
                  : "border-transparent text-fg-muted hover:text-fg hover:bg-hover"
              }`}
            >
              <Calendar className="w-4 h-4" />
              <span>{t("modal.tabs.profiles")}</span>
            </button>

            <button
              type="button"
              onClick={() => {
                setActiveTab("history");
                setEditingProfile(null);
                void loadHistory();
              }}
              disabled={isBusy}
              className={`flex items-center space-x-2 py-3 px-4 text-xs font-semibold border-b-2 transition-all shrink-0 ${
                activeTab === "history"
                  ? "border-accent text-accent-text bg-accent-soft"
                  : "border-transparent text-fg-muted hover:text-fg hover:bg-hover"
              }`}
            >
              <HistoryIcon className="w-4 h-4" />
              <span>{t("modal.tabs.history")}</span>
            </button>
          </>
        )}

        {hasServerBackups && (
          <button
            type="button"
            onClick={() => {
              setActiveTab("verify");
              setEditingProfile(null);
            }}
            disabled={isBusy}
            className={`flex items-center space-x-2 py-3 px-4 text-xs font-semibold border-b-2 transition-all shrink-0 ${
              activeTab === "verify"
                ? "border-accent text-accent-text bg-accent-soft"
                : "border-transparent text-fg-muted hover:text-fg hover:bg-hover"
            }`}
          >
            <FileCheck className="w-4 h-4" />
            <span>{t("modal.tabs.verify")}</span>
          </button>
        )}
      </div>
<div className="p-6 space-y-5 max-h-[calc(85vh-160px)] overflow-y-auto">
          {/* ========================================================================= */}
          {/* TAB 1: BACKUP / RESPALDAR */}
          {/* ========================================================================= */}
          {isFirebird && (activeTab === "backup" || activeTab === "restore") && (
            <FirebirdGbakPanel tab={activeTab} database={backupDb} onBusyChange={setFirebirdBusy} />
          )}
          {!isFirebird && activeTab === "backup" && <BackupTab state={state} />}

          {/* ========================================================================= */}
          {/* TAB 2: RESTORE / RESTAURAR */}
          {/* ========================================================================= */}
          {!isFirebird && activeTab === "restore" && <RestoreTab state={state} />}

          {/* ========================================================================= */}
          {/* TAB 3: VERIFY INTEGRITY / VERIFICAR INTEGRIDAD */}
          {/* ========================================================================= */}
          {activeTab === "verify" && <VerifyTab state={state} />}

          {/* ========================================================================= */}
          {/* TAB 4: PERFILES Y PROGRAMACIÓN AUTOMÁTICA */}
          {/* ========================================================================= */}
          {activeTab === "profiles" && <ProfilesTab state={state} />}

          {/* ========================================================================= */}
          {/* TAB 5: HISTORIAL DE EJECUCIONES */}
          {/* ========================================================================= */}
          {activeTab === "history" && <HistoryTab state={state} />}
        </div>

        {/* Modal Footer */}
        {isFirebird ? (
          <div className="flex justify-end px-6 py-3 border-t border-line">
            <button type="button" className={secondaryBtn} disabled={isBusy} onClick={closeBackupRestoreModal}>
              {t("footer.close")}
            </button>
          </div>
        ) : (
          <BackupRestoreFooter state={state} />
        )}
    </Modal>
  );
};
