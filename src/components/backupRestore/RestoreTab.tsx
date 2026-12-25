import React from "react";
import { useTranslation } from "react-i18next";
import { Segmented, SelectControl, SettingGroup, SettingRow, Switch } from "../settings/controls";
import { inputClass } from "../ui/styles";
import { RestoreSourceRows } from "./RestoreSourcePicker";
import { RestoreResults } from "./RestoreResults";
import type { BackupRestoreState } from "./useBackupRestore";

export const RestoreTab: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const {
    databases,
    isBusy,
    isDuckDb,
    isOracle,
    isSqlite,
    newDatabaseName,
    restoreDisableFk,
    restoreFormat,
    restoreStopOnError,
    restoreTargetDb,
    restoreTargetType,
    setNewDatabaseName,
    setRestoreDisableFk,
    setRestoreFormat,
    setRestoreStopOnError,
    setRestoreTargetDb,
    setRestoreTargetType,
    sqlDumpOnly,
  } = state;

  if (isSqlite) {
    return (
      <SettingGroup title={t("restoreTab.sqliteTitle")} description={`${t("restoreTab.sqliteSubtitle")} ${t("restoreTab.sqliteIntro")}`}>
        <SettingRow title={t("restoreTab.option1Title")} description={t("restoreTab.option1Desc")} />
        <SettingRow title={t("restoreTab.option2Title")} description={t("restoreTab.option2Desc")} />
      </SettingGroup>
    );
  }

  const intoNew = restoreTargetType === "new";
  return (
    <div className="space-y-5">
      <RestoreResults state={state} />
      <fieldset disabled={isBusy} className="space-y-5 min-w-0">
        <SettingGroup title={t("restoreTab.groupSource")}>
          {/* Folder backups are MariaDB/MySQL. */}
          {!sqlDumpOnly && (
            <SettingRow
              title={t("restoreTab.restoreFormat")}
              description={t(restoreFormat === "file" ? "restoreTab.sqlFileDesc" : "restoreTab.structuredDirDesc")}
            >
              <Segmented
                label={t("restoreTab.restoreFormat")}
                value={restoreFormat}
                options={[
                  { value: "file", label: t("restoreTab.sqlFileTitle") },
                  { value: "directory", label: t("restoreTab.structuredDirTitle") },
                ]}
                onChange={setRestoreFormat}
              />
            </SettingRow>
          )}
          <RestoreSourceRows state={state} />
          {isDuckDb && (
            <p className="px-4 py-3 text-[11px] text-fg-muted">{t("restoreTab.duckdbCopyNote")}</p>
          )}
        </SettingGroup>

        <SettingGroup title={t("restoreTab.targetDbHeader")}>
          <SettingRow
            title={t("restoreTab.target")}
            description={t(intoNew ? "restoreTab.newDbDesc" : "restoreTab.existingDbDesc")}
          >
            {/* An Oracle schema is a user: a restore never creates one. */}
            {isOracle ? (
              <span className="text-xs text-fg">{t("restoreTab.existingDbTitle")}</span>
            ) : (
              <Segmented
                label={t("restoreTab.target")}
                value={restoreTargetType}
                options={[
                  { value: "existing", label: t("restoreTab.existingDbTitle") },
                  { value: "new", label: t("restoreTab.newDbTitle") },
                ]}
                onChange={setRestoreTargetType}
              />
            )}
          </SettingRow>
          {intoNew ? (
            <SettingRow title={t("restoreTab.newDbNameLabel")}>
              <input
                type="text"
                className={`${inputClass} w-60 font-mono`}
                aria-label={t("restoreTab.newDbNameLabel")}
                value={newDatabaseName}
                placeholder={t("restoreTab.newDbPlaceholder")}
                onChange={(e) => setNewDatabaseName(e.target.value)}
              />
            </SettingRow>
          ) : (
            <SettingRow title={t("restoreTab.selectExistingDb")}>
              <SelectControl
                label={t("restoreTab.selectExistingDb")}
                value={restoreTargetDb}
                options={databases.map((db) => ({ value: db.name, label: db.name }))}
                onChange={setRestoreTargetDb}
              />
            </SettingRow>
          )}
        </SettingGroup>

        <SettingGroup title={t("restoreTab.execControlHeader")}>
          {/* DuckDB always checks them: its dumps are written in an order that works. */}
          {!isDuckDb && (
            <SettingRow title={t("restoreTab.disableFk")} description={t("restoreTab.disableFkDesc")}>
              <Switch label={t("restoreTab.disableFk")} checked={restoreDisableFk} onChange={setRestoreDisableFk} />
            </SettingRow>
          )}
          <SettingRow title={t("restoreTab.stopOnError")} description={t("restoreTab.stopOnErrorDesc")}>
            <Switch label={t("restoreTab.stopOnError")} checked={restoreStopOnError} onChange={setRestoreStopOnError} />
          </SettingRow>
        </SettingGroup>
      </fieldset>
    </div>
  );
};
