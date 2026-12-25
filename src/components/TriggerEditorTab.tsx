import React, { useState, useEffect, useCallback } from "react";
import { defaultName, isDefaultName, templateWord } from "../utils/defaultObjectNames";
import { useTranslation } from "react-i18next";
import CodeMirror from "@uiw/react-codemirror";
import { sql } from "@codemirror/lang-sql";
import {
  Save,
  Trash2,
  CheckCircle2,
  AlertCircle,
  Loader2,
  Code2,
  Zap,
  Table as TableIcon,
  Database,
  Layers,
} from "lucide-react";
import { dbService } from "../services/tauriDb";
import type { TriggerDetail } from "../types/database";
import { useIsLightTheme } from "../stores/preferenceStore";
import { useEditorPreferences } from "./queryEditor/useEditorPreferences";
import { editorZoomExtension } from "./queryEditor/editorZoom";
import { ConfirmModal } from "./ConfirmModal";
import { primaryBtn } from "./ui/styles";
import { errorText } from "../utils/errors";
import { useConnectionStore } from "../stores/connectionStore";
import { connectionEngine } from "../types/database";
import { ENGINE_OPTIONS } from "./connection/formConstants";
import { SQL_LITERALS } from "../services/sqlLiterals";

interface TriggerEditorTabProps {
  database: string;
  triggerName: string;
  /** Table of an existing trigger: PostgreSQL trigger names are per table. */
  triggerTable?: string;
  initialTableName?: string;
  onTriggerDeleted?: (name: string) => void;
}

