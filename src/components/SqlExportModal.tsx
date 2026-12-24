import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, Check, Copy, FileCode2, FileDown, Loader2, ShieldCheck } from "lucide-react";
import type { SqlDumpRequest, SqlDumpSummary } from "../types/database";
import { dbService } from "../services/tauriDb";
import { useSchemaStore } from "../stores/schemaStore";
import { useUIStore } from "../stores/uiStore";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { errorText } from "../utils/errors";
import { formatBytes } from "../utils/formatBytes";
import { uiLocale } from "../i18n/format";
import { formatDuration } from "../i18n/duration";
import { AdvancedGroup, ResultCard, ResultLine } from "./backupRestore/parts";
import { Segmented, SelectControl, SettingGroup, SettingRow, Switch } from "./settings/controls";
import { Modal } from "./ui/Modal";
import { ghostBtn, modalFooter, primaryBtn, secondaryBtn } from "./ui/styles";

interface SqlExportModalProps {
  isOpen: boolean;
  onClose: () => void;
  database: string;
  table?: string;
}

type ExportContentMode = "structure_and_data" | "structure_only" | "data_only";

/** Exports a database or one table to a .sql file or the clipboard, with the same options as a backup. */
export const SqlExportModal: React.FC<SqlExportModalProps> = ({ isOpen, onClose, database, table: initialTable }) => {
  const { t } = useTranslation(["transfer", "backup"]);
  const { tables, loadSchemaObjects } = useSchemaStore();
  const engine = useCapabilitiesStore((state) => state.engine);
  // Only MySQL/MariaDB has binlog coordinates and disables the foreign key
  // checks in the file; the other engines add the keys after the data.
  const isMysql = engine === "mysql";

  const [targetScope, setTargetScope] = useState<"database" | "table">(initialTable ? "table" : "database");
  const [selectedTable, setSelectedTable] = useState<string>(initialTable || "");
  const [contentMode, setContentMode] = useState<ExportContentMode>("structure_and_data");

  const [addDropTable, setAddDropTable] = useState(true);
  const [includeViews, setIncludeViews] = useState(true);
  const [includeRoutines, setIncludeRoutines] = useState(true);
  const [includeTriggers, setIncludeTriggers] = useState(true);
  const [insertBatchSize, setInsertBatchSize] = useState(250);
  const [includeReplicationCoords, setIncludeReplicationCoords] = useState(false);

  const [running, setRunning] = useState<"file" | "clipboard" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [summary, setSummary] = useState<SqlDumpSummary | null>(null);
  const [copied, setCopied] = useState(false);
  const bodyRef = useRef<HTMLDivElement>(null);

  // The result goes on top: bring it into view when the options were scrolled.
  useEffect(() => {
    if (summary && bodyRef.current) bodyRef.current.scrollTop = 0;
  }, [summary]);

  useEffect(() => {
    if (!isOpen) return;
    setError(null);
    setSummary(null);
    setCopied(false);
    setIncludeReplicationCoords(false);
    setTargetScope(initialTable ? "table" : "database");
    if (initialTable) setSelectedTable(initialTable);
    if (!tables[database] || tables[database].length === 0) void loadSchemaObjects(database);
  }, [isOpen, database, initialTable]);

  if (!isOpen) return null;

  const dbTables = tables[database] || [];
  const wholeDatabase = targetScope === "database";
  const withStructure = contentMode !== "data_only";
  const withRows = contentMode !== "structure_only";
  const isExporting = running !== null;
  const canExport = !isExporting && (wholeDatabase || Boolean(selectedTable));
  const number = (value: number) => value.toLocaleString(uiLocale());

  const suggestedFilename = () => {
    const timestamp = new Date().toISOString().replace(/[-:]/g, "").replace("T", "_").slice(0, 15);
    return `${database}${wholeDatabase ? "" : `_${selectedTable}`}_dump_${timestamp}.sql`;
  };

  const request = (outputFilePath?: string): SqlDumpRequest => ({
    database,
    tables: wholeDatabase ? undefined : [selectedTable],
    export_mode: contentMode,
    include_drop_table: addDropTable,
    include_views: includeViews && wholeDatabase,
    include_routines: includeRoutines && wholeDatabase,
    include_triggers: includeTriggers,
    insert_batch_size: insertBatchSize,
    output_file_path: outputFilePath,
    include_replication_coordinates: includeReplicationCoords && isMysql,
  });

  const exportToFile = async () => {
    setError(null);
    setSummary(null);
    try {
      const path = await dbService.saveSqlDialog(suggestedFilename());
      if (!path) return;
      setRunning("file");
      setSummary(await dbService.exportSqlDump(request(path)));
    } catch (err: unknown) {
      setError(errorText(err, t("sqlExport.exportError")));
    } finally {
      setRunning(null);
    }
  };

  const copyToClipboard = async () => {
    setError(null);
    setSummary(null);
    setRunning("clipboard");
    try {
      const result = await dbService.exportSqlDump(request());
      if (result.sql_preview) {
        await navigator.clipboard.writeText(result.sql_preview);
        setCopied(true);
        setTimeout(() => setCopied(false), 3000);
      }
      setSummary(result);
    } catch (err: unknown) {
      setError(errorText(err, t("sqlExport.clipboardError")));
    } finally {
      setRunning(null);
    }
  };

  const toggle = (title: string, checked: boolean, onChange: (value: boolean) => void, description?: React.ReactNode) => (
    <SettingRow title={title} description={description}>
      <Switch label={title} checked={checked} onChange={onChange} />
    </SettingRow>
  );
  const contentDescriptions = {
    structure_and_data: "backup:contentOptions.structureAndDataDesc",
    structure_only: "backup:contentOptions.structureOnlyDesc",
    data_only: "backup:contentOptions.dataOnlyDesc",
  } as const;

  return (
    <Modal
      isOpen={true}
      onClose={() => {
        if (!isExporting) onClose();
      }}
      title={t("sqlExport.title")}
      subtitle={<span className="font-mono">{database}</span>}
      icon={<FileCode2 className="w-5 h-5" />}
      size="md"
      bodyClassName="pyro-operation-modal flex flex-col overflow-hidden"
    >
      {/* Error Message (pinned above scrollable body) */}
      {error && (
        <div
          role="alert"
          aria-live="assertive"
          className="shrink-0 mx-5 mt-4 p-3 rounded-lg border border-danger/40 bg-canvas text-danger text-xs flex items-start gap-2.5 max-h-28 overflow-y-auto"
        >
          <AlertCircle className="w-4 h-4 shrink-0" />
          <div className="flex-1 min-w-0 select-text">
            <span className="font-semibold block mb-0.5">{t("sqlExport.errorHeader")}</span>
            <span className="font-mono text-[11px] break-words">{error}</span>
          </div>
        </div>
      )}

      <div ref={bodyRef} className="flex-1 min-h-0 overflow-y-auto p-5 space-y-5">
        {summary && (
          <ResultCard
            ok
            title={summary.file_path ? t("sqlExport.successFile") : t("sqlExport.successClipboard")}
            facts={[
              [t("backup:backupResults.tables"), number(summary.total_tables)],
              [t("backup:backupResults.rowsDumped"), number(summary.total_rows_exported)],
              [t("backup:backupResults.fileSize"), formatBytes(summary.file_size_bytes, 2)],
              [t("backup:backupResults.duration"), formatDuration(summary.duration_ms)],
            ]}
          >
            {summary.file_path && <ResultLine label={t("backup:backupResults.savedTo")}>{summary.file_path}</ResultLine>}
            {summary.consistent_snapshot && (
              <p className="text-[11px] text-fg-muted">{t(isMysql ? "backup:backupResults.consistentSnapshot" : "backup:backupResults.consistentSnapshotAll")}</p>
            )}
            {summary.binlog_coordinates && (
              <ResultLine label={t("backup:backupResults.binlogPosition")}>{summary.binlog_coordinates}</ResultLine>
            )}
            {summary.non_transactional_tables && summary.non_transactional_tables.length > 0 && (
              <div className="flex items-start gap-2 text-[11px]">
                <AlertCircle className="w-3.5 h-3.5 text-warning shrink-0 mt-px" />
                <div>
                  <div className="text-fg font-medium">{t("backup:backupResults.nonTransactionalTitle")}</div>
                  <div className="text-fg-muted">
                    {t("backup:backupResults.nonTransactionalDesc", { tables: summary.non_transactional_tables.join(", ") })}
                  </div>
                </div>
              </div>
            )}
          </ResultCard>
        )}

        <fieldset disabled={isExporting} className="space-y-5 min-w-0">
          <SettingGroup>
            <SettingRow
              title={t("sqlExport.exportTarget")}
              description={t(wholeDatabase ? "backup:contentOptions.wholeDbDesc" : "sqlExport.oneTableDesc")}
            >
              <Segmented
                label={t("sqlExport.exportTarget")}
                value={targetScope}
                options={[
                  { value: "database", label: t("sqlExport.wholeDb") },
                  { value: "table", label: t("sqlExport.oneTable") },
                ]}
                onChange={(scope) => {
                  setTargetScope(scope);
                  if (scope === "table" && !selectedTable && dbTables.length > 0) setSelectedTable(dbTables[0].name);
                }}
              />
            </SettingRow>
            {!wholeDatabase && (
              <SettingRow title={t("sqlExport.table")}>
                {dbTables.length === 0 ? (
                  <span className="text-[11px] text-fg-muted">{t("backup:contentOptions.noTables")}</span>
                ) : (
                  <SelectControl
                    label={t("sqlExport.table")}
                    value={selectedTable}
                    options={dbTables.map((tbl) => ({
                      value: tbl.name,
                      label:
                        tbl.rows_count != null
                          ? `${tbl.name} (${t("backup:contentOptions.rowsSuffix", { count: number(tbl.rows_count) as never })})`
                          : tbl.name,
                    }))}
                    onChange={setSelectedTable}
                  />
                )}
              </SettingRow>
            )}
            <SettingRow title={t("backup:contentOptions.contentModeLabel")} description={t(contentDescriptions[contentMode])}>
              <Segmented
                label={t("backup:contentOptions.contentModeLabel")}
                value={contentMode}
                options={[
                  { value: "structure_and_data", label: t("backup:contentOptions.structureAndData") },
                  { value: "structure_only", label: t("backup:contentOptions.structureOnly") },
                  { value: "data_only", label: t("backup:contentOptions.dataOnly") },
                ]}
                onChange={setContentMode}
              />
            </SettingRow>
          </SettingGroup>

          <AdvancedGroup title={t("backup:contentOptions.advancedOptions")}>
            {withStructure && (
              <>
                {wholeDatabase && toggle(t("backup:contentOptions.includeViews"), includeViews, setIncludeViews)}
                {wholeDatabase && toggle(t("backup:contentOptions.includeRoutines"), includeRoutines, setIncludeRoutines)}
                {toggle(t("backup:contentOptions.includeTriggers"), includeTriggers, setIncludeTriggers)}
                {toggle(
                  t("backup:contentOptions.addDropTable"),
                  addDropTable,
                  setAddDropTable,
                  <code className="font-mono">
                    {engine === "oracle" ? "DROP TABLE ... CASCADE CONSTRAINTS" : "DROP TABLE IF EXISTS"}
                  </code>,
                )}
              </>
            )}
            {withRows && (
              <SettingRow title={t("backup:contentOptions.rowsPerInsert")}>
                <SelectControl
                  label={t("backup:contentOptions.rowsPerInsert")}
                  value={insertBatchSize}
                  options={[
                    { value: 100, label: t("backup:contentOptions.batch100") },
                    { value: 250, label: t("backup:contentOptions.batch250") },
                    { value: 500, label: t("backup:contentOptions.batch500") },
                    { value: 1000, label: t("backup:contentOptions.batch1000") },
                  ]}
                  onChange={setInsertBatchSize}
                />
              </SettingRow>
            )}
            {isMysql &&
              toggle(
                t("backup:contentOptions.includeReplication"),
                includeReplicationCoords,
                setIncludeReplicationCoords,
                t("sqlExport.includeReplicationDesc"),
              )}
            {isMysql && <p className="px-4 py-3 text-[11px] text-fg-muted">{t("backup:contentOptions.fkNote")}</p>}
          </AdvancedGroup>
        </fieldset>
      </div>

      <div className={modalFooter}>
        <button
          type="button"
          onClick={() => {
            onClose();
            useUIStore.getState().openDataMaskingModal(database);
          }}
          disabled={isExporting}
          title={t("sqlExport.anonymizeTitle")}
          className={`${ghostBtn} mr-auto`}
        >
          <ShieldCheck className="w-3.5 h-3.5" />
          {t("sqlExport.anonymizeBtn")}
        </button>
        <button type="button" onClick={onClose} disabled={isExporting} className={secondaryBtn}>
          {t("sqlExport.close")}
        </button>
        <button type="button" onClick={() => void copyToClipboard()} disabled={!canExport} className={secondaryBtn}>
          {running === "clipboard" ? (
            <Loader2 className="w-3.5 h-3.5 animate-spin" />
          ) : copied ? (
            <Check className="w-3.5 h-3.5 text-success" />
          ) : (
            <Copy className="w-3.5 h-3.5" />
          )}
          {copied ? t("sqlExport.copiedClipboard") : t("sqlExport.copySql")}
        </button>
        <button type="button" onClick={() => void exportToFile()} disabled={!canExport} className={primaryBtn}>
          {running === "file" ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <FileDown className="w-3.5 h-3.5" />}
          {running === "file" ? t("sqlExport.exportingSql") : t("sqlExport.saveSqlFile")}
        </button>
      </div>
    </Modal>
  );
};
