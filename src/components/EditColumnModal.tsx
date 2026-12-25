import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Edit3,
  Loader2,
  AlertCircle,
  Code2,
} from "lucide-react";
import type { ColumnMetadata, DesignedSchema, MySqlColumnChangeRequest } from "../types/database";
import { dbService } from "../services/tauriDb";
import { useDdlBuilder, type ChangeColumnSpec } from "../services/ddl";
import { parseDuckDbType } from "../services/ddl/duckdbDdl";
import { parsePostgresType, postgresDefaultInput } from "../services/ddl/postgresDdl";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { PreviewStagedSqlModal } from "./PreviewStagedSqlModal";
import { primaryBtn, secondaryBtn } from "./ui/styles";
import { Modal } from "./ui/Modal";
import { errorText } from "../utils/errors";

interface EditColumnModalProps {
  isOpen: boolean;
  onClose: () => void;
  database: string;
  table: string;
  column: ColumnMetadata;
  onColumnUpdated: () => void;
}

const CHARACTER_SETS = [
  { name: "", key: "default" },
  { name: "utf8mb4", key: "utf8mb4" },
  { name: "utf8mb3", key: "utf8mb3" },
  { name: "latin1", key: "latin1" },
  { name: "ascii", key: "ascii" },
  { name: "binary", key: "binary" },
];

const COMMON_COLLATIONS = [
  { name: "", key: "default" },
  { name: "utf8mb4_unicode_ci", key: "utf8mb4_unicode_ci" },
  { name: "utf8mb4_general_ci", key: "utf8mb4_general_ci" },
  { name: "utf8mb4_spanish_ci", key: "utf8mb4_spanish_ci" },
  { name: "utf8mb4_spanish2_ci", key: "utf8mb4_spanish2_ci" },
  { name: "utf8mb4_bin", key: "utf8mb4_bin" },
  { name: "utf8mb4_0900_ai_ci", key: "utf8mb4_0900_ai_ci" },
  { name: "utf8_general_ci" },
  { name: "utf8_unicode_ci" },
  { name: "utf8_spanish_ci" },
  { name: "utf8_bin" },
  { name: "latin1_swedish_ci", key: "latin1_swedish_ci" },
  { name: "latin1_general_ci" },
  { name: "latin1_spanish_ci" },
  { name: "latin1_bin" },
  { name: "ascii_general_ci" },
  { name: "ascii_bin" },
  { name: "binary" },
];

/** Types written without a length (same list as the MariaDB/MySQL DDL builder). */
const TYPES_WITHOUT_LENGTH = ["TEXT", "MEDIUMTEXT", "LONGTEXT", "DATETIME", "TIMESTAMP", "DATE", "JSON", "BLOB", "BOOLEAN"];

/**
 * Splits `int(10) unsigned zerofill` / `enum('a(b)','c')` into base type,
 * the text inside the parentheses (quotes respected) and trailing attributes.
 */
export function parseColumnType(raw: string): { base: string; length: string; attributes: string } {
  const text = raw.trim();
  const open = text.indexOf("(");
  const firstSpace = text.search(/\s/);
  if (open < 0 || (firstSpace >= 0 && firstSpace < open)) {
    const base = firstSpace < 0 ? text : text.slice(0, firstSpace);
    return { base: base.toUpperCase(), length: "", attributes: firstSpace < 0 ? "" : text.slice(firstSpace).trim() };
  }
  let depth = 0;
  let inQuotes = false;
  let close = -1;
  for (let i = open; i < text.length; i++) {
    const c = text[i];
    if (c === "'") inQuotes = !inQuotes;
    else if (!inQuotes && c === "(") depth++;
    else if (!inQuotes && c === ")" && --depth === 0) {
      close = i;
      break;
    }
  }
  if (close < 0) return { base: text.slice(0, open).toUpperCase(), length: text.slice(open + 1), attributes: "" };
  return {
    base: text.slice(0, open).trim().toUpperCase(),
    length: text.slice(open + 1, close),
    attributes: text.slice(close + 1).trim(),
  };
}

