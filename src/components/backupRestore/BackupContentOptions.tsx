import React from "react";
import { useTranslation } from "react-i18next";
import { Segmented, SelectControl, SettingRow, Switch } from "../settings/controls";
import { ghostBtn } from "../ui/styles";
import { uiLocale } from "../../i18n/format";
import { AdvancedGroup } from "./parts";
import type { BackupRestoreState } from "./useBackupRestore";

/** Which tables, and whether their rows. An incremental copy follows the binlog: neither applies. */
export const BackupContentRows: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const {
    backupFormat,
    backupScope,
    contentMode,
    currentDbTables,
    folderCopyType,
    selectedTables,
    setBackupScope,
    setContentMode,
    setSelectedTables,
  } = state;
  if (folderCopyType === "incremental_binlog") return null;

  const inFolder = backupFormat === "directory";
  const descriptions = {
    structure_and_data: "contentOptions.structureAndDataDesc",
    structure_only: "contentOptions.structureOnlyDesc",
    data_only: "contentOptions.dataOnlyDesc",
  } as const;

  return (
    <>
      <SettingRow
        title={t("contentOptions.tables")}
        description={t(backupScope === "tables" ? "contentOptions.specificTablesDesc" : "contentOptions.wholeDbDesc")}
        below={
          backupScope === "tables" && (
            <div className="rounded-md border border-line bg-surface">
              <div className="flex items-center gap-1 px-1.5 py-1 border-b border-line">
                <button type="button" className={ghostBtn} onClick={() => setSelectedTables(currentDbTables.map((tbl) => tbl.name))}>
                  {t("contentOptions.selectAll")}
                </button>
                <button type="button" className={ghostBtn} onClick={() => setSelectedTables([])}>
                  {t("contentOptions.deselectAll")}
                </button>
              </div>
              <div className="max-h-44 overflow-y-auto p-1.5">
                {currentDbTables.length === 0 && (
                  <p className="px-2 py-1.5 text-[11px] text-fg-muted">{t("contentOptions.noTables")}</p>
                )}
                {currentDbTables.map((tbl) => (
                  <label key={tbl.name} className="flex items-center gap-2.5 px-2 py-1 rounded hover:bg-hover cursor-pointer text-xs">
                    <input
                      type="checkbox"
                      checked={selectedTables.includes(tbl.name)}
                      onChange={(e) =>
                        setSelectedTables(
                          e.target.checked
                            ? [...selectedTables, tbl.name]
                            : selectedTables.filter((name) => name !== tbl.name),
                        )
                      }
                    />
                    <span className="flex-1 font-mono text-fg break-all">{tbl.name}</span>
                    {tbl.rows_count != null && (
                      <span className="text-[11px] text-fg-muted">
                        {t("contentOptions.rowsSuffix", { count: tbl.rows_count.toLocaleString(uiLocale()) as never })}
                      </span>
                    )}
                  </label>
                ))}
              </div>
            </div>
          )
        }
      >
        <Segmented
          label={t("contentOptions.tables")}
          value={backupScope}
          options={[
            { value: "database", label: t("contentOptions.wholeDb", { count: currentDbTables.length }) },
            { value: "tables", label: t("contentOptions.specificTables", { count: selectedTables.length }) },
          ]}
          onChange={setBackupScope}
        />
      </SettingRow>

      {/* A differential copy always compares and copies the rows. */}
      {folderCopyType !== "differential" && (
        <SettingRow
          title={t("contentOptions.contentModeLabel")}
          description={
            inFolder
              ? `${t(descriptions[contentMode])} ${t("contentOptions.dataOnlyFolderHint")}`
              : t(descriptions[contentMode])
          }
        >
          <Segmented
            label={t("contentOptions.contentModeLabel")}
            value={contentMode}
            options={[
              { value: "structure_and_data" as const, label: t("contentOptions.structureAndData") },
              { value: "structure_only" as const, label: t("contentOptions.structureOnly") },
              ...(inFolder ? [] : [{ value: "data_only" as const, label: t("contentOptions.dataOnly") }]),
            ]}
            onChange={setContentMode}
          />
        </SettingRow>
      )}
    </>
  );
};

