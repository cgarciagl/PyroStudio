import React, { useEffect, useState } from "react";
import { defaultName } from "../utils/defaultObjectNames";
import { useTranslation } from "react-i18next";
import {
  AlertCircle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Loader2,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
  Zap,
} from "lucide-react";
import type { ColumnMetadata, CreateIndexRequest, IndexMetadata } from "../types/database";
import { dbService } from "../services/tauriDb";
import { SQL_LITERALS, qualifiedTable } from "../services/sqlLiterals";
import { useConnectionStore } from "../stores/connectionStore";
import { connectionEngine, type DbEngine } from "../types/database";
import { ConfirmModal } from "./ConfirmModal";
import { modalHeader, modalTitle, primaryBtn, secondaryBtn } from "./ui/styles";
import { errorText } from "../utils/errors";

interface IndexManagerTabProps {
  database: string;
  table: string;
  columns: ColumnMetadata[];
  /** Called after an index is created or dropped (DDL and index advice change). */
  onChanged?: () => void;
}

// ─── Add Index Modal ──────────────────────────────────────────────────────────

interface AddIndexModalProps {
  isOpen: boolean;
  onClose: () => void;
  database: string;
  table: string;
  columns: ColumnMetadata[];
  onIndexAdded: () => void;
}

const INDEX_TYPE_VALUES = ["INDEX", "UNIQUE", "FULLTEXT", "SPATIAL"] as const;
/** PostgreSQL access methods (the backend maps them to `USING gin` and so on). */
const POSTGRES_INDEX_TYPE_VALUES = ["INDEX", "UNIQUE", "GIN", "GIST", "BRIN", "HASH"] as const;
const ORACLE_INDEX_TYPE_VALUES = ["INDEX", "UNIQUE", "BITMAP"] as const;
const FIREBIRD_INDEX_TYPE_VALUES = ["INDEX", "UNIQUE", "DESC", "UNIQUE DESC"] as const;
const SQLITE_INDEX_TYPE_VALUES = ["INDEX", "UNIQUE"] as const;
const SQLSERVER_INDEX_TYPE_VALUES = ["INDEX", "UNIQUE", "CLUSTERED", "UNIQUE CLUSTERED"] as const;
type IndexTypeKey =
  | (typeof INDEX_TYPE_VALUES)[number]
  | (typeof POSTGRES_INDEX_TYPE_VALUES)[number]
  | (typeof ORACLE_INDEX_TYPE_VALUES)[number]
  | (typeof FIREBIRD_INDEX_TYPE_VALUES)[number]
  | (typeof SQLSERVER_INDEX_TYPE_VALUES)[number];

/** Index types the backend accepts for each engine. */
const INDEX_TYPES_BY_ENGINE: Record<DbEngine, readonly IndexTypeKey[]> = {
  mysql: INDEX_TYPE_VALUES,
  postgres: POSTGRES_INDEX_TYPE_VALUES,
  oracle: ORACLE_INDEX_TYPE_VALUES,
  firebird: FIREBIRD_INDEX_TYPE_VALUES,
  sqlite: SQLITE_INDEX_TYPE_VALUES,
  sqlserver: SQLSERVER_INDEX_TYPE_VALUES,
  duckdb: SQLITE_INDEX_TYPE_VALUES,
};

/** Engines whose backend stores the index comment (Oracle, SQLite and SQL Server have none). */
const ENGINES_WITH_INDEX_COMMENT: readonly DbEngine[] = ["mysql", "postgres", "firebird", "duckdb"];

