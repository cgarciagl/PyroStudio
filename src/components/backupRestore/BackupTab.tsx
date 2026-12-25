import React from "react";
import { useTranslation } from "react-i18next";
import { Segmented, SelectControl, SettingGroup, SettingRow } from "../settings/controls";
import { BackupAdvancedOptions, BackupContentRows } from "./BackupContentOptions";
import { DirectoryBackupRows } from "./DirectoryBackupSettings";
import { BackupResults } from "./BackupResults";
import type { BackupRestoreState } from "./useBackupRestore";

export const BackupTab: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const {
    backupDb,
    backupFormat,
    currentDbTables,
    databases,
    isBusy,
    copiesFile,
    isDuckDb,
    isPostgres,
    isSqlServer,
    isSqlite,
    sqlDumpOnly,
    setBackupDb,
    setBackupFormat,
    setCopiesFile,
    setSelectedTables,
  } = state;

  if (isSqlite) {
    return (
      <div className="space-y-5">
        <BackupResults state={state} />
        <SettingGroup title={t("backupTab.hotBackupTitle")}>
          <SettingRow title={t("backupTab.database")} description={t("backupTab.hotBackupSubtitle")}>
            <span className="font-mono text-xs text-fg">{backupDb || "main"}</span>
          </SettingRow>
          <div className="px-4 py-3 text-[11px] text-fg-muted leading-relaxed space-y-2">
            <p>
              {t("backupTab.vacuumIntro1")} <code className="font-mono text-fg">VACUUM INTO</code>{" "}
              {t("backupTab.vacuumIntro2")}
            </p>
            <ul className="list-disc pl-4 space-y-1">
              <li>{t("backupTab.vacuumBullet1")}</li>
              <li>{t("backupTab.vacuumBullet2", { count: currentDbTables.length })}</li>
              <li>{t("backupTab.vacuumBullet3")}</li>
            </ul>
          </div>
        </SettingGroup>
      </div>
    );
  }

  const inFolder = backupFormat === "directory";
  const databaseLabel = t(isPostgres || isSqlServer || isDuckDb ? "backupTab.schema" : "backupTab.database");

  return (
    <div className="space-y-5">
      <BackupResults state={state} />
      <fieldset disabled={isBusy} className="space-y-5 min-w-0">
        {/* The format goes first in DuckDB: a copy of the file has nothing else to choose. */}
        {isDuckDb && (
          <SettingGroup title={t("backupTab.groupHow")}>
            <SettingRow
              title={t("backupTab.backupFormat")}
              description={t(copiesFile ? "backupTab.fileCopyDesc" : "backupTab.duckdbSqlDesc")}
            >
              <Segmented
                label={t("backupTab.backupFormat")}
                value={copiesFile ? "copy" : "sql"}
                options={[
                  { value: "sql", label: t("backupTab.singleSqlTitle") },
                  { value: "copy", label: t("backupTab.fileCopyTitle") },
                ]}
                onChange={(format) => setCopiesFile(format === "copy")}
              />
            </SettingRow>
          </SettingGroup>
        )}
        {!(isDuckDb && copiesFile) && (
        <SettingGroup title={t("backupTab.groupWhat")}>
          <SettingRow title={databaseLabel}>
            <SelectControl
              label={databaseLabel}
              value={backupDb}
              options={databases.map((db) => ({
                value: db.name,
                label: db.tables_count ? `${db.name} ${t("backupTab.tablesCount", { count: db.tables_count })}` : db.name,
              }))}
              onChange={(name) => {
                setBackupDb(name);
                setSelectedTables([]);
              }}
            />
          </SettingRow>
          <BackupContentRows state={state} />
        </SettingGroup>
        )}

        {/* PostgreSQL, Oracle and SQL Server only have the SQL file. */}
        {!isDuckDb && (
        <SettingGroup title={t("backupTab.groupHow")}>
          <SettingRow
            title={t("backupTab.backupFormat")}
            description={t(inFolder ? "backupTab.structuredDirDesc" : "backupTab.singleSqlDesc")}
          >
            {sqlDumpOnly ? (
              <span className="text-xs text-fg">{t("backupTab.singleSqlTitle")}</span>
            ) : (
              <Segmented
                label={t("backupTab.backupFormat")}
                value={backupFormat}
                options={[
                  { value: "file", label: t("backupTab.singleSqlTitle") },
                  { value: "directory", label: t("backupTab.structuredDirTitle") },
                ]}
                onChange={setBackupFormat}
              />
            )}
          </SettingRow>
          {!sqlDumpOnly && inFolder && <DirectoryBackupRows state={state} />}
        </SettingGroup>
        )}

        {!(isDuckDb && copiesFile) && <BackupAdvancedOptions state={state} />}
      </fieldset>
    </div>
  );
};