/** Everything with a sensible default, limited to what the chosen format uses. */
export const BackupAdvancedOptions: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const {
    addDropTable,
    backupFormat,
    backupScope,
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
    isOracle,
    isPostgres,
    isSqlServer,
    setAddDropTable,
    setChunkSizeRows,
    setCompression,
    setIncludeCreateDb,
    setIncludeReplicationCoords,
    setIncludeRoutines,
    setIncludeTriggers,
    setIncludeViews,
    setInsertBatchSize,
    setZstdLevel,
    sqlDumpOnly,
    zstdLevel,
  } = state;

  const inFolder = backupFormat === "directory";
  const incremental = folderCopyType === "incremental_binlog";
  const wholeDatabase = backupScope === "database";
  const withStructure = folderCopyType === "differential" || contentMode !== "data_only";
  const withRows = folderCopyType === "differential" || contentMode !== "structure_only";

  const toggle = (title: string, checked: boolean, onChange: (value: boolean) => void, description?: React.ReactNode) => (
    <SettingRow title={title} description={description}>
      <Switch label={title} checked={checked} onChange={onChange} />
    </SettingRow>
  );
  const code = (sql: string) => <code className="font-mono">{sql}</code>;

  return (
    <AdvancedGroup title={t("contentOptions.advancedOptions")}>
      {!incremental && withStructure && (
        <>
          {wholeDatabase && toggle(t("contentOptions.includeViews"), includeViews, setIncludeViews)}
          {wholeDatabase && !isDuckDb && toggle(t("contentOptions.includeRoutines"), includeRoutines, setIncludeRoutines)}
          {toggle(t("contentOptions.includeTriggers"), includeTriggers, setIncludeTriggers)}
        </>
      )}
      {!inFolder && (
        <>
          {wholeDatabase && !isOracle &&
            toggle(
              t("contentOptions.includeCreateDb"),
              includeCreateDb,
              setIncludeCreateDb,
              code(isPostgres || isSqlServer || isDuckDb ? "CREATE SCHEMA IF NOT EXISTS" : "CREATE DATABASE IF NOT EXISTS"),
            )}
          {withStructure &&
            toggle(
              t("contentOptions.addDropTable"),
              addDropTable,
              setAddDropTable,
              code(isOracle ? "DROP TABLE ... CASCADE CONSTRAINTS" : "DROP TABLE IF EXISTS"),
            )}
          {withRows && (
            <SettingRow title={t("contentOptions.rowsPerInsert")}>
              <SelectControl
                label={t("contentOptions.rowsPerInsert")}
                value={insertBatchSize}
                options={[
                  { value: 100, label: t("contentOptions.batch100") },
                  { value: 250, label: t("contentOptions.batch250") },
                  { value: 500, label: t("contentOptions.batch500") },
                  { value: 1000, label: t("contentOptions.batch1000") },
                ]}
                onChange={setInsertBatchSize}
              />
            </SettingRow>
          )}
        </>
      )}
      {inFolder && (
        <>
          <SettingRow title={t("dirSettings.compression")}>
            <SelectControl
              label={t("dirSettings.compression")}
              value={compression}
              options={[
                { value: "zstd", label: t("dirSettings.compZstd") },
                { value: "gzip", label: t("dirSettings.compGzip") },
                { value: "none", label: t("dirSettings.compNone") },
              ]}
              onChange={setCompression}
            />
          </SettingRow>
          {!incremental && withRows && compression === "zstd" && (
            <SettingRow title={t("dirSettings.zstdLevel", { level: zstdLevel })} description={t("dirSettings.zstdLevelDesc")}>
              <input
                type="range"
                min={1}
                max={19}
                value={zstdLevel}
                aria-label={t("dirSettings.zstdLevel", { level: zstdLevel })}
                onChange={(e) => setZstdLevel(Number(e.target.value))}
                className="w-44 accent-accent"
              />
            </SettingRow>
          )}
          {!incremental && withRows && (
            <SettingRow title={t("dirSettings.chunkSize")}>
              <SelectControl
                label={t("dirSettings.chunkSize")}
                value={chunkSizeRows}
                options={[
                  { value: 25000, label: t("dirSettings.chunk25k") },
                  { value: 50000, label: t("dirSettings.chunk50k") },
                  { value: 100000, label: t("dirSettings.chunk100k") },
                  { value: 250000, label: t("dirSettings.chunk250k") },
                ]}
                onChange={setChunkSizeRows}
              />
            </SettingRow>
          )}
        </>
      )}
      {!sqlDumpOnly && !incremental &&
        toggle(
          t("contentOptions.includeReplication"),
          includeReplicationCoords,
          setIncludeReplicationCoords,
          t("contentOptions.includeReplicationDesc"),
        )}
      {!sqlDumpOnly && !inFolder && (
        <p className="px-4 py-3 text-[11px] text-fg-muted">{t("contentOptions.fkNote")}</p>
      )}
    </AdvancedGroup>
  );
};