/** Preview of the statement the backend builds for this engine. */
export function indexPreviewSql(
  engine: DbEngine,
  database: string,
  table: string,
  name: string,
  type: string,
  columns: string[],
  comment: string,
): string {
  if (engine === "firebird") {
    const rules = SQL_LITERALS.firebird;
    const unique = type === "UNIQUE" || type === "UNIQUE DESC" ? "UNIQUE " : "";
    const direction = type === "DESC" || type === "UNIQUE DESC" ? "DESCENDING " : "";
    const tableRef = qualifiedTable(rules, database, table);
    const create =
      columns.length === 1 && columns[0].includes("(")
        ? `CREATE ${unique}${direction}INDEX ${rules.quoteIdentifier(name)} ON ${tableRef} COMPUTED BY (${columns[0]});`
        : `CREATE ${unique}${direction}INDEX ${rules.quoteIdentifier(name)} ON ${tableRef} (${columns.map(rules.quoteIdentifier).join(", ")});`;
    return comment
      ? `${create}\nCOMMENT ON INDEX ${rules.quoteIdentifier(name)} IS ${rules.stringLiteral(comment)};`
      : create;
  }
  if (engine === "oracle") {
    // Entries with parentheses are expressions (function-based index).
    const rules = SQL_LITERALS.oracle;
    const keyword = type === "INDEX" ? "INDEX" : `${type} INDEX`;
    const schema = database ? `${rules.quoteIdentifier(database)}.` : "";
    const parts = columns.map((c) => (c.includes("(") ? c : rules.quoteIdentifier(c)));
    return `CREATE ${keyword} ${schema}${rules.quoteIdentifier(name)} ON ${qualifiedTable(rules, database, table)} (${parts.join(", ")});`;
  }
  if (engine === "postgres" || engine === "duckdb") {
    const rules = SQL_LITERALS[engine];
    const method = ["GIN", "GIST", "BRIN", "HASH"].includes(type) ? ` USING ${type.toLowerCase()}` : "";
    const create = `CREATE ${type === "UNIQUE" ? "UNIQUE " : ""}INDEX ${rules.quoteIdentifier(name)} ON ${qualifiedTable(
      rules,
      database,
      table,
    )}${method} (${columns.map(rules.quoteIdentifier).join(", ")});`;
    const schema = database ? `${rules.quoteIdentifier(database)}.` : "";
    return comment
      ? `${create}\nCOMMENT ON INDEX ${schema}${rules.quoteIdentifier(name)} IS ${rules.stringLiteral(comment)};`
      : create;
  }
  if (engine === "sqlite") {
    // The schema prefixes the index name; the table is never qualified (as the backend builds it).
    const rules = SQL_LITERALS.sqlite;
    const keyword = type === "UNIQUE" ? "UNIQUE INDEX" : "INDEX";
    return `CREATE ${keyword} ${qualifiedTable(rules, database, name)} ON ${rules.quoteIdentifier(table)} (${columns
      .map(rules.quoteIdentifier)
      .join(", ")});`;
  }
  if (engine === "sqlserver") {
    const rules = SQL_LITERALS.sqlserver;
    const keyword =
      type === "UNIQUE"
        ? "UNIQUE NONCLUSTERED INDEX"
        : type === "CLUSTERED" || type === "UNIQUE CLUSTERED"
          ? `${type} INDEX`
          : "NONCLUSTERED INDEX";
    return `CREATE ${keyword} ${rules.quoteIdentifier(name)} ON ${qualifiedTable(rules, database, table)} (${columns
      .map(rules.quoteIdentifier)
      .join(", ")});`;
  }
  return `ALTER TABLE \`${database}\`.\`${table}\` ADD ${type === "INDEX" ? "" : type + " "}INDEX \`${name}\` (${columns
    .map((c) => `\`${c}\``)
    .join(", ")})${comment ? ` COMMENT '${comment}'` : ""};`;
}

const AddIndexModal: React.FC<AddIndexModalProps> = ({
  isOpen,
  onClose,
  database,
  table,
  columns,
  onIndexAdded,
}) => {
  const { t } = useTranslation("schema");
  const engine = useConnectionStore((state) => connectionEngine(state.connectionStatus.config));
  const indexTypes: readonly string[] = INDEX_TYPES_BY_ENGINE[engine];
  const supportsComment = ENGINES_WITH_INDEX_COMMENT.includes(engine);
  const supportsExpression = engine === "oracle" || engine === "firebird";
  const [indexName, setIndexName] = useState("");
  const [indexType, setIndexType] = useState("INDEX");
  const [selectedColumns, setSelectedColumns] = useState<string[]>([]);
  const [comment, setComment] = useState("");
  const [expression, setExpression] = useState("");
  const [isSaving, setIsSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reset = () => {
    setIndexName("");
    setIndexType("INDEX");
    setSelectedColumns([]);
    setComment("");
    setExpression("");
    setError(null);
  };

  /** Selected columns plus the expression of a function-based index (Oracle). */
  const indexColumns = expression.trim() ? [...selectedColumns, expression.trim()] : selectedColumns;

  const handleClose = () => {
    reset();
    onClose();
  };

  const toggleColumn = (colName: string) => {
    setSelectedColumns((prev) =>
      prev.includes(colName) ? prev.filter((c) => c !== colName) : [...prev, colName],
    );
  };

  const moveColumn = (colName: string, direction: "up" | "down") => {
    setSelectedColumns((prev) => {
      const idx = prev.indexOf(colName);
      if (idx === -1) return prev;
      const next = [...prev];
      const swap = direction === "up" ? idx - 1 : idx + 1;
      if (swap < 0 || swap >= next.length) return prev;
      [next[idx], next[swap]] = [next[swap], next[idx]];
      return next;
    });
  };

  const handleSave = async () => {
    setError(null);
    if (!indexName.trim()) {
      setError(t("indexManager.nameRequired"));
      return;
    }
    if (indexColumns.length === 0) {
      setError(t("indexManager.columnsRequired"));
      return;
    }
    setIsSaving(true);
    try {
      const req: CreateIndexRequest = {
        database,
        table,
        index_name: indexName.trim(),
        index_type: indexType,
        columns: indexColumns,
        comment: supportsComment ? comment.trim() || undefined : undefined,
      };
      await dbService.createIndex(req);
      onIndexAdded();
      handleClose();
    } catch (err: unknown) {
      setError(errorText(err, t("indexManager.createError")));
    } finally {
      setIsSaving(false);
    }
  };

  if (!isOpen) return null;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center p-4 bg-black/60 animate-in fade-in duration-150" data-index-manager-modal-overlay>
      <div className="w-full max-w-[560px] max-h-[85vh] flex flex-col bg-surface border border-line rounded-xl shadow-modal overflow-hidden" data-index-manager-modal>
        {/* Header */}
        <div className={modalHeader}>
          <div className="flex items-center space-x-3">
            <div className="w-8 h-8 rounded-lg bg-raised border border-line flex items-center justify-center">
              <Zap className="w-4 h-4 text-fg-muted" />
            </div>
            <div>
              <h2 className={modalTitle}>{t("indexManager.addModalTitle")}</h2>
              <p className="text-xs text-fg-subtle font-mono">{database}.{table}</p>
            </div>
          </div>
          <button
            onClick={handleClose}
            className="text-fg-subtle hover:text-fg transition-colors text-lg leading-none"
          >
            ✕
          </button>
        </div>

        {/* Body */}
        <div className="flex-1 overflow-y-auto p-4 sm:p-6 space-y-5" data-index-manager-form>
          {/* Index name */}
          <div>
            <label className="block text-xs font-semibold text-fg mb-1.5">
              {t("indexManager.indexName")} <span className="text-danger">*</span>
            </label>
            <input
              type="text"
              value={indexName}
              onChange={(e) => setIndexName(e.target.value)}
              placeholder={defaultName("indexPlaceholder")}
              className="w-full px-3 py-2 rounded-md bg-raised border border-line text-fg font-mono text-sm placeholder:text-fg-subtle focus:outline-none focus:border-line focus:ring-1 focus: transition-colors"
            />
          </div>

          {/* Index type */}
          <div>
            <label className="block text-xs font-semibold text-fg mb-1.5">{t("indexManager.indexType")}</label>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2" data-index-manager-types>
              {indexTypes.map((typeVal) => (
                <button
                  key={typeVal}
                  onClick={() => setIndexType(typeVal)}
                  className={`p-3 rounded-lg border text-left transition-all ${
                    indexType === typeVal
                      ? "border-accent bg-accent-soft text-accent-text"
                      : "border-line bg-surface text-fg-muted hover:border-line hover:text-fg"
                  }`}
                >
                  <div className="text-xs font-bold font-mono mb-0.5">
                    {t(`indexManager.types.${typeVal as IndexTypeKey}.label` as const)}
                  </div>
                  <div className="text-[11px] text-fg-subtle leading-tight">
                    {t(`indexManager.types.${typeVal as IndexTypeKey}.description` as const)}
                  </div>
                </button>
              ))}
            </div>
          </div>

          {/* Column selector */}
          <div>
            <label className="block text-xs font-semibold text-fg mb-1.5">
              {t("indexManager.columns")} <span className="text-danger">*</span>
              <span className="ml-2 text-fg-subtle font-normal">
                {t("indexManager.columnsHint")}
              </span>
            </label>
            <div className="rounded-lg border border-line bg-surface overflow-hidden max-h-44 overflow-y-auto" data-index-manager-columns>
              {columns.map((col) => {
                const isSelected = selectedColumns.includes(col.name);
                const pos = selectedColumns.indexOf(col.name);
                return (
                  <div
                    key={col.name}
                    className={`flex items-center px-3 py-2 border-b border-line last:border-b-0 transition-colors ${
                      isSelected ? "bg-raised" : "hover:bg-hover"
                    }`}
                  >
                    <input
                      type="checkbox"
                      checked={isSelected}
                      onChange={() => toggleColumn(col.name)}
                      className="mr-3 cursor-pointer"
                    />
                    <span className="flex-1 font-mono text-xs text-fg">{col.name}</span>
                    <span className="text-[11px] font-mono text-accent-text mr-3">{col.column_type}</span>
                    {isSelected && (
                      <div className="flex items-center space-x-1">
                        <span className="text-[11px] text-fg-muted font-mono w-4 text-center">
                          #{pos + 1}
                        </span>
                        <button
                          onClick={() => moveColumn(col.name, "up")}
                          disabled={pos === 0}
                          className="p-0.5 text-fg-subtle hover:text-fg disabled:opacity-30 transition-colors"
                          title={t("indexManager.moveUp")}
                        >
                          ▲
                        </button>
                        <button
                          onClick={() => moveColumn(col.name, "down")}
                          disabled={pos === selectedColumns.length - 1}
                          className="p-0.5 text-fg-subtle hover:text-fg disabled:opacity-30 transition-colors"
                          title={t("indexManager.moveDown")}
                        >
                          ▼
                        </button>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
            {selectedColumns.length > 0 && (
              <p className="mt-1.5 text-[11px] text-fg-muted font-mono">
                {t("indexManager.order", { cols: selectedColumns.join(", ") })}
              </p>
            )}
          </div>

          {/* Expression of a function-based / computed index (Oracle, Firebird) */}
          {supportsExpression && (
            <div>
              <label className="block text-xs font-semibold text-fg mb-1.5">
                {t("indexManager.expression")} <span className="text-fg-subtle font-normal">{t("indexManager.optional")}</span>
              </label>
              <input
                type="text"
                value={expression}
                onChange={(e) => setExpression(e.target.value)}
                placeholder={'UPPER("NAME")'}
                className="w-full px-3 py-2 rounded-md bg-raised border border-line text-fg font-mono text-sm placeholder:text-fg-subtle focus:outline-none focus:border-line focus:ring-1 focus: transition-colors"
              />
              <p className="mt-1 text-[11px] text-fg-subtle">{t("indexManager.expressionHint")}</p>
            </div>
          )}

          {/* Comment (only where the backend stores it) */}
          {supportsComment && (
          <div>
            <label className="block text-xs font-semibold text-fg mb-1.5">
              {t("indexManager.comment")} <span className="text-fg-subtle font-normal">{t("indexManager.optional")}</span>
            </label>
            <input
              type="text"
              value={comment}
              onChange={(e) => setComment(e.target.value)}
              placeholder={t("indexManager.commentPlaceholder")}
              className="w-full px-3 py-2 rounded-md bg-raised border border-line text-fg text-sm placeholder:text-fg-subtle focus:outline-none focus:border-line focus:ring-1 focus: transition-colors"
            />
          </div>
          )}

          {/* SQL preview */}
          {indexColumns.length > 0 && indexName.trim() && (
            <div className="rounded-lg bg-canvas border border-line p-3" data-index-manager-sql-preview>
              <p className="text-[11px] text-fg-subtle mb-1.5 font-medium">
                {t("indexManager.generatedSql")}
              </p>
              <p className="text-xs font-mono text-success break-all whitespace-pre-wrap">
                {indexPreviewSql(
                  engine,
                  database,
                  table,
                  indexName.trim(),
                  indexType,
                  indexColumns,
                  supportsComment ? comment.trim() : "",
                )}
              </p>
            </div>
          )}

        </div>

        {/* Error (pinned above footer) */}
        {error && (
          <div
            role="alert"
            aria-live="assertive"
            className="mx-6 my-2.5 flex items-start space-x-2 px-3 py-2.5 rounded-lg border border-danger/40 bg-canvas text-danger text-xs shrink-0 max-h-28 overflow-y-auto"
          >
            <AlertCircle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
            <span className="select-text break-words">{error}</span>
          </div>
        )}

        {/* Footer */}
        <div className="px-6 py-4 border-t border-line flex items-center justify-end space-x-3 shrink-0">
          <button
            onClick={handleClose}
            className={secondaryBtn}
          >
            {t("indexManager.cancel")}
          </button>
          <button
            onClick={handleSave}
            disabled={isSaving}
            className={primaryBtn}
          >
            {isSaving ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <Plus className="w-3.5 h-3.5" />
            )}
            <span>{isSaving ? t("indexManager.creating") : t("indexManager.createIndex")}</span>
          </button>
        </div>
      </div>
    </div>
  );
};

// ─── Main IndexManagerTab ─────────────────────────────────────────────────────

export const IndexManagerTab: React.FC<IndexManagerTabProps> = ({
  database,
  table,
  columns,
  onChanged,
}) => {
  const { t } = useTranslation("schema");
  const [indexes, setIndexes] = useState<IndexMetadata[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [expandedKeys, setExpandedKeys] = useState<Set<string>>(new Set());
  const [isAddOpen, setIsAddOpen] = useState(false);
  const [actionStatus, setActionStatus] = useState<{
    success: boolean;
    message: string;
  } | null>(null);
  const [indexToDrop, setIndexToDrop] = useState<IndexMetadata | null>(null);

  const fetchIndexes = async () => {
    setIsLoading(true);
    try {
      const data = await dbService.listIndexes(database, table);
      setIndexes(data);
      // Auto-expand PRIMARY
      setExpandedKeys(new Set(data.filter((i) => i.is_primary).map((i) => i.key_name)));
    } catch (err: unknown) {
      const msg = errorText(err, t("indexManager.loadError"));
      showStatus(false, msg);
    } finally {
      setIsLoading(false);
    }
  };

  useEffect(() => {
    fetchIndexes();
  }, [database, table]);

  const showStatus = (success: boolean, message: string) => {
    setActionStatus({ success, message });
    setTimeout(() => setActionStatus(null), 5000);
  };

  const toggleExpand = (keyName: string) => {
    setExpandedKeys((prev) => {
      const next = new Set(prev);
      next.has(keyName) ? next.delete(keyName) : next.add(keyName);
      return next;
    });
  };

  const handleDrop = (idx: IndexMetadata) => {
    setIndexToDrop(idx);
  };

  const executeDropIndex = async () => {
    if (!indexToDrop) return;
    const idx = indexToDrop;
    setIndexToDrop(null);
    try {
      await dbService.dropIndex(database, table, idx.key_name);
      showStatus(true, t("indexManager.dropSuccess", { name: idx.key_name }));
      fetchIndexes();
      onChanged?.();
    } catch (err: unknown) {
      const msg = errorText(err, t("indexManager.dropError"));
      showStatus(false, msg);
    }
  };

  const indexTypeBadge = (idx: IndexMetadata) => {
    if (idx.is_primary)
      return (
        <span className="px-1.5 py-0.5 rounded text-[11px] font-bold text-warning border border-line">
          PRIMARY KEY
        </span>
      );
    if (idx.is_unique)
      return (
        <span className="px-1.5 py-0.5 rounded text-[11px] font-bold bg-raised text-fg-muted border border-line">
          UNIQUE
        </span>
      );
    return (
      <span className="px-1.5 py-0.5 rounded text-[11px] font-bold bg-raised text-fg-muted border border-line">
        INDEX
      </span>
    );
  };

  return (
    <div className="pyro-view pyro-index-manager space-y-4" data-index-manager-view>
      {/* Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-3" data-index-manager-toolbar data-view-toolbar>
        <div className="flex items-center space-x-2">
          {actionStatus && (
            <div
              className={`flex items-center space-x-1.5 px-3 py-1.5 rounded-lg text-xs font-mono border ${
                actionStatus.success
                  ? "border-line text-success"
                  : "border-line text-danger"
              }`}
            >
              {actionStatus.success ? (
                <CheckCircle2 className="w-3.5 h-3.5 text-success shrink-0" />
              ) : (
                <AlertCircle className="w-3.5 h-3.5 text-danger shrink-0" />
              )}
              <span className="truncate max-w-xs">{actionStatus.message}</span>
            </div>
          )}
        </div>
        <div className="flex items-center space-x-2">
          <button
            onClick={() => setIsAddOpen(true)}
            className={primaryBtn}
          >
            <Plus className="w-3.5 h-3.5" />
            <span>{t("indexManager.addIndex")}</span>
          </button>
          <button
            onClick={fetchIndexes}
            title={t("indexManager.refreshTitle")}
            className="p-1 rounded bg-raised hover:bg-hover border border-line text-fg-muted hover:text-fg transition-colors"
          >
            <RefreshCw className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {/* Content */}
      {isLoading ? (
        <div className="flex flex-col items-center justify-center py-16 space-y-2 text-fg-muted" data-index-manager-state="loading">
          <Loader2 className="w-6 h-6 animate-spin text-fg-muted" />
          <span className="text-xs">{t("indexManager.loading")}</span>
        </div>
      ) : indexes.length === 0 ? (
        <div className="flex flex-col items-center justify-center py-16 space-y-3 text-fg-subtle" data-index-manager-state="empty">
          <ShieldCheck className="w-10 h-10 opacity-30" />
          <p className="text-sm">{t("indexManager.empty")}</p>
          <button
            onClick={() => setIsAddOpen(true)}
            className="flex items-center space-x-1.5 px-3 py-1.5 bg-raised hover:bg-hover text-fg border border-line rounded text-xs font-medium transition-colors"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>{t("indexManager.createFirst")}</span>
          </button>
        </div>
      ) : (
        <div className="bg-surface border border-line rounded-lg overflow-hidden" data-index-manager-list>
          {indexes.map((idx, i) => {
            const isExpanded = expandedKeys.has(idx.key_name);
            return (
              <div key={idx.key_name} className={i > 0 ? "border-t border-line" : ""}>
                {/* Index header row */}
                <div
                  className="flex flex-wrap items-center gap-y-2 px-4 py-3 hover:bg-hover cursor-pointer transition-colors group" data-index-manager-item
                  onClick={() => toggleExpand(idx.key_name)}
                >
                  <button className="mr-2 text-fg-subtle group-hover:text-fg transition-colors">
                    {isExpanded ? (
                      <ChevronDown className="w-3.5 h-3.5" />
                    ) : (
                      <ChevronRight className="w-3.5 h-3.5" />
                    )}
                  </button>

                  <span className="flex-1 font-mono text-sm font-semibold text-fg">
                    {idx.key_name}
                  </span>

                  <div className="flex items-center space-x-2 mr-4">
                    {indexTypeBadge(idx)}
                    <span className="px-1.5 py-0.5 rounded text-[11px] font-mono text-fg-muted bg-raised border border-line">
                      {idx.index_type}
                    </span>
                    <span className="text-xs text-fg-subtle font-mono">
                      {t("indexManager.colCount", { count: idx.columns.length })}
                    </span>
                  </div>

                  {/* Drop button — hidden for PRIMARY unless you really want */}
                  {!idx.is_primary && (
                    <button
                      onClick={(e) => {
                        e.stopPropagation();
                        handleDrop(idx);
                      }}
                      title={t("indexManager.dropTitle")}
                      className="opacity-0 group-hover:opacity-100 p-1 rounded text-fg-subtle hover:text-danger hover:bg-hover transition-all"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  )}
                  {idx.is_primary && (
                    <div className="w-6" /> /* spacer */
                  )}
                </div>

                {/* Expanded: column detail */}
                {isExpanded && (
                  <div className="bg-surface border-t border-line px-4 py-3" data-index-manager-details>
                    {idx.comment && (
                      <p className="text-xs text-fg-muted italic mb-3">{idx.comment}</p>
                    )}
                    <table className="w-full text-left text-xs border-collapse">
                      <thead>
                        <tr className="text-[11px] font-mono text-fg-subtle border-b border-line">
                          <th className="pb-1.5 pr-4 w-8">#</th>
                          <th className="pb-1.5 pr-4">{t("indexManager.colHeader")}</th>
                          <th className="pb-1.5 pr-4">{t("indexManager.collationHeader")}</th>
                          <th className="pb-1.5">{t("indexManager.subPartHeader")}</th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-line">
                        {idx.columns.map((col) => (
                          <tr key={col.seq_in_index} className="text-[11px]">
                            <td className="py-1.5 pr-4 text-fg-subtle font-mono">
                              {col.seq_in_index}
                            </td>
                            <td className="py-1.5 pr-4 font-mono font-semibold text-fg">
                              {col.column_name}
                            </td>
                            <td className="py-1.5 pr-4 font-mono text-fg-muted">
                              {col.collation ?? "—"}
                            </td>
                            <td className="py-1.5 font-mono text-fg-muted">
                              {col.sub_part != null ? col.sub_part : "—"}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>

                    {/* Drop link also visible when expanded */}
                    {!idx.is_primary && (
                      <div className="mt-3 pt-3 border-t border-line flex justify-end">
                        <button
                          onClick={() => handleDrop(idx)}
                          className="flex items-center space-x-1 text-xs text-fg-subtle hover:text-danger transition-colors"
                        >
                          <Trash2 className="w-3 h-3" />
                          <span>{t("indexManager.dropIndexBtn")}</span>
                        </button>
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}

      <AddIndexModal
        isOpen={isAddOpen}
        onClose={() => setIsAddOpen(false)}
        database={database}
        table={table}
        columns={columns}
        onIndexAdded={() => {
          fetchIndexes();
          onChanged?.();
        }}
      />

      <ConfirmModal
        isOpen={!!indexToDrop}
        title={t("indexManager.dropConfirmTitle")}
        message={t("indexManager.dropConfirmMsg", {
          target: indexToDrop?.is_primary
            ? t("indexManager.dropConfirmPrimary")
            : t("indexManager.dropConfirmIndex", { name: indexToDrop?.key_name }),
          table,
        })}
        details={t("indexManager.dropConfirmDetails")}
        confirmText={t("indexManager.dropConfirmBtn")}
        variant="danger"
        onConfirm={executeDropIndex}
        onClose={() => setIndexToDrop(null)}
      />
    </div>
  );
};
