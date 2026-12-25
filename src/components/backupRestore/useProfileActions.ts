import type {
  BackupProfile,
} from "../../types/database";
import { dbService } from "../../services/tauriDb";
import { useUIStore } from "../../stores/uiStore";
import { formatBytes } from "./formatBytes";
import type { BackupRestoreBaseState } from "./useBackupRestoreState";
import { uid } from "../../utils/uid";
import { errorText, reportError } from "../../utils/errors";
import i18n from "../../i18n";

/** Scheduled backup profiles: create, edit, save, delete, run now, retention and history cleanup. */
export function useProfileActions(state: BackupRestoreBaseState) {
  const {
    backupDb,
    backupDir,
    databases,
    editingProfile,
    isPostgres,
    loadHistory,
    loadProfiles,
    setEditingProfile,
    setEnforcingRetentionId,
    setProfileActionError,
    setProfileActionSuccess,
    setRunningProfileId,
  } = state;

  const handleNewProfile = () => {
    setEditingProfile({
      id: `bp-${uid()}`,
      name: "",
      connection_id: "default",
      database: backupDb || (databases.length > 0 ? databases[0].name : ""),
      target_dir: backupDir || "",
      backup_format: isPostgres ? "sql" : "directory",
      structured_type: "full",
      base_backup_dir: undefined,
      compression: "zstd",
      zstd_level: 3,
      chunk_size_rows: 50000,
      include_views: true,
      include_routines: true,
      include_triggers: true,
      schedule_enabled: true,
      schedule_interval_hours: 24,
      retention_max_backups: 5,
      retention_max_days: 30,
      created_at: new Date().toISOString(),
    });
    setProfileActionError(null);
    setProfileActionSuccess(null);
  };

  const handleEditProfile = (profile: BackupProfile) => {
    setEditingProfile({ ...profile });
    setProfileActionError(null);
    setProfileActionSuccess(null);
  };

  // The window stays usable while the folder dialog is open: the profile may have been changed, saved or closed.
  const applyPickedDir = (patch: Partial<BackupProfile>) =>
    setEditingProfile((current) => (current && current.id === editingProfile?.id ? { ...current, ...patch } : current));

  const handlePickProfileTargetDir = async () => {
    if (!editingProfile) return;
    try {
      const dir = await dbService.pickBackupDirectoryDialog(editingProfile.target_dir || undefined);
      if (dir) {
        applyPickedDir({ target_dir: dir });
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.folderPicker"), err);
    }
  };

  const handlePickProfileBaseDir = async () => {
    if (!editingProfile) return;
    try {
      const dir = await dbService.pickBackupDirectoryDialog(editingProfile.base_backup_dir || undefined);
      if (dir) {
        applyPickedDir({ base_backup_dir: dir });
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.folderPicker"), err);
    }
  };

  const handleSaveProfile = async () => {
    if (!editingProfile) return;
    if (!editingProfile.name.trim()) {
      setProfileActionError(i18n.t("backup:runtime.profileNameRequired"));
      return;
    }
    if (!editingProfile.database.trim()) {
      setProfileActionError(i18n.t("backup:runtime.profileDatabaseRequired"));
      return;
    }
    if (!editingProfile.target_dir.trim()) {
      setProfileActionError(i18n.t("backup:runtime.profileDirRequired"));
      return;
    }
    // Without a base the backend would silently make full copies.
    if (
      editingProfile.backup_format === "directory" &&
      editingProfile.structured_type === "differential" &&
      !editingProfile.base_backup_dir
    ) {
      setProfileActionError(i18n.t("backup:runtime.selectBaseProfile"));
      return;
    }

    try {
      setProfileActionError(null);
      await dbService.saveBackupProfile(editingProfile);
      setProfileActionSuccess(i18n.t("backup:runtime.profileSaved", { name: editingProfile.name }));
      setEditingProfile(null);
      await loadProfiles();
    } catch (err) {
      console.error("Error saving backup profile:", err);
      setProfileActionError(
        errorText(err, i18n.t("backup:runtime.profileSaveFailed"))
      );
    }
  };

  const handleDeleteProfile = (profile: BackupProfile) => {
    useUIStore.getState().showConfirm({
      title: i18n.t("backup:runtime.deleteProfileTitle"),
      message: i18n.t("backup:runtime.deleteProfileMessage", { name: profile.name }),
      confirmText: i18n.t("backup:runtime.delete"),
      variant: "danger",
      onConfirm: async () => {
        try {
          await dbService.deleteBackupProfile(profile.id);
          setProfileActionSuccess(i18n.t("backup:runtime.profileDeleted", { name: profile.name }));
          await loadProfiles();
        } catch (err) {
          console.error("Error deleting profile:", err);
          setProfileActionError(
            errorText(err, i18n.t("backup:runtime.profileDeleteFailed"))
          );
        }
      },
    });
  };

  const handleRunProfile = async (profile: BackupProfile) => {
    setRunningProfileId(profile.id);
    setProfileActionError(null);
    setProfileActionSuccess(null);
    try {
      await dbService.runBackupProfile(profile.id);
      setProfileActionSuccess(i18n.t("backup:runtime.profileRun", { name: profile.name }));
      await loadProfiles();
      await loadHistory();
    } catch (err) {
      console.error("Error running backup profile:", err);
      setProfileActionError(
        errorText(err, i18n.t("backup:runtime.profileRunFailed"))
      );
    } finally {
      setRunningProfileId(null);
    }
  };

  const handleEnforceRetention = async (profile: BackupProfile) => {
    setEnforcingRetentionId(profile.id);
    setProfileActionError(null);
    setProfileActionSuccess(null);
    try {
      const res = await dbService.enforceProfileRetention(profile.id);
      let msg = i18n.t("backup:runtime.retentionApplied", { deleted: res.deleted_backups, freed: formatBytes(res.freed_bytes) });
      if (res.protected_base_backups > 0) {
        msg += i18n.t("backup:runtime.retentionProtected", { n: res.protected_base_backups });
      }
      setProfileActionSuccess(msg);
      await loadProfiles();
    } catch (err) {
      console.error("Error enforcing profile retention:", err);
      setProfileActionError(
        errorText(err, i18n.t("backup:runtime.retentionFailed"))
      );
    } finally {
      setEnforcingRetentionId(null);
    }
  };

  const handleClearHistory = () => {
    useUIStore.getState().showConfirm({
      title: i18n.t("backup:runtime.clearHistoryTitle"),
      message: i18n.t("backup:runtime.clearHistoryMessage"),
      confirmText: i18n.t("backup:runtime.clearHistoryConfirm"),
      variant: "danger",
      onConfirm: async () => {
        try {
          await dbService.clearBackupHistory();
          await loadHistory();
        } catch (err) {
          reportError(i18n.t("backup:runtime.clearHistoryFailed"), err);
        }
      },
    });
  };

  return {
    handleNewProfile,
    handleEditProfile,
    handlePickProfileBaseDir,
    handlePickProfileTargetDir,
    handleSaveProfile,
    handleDeleteProfile,
    handleRunProfile,
    handleEnforceRetention,
    handleClearHistory,
  };
}
