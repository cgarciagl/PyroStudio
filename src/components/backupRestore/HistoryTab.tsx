import React from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, CheckCircle2, History as HistoryIcon, RefreshCw, Trash2 } from "lucide-react";
import { ghostBtn } from "../ui/styles";
import { EmptyState, Spinner } from "../ui/Modal";
import { uiLocale } from "../../i18n/format";
import { formatDuration } from "../../i18n/duration";
import { formatBytes } from "./formatBytes";
import type { BackupRestoreState } from "./useBackupRestore";

export const HistoryTab: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const { handleClearHistory, historyRecords, isLoadingHistory, loadHistory } = state;
  const second = "text-[11px] text-fg-muted";

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className={second}>{t("historyTab.subtitle")}</p>
        <div className="flex items-center gap-1">
          <button type="button" onClick={() => void loadHistory()} disabled={isLoadingHistory} className={ghostBtn}>
            <RefreshCw className={`w-3.5 h-3.5 ${isLoadingHistory ? "animate-spin" : ""}`} />
            {t("historyTab.refresh")}
          </button>
          <button
            type="button"
            onClick={handleClearHistory}
            disabled={historyRecords.length === 0 || isLoadingHistory}
            className={`${ghostBtn} hover:text-danger`}
          >
            <Trash2 className="w-3.5 h-3.5" />
            {t("historyTab.clearHistory")}
          </button>
        </div>
      </div>

      {isLoadingHistory ? (
        <div className="py-12 flex justify-center">
          <Spinner className="w-6 h-6" />
        </div>
      ) : historyRecords.length === 0 ? (
        <EmptyState
          icon={<HistoryIcon className="w-8 h-8" />}
          title={t("historyTab.emptyTitle")}
          description={t("historyTab.emptyDesc")}
        />
      ) : (
        <div className="border border-line rounded-lg overflow-x-auto bg-raised">
          <table className="w-full text-left text-xs">
            <thead className="border-b border-line text-[11px] text-fg-muted whitespace-nowrap">
              <tr>
                <th className="py-2 pl-3 pr-1 w-8">
                  <span className="sr-only">{t("historyTab.colStatus")}</span>
                </th>
                <th className="py-2 px-3 font-medium">{t("historyTab.colDateTime")}</th>
                <th className="py-2 px-3 font-medium">{t("historyTab.colProfileSource")}</th>
                <th className="py-2 px-3 font-medium">{t("historyTab.colDatabase")}</th>
                <th className="py-2 px-3 font-medium text-right">{t("historyTab.colRowsTables")}</th>
                <th className="py-2 px-3 font-medium text-right">{t("historyTab.colSize")}</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {historyRecords.map((record) => {
                const ok = record.status === "success";
                const Icon = ok ? CheckCircle2 : AlertCircle;
                return (
                    <tr key={record.id} className="align-top" title={record.target_path}>
                      <td className="py-2 pl-3 pr-1">
                        <Icon
                          role="img"
                          aria-label={t(ok ? "historyTab.statusSuccess" : "historyTab.statusFailed")}
                          className={`w-4 h-4 ${ok ? "text-success" : "text-danger"}`}
                        />
                      </td>
                      <td className="py-2 px-3 whitespace-nowrap">
                        <div className="text-fg">{new Date(record.started_at).toLocaleString(uiLocale())}</div>
                        <div className={second}>{formatDuration(record.duration_ms)}</div>
                      </td>
                      <td className="py-2 px-3">
                        <div className="text-fg">{record.profile_name || t("historyTab.manualFallback")}</div>
                        {record.error_message && (
                          <div className="mt-0.5 max-w-[260px] text-[11px] text-danger break-words select-text">
                            {record.error_message}
                          </div>
                        )}
                      </td>
                      <td className="py-2 px-3">
                        <div className="font-mono text-fg">{record.database}</div>
                        <div className={second}>
                          {t(record.backup_format === "sql" ? "profilesTab.formatSql" : "profilesTab.formatDir")}
                        </div>
                      </td>
                      <td className="py-2 px-3 text-right whitespace-nowrap">
                        <div className="text-fg tabular-nums">{record.total_rows.toLocaleString(uiLocale())}</div>
                        <div className={second}>{t("historyTab.tablesCount", { count: record.total_tables })}</div>
                      </td>
                      <td className="py-2 px-3 text-right whitespace-nowrap text-fg tabular-nums">
                        {formatBytes(record.total_bytes)}
                      </td>
                    </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
};
