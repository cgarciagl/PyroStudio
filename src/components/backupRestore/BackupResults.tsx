import React from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle } from "lucide-react";
import { secondaryBtn } from "../ui/styles";
import { formatDecimal, uiLocale } from "../../i18n/format";
import { formatDuration } from "../../i18n/duration";
import { formatBytes } from "./formatBytes";
import { ResultCard, ResultLine } from "./parts";
import { useCapabilitiesStore } from "../../stores/capabilitiesStore";
import type { BackupRestoreState } from "./useBackupRestore";

/** Result of the last backup run: error, SQL dump, folder, binlog incremental or SQLite summaries. */
export const BackupResults: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const isMysql = useCapabilitiesStore((store) => store.engine) === "mysql";
  const {
    backupError,
    backupSummary,
    binlogBackupSummary,
    dirBackupSummary,
    openVerify,
    fileBackupPath,
    isDuckDb,
  } = state;
  const number = (value: number) => value.toLocaleString(uiLocale());

  const consistency = (summary: { consistent_snapshot?: boolean; binlog_coordinates?: string | null; non_transactional_tables?: string[] }) => (
    <>
      {summary.consistent_snapshot && <p className="text-[11px] text-fg-muted">{t(isMysql ? "backupResults.consistentSnapshot" : "backupResults.consistentSnapshotAll")}</p>}
      {summary.binlog_coordinates && (
        <ResultLine label={t("backupResults.binlogPosition")}>{summary.binlog_coordinates}</ResultLine>
      )}
      {summary.non_transactional_tables && summary.non_transactional_tables.length > 0 && (
        <div className="flex items-start gap-2 text-[11px]">
          <AlertCircle className="w-3.5 h-3.5 text-warning shrink-0 mt-px" />
          <div>
            <div className="text-fg font-medium">{t("backupResults.nonTransactionalTitle")}</div>
            <div className="text-fg-muted">
              {t("backupResults.nonTransactionalDesc", { tables: summary.non_transactional_tables.join(", ") })}
            </div>
          </div>
        </div>
      )}
    </>
  );
  const warnings = (list?: string[]) =>
    list?.map((warning) => (
      <p key={warning} className="flex items-start gap-2 text-[11px] text-fg-muted">
        <AlertCircle className="w-3.5 h-3.5 text-warning shrink-0 mt-px" /> {warning}
      </p>
    ));
  const verifyButton = (directory: string, base?: string | null) => (
    <button type="button" className={secondaryBtn} onClick={() => openVerify(directory, base)}>
      {t("backupResults.verifyIntegrity")}
    </button>
  );

  return (
    <>
      {backupError && (
        <div
          role="alert"
          aria-live="assertive"
          className="sticky top-0 z-10 p-3.5 rounded-lg border border-danger/40 bg-surface shadow-pop text-danger text-xs flex items-start gap-2.5"
        >
          <AlertCircle className="w-4 h-4 shrink-0" />
          <div className="flex-1 min-w-0 select-text">
            <span className="font-semibold block mb-0.5">{t("backupResults.errorHeader")}</span>
            <span className="text-[11px] text-fg break-words">{backupError}</span>
          </div>
        </div>
      )}

      {backupSummary && (
        <ResultCard
          ok
          title={t("backupResults.sqlSuccess")}
          facts={[
            [t("backupResults.tables"), number(backupSummary.total_tables)],
            [t("backupResults.viewsRoutines"), number(backupSummary.total_views + backupSummary.total_routines)],
            [t("backupResults.rowsDumped"), number(backupSummary.total_rows_exported)],
            [t("backupResults.fileSize"), formatBytes(backupSummary.file_size_bytes)],
            [t("backupResults.duration"), formatDuration(backupSummary.duration_ms)],
          ]}
        >
          {backupSummary.file_path && <ResultLine label={t("backupResults.savedTo")}>{backupSummary.file_path}</ResultLine>}
          {consistency(backupSummary)}
        </ResultCard>
      )}

      {dirBackupSummary && (
        <ResultCard
          ok
          title={t("backupResults.dirSuccess")}
          action={verifyButton(dirBackupSummary.directory, dirBackupSummary.base_backup_dir)}
          facts={[
            [t("backupResults.tables"), number(dirBackupSummary.total_tables)],
            [t("backupResults.rowsDumped"), number(dirBackupSummary.total_rows)],
            [t("backupResults.chunks"), number(dirBackupSummary.total_chunks)],
            [
              t("backupResults.compressedSize"),
              <>
                {formatBytes(dirBackupSummary.total_compressed_bytes)}{" "}
                <span className="text-[11px] text-fg-muted">
                  {t("backupResults.uncompressedOf", { size: formatBytes(dirBackupSummary.total_uncompressed_bytes) })}
                </span>
              </>,
            ],
            [
              t("backupResults.compression"),
              dirBackupSummary.total_compressed_bytes > 0
                ? `${dirBackupSummary.compression} (${formatDecimal(dirBackupSummary.total_uncompressed_bytes / dirBackupSummary.total_compressed_bytes, 1)}x)`
                : dirBackupSummary.compression,
            ],
            [t("backupResults.duration"), formatDuration(dirBackupSummary.duration_ms)],
          ]}
        >
          <ResultLine label={t("backupResults.savedTo")}>{dirBackupSummary.directory}</ResultLine>
          <ResultLine label={t("backupResults.manifestId")}>{dirBackupSummary.backup_id}</ResultLine>
          {consistency(dirBackupSummary)}
          {warnings(dirBackupSummary.warnings)}
        </ResultCard>
      )}

      {binlogBackupSummary && (
        <ResultCard
          ok
          title={t("backupResults.binlogSuccess")}
          action={verifyButton(binlogBackupSummary.target_dir)}
          facts={[
            [t("backupResults.database"), binlogBackupSummary.database],
            [t("backupResults.binlogEvents"), number(binlogBackupSummary.total_events)],
            [t("backupResults.compressedSize"), formatBytes(binlogBackupSummary.total_compressed_bytes)],
            [t("backupResults.duration"), formatDuration(binlogBackupSummary.duration_ms)],
          ]}
        >
          <ResultLine label={t("backupResults.savedTo")}>{binlogBackupSummary.target_dir}</ResultLine>
          <ResultLine label={t("backupResults.startCoords")}>{binlogBackupSummary.start_coordinates}</ResultLine>
          <ResultLine label={t("backupResults.endCoords")}>{binlogBackupSummary.end_coordinates}</ResultLine>
          <ResultLine label={t("backupResults.manifestId")}>{binlogBackupSummary.backup_id}</ResultLine>
        </ResultCard>
      )}

      {fileBackupPath && (
        <ResultCard ok title={t("backupResults.fileCopySuccess", { engine: isDuckDb ? "DuckDB" : "SQLite" })} facts={[]}>
          <ResultLine label={t("backupResults.savedTo")}>{fileBackupPath}</ResultLine>
          <p className="text-[11px] text-fg-muted">
            {isDuckDb ? (
              t("backupResults.duckdbNote")
            ) : (
              <>
                {t("backupResults.sqliteNote1")} <code className="font-mono">VACUUM INTO</code>{" "}
                {t("backupResults.sqliteNote2")}
              </>
            )}
          </p>
        </ResultCard>
      )}
    </>
  );
};
