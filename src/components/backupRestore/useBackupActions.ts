import type {
  SqlDumpRequest,
  DirectoryBackupOptions,
} from "../../types/database";
import { dbService } from "../../services/tauriDb";
import type { BackupRestoreBaseState } from "./useBackupRestoreState";
import type { useProfileActions } from "./useProfileActions";
import { useConnectionStore } from "../../stores/connectionStore";
import { errorText, reportError } from "../../utils/errors";
import i18n from "../../i18n";

/** Name of the open file, without folder or extension. */
function connectedFileName(): string {
  const path = useConnectionStore.getState().connectionStatus.config?.file_path ?? "";
  return path.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, "") || "duckdb";
}

/** Backup actions: directory pickers, binlog checks, chain verification and the SQL/directory backup run. */
export function useBackupActions(state: BackupRestoreBaseState & ReturnType<typeof useProfileActions>) {
  const {
    addDropTable,
    backupDb,
    backupDir,
    backupFormat,
    backupScope,
    baseBackupDir,
    chunkSizeRows,
    compression,
    contentMode,
    folderCopyType,
    includeCreateDb,
    includeReplicationCoords,
    includeRoutines,
    includeTriggers,
    includeViews,
    insertBatchSize,
    isDuckDb,
    isFileCopy,
    restoreBackupDir,
    restoreBaseBackupDir,
    restoreIncrementalDirs,
    selectedTables,
    setBackupDir,
    setBackupError,
    setBackupSummary,
    setBaseBackupDir,
    setBinlogBackupSummary,
    setBinlogChainCheck,
    setBinlogReq,
    setDirBackupSummary,
    setIsBackingUp,
    setIsCheckingChain,
    setIsLoadingBinlogReq,
    setIsVerifying,
    setRestoreBackupDir,
    setRestoreBaseBackupDir,
    setRestoreError,
    setRestoreIncrementalDirs,
    setFileBackupPath,
    setVerifyBaseDir,
    setVerifyDir,
    setVerifyError,
    setVerifyResult,
    structuredBackupType,
    tables,
    verifyBaseDir,
    verifyDir,
    zstdLevel,
  } = state;

  const currentDbTables = backupDb ? tables[backupDb] || [] : [];

  const handlePickBackupDir = async () => {
    try {
      const dir = await dbService.pickBackupDirectoryDialog(backupDir || undefined);
      if (dir) {
        setBackupDir(dir);
        setBackupError(null);
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.folderPicker"), err);
    }
  };

  const handlePickVerifyDir = async () => {
    try {
      const dir = await dbService.pickBackupDirectoryDialog(verifyDir || undefined);
      if (dir) {
        setVerifyDir(dir);
        setVerifyError(null);
        setVerifyResult(null);
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.folderPicker"), err);
    }
  };

  const handlePickVerifyBaseDir = async () => {
    try {
      const dir = await dbService.pickBackupDirectoryDialog(verifyBaseDir || undefined);
      if (dir) {
        setVerifyBaseDir(dir);
        setVerifyError(null);
        setVerifyResult(null);
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.folderPicker"), err);
    }
  };

  const handleCheckBinlogReq = async () => {
    setIsLoadingBinlogReq(true);
    try {
      const req = await dbService.checkBinlogRequirements();
      setBinlogReq(req);
    } catch (err) {
      reportError(i18n.t("backup:runtime.binlogRequirements"), err);
    } finally {
      setIsLoadingBinlogReq(false);
    }
  };

  const handleVerifyChain = async (baseDir: string) => {
    if (!baseDir.trim()) return;
    setIsCheckingChain(true);
    try {
      const res = await dbService.verifyBinlogChain(baseDir.trim());
      setBinlogChainCheck(res);
    } catch (err) {
      console.error("Error verifying binlog chain:", err);
      setBinlogChainCheck({
        is_valid: false,
        base_file: "",
        base_pos: 0,
        current_file: "",
        current_pos: 0,
        missing_file: undefined,
        message: errorText(err, i18n.t("backup:runtime.verifyBinlogFailed")),
      });
    } finally {
      setIsCheckingChain(false);
    }
  };

  const handlePickBaseBackupDir = async () => {
    try {
      const dir = await dbService.pickBackupDirectoryDialog(baseBackupDir || undefined);
      if (dir) {
        setBaseBackupDir(dir);
        setBackupError(null);
        if (structuredBackupType === "incremental_binlog") {
          void handleVerifyChain(dir);
        }
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.folderPicker"), err);
    }
  };

  const handlePickRestoreBackupDir = async () => {
    try {
      const dir = await dbService.pickBackupDirectoryDialog(restoreBackupDir || undefined);
      if (dir) {
        setRestoreBackupDir(dir);
        setRestoreError(null);
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.folderPicker"), err);
    }
  };

  const handlePickRestoreBaseDir = async () => {
    try {
      const dir = await dbService.pickBackupDirectoryDialog(restoreBaseBackupDir || undefined);
      if (dir) {
        setRestoreBaseBackupDir(dir);
        setRestoreError(null);
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.folderPicker"), err);
    }
  };

  const handlePickRestoreIncrementalDir = async () => {
    try {
      const dir = await dbService.pickBackupDirectoryDialog();
      if (dir && !restoreIncrementalDirs.includes(dir)) {
        setRestoreIncrementalDirs((prev) => [...prev, dir]);
        setRestoreError(null);
      }
    } catch (err) {
      reportError(i18n.t("errors:ui.folderPicker"), err);
    }
  };

  const handleRemoveIncrementalDir = (idx: number) => {
    setRestoreIncrementalDirs((prev) => prev.filter((_, i) => i !== idx));
  };

  const handleStartVerify = async () => {
    if (!verifyDir) {
      setVerifyError(i18n.t("backup:runtime.selectStructuredFolder"));
      return;
    }
    setVerifyError(null);
    setVerifyResult(null);
    setIsVerifying(true);
    try {
      const res = await dbService.verifyDirectoryBackup(verifyDir);
      setVerifyResult(res);
    } catch (err: unknown) {
      setVerifyError(
        errorText(err, i18n.t("backup:runtime.verifyFailed"))
      );
    } finally {
      setIsVerifying(false);
    }
  };

  // ─── BACKUP HANDLER ───────────────────────────────────────────────────────
  const handleStartBackup = async () => {
    if (isFileCopy) {
      setBackupError(null);
      setBackupSummary(null);
      setDirBackupSummary(null);
      setFileBackupPath(null);

      const timestamp = new Date()
        .toISOString()
        .replace(/[-:]/g, "")
        .replace("T", "_")
        .slice(0, 15);
      const cleanDbName = (isDuckDb ? connectedFileName() : backupDb || "sqlite").replace(/[^a-zA-Z0-9_-]/g, "_");
      const defaultFilename = `${cleanDbName}_backup_${timestamp}.${isDuckDb ? "duckdb" : "sqlite3"}`;

      try {
        const savePath = await dbService.saveFileBackupDialog(isDuckDb ? "duckdb" : "sqlite", defaultFilename);
        if (!savePath) {
          return;
        }

        setIsBackingUp(true);
        await dbService.backupDatabaseFile(savePath);
        setFileBackupPath(savePath);
      } catch (err: unknown) {
        console.error("File backup error:", err);
        setBackupError(
          errorText(err, i18n.t("backup:runtime.fileBackupFailed"))
        );
      } finally {
        setIsBackingUp(false);
      }
      return;
    }

    if (!backupDb) {
      setBackupError(i18n.t("backup:runtime.selectDatabase"));
      return;
    }

    if (folderCopyType !== "incremental_binlog" && backupScope === "tables" && selectedTables.length === 0) {
      setBackupError(i18n.t("backup:runtime.selectTables"));
      return;
    }

    setBackupError(null);
    setBackupSummary(null);
    setDirBackupSummary(null);
    setBinlogBackupSummary(null);
    setFileBackupPath(null);

    // Phase 4 Directory Backup
    if (backupFormat === "directory") {
      let targetPath = backupDir;
      if (!targetPath) {
        targetPath = (await dbService.pickBackupDirectoryDialog()) || "";
        if (!targetPath) {
          return;
        }
        setBackupDir(targetPath);
      }

      if (structuredBackupType === "differential" && !baseBackupDir.trim()) {
        setBackupError(i18n.t("backup:runtime.selectBaseDifferential"));
        return;
      }

      if (structuredBackupType === "incremental_binlog") {
        if (!baseBackupDir.trim()) {
          setBackupError(i18n.t("backup:runtime.selectBaseBinlog"));
          return;
        }

        setIsBackingUp(true);
        try {
          const res = await dbService.executeBinlogBackup({
            database: backupDb,
            base_backup_dir: baseBackupDir.trim(),
            output_dir: targetPath,
            compression,
          });
          setBinlogBackupSummary(res);
        } catch (err: unknown) {
          console.error("Binlog backup error:", err);
          setBackupError(
            errorText(err, i18n.t("backup:runtime.binlogBackupFailed"))
          );
        } finally {
          setIsBackingUp(false);
        }
        return;
      }

      setIsBackingUp(true);
      try {
        const differential = structuredBackupType === "differential";
        const wholeDatabase = backupScope === "database";
        const options: DirectoryBackupOptions = {
          database: backupDb,
          output_dir: targetPath,
          backup_type: differential ? "differential" : "full",
          base_backup_dir: differential ? baseBackupDir.trim() : undefined,
          compression,
          chunk_size_rows: chunkSizeRows,
          zstd_level: zstdLevel,
          tables: wholeDatabase ? undefined : selectedTables,
          structure_only: !differential && contentMode === "structure_only",
          include_views: includeViews && wholeDatabase,
          include_routines: includeRoutines && wholeDatabase,
          include_triggers: includeTriggers,
          include_replication_coordinates: includeReplicationCoords,
        };

        const result = await dbService.executeDirectoryBackup(options);
        setDirBackupSummary(result);
      } catch (err: unknown) {
        console.error("Directory backup error:", err);
        setBackupError(
          errorText(err, i18n.t("backup:runtime.structuredBackupFailed"))
        );
      } finally {
        setIsBackingUp(false);
      }
      return;
    }

    const timestamp = new Date()
      .toISOString()
      .replace(/[-:]/g, "")
      .replace("T", "_")
      .slice(0, 15);
    const defaultFilename = `${backupDb}_backup_${timestamp}.sql`;

    try {
      const savePath = await dbService.saveSqlDialog(defaultFilename);
      if (!savePath) {
        return; // User canceled save dialog
      }

      setIsBackingUp(true);

      const request: SqlDumpRequest = {
        database: backupDb,
        tables: backupScope === "tables" ? selectedTables : undefined,
        export_mode: contentMode,
        include_drop_table: addDropTable,
        include_views: includeViews && backupScope === "database",
        include_routines: includeRoutines && backupScope === "database",
        include_triggers: includeTriggers,
        include_create_database: includeCreateDb && backupScope === "database",
        insert_batch_size: insertBatchSize,
        output_file_path: savePath,
        include_replication_coordinates: includeReplicationCoords,
      };

      const result = await dbService.exportSqlDump(request);
      setBackupSummary(result);
    } catch (err: unknown) {
      console.error("Backup error:", err);
      setBackupError(
        errorText(err, i18n.t("backup:runtime.backupFailed"))
      );
    } finally {
      setIsBackingUp(false);
    }
  };

  return {
    currentDbTables,
    handlePickBackupDir,
    handlePickVerifyBaseDir,
    handlePickVerifyDir,
    handleCheckBinlogReq,
    handleVerifyChain,
    handlePickBaseBackupDir,
    handlePickRestoreBackupDir,
    handlePickRestoreBaseDir,
    handlePickRestoreIncrementalDir,
    handleRemoveIncrementalDir,
    handleStartVerify,
    handleStartBackup,
  };
}
