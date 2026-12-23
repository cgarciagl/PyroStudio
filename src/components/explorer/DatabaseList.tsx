import { useState, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import { Check, Search } from "lucide-react";
import { inputClass, sectionLabel } from "../ui/styles";
import { ObjectIcon } from "../objectIcons";
import { splitSystemDatabases } from "../../utils/systemDatabases";
import { uiLocale } from "../../i18n/format";
import type { DatabaseSchema, DbEngine } from "../../types/database";

/** With fewer databases than this, reading the list is faster than filtering it. */
const FILTER_FROM = 7;

interface DatabaseListProps {
  databases: DatabaseSchema[];
  selected: string | null;
  engine: DbEngine | null;
  onPick: (name: string) => void;
  onMenu: (e: MouseEvent, name: string) => void;
}

/** Databases (or schemas) of the connection: the user's first, the server's own at the end. */
export function DatabaseList({ databases, selected, engine, onPick, onMenu }: DatabaseListProps) {
  const { t } = useTranslation("shell");
  const [filter, setFilter] = useState("");
  const term = filter.trim().toLowerCase();
  const { user, system } = splitSystemDatabases(
    term ? databases.filter((db) => db.name.toLowerCase().includes(term)) : databases,
    engine,
  );

  const renderDatabase = (db: DatabaseSchema) => (
    <button
      key={db.name}
      type="button"
      data-database-option={db.name}
      aria-current={db.name === selected || undefined}
      onClick={() => onPick(db.name)}
      onContextMenu={(e) => onMenu(e, db.name)}
      className={`w-full flex items-center gap-2 px-2.5 py-1.5 text-left text-xs hover:bg-hover focus-visible:bg-hover focus:outline-none ${
        db.name === selected ? "text-fg font-medium" : "text-fg-muted hover:text-fg"
      }`}
    >
      <ObjectIcon kind="database" />
      <span className="flex-1 min-w-0 truncate font-mono">{db.name}</span>
      {db.name === selected && <Check className="w-3.5 h-3.5 text-accent shrink-0" />}
      <span className="text-[11px] text-fg-subtle tabular-nums" title={t("sidebar.tablesCount", { count: db.tables_count })}>
        {db.tables_count.toLocaleString(uiLocale())}
      </span>
    </button>
  );

  return (
    <div className="flex flex-col min-h-0">
      {databases.length >= FILTER_FROM && (
        <div className="relative p-1.5 border-b border-line">
          <Search className="w-3.5 h-3.5 absolute left-3.5 top-1/2 -translate-y-1/2 text-fg-subtle pointer-events-none" />
          <input
            autoFocus
            type="text"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && term && (user[0] ?? system[0])) onPick((user[0] ?? system[0]).name);
            }}
            placeholder={t("sidebar.pgFilterPlaceholder")}
            aria-label={t("sidebar.pgFilterPlaceholder")}
            className={`${inputClass} pl-7`}
          />
        </div>
      )}
      <div className="min-h-0 overflow-y-auto py-1">
        {user.map(renderDatabase)}
        {system.length > 0 && <div className={`${sectionLabel} px-2.5 pt-2 pb-1`}>{t("sidebar.systemDatabases")}</div>}
        {system.map(renderDatabase)}
        {user.length + system.length === 0 && (
          <p className="px-2.5 py-3 text-[11px] text-fg-muted">{t("sidebar.noMatches")}</p>
        )}
      </div>
    </div>
  );
}
