import type {
  SqlRestoreRequest,
  DirectoryRestoreRequest,
} from "../../types/database";
import { dbService } from "../../services/tauriDb";
import type { BackupRestoreBaseState } from "./useBackupRestoreState";
import type { useProfileActions } from "./useProfileActions";
import type { useBackupActions } from "./useBackupActions";
import { errorText, reportError } from "../../utils/errors";
import i18n from "../../i18n";

/** Restore actions: file picker and the SQL, structured-directory or point-in-time restore run. */
export function useRestoreActions(state: BackupRestoreBaseState & ReturnType<typeof useProfileActions> & ReturnType<typeof useBackupActions>) {
  const {
    loadDatabases,
    loadSchemaObjects,
    newDatabaseName,
    restoreBackupDir,
    restoreBaseBackupDir,
    restoreDisableFk,
    restoreFilePath,
    restoreFormat,
    restoreIncrementalDirs,
    restoreStopOnError,
    restoreStrategy,
    restoreTargetDb,
    restoreTargetTimestamp,
    restoreTargetType,
    setDirRestoreProgress,
    setDirRestoreSummary,
    setIsRestoring,
    setPointInTimeSummary,
    setRestoreError,
    setRestoreFilePath,
    setRestoreProgress,
    setRestoreSummary,
  } = state;

  // ─── RESTORE HANDLER ──────────────────────────────────────────────────────
  const handlePickRestoreFile = async () => {
    try {
      const filePath = await dbService.openSqlDialog();
      if (filePath) {
        setRestoreFilePath(filePath);
        setRestoreError(null);
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.filePicker"), err);
    }
  };

  const handleStartRestore = async () => {
    const effectiveTargetDb =
      restoreTargetType === "new" ? newDatabaseName.trim() : restoreTargetDb.trim();

    if (!effectiveTargetDb) {
      setRestoreError(i18n.t("backup:runtime.targetDatabaseRequired"));
      return;
    }

    if (restoreFormat === "directory") {
      if (restoreStrategy === "point_in_time") {
        if (!restoreBaseBackupDir.trim()) {
          setRestoreError(i18n.t("backup:runtime.selectBasePitr"));
          return;
        }
        if (restoreIncrementalDirs.length === 0) {
          setRestoreError(i18n.t("backup:runtime.addIncremental"));
          return;
        }

        setRestoreError(null);
        setPointInTimeSummary(null);
        setDirRestoreSummary(null);
        setIsRestoring(true);

        try {
          const req = {
            base_backup_dir: restoreBaseBackupDir.trim(),
            incremental_dirs: restoreIncrementalDirs,
            target_database: effectiveTargetDb,
            create_database_if_not_exists: restoreTargetType === "new",
            target_timestamp: restoreTargetTimestamp.trim() || undefined,
            disable_foreign_keys: restoreDisableFk,
            stop_on_error: restoreStopOnError,
          };

          const summary = await dbService.executePointInTimeRestore(req);
          setPointInTimeSummary(summary);

          void loadDatabases();
          if (effectiveTargetDb) {
            void loadSchemaObjects(effectiveTargetDb);
          }
        } catch (err: unknown) {
          console.error("Point-in-time restore error:", err);
          setRestoreError(
            errorText(err, i18n.t("backup:runtime.pitrFailed"))
          );
        } finally {
          setIsRestoring(false);
        }
        return;
      }

      if (!restoreBackupDir.trim()) {
        setRestoreError(i18n.t("backup:runtime.selectStructuredFolder"));
        return;
      }

      setRestoreError(null);
      setDirRestoreSummary(null);
      setPointInTimeSummary(null);
      setDirRestoreProgress(null);
      setIsRestoring(true);

      try {
        const req: DirectoryRestoreRequest = {
          backup_dir: restoreBackupDir.trim(),
          base_backup_dir: restoreBaseBackupDir.trim() ? restoreBaseBackupDir.trim() : undefined,
          target_database: effectiveTargetDb,
          create_database_if_not_exists: restoreTargetType === "new",
          disable_foreign_keys: restoreDisableFk,
          stop_on_error: restoreStopOnError,
        };

        const summary = await dbService.executeDirectoryRestore(req);
        setDirRestoreSummary(summary);

        void loadDatabases();
        if (effectiveTargetDb) {
          void loadSchemaObjects(effectiveTargetDb);
        }
      } catch (err: unknown) {
        console.error("Directory restore error:", err);
        setRestoreError(
          errorText(err, i18n.t("backup:runtime.structuredRestoreFailed"))
        );
      } finally {
        setIsRestoring(false);
      }
      return;
    }

    if (!restoreFilePath) {
      setRestoreError(i18n.t("backup:runtime.selectSqlFile"));
      return;
    }

    setRestoreError(null);
    setRestoreSummary(null);
    setRestoreProgress(null);
    setIsRestoring(true);

    try {
      const request: SqlRestoreRequest = {
        file_path: restoreFilePath,
        target_database: effectiveTargetDb,
        create_database_if_not_exists: restoreTargetType === "new",
        stop_on_error: restoreStopOnError,
        disable_foreign_keys: restoreDisableFk,
      };

      const summary = await dbService.executeSqlRestore(request);
      setRestoreSummary(summary);

      // Refresh database list & schemas upon completion
      void loadDatabases();
      if (effectiveTargetDb) {
        void loadSchemaObjects(effectiveTargetDb);
      }
    } catch (err: unknown) {
      console.error("Restore error:", err);
      setRestoreError(
        errorText(err, i18n.t("backup:runtime.restoreFailed"))
      );
    } finally {
      setIsRestoring(false);
    }
  };

  return {
    handlePickRestoreFile,
    handleStartRestore,
  };
}
