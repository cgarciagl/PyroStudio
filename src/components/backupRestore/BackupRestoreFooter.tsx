import React from "react";
import { useTranslation } from "react-i18next";
import { Loader2 } from "lucide-react";
import { modalFooter, primaryBtn, secondaryBtn } from "../ui/styles";
import { useUIStore } from "../../stores/uiStore";
import type { BackupRestoreState } from "./useBackupRestore";

/** Action of the current section, with what is still missing to run it. */
export const BackupRestoreFooter: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const {
    activeTab,
    backupDb,
    backupScope,
    baseBackupDir,
    closeBackupRestoreModal,
    databases,
    editingProfile,
    folderCopyType,
    handleSaveProfile,
    handleStartBackup,
    handleStartRestore,
    handleStartVerify,
    isBackingUp,
    isBusy,
    isRestoring,
    isFileCopy,
    isSqlite,
    isVerifying,
    newDatabaseName,
    openConnectModal,
    restoreBackupDir,
    restoreBaseBackupDir,
    restoreFilePath,
    restoreFormat,
    restoreIncrementalDirs,
    restoreStrategy,
    restoreTargetDb,
    restoreTargetType,
    selectedTables,
    setEditingProfile,
    verifyDir,
  } = state;

  const target = (restoreTargetType === "new" ? newDatabaseName : restoreTargetDb).trim();

  // A "new" database may be there already: that is a restore over it.
  const isNewTarget =
    restoreTargetType === "new" && !databases.some((db) => db.name.toLowerCase() === target.toLowerCase());

  // Restoring over an existing database overwrites it: always confirm first (#57).
  const requestRestore = () => {
    if (isNewTarget) {
      void handleStartRestore();
      return;
    }
    useUIStore.getState().showConfirm({
      title: t("footer.restoreConfirmTitle"),
      message: t("footer.restoreConfirmMessage", { db: target }),
      variant: "danger",
      confirmText: t("footer.restoreConfirmAction"),
      cancelText: t("footer.cancel"),
      onConfirm: () => {
        void handleStartRestore();
      },
    });
  };

  const missingForBackup = () => {
    if (isFileCopy) return null;
    if (!backupDb) return t("runtime.selectDatabase");
    if (folderCopyType !== "incremental_binlog" && backupScope === "tables" && selectedTables.length === 0) {
      return t("footer.missing.tables");
    }
    if (folderCopyType && folderCopyType !== "full" && !baseBackupDir) return t("footer.missing.base");
    return null;
  };
  const missingForRestore = () => {
    if (restoreFormat === "file") {
      if (!restoreFilePath) return t("footer.missing.file");
    } else if (restoreStrategy === "point_in_time") {
      if (!restoreBaseBackupDir) return t("footer.missing.base");
      if (restoreIncrementalDirs.length === 0) return t("footer.missing.incremental");
    } else if (!restoreBackupDir) return t("footer.missing.folder");
    return target ? null : t("footer.missing.target");
  };

  const action = (): { label: string; busy?: string; missing?: string | null; note?: string; run: () => void } | null => {
    switch (activeTab) {
      case "backup":
        return {
          label: t("footer.startBackup"),
          busy: isBackingUp ? t("footer.generatingBackup") : undefined,
          missing: missingForBackup(),
          run: () => void handleStartBackup(),
        };
      case "restore":
        if (isSqlite) {
          return {
            label: t("footer.manageSqlite"),
            run: () => {
              closeBackupRestoreModal();
              openConnectModal();
            },
          };
        }
        return {
          label: t("footer.startRestore"),
          busy: isRestoring ? t("footer.restoringDb") : undefined,
          missing: missingForRestore(),
          note: t(isNewTarget ? "footer.creates" : "footer.overwrites", { db: target }),
          run: requestRestore,
        };
      case "verify":
        return {
          label: t("footer.startVerify"),
          busy: isVerifying ? t("footer.verifyingSha") : undefined,
          missing: verifyDir ? null : t("footer.missing.folder"),
          run: () => void handleStartVerify(),
        };
      case "profiles":
        return editingProfile ? { label: t("footer.saveProfile"), run: () => void handleSaveProfile() } : null;
      default:
        return null;
    }
  };
  const current = action();
  const editing = activeTab === "profiles" && editingProfile;

  return (
    <div className={modalFooter}>
      <p className="flex-1 min-w-0 text-[11px] text-fg-muted" aria-live="polite" data-backup-hint>
        {!isBusy && (current?.missing ?? current?.note)}
      </p>
      <button
        type="button"
        onClick={editing ? () => setEditingProfile(null) : closeBackupRestoreModal}
        disabled={isBusy}
        className={secondaryBtn}
      >
        {t(editing ? "footer.cancel" : "footer.close")}
      </button>
      {current && (
        <button type="button" onClick={current.run} disabled={isBusy || Boolean(current.missing)} className={primaryBtn} data-backup-action>
          {current.busy && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
          {current.busy ?? current.label}
        </button>
      )}
    </div>
  );
};
