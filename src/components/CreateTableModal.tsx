import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  X,
  Plus,
  Trash2,
  Code2,
  Loader2,
  AlertCircle,
  Table as TableIcon,
  ChevronUp,
  ChevronDown,
  Sparkles,
  Key,
} from "lucide-react";
import type { ColumnDefinition } from "../types/database";
import {
  useDdlBuilder,
  type ColumnSpec,
  PRIMARY_KEY_PRESETS,
  updateColumnInTable,
  prependPrimaryKeyColumn,
  uniqueColumnName,
  type PkPreset,
} from "../services/ddl";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { dbService } from "../services/tauriDb";
import { iconBtn, menuItem, menuPanel, modalHeader, modalTitle, primaryBtn, secondaryBtn } from "./ui/styles";
import { uid } from "../utils/uid";
import { errorText } from "../utils/errors";

interface CreateTableModalProps {
  isOpen: boolean;
  onClose: () => void;
  database: string;
  onTableCreated: (dbName: string, tableName: string) => void;
}

const ENGINES = ["InnoDB", "Aria", "MyISAM", "MEMORY"];
const COLLATIONS = [
  "utf8mb4_unicode_ci",
  "utf8mb4_general_ci",
  "utf8mb4_spanish_ci",
  "utf8mb4_spanish2_ci",
  "utf8mb4_bin",
  "utf8mb4_0900_ai_ci",
  "utf8_general_ci",
  "utf8_unicode_ci",
  "utf8_spanish_ci",
  "utf8_bin",
  "latin1_swedish_ci",
  "latin1_general_ci",
  "latin1_spanish_ci",
  "latin1_bin",
  "ascii_general_ci",
  "ascii_bin",
  "binary",
];

