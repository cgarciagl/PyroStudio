import React from "react";
import { useTranslation } from "react-i18next";
import { Plus, Trash2 } from "lucide-react";
import { Segmented, SettingRow } from "../settings/controls";
import { dangerGhostBtn, secondaryBtn } from "../ui/styles";
import { PathRow } from "./parts";
import type { BackupRestoreState } from "./useBackupRestore";

/** Restore source: a .sql file, or a backup folder with its incremental chain. */
export const RestoreSourceRows: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const {
    handlePickRestoreBackupDir,
    handlePickRestoreBaseDir,
    handlePickRestoreFile,
    handlePickRestoreIncrementalDir,
    handleRemoveIncrementalDir,
    restoreBackupDir,
    restoreBaseBackupDir,
    restoreFilePath,
    restoreFormat,
    restoreIncrementalDirs,
    restoreStrategy,
    setRestoreBaseBackupDir,
    setRestoreStrategy,
  } = state;

  if (restoreFormat === "file") {
    return (
      <PathRow
        title={t("restoreSource.sqlFileLabel")}
        value={restoreFilePath}
        empty={t("restoreSource.noFileSelected")}
        onPick={() => void handlePickRestoreFile()}
      />
    );
  }

  const withIncrementals = restoreStrategy === "point_in_time";
  return (
    <>
      <SettingRow
        title={t("restoreSource.restoreMode")}
        description={t(withIncrementals ? "restoreSource.pitDesc" : "restoreSource.snapshotDesc")}
      >
        <Segmented
          label={t("restoreSource.restoreMode")}
          value={restoreStrategy}
          options={[
            { value: "snapshot", label: t("restoreSource.snapshotTitle") },
            { value: "point_in_time", label: t("restoreSource.pitTitle") },
          ]}
          onChange={setRestoreStrategy}
        />
      </SettingRow>

      {!withIncrementals && (
        <PathRow
          title={t("restoreSource.dirLabel")}
          description={t("restoreSource.dirDesc")}
          value={restoreBackupDir}
          onPick={() => void handlePickRestoreBackupDir()}
        />
      )}
      <PathRow
        title={t(withIncrementals ? "restoreSource.pitStep1" : "restoreSource.baseDirOptional")}
        description={t(withIncrementals ? "restoreSource.pitStartPoint" : "restoreSource.baseDirMovedHint")}
        value={restoreBaseBackupDir}
        onPick={() => void handlePickRestoreBaseDir()}
        onClear={() => setRestoreBaseBackupDir("")}
      />

      {withIncrementals && (
        <>
          <SettingRow
            title={t("restoreSource.pitStep2")}
            description={t("restoreSource.pitStep2Desc")}
            below={
              restoreIncrementalDirs.length > 0 && (
                <ol className="rounded-md border border-line bg-surface divide-y divide-line">
                  {restoreIncrementalDirs.map((dir, index) => (
                    <li key={dir} className="flex items-center gap-2.5 pl-2.5 pr-1 py-0.5 text-[11px]">
                      <span className="text-fg-muted tabular-nums">{index + 1}</span>
                      <span className="flex-1 min-w-0 font-mono text-fg break-all">{dir}</span>
                      <button
                        type="button"
                        className={dangerGhostBtn}
                        onClick={() => handleRemoveIncrementalDir(index)}
                        title={t("restoreSource.removeFolder")}
                        aria-label={`${t("restoreSource.removeFolder")} ${index + 1}`}
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </li>
                  ))}
                </ol>
              )
            }
          >
            <button type="button" className={secondaryBtn} onClick={() => void handlePickRestoreIncrementalDir()}>
              <Plus className="w-3.5 h-3.5" /> {t("restoreSource.addFolder")}
            </button>
          </SettingRow>
        </>
      )}
    </>
  );
};
