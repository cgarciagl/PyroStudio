import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Plus,
  Trash2,
  Loader2,
  AlertCircle,
  Table as TableIcon,
  ChevronUp,
  ChevronDown,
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
  starterColumnTypes,
  defaultLengthFor,
} from "../services/ddl";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { runConfirmedDdl } from "../services/ddl/runDdl";
import {
  dangerGhostBtn,
  fieldLabel,
  ghostBtn,
  iconBtn,
  inputClass,
  menuItem,
  menuPanel,
  modalFooter,
  primaryBtn,
  secondaryBtn,
} from "./ui/styles";
import { AdvancedGroup } from "./backupRestore/parts";
import { Modal } from "./ui/Modal";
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

  const [columns, setColumns] = useState<ColumnDefinition[]>(() => {
    const plain = { isPrimaryKey: false, isAutoIncrement: false, isNullable: false, isUnique: false };
    const types = starterColumnTypes(ddl.engine);
    // Names are quoted: in lower case these engines would ask for the quotes in every query.
    const named = (name: string) => (ddl.engine === "oracle" || ddl.engine === "firebird" ? name.toUpperCase() : name);
    return [
      {
        ...plain,
        id: "col-1",
        name: named("id"),
        ...types.id,
        isPrimaryKey: true,
        isAutoIncrement: true,
        defaultValue: "",
        comment: t("createTable.defaultIdComment"),
      },
      { ...plain, id: "col-2", name: named(t("createTable.defaultNameColumn")), ...types.name, defaultValue: "", comment: "" },
      {
        ...plain,
        id: "col-3",
        name: named(t("createTable.defaultStatusColumn")),
        ...types.status,
        defaultValue: "1",
        comment: t("createTable.defaultStatusComment"),
      },
      {
        ...plain,
        id: "col-4",
        name: named(t("createTable.defaultCreatedColumn")),
        ...types.created,
        defaultValue: "CURRENT_TIMESTAMP",
        comment: t("createTable.defaultCreatedComment"),
      },
    ];
  });

  const [isExecuting, setIsExecuting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [isPresetsOpen, setIsPresetsOpen] = useState(false);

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
      dataType: starterColumnTypes(ddl.engine).name.dataType,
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
      await runConfirmedDdl(ddl.engine, createSql, database);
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
    <Modal
      isOpen={true}
      onClose={onClose}
      title={t("createTable.title")}
      subtitle={<span className="font-mono">{database}</span>}
      icon={<TableIcon className="w-5 h-5" />}
      size="xl"
      className="h-[720px]"
      bodyClassName="flex flex-col overflow-hidden"
    >
        <form
          onSubmit={handleSubmit}
          className="flex-1 min-h-0 flex flex-col"
        >
          {/* The dialog scrolls as a whole: the column list has no scrollbar of its own. */}
          <div className="px-5 pb-5 overflow-auto space-y-4 flex-1 min-h-0" data-create-table-body>
            {/* Table Settings Row */}
            <div className="grid grid-cols-1 sm:grid-cols-4 gap-3 pt-4">
              <label className="block">
                <span className={fieldLabel}>
                  {t("createTable.tableName")} <span className="text-accent-text">*</span>
                </span>
                <input
                  type="text"
                  required
                  autoFocus
                  value={tableName}
                  onChange={(e) => setTableName(e.target.value)}
                  placeholder={t("createTable.tableNamePlaceholder")}
                  className={`${inputClass} font-mono`}
                />
              </label>

              {supportsFeature("storageEngines") && (
              <label className="block">
                <span className={fieldLabel}>
                  {t("createTable.engine")}
                </span>
                <select
                  value={engine}
                  onChange={(e) => setEngine(e.target.value)}
                  className={`${inputClass} font-mono`}
                >
                  {ENGINES.map((eng) => (
                    <option key={eng} value={eng}>
                      {eng}
                    </option>
                  ))}
                </select>
              </label>
              )}

              {supportsFeature("collations") && (
              <label className="block">
                <span className={fieldLabel}>
                  {t("createTable.collation")}
                </span>
                <select
                  value={collation}
                  onChange={(e) => setCollation(e.target.value)}
                  className={`${inputClass} font-mono`}
                >
                  {COLLATIONS.map((c) => (
                    <option key={c} value={c}>
                      {c}
                    </option>
                  ))}
                </select>
              </label>
              )}

              {supportsFeature("comments") && (
              <label className="block">
                <span className={fieldLabel}>
                  {t("createTable.commentOptional")}
                </span>
                <input
                  type="text"
                  value={comment}
                  onChange={(e) => setComment(e.target.value)}
                  placeholder={t("createTable.commentPlaceholder")}
                  className={inputClass}
                />
              </label>
              )}
            </div>

            {/* Columns Designer Header & Add Button */}
            <div className="flex items-center justify-between pt-1">
              <h3 className="text-xs font-medium text-fg-muted">{t("createTable.columnsCount", { count: columns.length })}</h3>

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
                  className={ghostBtn}
                >
                  <Key className="w-3.5 h-3.5" />
                  <span>{t("createTable.addIdAi")}</span>
                </button>

                <div
                  className="relative"
                  onKeyDown={(e) => {
                    if (e.key !== "Escape" || !isPresetsOpen) return;
                    // Escape closes the menu first, not the whole dialog.
                    e.preventDefault();
                    e.stopPropagation();
                    setIsPresetsOpen(false);
                  }}
                >
                  <button
                    type="button"
                    onClick={() => setIsPresetsOpen((prev) => !prev)}
                    title={t("createTable.pkPresetsTooltip")}
                    aria-expanded={isPresetsOpen}
                    className={ghostBtn}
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
                  className={secondaryBtn}
                >
                  <Plus className="w-3.5 h-3.5" />
                  <span>{t("createTable.addColumn")}</span>
                </button>
              </div>
            </div>

            {/* Columns Table Editor */}
            <div className="border border-line rounded-lg min-w-fit" data-create-table-columns>
              <table className="w-full text-left text-xs border-collapse">
                <thead>
                  <tr className="bg-raised text-fg-muted border-b border-line text-[11px] sticky top-0 z-10 [&>th]:font-medium [&>th]:whitespace-nowrap">
                    <th className="py-2 px-2 w-10 text-center">#</th>
                    <th className="py-2 px-2 min-w-36">{t("createTable.colNameHeader")}</th>
                    <th className="py-2 px-2 w-36 min-w-36">{t("createTable.typeHeader")}</th>
                    <th className="py-2 px-2 w-20 min-w-20">{t("createTable.lengthHeader")}</th>
                    {supportsFeature("collations") && <th className="py-2 px-2 w-40 min-w-40">{t("createTable.collationHeader")}</th>}
                    <th className="py-2 px-2 text-center w-10" title={t("createTable.pkHeaderTitle")}>PK</th>
                    <th className="py-2 px-2 text-center w-10" title={t("createTable.aiHeaderTitle")}>AI</th>
                    <th className="py-2 px-2 text-center w-10" title={t("createTable.nullHeaderTitle")}>NULL</th>
                    <th className="py-2 px-2 w-44 min-w-44">{t("createTable.defaultHeader")}</th>
                    {supportsFeature("comments") && <th className="py-2 px-2 min-w-36">{t("createTable.commentHeader")}</th>}
                    <th className="py-2 px-2 w-24"><span className="sr-only">{t("createTable.actionsHeader")}</span></th>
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
                            aria-label={`${t("createTable.colNameHeader")} ${idx + 1}`}
                            value={col.name}
                            onChange={(e) =>
                              handleUpdateColumn(col.id, { name: e.target.value })
                            }
                            placeholder={t("createTable.colNamePlaceholder")}
                            className={`${inputClass} font-mono`}
                          />
                        </td>

                        <td className="py-1.5 px-2">
                          <select
                            aria-label={`${t("createTable.typeHeader")} ${idx + 1}`}
                            value={col.dataType}
                            onChange={(e) => {
                              const t = e.target.value;
                              const defaultLen = col.length || defaultLengthFor(t, ddl.engine);

                              handleUpdateColumn(col.id, {
                                dataType: t,
                                length: defaultLen,
                              });
                            }}
                            className={`${inputClass} font-mono`}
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
                            aria-label={`${t("createTable.lengthHeader")} ${idx + 1}`}
                            value={col.length}
                            onChange={(e) =>
                              handleUpdateColumn(col.id, { length: e.target.value })
                            }
                            placeholder="255"
                            className={`${inputClass} font-mono`}
                          />
                        </td>

                        {supportsFeature("collations") && (
                        <td className="py-1.5 px-2">
                          {isText ? (
                            <select
                              aria-label={`${t("createTable.collationHeader")} ${idx + 1}`}
                            value={col.collation || ""}
                              onChange={(e) =>
                                handleUpdateColumn(col.id, { collation: e.target.value })
                              }
                              className={`${inputClass} font-mono`}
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
                            className="disabled:opacity-30"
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
                            className="disabled:opacity-30"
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
                            className="disabled:opacity-30"
                          />
                        </td>

                        <td className="py-1.5 px-2">
                          <input
                            type="text"
                            aria-label={`${t("createTable.defaultHeader")} ${idx + 1}`}
                            value={col.defaultValue}
                            onChange={(e) =>
                              handleUpdateColumn(col.id, {
                                defaultValue: e.target.value,
                              })
                            }
                            placeholder="NULL"
                            className={`${inputClass} font-mono`}
                          />
                        </td>

                        {supportsFeature("comments") && (
                        <td className="py-1.5 px-2">
                          <input
                            type="text"
                            aria-label={`${t("createTable.commentHeader")} ${idx + 1}`}
                            value={col.comment}
                            onChange={(e) =>
                              handleUpdateColumn(col.id, { comment: e.target.value })
                            }
                            placeholder={t("createTable.colCommentPlaceholder")}
                            className={inputClass}
                          />
                        </td>
                        )}

                      <td className="py-1.5 px-2 text-center">
                        <div className="flex items-center justify-center ">
                          <button
                            type="button"
                            disabled={idx === 0}
                            onClick={() => handleMoveColumn(idx, "up")}
                            title={t("createTable.moveUp")}
                            aria-label={t("createTable.moveUp")}
                            className={iconBtn}
                          >
                            <ChevronUp className="w-3.5 h-3.5" />
                          </button>
                          <button
                            type="button"
                            disabled={idx === columns.length - 1}
                            onClick={() => handleMoveColumn(idx, "down")}
                            title={t("createTable.moveDown")}
                            aria-label={t("createTable.moveDown")}
                            className={iconBtn}
                          >
                            <ChevronDown className="w-3.5 h-3.5" />
                          </button>
                          <button
                            type="button"
                            onClick={() => handleRemoveColumn(col.id)}
                            title={t("createTable.removeColumn")}
                            aria-label={t("createTable.removeColumn")}
                            disabled={columns.length <= 1}
                            className={`${dangerGhostBtn} disabled:opacity-40 disabled:pointer-events-none`}
                          >
                            <Trash2 className="w-3.5 h-3.5" />
                          </button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
                </tbody>
              </table>
            </div>

            <AdvancedGroup title={t("createTable.ddlPreview")}>
              <pre className="p-3 text-fg font-mono text-[11px] whitespace-pre-wrap select-all" data-create-table-sql>
                {buildSql()}
              </pre>
            </AdvancedGroup>
          </div>

          {/* Error message (pinned above footer) */}
          {error && (
            <div
              role="alert"
              aria-live="assertive"
              className="mx-5 my-2.5 p-3 rounded-lg border border-danger/40 bg-canvas text-danger text-xs flex items-start space-x-2 shrink-0 max-h-28 overflow-y-auto"
            >
              <AlertCircle className="w-4 h-4 text-danger shrink-0 mt-0.5" />
              <span className="select-text break-words">{error}</span>
            </div>
          )}

          {/* Modal Footer */}
          <div className={modalFooter}>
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
    </Modal>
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