export const TriggerEditorTab: React.FC<TriggerEditorTabProps> = ({
  database,
  triggerName,
  triggerTable,
  initialTableName,
  onTriggerDeleted,
}) => {
  const engine = useConnectionStore((state) => connectionEngine(state.connectionStatus.config));
  const { t } = useTranslation("objects");
  const editorPrefs = useEditorPreferences();
  const isLight = useIsLightTheme();
  const isNew =
    !triggerName ||
    isDefaultName(triggerName, "trigger") ||
    (!!initialTableName && triggerName === `trg_${initialTableName}_before_insert`);
  const targetTable = initialTableName || t("triggerEditor.targetTableFallback");
  const defaultTriggerName = initialTableName
    ? `trg_${initialTableName}_before_insert`
    : defaultName("trigger");
  const [name, setName] = useState(
    triggerName && !isDefaultName(triggerName, "trigger") ? triggerName : defaultTriggerName
  );
  const [originalName, setOriginalName] = useState(
    isNew ? null : triggerName
  );
  const [originalTable, setOriginalTable] = useState<string | null>(
    isNew ? null : triggerTable ?? null
  );
  const [tableName, setTableName] = useState(targetTable);
  // Firebird database triggers (ON CONNECT, ON TRANSACTION …) and DDL
  // triggers have no table, and no NEW/OLD rows.
  const isDatabaseLevel = !isNew && !tableName;
  const [timing, setTiming] = useState("BEFORE");
  const [event, setEvent] = useState("INSERT");
  const [code, setCode] = useState("");

  const [isLoading, setIsLoading] = useState(false);
  const [isSaving, setIsSaving] = useState(false);
  const [feedback, setFeedback] = useState<{ success: boolean; message: string } | null>(null);

  const loadTrigger = useCallback(async () => {
    if (isNew) {
      if (engine === "postgres") {
        // PostgreSQL triggers run a trigger function; the schema comes from the search path.
        const fn = `${name}_fn`;
        setCode(
          `CREATE OR REPLACE FUNCTION "${fn}"() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n -- IF NEW.${templateWord("createdColumn")} IS NULL THEN\n --   NEW.${templateWord("createdColumn")} := now();\n -- END IF;\n RETURN NEW;\nEND\n$$;\n\nCREATE TRIGGER "${name}"\n${timing} ${event} ON "${tableName}"\nFOR EACH ROW EXECUTE FUNCTION "${fn}"();`
        );
        return;
      }
      if (engine === "duckdb") {
        // One statement per trigger; the new or old rows are read as a table.
        const quote = SQL_LITERALS.duckdb.quoteIdentifier;
        const rows = event === "DELETE" ? "OLD TABLE AS old_rows" : "NEW TABLE AS new_rows";
        setCode(
          `-- ${templateWord("triggerExample")}\nCREATE TRIGGER ${quote(name)}\nAFTER ${event} ON ${quote(database)}.${quote(tableName)}\nREFERENCING ${rows}\nFOR EACH STATEMENT\nINSERT INTO ${quote(database)}.audit_log SELECT * FROM ${event === "DELETE" ? "old_rows" : "new_rows"};`
        );
        return;
      }
      if (engine === "firebird") {
        const nameQ = `"${name.replace(/"/g, '""')}"`;
        const tableQ = `"${tableName.replace(/"/g, '""')}"`;
        setCode(
          `SET TERM ^ ;\n\nCREATE OR ALTER TRIGGER ${nameQ} FOR ${tableQ}\nACTIVE ${timing} ${event} POSITION 0\nAS\nBEGIN\n  -- ${templateWord("triggerExample")}\n  -- IF (NEW.${templateWord("createdColumn").toUpperCase()} IS NULL) THEN\n  --   NEW.${templateWord("createdColumn").toUpperCase()} = CURRENT_TIMESTAMP;\nEND^\n\nSET TERM ; ^`
        );
        return;
      }
      if (engine === "oracle") {
        const dbQ = `"${database.replace(/"/g, '""')}"`;
        const nameQ = `"${name.replace(/"/g, '""')}"`;
        const tableQ = `"${tableName.replace(/"/g, '""')}"`;
        setCode(
          `CREATE OR REPLACE TRIGGER ${dbQ}.${nameQ}\n${timing} ${event} ON ${dbQ}.${tableQ}\nFOR EACH ROW\nBEGIN\n  -- ${templateWord("triggerExample")}\n  -- IF :NEW.${templateWord("createdColumn")} IS NULL THEN\n  --   :NEW.${templateWord("createdColumn")} := SYSTIMESTAMP;\n  -- END IF;\n  NULL;\nEND;`
        );
        return;
      }
      setCode(
        `CREATE TRIGGER \`${database}\`.\`${name}\`\n${timing} ${event} ON \`${database}\`.\`${tableName}\`\nFOR EACH ROW\nBEGIN\n -- ${templateWord("triggerExample")}\n -- IF NEW.${templateWord("createdColumn")} IS NULL THEN\n -- SET NEW.${templateWord("createdColumn")} = NOW();\n -- END IF;\nEND`
      );
      return;
    }

    setIsLoading(true);
    setFeedback(null);
    try {
      const detail: TriggerDetail = await dbService.getTriggerDefinition(
        database,
        triggerName,
        triggerTable
      );
      setCode(detail.ddl || "");
      setTableName(detail.table_name || "");
      setTiming(detail.timing || "BEFORE");
      setEvent(detail.event || "INSERT");
      setName(detail.name);
      setOriginalName(detail.name);
      setOriginalTable(detail.table_name || null);
    } catch (err: unknown) {
      const msg = errorText(err, t("triggerEditor.loadError"));
      setFeedback({ success: false, message: msg });
    } finally {
      setIsLoading(false);
    }
  }, [database, triggerName, triggerTable, engine, isNew, name, timing, event, tableName, t]);

  useEffect(() => {
    loadTrigger();
  }, [loadTrigger]);

  const handleSave = async () => {
    if (!code.trim()) {
      setFeedback({ success: false, message: t("triggerEditor.emptySqlError") });
      return;
    }

    setIsSaving(true);
    setFeedback(null);
    try {
      await dbService.saveTrigger(database, originalName, code, originalTable);
      setOriginalName(name);
      setOriginalTable(tableName || null);
      setFeedback({
        success: true,
        message: t("triggerEditor.saveSuccess", { database }),
      });
      setTimeout(() => setFeedback(null), 4000);
    } catch (err: unknown) {
      const msg = errorText(err, t("triggerEditor.saveError"));
      setFeedback({ success: false, message: msg });
    } finally {
      setIsSaving(false);
    }
  };

  const [showDeleteConfirm, setShowDeleteConfirm] = useState(false);

  const handleDelete = () => {
    setShowDeleteConfirm(true);
  };

  const executeDelete = async () => {
    setShowDeleteConfirm(false);
    try {
      await dbService.dropTrigger(database, name, originalTable ?? undefined);
      if (onTriggerDeleted) {
        onTriggerDeleted(name);
      }
    } catch (err: unknown) {
      const msg = errorText(err, t("triggerEditor.dropError"));
      setFeedback({ success: false, message: msg });
    }
  };

  return (
    <div className="pyro-view pyro-object-editor h-full flex flex-col bg-canvas text-fg overflow-hidden font-sans">
      {/* Top Action Toolbar */}
      <div data-object-editor-toolbar className="px-4 py-2.5 bg-raised border-b border-line flex items-center justify-between gap-3 shrink-0">
        <div className="flex items-center space-x-3">
          <div className="w-8 h-8 rounded-lg border border-line flex items-center justify-center text-warning">
            <Zap className="w-4 h-4" />
          </div>

          <div>
            <div className="flex items-center space-x-2">
              <span className="text-xs font-bold text-fg font-mono">
                {name}
              </span>
              <span className="text-[11px] font-bold px-1.5 py-0.5 rounded text-warning border border-line font-mono">
                {timing} {event}
              </span>
            </div>
            <div className="flex items-center space-x-2 text-[11px] text-fg-muted">
              <span className="flex items-center space-x-1">
                <Database className="w-3 h-3 text-fg-subtle" />
                <span>{database}</span>
              </span>
              <span>•</span>
              <span className="flex items-center space-x-1">
                <TableIcon className="w-3 h-3 text-fg-subtle" />
                {isDatabaseLevel ? (
                  <span>{t("triggerEditor.databaseLevel")}</span>
                ) : (
                  <span>{t("triggerEditor.tablePrefix")} <span className="font-mono text-fg">{tableName}</span></span>
                )}
              </span>
            </div>
          </div>
        </div>

        {/* Buttons */}
        <div className="flex items-center space-x-2">
          <button
            type="button"
            onClick={handleSave}
            disabled={isSaving}
            className={primaryBtn}
          >
            {isSaving ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <Save className="w-3.5 h-3.5" />
            )}
            <span>{t("triggerEditor.saveBtn")}</span>
          </button>

          {!isNew && (
            <button
              type="button"
              onClick={handleDelete}
              title={t("triggerEditor.dropTitle")}
              className="p-1.5 rounded hover:bg-hover border border-transparent text-fg-muted hover:text-danger transition-colors"
            >
              <Trash2 className="w-4 h-4" />
            </button>
          )}
        </div>
      </div>

      {/* Feedback Alert Bar */}
      {feedback && (
        <div
          className={`px-4 py-2 border-b text-xs flex items-center space-x-2 ${
            feedback.success
              ? "border-line text-success"
              : "border-line text-danger"
          }`}
        >
          {feedback.success ? (
            <CheckCircle2 className="w-4 h-4 text-success shrink-0" />
          ) : (
            <AlertCircle className="w-4 h-4 text-danger shrink-0" />
          )}
          <span className="font-mono">{feedback.message}</span>
        </div>
      )}

      {/* Main Content Area */}
      <div data-object-editor-body className="flex-1 flex overflow-hidden">
        {/* SQL Editor Area */}
        <div className="flex-1 flex flex-col border-r border-line overflow-hidden">
          <div className="px-3 py-1.5 bg-surface border-b border-line flex items-center justify-between text-[11px] text-fg-muted">
            <span className="flex items-center space-x-1.5">
              <Code2 className="w-3.5 h-3.5 text-fg-muted" />
              <span>{t("triggerEditor.ddlHeader")}</span>
            </span>
            <span className="font-mono text-fg-subtle">{t("triggerEditor.syntaxLabel", { engine: engine === "oracle" ? "Oracle" : (ENGINE_OPTIONS.find((o) => o.id === engine)?.label ?? "SQL") })}</span>
          </div>

          <div className="flex-1 overflow-auto bg-canvas">
            {isLoading ? (
              <div className="flex flex-col items-center justify-center h-full space-y-2 text-fg-subtle text-xs">
                <Loader2 className="w-5 h-5 animate-spin text-fg-muted" />
                <span>{t("triggerEditor.loading")}</span>
              </div>
            ) : (
              <CodeMirror
                value={code}
                height="100%"
                extensions={[sql(), editorZoomExtension]}
                theme={isLight ? "light" : "dark"}
                onChange={(value) => setCode(value)}
                basicSetup={editorPrefs.basicSetup}
                style={editorPrefs.style}
                className="font-mono h-full"
              />
            )}
          </div>
        </div>

        {/* Trigger Info & Inspector Sidebar */}
        <div className="w-72 bg-canvas flex flex-col overflow-y-auto p-3 space-y-3 text-xs">
          <div>
            <span className="font-semibold text-fg flex items-center space-x-1.5">
              <Layers className="w-3.5 h-3.5 text-fg-muted" />
              <span>{t("triggerEditor.detailsTitle")}</span>
            </span>
            <p className="text-[11px] text-fg-subtle mt-0.5">
              {t("triggerEditor.detailsSubtitle")}
            </p>
          </div>

          <div className="space-y-2">
            <div className="p-2.5 bg-raised border border-line rounded space-y-1 text-[11px]">
              <div className="text-fg-muted">{t("triggerEditor.associatedTable")}</div>
              <div className="font-mono font-semibold text-fg">
                {isDatabaseLevel ? t("triggerEditor.databaseLevel") : `\`${tableName}\``}
              </div>
            </div>

            <div className="p-2.5 bg-raised border border-line rounded space-y-1 text-[11px]">
              <div className="text-fg-muted">{t("triggerEditor.timingLabel")}</div>
              <div className="font-mono font-semibold text-warning">{timing}</div>
            </div>

            <div className="p-2.5 bg-raised border border-line rounded space-y-1 text-[11px]">
              <div className="text-fg-muted">{t("triggerEditor.eventLabel")}</div>
              <div className="font-mono font-semibold text-fg-muted">{event}</div>
            </div>
          </div>

          <div className="pt-2 border-t border-line text-[11px] text-fg-muted space-y-1">
            <div className="font-semibold text-fg">{t("triggerEditor.specialVarsTitle")}</div>
            <ul className="list-disc list-inside space-y-1 text-fg-muted text-[11px]">
              {!isDatabaseLevel && (
                <>
                  <li><code className="text-warning font-mono">NEW.{templateWord("columnWord")}</code>: {t("triggerEditor.newVarDesc")}</li>
                  <li><code className="text-warning font-mono">OLD.{templateWord("columnWord")}</code>: {t("triggerEditor.oldVarDesc")}</li>
                </>
              )}
              {isDatabaseLevel && timing !== "ON" && (
                <li>
                  <code className="text-warning font-mono">RDB$GET_CONTEXT('DDL_TRIGGER', 'OBJECT_NAME')</code>: {t("triggerEditor.ddlContextDesc")}
                </li>
              )}
              <li>{t("triggerEditor.tunnelSupport")}</li>
            </ul>
          </div>
        </div>
      </div>

      <ConfirmModal
        isOpen={showDeleteConfirm}
        title={t("triggerEditor.dropConfirmTitle")}
        message={t("triggerEditor.dropConfirmMsg", { name, database })}
        details={t("triggerEditor.dropConfirmDetails")}
        confirmText={t("triggerEditor.dropConfirmBtn")}
        variant="danger"
        onConfirm={executeDelete}
        onClose={() => setShowDeleteConfirm(false)}
      />
    </div>
  );
};
