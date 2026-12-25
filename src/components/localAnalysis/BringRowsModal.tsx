import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { DatabaseZap, Search } from "lucide-react";
import { dbService } from "../../services/tauriDb";
import { useConnectionStore } from "../../stores/connectionStore";
import { useLocalAnalysisStore, type BringTarget } from "../../stores/localAnalysisStore";
import { useSchemaStore } from "../../stores/schemaStore";
import { useUIStore } from "../../stores/uiStore";
import { errorText } from "../../utils/errors";
import { uiLocale } from "../../i18n/format";
import { Modal, Spinner } from "../ui/Modal";
import { fieldLabel, ghostBtn, inputClass, primaryBtn, secondaryBtn, selectClass } from "../ui/styles";

/** Brings a table, or the result of a query, from the open connection. */
export function BringRowsModal({ target }: { target: BringTarget }) {
  const { t } = useTranslation("localAnalysis");
  const { task, progressRows, error, closeBring, importRows, cancel } = useLocalAnalysisStore();
  const isConnected = useConnectionStore((s) => s.connectionStatus.is_connected);
  const { databases, selectedDatabase, tables, loadSchemaObjects } = useSchemaStore();
  const [database, setDatabase] = useState(target.database ?? selectedDatabase ?? databases[0]?.name ?? "");
  const [table, setTable] = useState(target.table ?? "");
  const [search, setSearch] = useState("");
  const [name, setName] = useState(target.name ?? target.table ?? "");
  const [filter, setFilter] = useState("");
  const [columns, setColumns] = useState<{ name: string; type: string }[] | null>(null);
  const [excluded, setExcluded] = useState<Set<string>>(new Set());
  const [columnsError, setColumnsError] = useState<string | null>(null);
  const isQuery = target.query !== undefined;
  const isImporting = task === "import";

  useEffect(() => {
    if (isConnected && !isQuery && database) void loadSchemaObjects(database);
  }, [isConnected, isQuery, database, loadSchemaObjects]);

  useEffect(() => {
    setColumns(null);
    setColumnsError(null);
    setExcluded(new Set());
    if (!isConnected || isQuery || !table) return;
    let active = true;
    dbService
      .getTableColumns(database, table)
      .then((found) => active && setColumns(found.map((c) => ({ name: c.name, type: c.column_type || c.data_type }))))
      .catch((err) => active && setColumnsError(errorText(err)));
    return () => {
      active = false;
    };
  }, [isConnected, isQuery, database, table]);

  const found = useMemo(() => {
    const term = search.trim().toLowerCase();
    return (tables[database] ?? []).filter((candidate) => candidate.name.toLowerCase().includes(term));
  }, [tables, database, search]);

  if (!isConnected) {
    return (
      <Modal
        isOpen
        onClose={closeBring}
        size="sm"
        title={t("bring.title")}
        icon={<DatabaseZap className="w-4 h-4" />}
        footer={
          <>
            <button type="button" className={secondaryBtn} onClick={closeBring}>{t("bring.cancel")}</button>
            <button
              type="button"
              className={primaryBtn}
              onClick={() => {
                closeBring();
                useUIStore.getState().openConnectModal();
              }}
            >
              {t("bring.connect")}
            </button>
          </>
        }
      >
        <p className="text-xs text-fg">{t("bring.notConnected")}</p>
      </Modal>
    );
  }

  const chosen = columns?.filter((column) => !excluded.has(column.name)) ?? [];
  const canBring = !task && (isQuery ? !!name.trim() : !!table && !!name.trim() && !!columns && chosen.length > 0);

  const bring = () =>
    void importRows({
      name: name.trim(),
      database,
      ...(isQuery
        ? { query: target.query }
        : {
            table,
            // All of them: the table is read whole, by its key.
            columns: excluded.size > 0 ? chosen.map((column) => column.name) : [],
            filter: filter.trim() || undefined,
          }),
    });

  const toggle = (column: string) =>
    setExcluded((previous) => {
      const next = new Set(previous);
      if (!next.delete(column)) next.add(column);
      return next;
    });

  return (
    <Modal
      isOpen
      onClose={closeBring}
      closeOnBackdrop={!isImporting}
      closeOnEscape={!isImporting}
      title={isQuery ? t("bring.queryTitle") : t("bring.title")}
      subtitle={table ? `${database ? `${database}.` : ""}${table}` : undefined}
      icon={<DatabaseZap className="w-4 h-4" />}
      footer={
        <>
          {isImporting && (
            <span role="status" className="mr-auto flex items-center gap-2 text-xs text-fg-muted tabular-nums">
              <Spinner className="w-3.5 h-3.5" />
              {t("bring.progress", { rows: progressRows.toLocaleString(uiLocale()) })}
            </span>
          )}
          <button type="button" className={secondaryBtn} onClick={isImporting ? cancel : closeBring}>
            {t("bring.cancel")}
          </button>
          <button type="button" className={primaryBtn} disabled={!canBring} onClick={bring} data-analysis-bring>
            {t("bring.action")}
          </button>
        </>
      }
    >
      <fieldset disabled={isImporting} className="flex flex-col gap-4 min-w-0">
        <p className="text-xs text-fg-muted">{isQuery ? t("bring.queryIntro") : t("bring.intro")}</p>

        {isQuery && (
          <pre className="max-h-40 overflow-auto rounded-md border border-line bg-canvas p-2.5 text-[11px] font-mono text-fg whitespace-pre-wrap">
            {target.query}
          </pre>
        )}

        {!isQuery && !target.table && (
          <div className="grid gap-3 sm:grid-cols-2">
            <label>
              <span className={fieldLabel}>{t("bring.database")}</span>
              <select
                className={selectClass}
                value={database}
                onChange={(event) => {
                  setDatabase(event.target.value);
                  setTable("");
                }}
              >
                {databases.map((candidate) => (
                  <option key={candidate.name} value={candidate.name}>{candidate.name}</option>
                ))}
              </select>
            </label>
            <label>
              <span className={fieldLabel}>{t("bring.searchTable")}</span>
              <span className="relative block">
                <Search className="absolute left-2 top-2 w-3.5 h-3.5 text-fg-subtle" aria-hidden />
                <input className={`${inputClass} pl-7`} value={search} onChange={(event) => setSearch(event.target.value)} />
              </span>
            </label>
            <div role="listbox" aria-label={t("bring.table")} className="sm:col-span-2 h-36 overflow-y-auto rounded-md border border-line">
              {found.map((candidate) => (
                <button
                  key={candidate.name}
                  type="button"
                  role="option"
                  aria-selected={candidate.name === table}
                  onClick={() => {
                    setTable(candidate.name);
                    setName(candidate.name);
                  }}
                  className={`block w-full px-2.5 py-1 text-left text-xs font-mono ${
                    candidate.name === table ? "bg-accent-soft text-accent-text" : "text-fg hover:bg-hover"
                  }`}
                >
                  {candidate.name}
                </button>
              ))}
              {found.length === 0 && <p className="p-3 text-xs text-fg-muted">{t("bring.noTables")}</p>}
            </div>
          </div>
        )}

        {(isQuery || table) && (
          <label>
            <span className={fieldLabel}>{t("bring.name")}</span>
            <input className={`${inputClass} font-mono`} value={name} onChange={(event) => setName(event.target.value)} />
          </label>
        )}

        {!isQuery && table && (
          <>
            <div>
              <div className="flex items-center justify-between">
                <span className={fieldLabel}>
                  {t("bring.columns", { chosen: chosen.length, total: columns?.length ?? 0 })}
                </span>
                <span className="flex">
                  <button type="button" className={ghostBtn} onClick={() => setExcluded(new Set())}>{t("bring.all")}</button>
                  <button
                    type="button"
                    className={ghostBtn}
                    onClick={() => setExcluded(new Set(columns?.map((column) => column.name)))}
                  >
                    {t("bring.none")}
                  </button>
                </span>
              </div>
              {columnsError ? (
                <p role="alert" className="text-xs text-danger">{columnsError}</p>
              ) : !columns ? (
                <Spinner className="w-4 h-4" />
              ) : (
                <div className="grid max-h-44 gap-x-4 overflow-y-auto rounded-md border border-line px-2.5 py-1.5 sm:grid-cols-2">
                  {columns.map((column) => (
                    <label key={column.name} className="flex items-center gap-2 py-0.5 text-xs text-fg min-w-0">
                      <input type="checkbox" checked={!excluded.has(column.name)} onChange={() => toggle(column.name)} />
                      <span className="truncate font-mono">{column.name}</span>
                      <span className="ml-auto max-w-[45%] shrink-0 truncate text-[11px] text-fg-subtle">{column.type}</span>
                    </label>
                  ))}
                </div>
              )}
            </div>
            <label>
              <span className={fieldLabel}>{t("bring.filter")}</span>
              <input
                className={`${inputClass} font-mono`}
                value={filter}
                placeholder={t("bring.filterPlaceholder")}
                onChange={(event) => setFilter(event.target.value)}
              />
              <span className="mt-1 block text-[11px] text-fg-muted">{t("bring.filterHint")}</span>
            </label>
          </>
        )}

        {error && <p role="alert" className="text-xs text-danger break-words">{error}</p>}
      </fieldset>
    </Modal>
  );
}