export const CreateTableModal: React.FC<CreateTableModalProps> = ({
  isOpen,
  onClose,
  database,
  onTableCreated,
}) => {
  const { t } = useTranslation("schema");
  const ddl = useDdlBuilder();
  const supportsFeature = useCapabilitiesStore((state) => state.supportsFeature);
  const [tableName, setTableName] = useState("");
  const [engine, setEngine] = useState("InnoDB");
  const [collation, setCollation] = useState("utf8mb4_unicode_ci");
  const [comment, setComment] = useState("");

  const [columns, setColumns] = useState<ColumnDefinition[]>([
    {
      id: "col-1",
      name: "id",
      dataType: "BIGINT",
      length: "20",
      isPrimaryKey: true,
      isAutoIncrement: true,
      isNullable: false,
      isUnique: false,
      defaultValue: "",
      comment: t("createTable.defaultIdComment"),
    },
    {
      id: "col-2",
      name: t("createTable.defaultNameColumn"),
      dataType: "VARCHAR",
      length: "150",
      isPrimaryKey: false,
      isAutoIncrement: false,
      isNullable: false,
      isUnique: false,
      defaultValue: "",
      comment: "",
    },
    {
      id: "col-3",
      name: t("createTable.defaultStatusColumn"),
      dataType: "TINYINT",
      length: "1",
      isPrimaryKey: false,
      isAutoIncrement: false,
      isNullable: false,
      isUnique: false,
      defaultValue: "1",
      comment: t("createTable.defaultStatusComment"),
    },
    {
      id: "col-4",
      name: t("createTable.defaultCreatedColumn"),
      dataType: "TIMESTAMP",
      length: "",
      isPrimaryKey: false,
      isAutoIncrement: false,
      isNullable: false,
      isUnique: false,
      defaultValue: "CURRENT_TIMESTAMP",
      comment: t("createTable.defaultCreatedComment"),
    },
  ]);

  const [isExecuting, setIsExecuting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [isPresetsOpen, setIsPresetsOpen] = useState(false);

  React.useEffect(() => {
    if (!isOpen) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [isOpen, onClose]);

  if (!isOpen) return null;

  // Inserts a preset key first and makes it the table's only primary key, so a
  // second click or an existing key never yields duplicate names or two AI columns.
  const handleApplyPreset = (preset: PkPreset) => {
    const colDef = preset.createColumn(ddl.engine);
    setColumns((prev) => {
      const newCol: ColumnDefinition = {
        id: `col-${uid()}`,
        ...colDef,
        name: uniqueColumnName(colDef.name, prev.map((c) => c.name)),
      };
      return prependPrimaryKeyColumn(prev, newCol);
    });
    setIsPresetsOpen(false);
  };

  const idPreset = PRIMARY_KEY_PRESETS.find((p) => p.id === "id_autoincrement");
  const hasAutoIncrementKey = columns.some((c) => c.isPrimaryKey && c.isAutoIncrement);

  const handleAddColumn = () => {
    const newCol: ColumnDefinition = {
      id: `col-${uid()}`,
      name: `${t("createTable.colPrefix")}${columns.length + 1}`,
      dataType: "VARCHAR",
      length: "100",
      isPrimaryKey: false,
      isAutoIncrement: false,
      isNullable: true,
      isUnique: false,
      defaultValue: "",
      comment: "",
    };
    setColumns((prev) => [...prev, newCol]);
  };

  const handleRemoveColumn = (id: string) => {
    if (columns.length <= 1) return;
    setColumns((prev) => prev.filter((c) => c.id !== id));
  };

  const handleUpdateColumn = (id: string, updates: Partial<ColumnDefinition>) => {
    setColumns((prev) =>
      updateColumnInTable(prev, id, updates, ddl.engine),
    );
  };

  const handleMoveColumn = (index: number, direction: "up" | "down") => {
    const newIdx = direction === "up" ? index - 1 : index + 1;
    if (newIdx < 0 || newIdx >= columns.length) return;
    const next = [...columns];
    const item = next.splice(index, 1)[0];
    next.splice(newIdx, 0, item);
    setColumns(next);
  };

  // Build the complete CREATE TABLE SQL
  const buildSql = () =>
    ddl.createTable({
      database,
      table: tableName.trim() || t("createTable.newTableFallback"),
      columns: columns.map(toColumnSpec),
      engine,
      collation,
      comment,
    });

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!tableName.trim()) {
      setError(t("createTable.nameRequired"));
      return;
    }
    if (columns.length === 0 || !columns.some((c) => c.name.trim())) {
      setError(t("createTable.columnsRequired"));
      return;
    }
    // Same rule as the schema designer: column names are unique, ignoring case.
    const seen = new Set<string>();
    for (const c of columns) {
      const name = c.name.trim().toLowerCase();
      if (!name) continue;
      if (seen.has(name)) {
        setError(t("createTable.duplicateColumn", { col: c.name.trim() }));
        return;
      }
      seen.add(name);
    }
    const autoIncrement = columns.filter((c) => c.name.trim() && c.isAutoIncrement);
    if (autoIncrement.length > 1) {
      setError(t("createTable.singleAutoIncrement"));
      return;
    }

    setIsExecuting(true);
    setError(null);

    const createSql = buildSql();

    try {
      await dbService.executeConfirmedQuery(createSql, database);
      onTableCreated(database, tableName.trim());
      onClose();
    } catch (err: unknown) {
      const msg =
        errorText(err, t("createTable.createError"));
      setError(msg);
    } finally {
      setIsExecuting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-4 bg-black/60 animate-in fade-in duration-150"
      onClick={onClose}
    >
      <div
        className="w-full max-w-5xl h-[640px] bg-surface border border-line rounded-xl shadow-modal overflow-hidden flex flex-col zoom-in-95"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className={modalHeader}>
          <div className="flex items-center space-x-3">
            <div className="w-8 h-8 rounded-lg bg-accent-soft border border-accent/30 flex items-center justify-center">
              <TableIcon className="w-4 h-4 text-fg-muted" />
            </div>
            <div>
              <h2 className={modalTitle}>
                {t("createTable.title")}
              </h2>
              <p className="text-xs text-fg-muted font-mono">
                {t("createTable.targetSchema")} <strong className="text-accent-text">{database}</strong>
              </p>
            </div>
          </div>
          <button
            onClick={onClose}
            className={iconBtn}
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Modal Form */}
        <form
          onSubmit={handleSubmit}
          className="flex-1 flex flex-col justify-between overflow-hidden"
        >
          <div className="p-6 overflow-y-auto space-y-4 flex-1">
            {/* Table Settings Row */}
            <div className="grid grid-cols-1 sm:grid-cols-4 gap-3 bg-surface p-3.5 rounded-lg border border-line">
              <div className="space-y-1">
                <label className="text-xs font-semibold text-fg">
                  {t("createTable.tableName")} <span className="text-accent-text">*</span>
                </label>
                <input
                  type="text"
                  required
                  autoFocus
                  value={tableName}
                  onChange={(e) => setTableName(e.target.value)}
                  placeholder={t("createTable.tableNamePlaceholder")}
                  className="w-full px-3 py-1.5 text-xs bg-raised border border-line rounded text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent font-mono"
                />
              </div>

              {supportsFeature("storageEngines") && (
              <div className="space-y-1">
                <label className="text-xs font-semibold text-fg">
                  {t("createTable.engine")}
                </label>
                <select
                  value={engine}
                  onChange={(e) => setEngine(e.target.value)}
                  className="w-full px-2.5 py-1.5 text-xs bg-raised border border-line rounded text-fg focus:outline-none focus:border-accent font-mono"
                >
                  {ENGINES.map((eng) => (
                    <option key={eng} value={eng}>
                      {eng}
                    </option>
                  ))}
                </select>
              </div>
              )}

              {supportsFeature("collations") && (
              <div className="space-y-1">
                <label className="text-xs font-semibold text-fg">
                  {t("createTable.collation")}
                </label>
                <select
                  value={collation}
                  onChange={(e) => setCollation(e.target.value)}
                  className="w-full px-2.5 py-1.5 text-xs bg-raised border border-line rounded text-fg focus:outline-none focus:border-accent font-mono text-[11px]"
                >
                  {COLLATIONS.map((c) => (
                    <option key={c} value={c}>
                      {c}
                    </option>
                  ))}
                </select>
              </div>
              )}

              {supportsFeature("comments") && (
              <div className="space-y-1">
                <label className="text-xs font-semibold text-fg">
                  {t("createTable.commentOptional")}
                </label>
                <input
                  type="text"
                  value={comment}
                  onChange={(e) => setComment(e.target.value)}
                  placeholder={t("createTable.commentPlaceholder")}
                  className="w-full px-3 py-1.5 text-xs bg-raised border border-line rounded text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent text-[11px]"
                />
              </div>
              )}
            </div>

            {/* Columns Designer Header & Add Button */}
            <div className="flex items-center justify-between pt-1">
              <div className="flex items-center space-x-2 text-xs font-semibold text-fg">
                <Sparkles className="w-4 h-4 text-fg-muted" />
                <span>{t("createTable.columnsCount", { count: columns.length })}</span>
              </div>

              <div className="flex items-center space-x-2">
                <button
                  type="button"
                  onClick={() => idPreset && handleApplyPreset(idPreset)}
                  disabled={hasAutoIncrementKey}
                  title={
                    hasAutoIncrementKey
                      ? t("createTable.aiExistsTooltip")
                      : t("createTable.aiPresetTooltip")
                  }
                  className="flex items-center space-x-1.5 px-2.5 py-1.5 bg-accent-soft hover:bg-hover text-accent-text border border-accent/40 rounded text-xs font-medium transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
                >
                  <Key className="w-3.5 h-3.5 text-warning" />
                  <span>{t("createTable.addIdAi")}</span>
                </button>

                <div className="relative">
                  <button
                    type="button"
                    onClick={() => setIsPresetsOpen((prev) => !prev)}
                    title={t("createTable.pkPresetsTooltip")}
                    className="flex items-center space-x-1 px-2.5 py-1.5 bg-raised hover:bg-hover text-fg-muted hover:text-fg border border-line rounded text-xs font-medium transition-colors"
                  >
                    <span>{t("createTable.pkPresets")}</span>
                    <ChevronDown className="w-3 h-3" />
                  </button>

                  {isPresetsOpen && (
                    <div
                      className={menuPanel}
                      onClick={() => setIsPresetsOpen(false)}
                    >
                      <div className="px-3 py-1 text-[11px] font-semibold text-fg-muted border-b border-line mb-1">
                        {t("createTable.pkPresetsHeader")}
                      </div>
                      {PRIMARY_KEY_PRESETS.map((preset) => (
                        <button
                          key={preset.id}
                          type="button"
                          onClick={() => handleApplyPreset(preset)}
                          className={menuItem}
                        >
                          <div className="flex flex-col text-left py-0.5">
                            <div className="flex items-center space-x-2">
                              <span className="font-semibold text-fg text-xs">{t(`createTable.presets.${preset.id}.label`, { defaultValue: preset.label })}</span>
                              <span className="text-[10px] px-1.5 py-0.2 rounded bg-surface border border-line text-fg-muted font-mono">
                                {t(`createTable.presets.${preset.id}.badge`, { defaultValue: preset.badge })}
                              </span>
                            </div>
                            <span className="text-[11px] text-fg-muted font-normal mt-0.5">
                              {t(`createTable.presets.${preset.id}.description`, { defaultValue: preset.description })}
                            </span>
                          </div>
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <button
                  type="button"
                  onClick={handleAddColumn}
                  className="flex items-center space-x-1.5 px-3 py-1.5 bg-raised hover:bg-hover text-fg border border-line rounded text-xs font-medium transition-colors"
                >
                  <Plus className="w-3.5 h-3.5" />
                  <span>{t("createTable.addColumn")}</span>
                </button>
              </div>
            </div>

            {/* Columns Table Editor */}
            <div className="bg-canvas border border-line rounded-lg overflow-hidden shadow-inner max-h-56 overflow-y-auto">
              <table className="w-full text-left text-xs border-collapse">
                <thead>
                  <tr className="bg-raised text-fg-muted font-semibold border-b border-line text-[11px] font-mono sticky top-0 z-10">
                    <th className="py-2 px-2 w-10 text-center">#</th>
                    <th className="py-2 px-3">{t("createTable.colNameHeader")}</th>
                    <th className="py-2 px-3 w-28">{t("createTable.typeHeader")}</th>
                    <th className="py-2 px-2 w-16">{t("createTable.lengthHeader")}</th>
                    {supportsFeature("collations") && <th className="py-2 px-2 w-28">{t("createTable.collationHeader")}</th>}
                    <th className="py-2 px-2 text-center w-10" title={t("createTable.pkHeaderTitle")}>🔑 PK</th>
                    <th className="py-2 px-2 text-center w-10" title={t("createTable.aiHeaderTitle")}>⚡ AI</th>
                    <th className="py-2 px-2 text-center w-10" title={t("createTable.nullHeaderTitle")}>NULL</th>
                    <th className="py-2 px-2 w-24">{t("createTable.defaultHeader")}</th>
                    {supportsFeature("comments") && <th className="py-2 px-3">{t("createTable.commentHeader")}</th>}
                    <th className="py-2 px-2 w-16 text-center">{t("createTable.actionsHeader")}</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-line font-mono text-xs">
                  {columns.map((col, idx) => {
                    const isText = [
                      "VARCHAR",
                      "CHAR",
                      "TEXT",
                      "MEDIUMTEXT",
                      "LONGTEXT",
                      "ENUM",
                      "SET",
                    ].includes(col.dataType.toUpperCase());

                    return (
                      <tr key={col.id} className="hover:bg-hover transition-colors">
                        <td className="py-1.5 px-2 text-center text-fg-subtle text-[11px]">
                          {idx + 1}
                        </td>

                        <td className="py-1.5 px-2">
                          <input
                            type="text"
                            required
                            value={col.name}
                            onChange={(e) =>
                              handleUpdateColumn(col.id, { name: e.target.value })
                            }
                            placeholder={t("createTable.colNamePlaceholder")}
                            className="w-full px-2 py-1 bg-raised border border-line rounded text-fg text-xs font-mono focus:outline-none focus:border-accent"
                          />
                        </td>

                        <td className="py-1.5 px-2">
                          <select
                            value={col.dataType}
                            onChange={(e) => {
                              const t = e.target.value;
                              let defaultLen = col.length;
                              if (t === "VARCHAR" && !col.length) defaultLen = "255";
                              else if (t === "INT" && !col.length) defaultLen = "11";
                              else if (t === "BIGINT" && !col.length) defaultLen = "20";
                              else if (t === "TINYINT" && !col.length) defaultLen = "1";
                              else if (t === "DECIMAL" && !col.length) defaultLen = "10,2";

                              handleUpdateColumn(col.id, {
                                dataType: t,
                                length: defaultLen,
                              });
                            }}
                            className="w-full px-1.5 py-1 bg-raised border border-line rounded text-fg text-xs font-mono focus:outline-none focus:border-accent"
                          >
                            {ddl.dataTypes.map((t) => (
                              <option key={t} value={t}>
                                {t}
                              </option>
                            ))}
                          </select>
                        </td>

                        <td className="py-1.5 px-2">
                          <input
                            type="text"
                            value={col.length}
                            onChange={(e) =>
                              handleUpdateColumn(col.id, { length: e.target.value })
                            }
                            placeholder="255"
                            className="w-full px-2 py-1 bg-raised border border-line rounded text-fg text-xs font-mono focus:outline-none focus:border-accent"
                          />
                        </td>

                        {supportsFeature("collations") && (
                        <td className="py-1.5 px-2">
                          {isText ? (
                            <select
                              value={col.collation || ""}
                              onChange={(e) =>
                                handleUpdateColumn(col.id, { collation: e.target.value })
                              }
                              className="w-full px-1 py-1 bg-raised border border-line rounded text-fg text-[11px] font-mono focus:outline-none focus:border-accent"
                            >
                              <option value="">{t("createTable.defaultCollationOption")}</option>
                              {COLLATIONS.map((c) => (
                                <option key={c} value={c}>
                                  {c}
                                </option>
                              ))}
                            </select>
                          ) : (
                            <span className="text-fg-subtle text-center block text-[11px]">—</span>
                          )}
                        </td>
                        )}

                        <td className="py-1.5 px-2 text-center">
                          <input
                            type="checkbox"
                            title={t("createTable.pkCheckTitle")}
                            checked={col.isPrimaryKey}
                            onChange={(e) => {
                              handleUpdateColumn(col.id, {
                                isPrimaryKey: e.target.checked,
                              });
                            }}
                            className="rounded border-line-strong text-warning focus:ring-0 bg-raised"
                          />
                        </td>

                        <td className="py-1.5 px-2 text-center">
                          <input
                            type="checkbox"
                            title={t("createTable.aiCheckTitle")}
                            checked={col.isAutoIncrement}
                            onChange={(e) => {
                              handleUpdateColumn(col.id, {
                                isAutoIncrement: e.target.checked,
                              });
                            }}
                            className="rounded border-line-strong text-accent-text focus:ring-0 bg-raised"
                          />
                        </td>

                        <td className="py-1.5 px-2 text-center">
                          <input
                            type="checkbox"
                            title={t("createTable.nullCheckTitle")}
                            checked={col.isNullable}
                            disabled={col.isPrimaryKey || col.isAutoIncrement}
                            onChange={(e) =>
                              handleUpdateColumn(col.id, { isNullable: e.target.checked })
                            }
                            className="rounded border-line-strong text-success focus:ring-0 bg-raised disabled:opacity-30"
                          />
                        </td>

                        <td className="py-1.5 px-2">
                          <input
                            type="text"
                            value={col.defaultValue}
                            onChange={(e) =>
                              handleUpdateColumn(col.id, {
                                defaultValue: e.target.value,
                              })
                            }
                            placeholder="NULL"
                            className="w-full px-2 py-1 bg-raised border border-line rounded text-fg text-xs font-mono focus:outline-none focus:border-accent"
                          />
                        </td>

                        {supportsFeature("comments") && (
                        <td className="py-1.5 px-2">
                          <input
                            type="text"
                            value={col.comment}
                            onChange={(e) =>
                              handleUpdateColumn(col.id, { comment: e.target.value })
                            }
                            placeholder={t("createTable.colCommentPlaceholder")}
                            className="w-full px-2 py-1 bg-raised border border-line rounded text-fg-muted text-xs focus:outline-none focus:border-accent font-sans"
                          />
                        </td>
                        )}

                      <td className="py-1.5 px-2 text-center">
                        <div className="flex items-center justify-center space-x-1">
                          <button
                            type="button"
                            disabled={idx === 0}
                            onClick={() => handleMoveColumn(idx, "up")}
                            className="p-1 text-fg-subtle hover:text-fg disabled:opacity-20"
                          >
                            <ChevronUp className="w-3 h-3" />
                          </button>
                          <button
                            type="button"
                            disabled={idx === columns.length - 1}
                            onClick={() => handleMoveColumn(idx, "down")}
                            className="p-1 text-fg-subtle hover:text-fg disabled:opacity-20"
                          >
                            <ChevronDown className="w-3 h-3" />
                          </button>
                          <button
                            type="button"
                            onClick={() => handleRemoveColumn(col.id)}
                            className="p-1 text-fg-subtle hover:text-danger"
                          >
                            <Trash2 className="w-3 h-3" />
                          </button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
                </tbody>
              </table>
            </div>

            {/* SQL Live Preview */}
            <div className="space-y-1">
              <div className="flex items-center space-x-1.5 text-xs text-fg-muted font-mono">
                <Code2 className="w-3.5 h-3.5 text-fg-muted" />
                <span>{t("createTable.ddlPreview")}</span>
              </div>
              <pre className="p-3 bg-canvas border border-line rounded-md text-accent-text font-mono text-[11px] whitespace-pre-wrap select-all max-h-28 overflow-y-auto">
                {buildSql()}
              </pre>
            </div>

          </div>

          {/* Error message (pinned above footer) */}
          {error && (
            <div
              role="alert"
              aria-live="assertive"
              className="mx-6 my-2.5 p-3 rounded-lg border border-danger/40 bg-canvas text-danger text-xs flex items-start space-x-2 shrink-0 max-h-28 overflow-y-auto"
            >
              <AlertCircle className="w-4 h-4 text-danger shrink-0 mt-0.5" />
              <span className="select-text break-words">{error}</span>
            </div>
          )}

          {/* Modal Footer */}
          <div className="px-6 py-3 bg-raised border-t border-line flex items-center justify-end space-x-2 shrink-0">
            <button
              type="button"
              onClick={onClose}
              className={secondaryBtn}
            >
              {t("createTable.cancel")}
            </button>
            <button
              type="submit"
              disabled={isExecuting || !tableName.trim()}
              className={primaryBtn}
            >
              {isExecuting ? (
                <>
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  <span>{t("createTable.creating")}</span>
                </>
              ) : (
                <>
                  <TableIcon className="w-3.5 h-3.5" />
                  <span>{t("createTable.submit")}</span>
                </>
              )}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};

/** Dialog row → engine-neutral column; Create Table trims the default. */
function toColumnSpec(column: ColumnDefinition): ColumnSpec {
  return {
    name: column.name,
    dataType: column.dataType,
    length: column.length,
    nullable: column.isNullable,
    defaultValue: column.defaultValue?.trim(),
    autoIncrement: column.isAutoIncrement,
    primaryKey: column.isPrimaryKey,
    unique: column.isUnique,
    charset: column.charset,
    collation: column.collation,
    comment: column.comment,
  };
}
