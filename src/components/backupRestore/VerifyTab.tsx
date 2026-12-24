import React from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle } from "lucide-react";
import { SettingGroup } from "../settings/controls";
import { uiLocale } from "../../i18n/format";
import { PathRow, ProblemList, ResultCard } from "./parts";
import type { BackupRestoreState } from "./useBackupRestore";

export const VerifyTab: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const { handlePickVerifyBaseDir, handlePickVerifyDir, isBusy, verifyBaseDir, verifyDir, verifyError, verifyResult } = state;
  const number = (value: number) => value.toLocaleString(uiLocale());

  return (
    <div className="space-y-5">
      {verifyError && (
        <div
          role="alert"
          aria-live="assertive"
          className="sticky top-0 z-10 p-3.5 rounded-lg border border-danger/40 bg-surface shadow-pop text-danger text-xs flex items-start gap-2.5"
        >
          <AlertCircle className="w-4 h-4 shrink-0" />
          <div className="flex-1 min-w-0 select-text">
            <span className="font-semibold block mb-0.5">{t("verifyTab.errorHeader")}</span>
            <span className="text-[11px] text-fg break-words">{verifyError}</span>
          </div>
        </div>
      )}

      {verifyResult && (
        <ResultCard
          ok={verifyResult.valid}
          title={t(verifyResult.valid ? "verifyTab.validTitle" : "verifyTab.invalidTitle")}
          facts={[
            [t("verifyTab.totalFiles"), number(verifyResult.total_files)],
            [t("verifyTab.verifiedFiles"), number(verifyResult.verified_files)],
            [
              t("verifyTab.corruptedMissing"),
              number(
                verifyResult.corrupted_files.length +
                  verifyResult.missing_files.length +
                  verifyResult.decompression_errors.length,
              ),
            ],
          ]}
        >
          <ProblemList title={t("verifyTab.missingListTitle")} items={verifyResult.missing_files} />
          <ProblemList title={t("verifyTab.corruptedListTitle")} items={verifyResult.corrupted_files} />
          <ProblemList title={t("verifyTab.decompErrorsTitle")} items={verifyResult.decompression_errors} />
          <ProblemList title={t("verifyTab.detailsTitle")} items={verifyResult.errors} />
        </ResultCard>
      )}

      <fieldset disabled={isBusy} className="min-w-0">
        <SettingGroup description={t("verifyTab.description")}>
          <PathRow
            title={t("restoreSource.dirLabel")}
            description={t("restoreSource.dirDesc")}
            value={verifyDir}
            onPick={() => void handlePickVerifyDir()}
          />
          <PathRow
            title={t("restoreSource.baseDirOptional")}
            description={t("restoreSource.baseDirMovedHint")}
            value={verifyBaseDir}
            onPick={() => void handlePickVerifyBaseDir()}
          />
        </SettingGroup>
      </fieldset>
    </div>
  );
};