export const EditColumnModal: React.FC<EditColumnModalProps> = ({
  isOpen,
  onClose,
  database,
  table,
  column,
  onColumnUpdated,
}) => {
  const { t } = useTranslation("schema");
  const ddl = useDdlBuilder();
  /** Engines whose form is filled from the designer model instead of the catalog text. */
  const usesDesignModel = ddl.engine === "postgres" || ddl.engine === "duckdb";
  const rawType = column.column_type || column.data_type || "VARCHAR";
  // PostgreSQL catalog types have spaces (`character varying(80)`, `timestamp with time zone`).
  const parsedType =
    ddl.engine === "postgres"
      ? { ...parsePostgresType(rawType), attributes: "" }
      : ddl.engine === "duckdb"
        ? { ...parseDuckDbType(rawType), attributes: "" }
        : parseColumnType(rawType);
  const initialType = parsedType.base || (column.data_type || "VARCHAR").toUpperCase();
  const initialLength = parsedType.length;
  const supportsFeature = useCapabilitiesStore((state) => state.supportsFeature);
  /** Planned statements awaiting confirmation (engines that rebuild tables). */
  const [pendingPlan, setPendingPlan] = useState<string[] | null>(null);
  const [columnName, setColumnName] = useState(column.name);
  const [dataType, setDataType] = useState(initialType);
  const [length, setLength] = useState(initialLength);
  const [characterSet, setCharacterSet] = useState(column.character_set || "");
  const [collation, setCollation] = useState(column.collation || "");
  const [isNullable, setIsNullable] = useState(column.is_nullable);
  // PostgreSQL catalog defaults carry casts ('x'::text): the design model below has the plain value.
  const [defaultValue, setDefaultValue] = useState(usesDesignModel ? "" : column.column_default || "");
  const [isAutoIncrement, setIsAutoIncrement] = useState(
    column.extra?.toLowerCase().includes("auto_increment") || false,
  );
  const [comment, setComment] = useState(column.comment || "");
  // MariaDB/MySQL: what the designer model knows and the form would otherwise lose.
  const isMysql = ddl.engine === "mysql";
  const [attributes, setAttributes] = useState(isMysql ? parsedType.attributes : "");
  const [defaultIsExpression, setDefaultIsExpression] = useState(false);
  const [onUpdate, setOnUpdate] = useState("");
  const [isGenerated, setIsGenerated] = useState(false);
  const isSqlite = ddl.engine === "sqlite";
  const [isLoadingDesign, setIsLoadingDesign] = useState(true);
  // SQLite: AUTOINCREMENT as declared (rowid aliases without it are not auto-increment).
  const [initialAutoIncrement, setInitialAutoIncrement] = useState(isAutoIncrement);
  /** SQLite auto-increment changes go through the designer engine (table rebuild). */
  const [designReview, setDesignReview] = useState<{ desired: DesignedSchema; upSql: string } | null>(null);
  const [pendingWarnings, setPendingWarnings] = useState<string[]>([]);

  React.useEffect(() => {
    if (!isOpen) return;
    let cancelled = false;
    setIsLoadingDesign(true);
    dbService
      .getDesignColumns(database, table)
      .then((columns) => {
        if (cancelled) return;
        const design = columns.find((c) => c.name === column.name);
        if (!design) return;
        if (!isMysql) {
          setIsAutoIncrement(!!design.auto_increment);
          setInitialAutoIncrement(!!design.auto_increment);
          if (usesDesignModel) {
            setDefaultValue(postgresDefaultInput(design.default_value, !!design.default_is_expression));
            setIsGenerated(!!design.generated);
          }
          return;
        }
        // The raw default is quoted by MariaDB ('abc'); the model has the plain value.
        setDefaultValue(design.default_value ?? "");
        setDefaultIsExpression(!!design.default_is_expression);
        setOnUpdate(design.on_update ?? "");
        setIsGenerated(!!design.generated);
      })
      .catch((err) => !cancelled && setError(String(err)))
      .finally(() => !cancelled && setIsLoadingDesign(false));
    return () => {
      cancelled = true;
    };
  }, [isOpen, isMysql, usesDesignModel, database, table, column.name]);

  const [isExecuting, setIsExecuting] = useState(false);
  const [error, setError] = useState<string | null>(null);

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

  const isTextType = [
    "VARCHAR",
    "CHAR",
    "TEXT",
    "MEDIUMTEXT",
    "LONGTEXT",
    "TINYTEXT",
    "ENUM",
    "SET",
  ].includes(dataType.toUpperCase());

  const changeSpec = (): ChangeColumnSpec => ({
    database,
    table,
    column: column.name,
    definition: {
      name: columnName,
      dataType,
      length,
      nullable: isNullable,
      defaultValue,
      autoIncrement: isAutoIncrement,
      charset: characterSet,
      collation,
      comment,
    },
  });


  const fullType = (): string => {
    const len = length.trim();
    const typed = len && !TYPES_WITHOUT_LENGTH.includes(dataType) ? `${dataType}(${len})` : dataType;
    return attributes.trim() ? `${typed} ${attributes.trim()}` : typed;
  };

  const mysqlRequest = (): MySqlColumnChangeRequest => {
    const value = defaultValue.trim();
    const noDefault = value === "" || (!defaultIsExpression && value.toUpperCase() === "NULL");
    return {
      database,
      table,
      column: column.name,
      definition: {
        name: columnName.trim(),
        original_name: column.name,
        column_type: fullType(),
        nullable: isNullable,
        primary_key: column.column_key === "PRI",
        auto_increment: isAutoIncrement,
        default_value: noDefault ? null : defaultValue,
        default_is_expression: !noDefault && defaultIsExpression,
        comment,
        on_update: onUpdate.trim() || null,
        collation: isTextType && collation ? collation : null,
        charset: isTextType && characterSet && characterSet !== column.character_set ? characterSet : null,
        generated: false,
      },
    };
  };

  const applyChange = async (statements: string[]) => {
    setIsExecuting(true);
    setError(null);
    try {
      if (designReview) await dbService.applySchemaMigration(database, designReview.desired, designReview.upSql);
      else if (isMysql) await dbService.applyMysqlColumnChange(mysqlRequest());
      else await ddl.applyColumnChange(changeSpec(), statements);
      setPendingPlan(null);
      onColumnUpdated();
      onClose();
    } catch (err: unknown) {
      const msg =
        errorText(err, t("editColumn.modifyError"));
      setPendingPlan(null);
      setError(msg);
    } finally {
      setIsExecuting(false);
    }
  };

  /**
   * SQLite only autoincrements a single INTEGER PRIMARY KEY, and turning it on
   * or off rebuilds the table: plan it with the designer engine. Turning it on
   * makes this column the table's only key column.
   */
  const planSqliteAutoIncrement = async () => {
    const schema = await dbService.getDesignSchema(database);
    const value = defaultValue.trim();
    const isExpression = /^\(.*\)$/.test(value) || /^(CURRENT_TIMESTAMP|CURRENT_DATE|CURRENT_TIME|TRUE|FALSE)$/i.test(value);
    const desired: DesignedSchema = {
      tables: schema.tables.map((t) =>
        t.name !== table
          ? t
          : {
              ...t,
              columns: t.columns.map((c) => {
                if (c.name !== column.name) {
                  return isAutoIncrement ? { ...c, primary_key: false, auto_increment: false } : c;
                }
                const len = length.trim();
                return {
                  ...c,
                  name: columnName.trim(),
                  column_type: isAutoIncrement ? "INTEGER" : len ? `${dataType}(${len})` : dataType,
                  nullable: isAutoIncrement ? false : isNullable,
                  primary_key: isAutoIncrement ? true : c.primary_key,
                  auto_increment: isAutoIncrement,
                  default_value: isAutoIncrement || !value || value.toUpperCase() === "NULL" ? null : value,
                  default_is_expression: !isAutoIncrement && isExpression,
                };
              }),
            },
      ),
    };
    const migration = await dbService.generateSchemaMigration(database, desired);
    if (!migration.has_changes) {
      onClose();
      return;
    }
    setDesignReview({ desired, upSql: migration.up_sql });
    setPendingWarnings(migration.warnings);
    setPendingPlan(migration.up.map((st) => st.sql));
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!columnName.trim()) {
      setError(t("editColumn.nameEmpty"));
      return;
    }
    setError(null);
    try {
      if (isMysql) {
        const plan = await dbService.planMysqlColumnChange(mysqlRequest());
        if (plan.statements.length === 0) onClose();
        else {
          setPendingWarnings(plan.warnings);
          setPendingPlan(plan.statements);
        }
        return;
      }
      if (isSqlite && isAutoIncrement !== initialAutoIncrement) {
        await planSqliteAutoIncrement();
        return;
      }
      setDesignReview(null);
      const statements = await ddl.planColumnChange(changeSpec());
      if (statements.length === 0) {
        onClose();
      } else if (ddl.previewsColumnChanges) {
        setPendingPlan(statements);
      } else {
        await applyChange(statements);
      }
    } catch (err: unknown) {
      setError(errorText(err, t("editColumn.planError")));
    }
  };

  return (
    <Modal
      isOpen={true}
      onClose={onClose}
      title={<>{t("editColumn.title", { col: column.name })}</>}
      subtitle={<>{database}.{table}</>}
      icon={<Edit3 className="w-4 h-4" />}
      size="md"
      bodyClassName="flex flex-col overflow-hidden"
    >
      <form onSubmit={handleSubmit} className="p-6 space-y-4 max-h-[75vh] overflow-y-auto">
          {isGenerated && (
            <div className="p-3 rounded-lg border border-line text-warning text-xs flex items-start space-x-2">
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
              <span>
                {t("editColumn.generatedWarning")}
              </span>
            </div>
          )}
          {/* Column Name & Data Type */}
          <div className="grid grid-cols-3 gap-3">
            <div className="col-span-2 space-y-1.5">
              <label className="text-xs font-medium text-fg">
                {t("editColumn.colName")}
              </label>
              <input
                type="text"
                required
                value={columnName}
                onChange={(e) => setColumnName(e.target.value)}
                className="w-full px-3 py-2 text-xs bg-canvas border border-line rounded-md text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent font-mono transition-colors"
              />
            </div>

            <div className="space-y-1.5">
              <label className="text-xs font-medium text-fg">
                {t("editColumn.dataType")}
              </label>
              <select
                value={dataType}
                onChange={(e) => {
                  const t = e.target.value;
                  setDataType(t);
                  if (t === "VARCHAR" && !length && ddl.engine !== "duckdb") setLength("255");
                }}
                className="w-full px-3 py-2 text-xs bg-canvas border border-line rounded-md text-fg focus:outline-none focus:border-accent font-mono transition-colors"
              >
                {(ddl.dataTypes.includes(dataType) ? ddl.dataTypes : [dataType, ...ddl.dataTypes]).map((t) => (
                  <option key={t} value={t}>
                    {t}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {/* Length & Default Value */}
          <div className="grid grid-cols-2 gap-3">
            <div className="space-y-1.5">
              <label className="text-xs font-medium text-fg">
                {t("editColumn.lengthPrecision")}
              </label>
              <input
                type="text"
                value={length}
                onChange={(e) => setLength(e.target.value)}
                placeholder={t("editColumn.lengthPlaceholder")}
                className="w-full px-3 py-2 text-xs bg-canvas border border-line rounded-md text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent font-mono transition-colors"
              />
            </div>

            <div className="space-y-1.5">
              <label className="text-xs font-medium text-fg">
                {t("editColumn.defaultValue")}
              </label>
              <input
                type="text"
                value={defaultValue}
                onChange={(e) => setDefaultValue(e.target.value)}
                placeholder={t("editColumn.defaultPlaceholder")}
                className="w-full px-3 py-2 text-xs bg-canvas border border-line rounded-md text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent font-mono transition-colors"
              />
              {isMysql && (
                <label className="flex items-center gap-1.5 text-[11px] text-fg-muted cursor-pointer">
                  <input
                    type="checkbox"
                    checked={defaultIsExpression}
                    onChange={(e) => setDefaultIsExpression(e.target.checked)}
                  />
                  {t("editColumn.defaultIsExpr")}
                </label>
              )}
            </div>
          </div>

          {isMysql && (
            <div className="grid grid-cols-2 gap-3">
              <div className="space-y-1.5">
                <label className="text-xs font-medium text-fg">{t("editColumn.attributes")}</label>
                <input
                  type="text"
                  value={attributes}
                  onChange={(e) => setAttributes(e.target.value)}
                  placeholder="UNSIGNED, ZEROFILL"
                  className="w-full px-3 py-2 text-xs bg-canvas border border-line rounded-md text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent font-mono transition-colors"
                />
              </div>
              <div className="space-y-1.5">
                <label className="text-xs font-medium text-fg">ON UPDATE</label>
                <input
                  type="text"
                  value={onUpdate}
                  onChange={(e) => setOnUpdate(e.target.value)}
                  placeholder="current_timestamp()"
                  className="w-full px-3 py-2 text-xs bg-canvas border border-line rounded-md text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent font-mono transition-colors"
                />
              </div>
            </div>
          )}

          {/* Charset & Collation (Active for text/string types) */}
          {supportsFeature("collations") && (
          <div className={`grid grid-cols-2 gap-3 p-3 rounded-lg border transition-opacity ${isTextType ? "bg-surface border-line opacity-100" : "bg-canvas border-line opacity-50 pointer-events-none"}`}>
            <div className="space-y-1.5">
              <label className="text-xs font-medium text-fg flex items-center justify-between">
                <span>{t("editColumn.charset")}</span>
                {!isTextType && <span className="text-[11px] text-fg-subtle">{t("editColumn.textOnly")}</span>}
              </label>
              <select
                disabled={!isTextType}
                value={characterSet}
                onChange={(e) => {
                  const val = e.target.value;
                  setCharacterSet(val);
                  if (val === "utf8mb4" && !collation) setCollation("utf8mb4_unicode_ci");
                  else if (val === "utf8mb3" && !collation) setCollation("utf8_general_ci");
                  else if (val === "latin1" && !collation) setCollation("latin1_swedish_ci");
                }}
                className="w-full px-2.5 py-1.5 text-xs bg-canvas border border-line rounded-md text-fg focus:outline-none focus:border-accent font-mono text-[11px] transition-colors"
              >
                {CHARACTER_SETS.map((cs) => (
                  <option key={cs.name} value={cs.name}>
                    {t(`charsets.${cs.key}`, { defaultValue: cs.name })}
                  </option>
                ))}
              </select>
            </div>

            <div className="space-y-1.5">
              <label className="text-xs font-medium text-fg">
                {t("editColumn.collation")}
              </label>
              <select
                disabled={!isTextType}
                value={collation}
                onChange={(e) => setCollation(e.target.value)}
                className="w-full px-2.5 py-1.5 text-xs bg-canvas border border-line rounded-md text-fg focus:outline-none focus:border-accent font-mono text-[11px] transition-colors"
              >
                {COMMON_COLLATIONS.map((c) => (
                  <option key={c.name} value={c.name}>
                    {c.key ? t(`collations.${c.key}`, { defaultValue: c.name }) : c.name}
                  </option>
                ))}
              </select>
            </div>
          </div>
          )}

          {/* Flags */}
          <div className="p-3 bg-canvas border border-line rounded-lg flex items-center space-x-6 text-xs">
            <label className="flex items-center space-x-2 cursor-pointer text-fg hover:text-fg">
              <input
                type="checkbox"
                checked={isNullable}
                onChange={(e) => setIsNullable(e.target.checked)}
                className="rounded border-line-strong text-accent-text focus:ring-0 bg-raised"
              />
              <span>{t("editColumn.nullable")}</span>
            </label>

            {(ddl.changesAutoIncrement || isSqlite) && (
            <label
              className="flex items-center space-x-2 cursor-pointer text-fg hover:text-fg"
              title={isSqlite ? t("editColumn.aiSqliteTooltip") : undefined}
            >
              <input
                type="checkbox"
                checked={isAutoIncrement}
                onChange={(e) => {
                  setIsAutoIncrement(e.target.checked);
                  if (e.target.checked) setIsNullable(false);
                  if (e.target.checked && isSqlite) {
                    setDataType("INTEGER");
                    setLength("");
                  }
                }}
                className="rounded border-line-strong text-accent-text focus:ring-0 bg-raised"
              />
              <span>{t("editColumn.autoIncrement")}</span>
            </label>
            )}
          </div>

          {/* Comment */}
          {supportsFeature("comments") && (
          <div className="space-y-1.5">
            <label className="text-xs font-medium text-fg">
              {t("editColumn.comment")}
            </label>
            <input
              type="text"
              value={comment}
              onChange={(e) => setComment(e.target.value)}
              placeholder={t("editColumn.commentPlaceholder")}
              className="w-full px-3 py-2 text-xs bg-canvas border border-line rounded-md text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent transition-colors"
            />
          </div>
          )}

          {/* Live SQL Preview */}
          <div className="space-y-1.5">
            <div className="flex items-center space-x-1.5 text-xs text-fg-muted font-mono">
              <Code2 className="w-3.5 h-3.5 text-fg-muted" />
              <span>{t("editColumn.generatedSql")}</span>
            </div>
            <pre className="p-3 bg-canvas border border-line rounded text-accent-text font-mono text-[11px] whitespace-pre-wrap select-all">
              {isMysql
                ? t("editColumn.mysqlPreviewHint")
                : ddl.describeColumnChange(changeSpec())}
            </pre>
          </div>

          {/* Error alert */}
          {error && (
            <div className="p-3 rounded-lg border border-line text-danger text-xs flex items-start space-x-2">
              <AlertCircle className="w-4 h-4 text-danger shrink-0 mt-0.5" />
              <span>{error}</span>
            </div>
          )}

          {/* Modal Footer */}
          <div className="pt-3 flex items-center justify-end space-x-2 border-t border-line">
            <button
              type="button"
              onClick={onClose}
              className={secondaryBtn}
            >
              {t("editColumn.cancel")}
            </button>
            <button
              type="submit"
              disabled={isExecuting || isLoadingDesign || isGenerated || !columnName.trim()}
              className={primaryBtn}
            >
              {isExecuting ? (
                <>
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  <span>{t("editColumn.saving")}</span>
                </>
              ) : (
                <>
                  <Edit3 className="w-3.5 h-3.5" />
                  <span>{t("editColumn.submit")}</span>
                </>
              )}
            </button>
          </div>
        </form>
        <PreviewStagedSqlModal
          isOpen={pendingPlan !== null}
          onClose={() => {
            setPendingPlan(null);
            setDesignReview(null);
          }}
          onApply={() => pendingPlan && applyChange(pendingPlan)}
          sqlStatements={pendingPlan ?? []}
          database={database}
          table={table}
          isApplying={isExecuting}
          warnings={pendingWarnings}
          notice={
            designReview
              ? t("editColumn.sqliteNotice")
              : isMysql
              ? t("editColumn.mysqlNotice")
              : undefined
          }
        />
    </Modal>
  );
};
