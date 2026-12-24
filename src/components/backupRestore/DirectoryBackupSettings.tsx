import React from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, CheckCircle2, RefreshCw } from "lucide-react";
import { Segmented, SettingRow } from "../settings/controls";
import { Spinner } from "../ui/Modal";
import { ghostBtn } from "../ui/styles";
import { PathRow } from "./parts";
import type { BackupRestoreState } from "./useBackupRestore";

/** Folder backup: destination, kind of copy and what each kind needs. */
export const DirectoryBackupRows: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const {
    backupDir,
    baseBackupDir,
    binlogChainCheck,
    binlogReq,
    handleCheckBinlogReq,
    handlePickBackupDir,
    handlePickBaseBackupDir,
    handleVerifyChain,
    isCheckingChain,
    isLoadingBinlogReq,
    setStructuredBackupType,
    structuredBackupType,
  } = state;
  const incremental = structuredBackupType === "incremental_binlog";
  const descriptions = {
    full: "dirSettings.fullDesc",
    differential: "dirSettings.diffDesc",
    incremental_binlog: "dirSettings.incDesc",
  } as const;

  return (
    <>
      <PathRow
        title={t("dirSettings.destDir")}
        description={t("dirSettings.destDirDesc")}
        value={backupDir}
        onPick={() => void handlePickBackupDir()}
      />
      <SettingRow title={t("dirSettings.strategyLabel")} description={t(descriptions[structuredBackupType])}>
        <Segmented
          label={t("dirSettings.strategyLabel")}
          value={structuredBackupType}
          options={[
            { value: "full", label: t("dirSettings.fullTitle") },
            { value: "differential", label: t("dirSettings.diffTitle") },
            { value: "incremental_binlog", label: t("dirSettings.incTitle") },
          ]}
          onChange={(type) => {
            setStructuredBackupType(type);
            if (type === "incremental_binlog") {
              if (!binlogReq) void handleCheckBinlogReq();
              if (baseBackupDir) void handleVerifyChain(baseBackupDir);
            }
          }}
        />
      </SettingRow>

      {structuredBackupType !== "full" && (
        <PathRow
          title={t("dirSettings.baseBackupDir")}
          description={t(incremental ? "dirSettings.baseBackupHint" : "dirSettings.diffChecksumHint")}
          value={baseBackupDir}
          onPick={() => void handlePickBaseBackupDir()}
        >
          {incremental && isCheckingChain && (
            <p className="flex items-center gap-2 text-[11px] text-fg-muted">
              <Spinner className="w-3.5 h-3.5" /> {t("dirSettings.verifyingChain")}
            </p>
          )}
          {incremental && !isCheckingChain && binlogChainCheck && (
            <div className="flex items-start gap-2 text-[11px]">
              {binlogChainCheck.is_valid ? (
                <CheckCircle2 className="w-3.5 h-3.5 text-success shrink-0 mt-px" />
              ) : (
                <AlertCircle className="w-3.5 h-3.5 text-warning shrink-0 mt-px" />
              )}
              <div>
                <div className="text-fg">{t(binlogChainCheck.is_valid ? "dirSettings.chainValid" : "dirSettings.chainWarning")}</div>
                <div className="text-fg-muted">{binlogChainCheck.message}</div>
              </div>
            </div>
          )}
        </PathRow>
      )}

      {incremental && (
        <SettingRow
          title={t("dirSettings.binlogStatusTitle")}
          below={
            binlogReq && (
              <>
                <dl className="grid grid-cols-[repeat(auto-fill,minmax(130px,1fr))] gap-x-4 gap-y-2 text-[11px]">
                  {([
                    ["log_bin", t(binlogReq.log_bin_enabled ? "dirSettings.activeOn" : "dirSettings.inactiveOff"), !binlogReq.log_bin_enabled],
                    [t("dirSettings.formatLabel"), binlogReq.binlog_format, binlogReq.binlog_format.toUpperCase() === "ROW"],
                    [
                      t("dirSettings.replPrivs"),
                      t(binlogReq.has_replication_client ? "dirSettings.granted" : "dirSettings.limited"),
                      !binlogReq.has_replication_client,
                    ],
                    [t("dirSettings.availableLogs"), binlogReq.available_logs_count, false],
                    ...(binlogReq.current_binlog_file
                      ? [[t("dirSettings.activeCoords"), `${binlogReq.current_binlog_file}:${binlogReq.current_binlog_pos || 0}`, false] as const]
                      : []),
                  ] as const).map(([label, value, problem]) => (
                    <div key={label} className="min-w-0">
                      <dt className="text-fg-muted">{label}</dt>
                      <dd className={`break-all ${problem ? "text-warning" : "text-fg"}`}>{value}</dd>
                    </div>
                  ))}
                </dl>
                {binlogReq.suggestions.length > 0 && (
                  <div className="text-[11px]">
                    <div className="text-warning mb-0.5">{t("dirSettings.suggestionsTitle")}</div>
                    <ul className="list-disc pl-4 space-y-0.5 text-fg-muted">
                      {binlogReq.suggestions.map((suggestion) => (
                        <li key={suggestion}>{suggestion}</li>
                      ))}
                    </ul>
                  </div>
                )}
              </>
            )
          }
        >
          <button type="button" className={ghostBtn} onClick={() => void handleCheckBinlogReq()} disabled={isLoadingBinlogReq}>
            <RefreshCw className={`w-3.5 h-3.5 ${isLoadingBinlogReq ? "animate-spin" : ""}`} />
            {t(isLoadingBinlogReq ? "dirSettings.checkingBinlog" : "dirSettings.checkBtn")}
          </button>
        </SettingRow>
      )}
    </>
  );
};
