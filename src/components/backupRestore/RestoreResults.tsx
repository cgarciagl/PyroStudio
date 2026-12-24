import React from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle } from "lucide-react";
import { Spinner } from "../ui/Modal";
import { formatDecimal, uiLocale } from "../../i18n/format";
import { formatDuration } from "../../i18n/duration";
import { formatBytes } from "./formatBytes";
import { ProblemList, ResultCard, ResultLine } from "./parts";
import type { BackupRestoreState } from "./useBackupRestore";

const Progress: React.FC<{ stage: string; percent: number; left: string; right: string; detail?: string }> = ({
  stage,
  percent,
  left,
  right,
  detail,
}) => (
  <div className="p-4 rounded-lg border border-line-strong bg-raised text-xs space-y-2.5" data-restore-progress>
    <div className="flex items-center justify-between gap-3">
      <span className="flex items-center gap-2 text-sm font-semibold text-fg">
        <Spinner className="w-4 h-4" /> {stage}
      </span>
      <span className="text-fg tabular-nums">{formatDecimal(percent, 1)}%</span>
    </div>
    <div
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(percent)}
      aria-label={stage}
      className="h-1.5 rounded-full bg-canvas overflow-hidden"
    >
      <div
        className="h-full rounded-full bg-accent transition-[width] duration-150"
        style={{ width: `${Math.min(100, Math.max(0, percent))}%` }}
      />
    </div>
    <div className="flex items-center justify-between gap-3 text-[11px] text-fg-muted">
      <span>{left}</span>
      <span>{right}</span>
    </div>
    {detail && <div className="font-mono text-[11px] text-fg-muted truncate">{detail}</div>}
  </div>
);

/** Restore progress (SQL file or folder) and the summary of the last restore, including point-in-time. */
export const RestoreResults: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const {
    dirRestoreProgress,
    dirRestoreSummary,
    isRestoring,
    pointInTimeSummary,
    restoreError,
    restoreProgress,
    restoreSummary,
  } = state;
  const number = (value: number) => value.toLocaleString(uiLocale());

  return (
    <>
      {restoreError && (
        <div
          role="alert"
          aria-live="assertive"
          className="sticky top-0 z-10 p-3.5 rounded-lg border border-danger/40 bg-surface shadow-pop text-danger text-xs flex items-start gap-2.5"
        >
          <AlertCircle className="w-4 h-4 shrink-0" />
          <div className="flex-1 min-w-0 select-text">
            <span className="font-semibold block mb-0.5">{t("restoreResults.errorHeader")}</span>
            <span className="text-[11px] text-fg break-words">{restoreError}</span>
          </div>
        </div>
      )}

      {isRestoring && restoreProgress && (
        <Progress
          stage={restoreProgress.stage}
          percent={restoreProgress.percent_complete}
          left={t("restoreResults.stmtsExecuted", { count: number(restoreProgress.statements_executed) as never })}
          right={`${formatBytes(restoreProgress.bytes_read)} / ${formatBytes(restoreProgress.total_bytes)}`}
          detail={restoreProgress.current_statement_preview}
        />
      )}
      {isRestoring && dirRestoreProgress && (
        <Progress
          stage={dirRestoreProgress.stage}
          percent={dirRestoreProgress.percent_complete}
          left={
            dirRestoreProgress.current_table
              ? t("restoreResults.tablePrefix", { table: dirRestoreProgress.current_table })
              : t("restoreResults.processingMetadata")
          }
          right={t("restoreResults.rowsRestored", { count: number(dirRestoreProgress.rows_restored) as never })}
        />
      )}

      {restoreSummary && !isRestoring && (
        <ResultCard
          ok={restoreSummary.failed_statements === 0}
          title={t(restoreSummary.failed_statements === 0 ? "restoreResults.sqlSuccess" : "restoreResults.sqlWarnings")}
          facts={[
            [t("restoreResults.targetDb"), restoreSummary.target_database],
            [t("restoreResults.totalStmts"), number(restoreSummary.total_statements)],
            [t("restoreResults.succeeded"), number(restoreSummary.successful_statements)],
            [t("restoreResults.failed"), number(restoreSummary.failed_statements)],
            [t("restoreResults.duration"), formatDuration(restoreSummary.duration_ms)],
          ]}
        >
          <ProblemList
            title={t("restoreResults.errorDetails", { count: restoreSummary.errors.length })}
            items={restoreSummary.errors}
          />
        </ResultCard>
      )}

      {dirRestoreSummary && !isRestoring && (
        <ResultCard
          ok={dirRestoreSummary.errors.length === 0}
          title={t(dirRestoreSummary.errors.length === 0 ? "restoreResults.dirSuccess" : "restoreResults.sqlWarnings")}
          facts={[
            [t("restoreResults.targetDb"), dirRestoreSummary.target_database],
            [t("restoreResults.tables"), number(dirRestoreSummary.total_tables)],
            [t("restoreResults.insertedRows"), number(dirRestoreSummary.total_rows)],
            [t("restoreResults.chunks"), number(dirRestoreSummary.total_chunks)],
            dirRestoreSummary.failed_statements > 0 && [
              t("restoreResults.failed"),
              number(dirRestoreSummary.failed_statements),
            ],
            [t("restoreResults.processedBytes"), formatBytes(dirRestoreSummary.bytes_processed)],
            [t("restoreResults.duration"), formatDuration(dirRestoreSummary.duration_ms)],
          ]}
        >
          <ProblemList
            title={t("restoreResults.errorDetails", { count: dirRestoreSummary.errors.length })}
            items={dirRestoreSummary.errors}
          />
        </ResultCard>
      )}

      {pointInTimeSummary && !isRestoring && (
        <ResultCard
          ok
          title={t("restoreResults.pitSuccess")}
          facts={[
            [t("restoreResults.targetDb"), pointInTimeSummary.target_database],
            [t("restoreResults.baseTables"), number(pointInTimeSummary.base_tables_restored)],
            [t("restoreResults.incrementals"), number(pointInTimeSummary.incrementals_applied)],
            [t("restoreResults.binlogEvents"), number(pointInTimeSummary.events_replayed)],
            [t("restoreResults.duration"), formatDuration(pointInTimeSummary.duration_ms)],
          ]}
        >
          {pointInTimeSummary.point_in_time_reached && (
            <ResultLine label={t("restoreResults.pitReached")}>{pointInTimeSummary.point_in_time_reached}</ResultLine>
          )}
        </ResultCard>
      )}
    </>
  );
};
