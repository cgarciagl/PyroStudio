import { useCallback, useRef, useState, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, FileText, Layers, MoreHorizontal } from "lucide-react";
import { iconBtn } from "../ui/styles";
import { ObjectIcon } from "../objectIcons";
import { fileName } from "../connectionTransport";
import { DatabaseList } from "./DatabaseList";
import { useDismiss } from "./useDismiss";
import type { DatabaseSchema, DbEngine } from "../../types/database";
import { managesSchemas } from "../../utils/databaseDdl";

interface DatabasePickerProps {
  databases: DatabaseSchema[];
  selected: string | null;
  engine: DbEngine | null;
  /** SQLite: the open file, which says more than its "main" schema. */
  filePath?: string;
  onSelect: (name: string) => void;
  onMenu: (e: MouseEvent, name: string) => void;
}

/** Active database (a schema on PostgreSQL, Oracle and SQL Server) and the way to change it. */
export function DatabasePicker({ databases, selected, engine, filePath, onSelect, onMenu }: DatabasePickerProps) {
  const { t } = useTranslation("shell");
  const [isOpen, setIsOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const close = useCallback(() => setIsOpen(false), []);
  useDismiss(ref, isOpen, close);

  const isFile = !!filePath && databases.length <= 1;
  const usesSchemas = managesSchemas(engine) || engine === "sqlserver";
  const placeholder = t(usesSchemas ? "sidebar.chooseSchema" : "sidebar.chooseDatabase");

  return (
    <div ref={ref} data-database-picker className="relative flex items-center gap-0.5">
      <button
        type="button"
        disabled={isFile || databases.length === 0}
        onClick={() => setIsOpen((open) => !open)}
        onContextMenu={(e) => selected && onMenu(e, selected)}
        aria-expanded={isOpen}
        title={filePath ?? placeholder}
        className="flex-1 min-w-0 flex items-center gap-2 px-2 py-1.5 rounded-md border border-line bg-surface text-xs text-fg hover:bg-hover disabled:hover:bg-surface focus:outline-none focus-visible:border-accent"
      >
        {isFile ? (
          <FileText className="w-3.5 h-3.5 text-fg-muted shrink-0" />
        ) : usesSchemas ? (
          <Layers className="w-3.5 h-3.5 text-fg-muted shrink-0" />
        ) : (
          <ObjectIcon kind="database" />
        )}
        <span className={`flex-1 min-w-0 truncate text-left font-mono ${selected ? "font-medium" : "text-fg-muted"}`}>
          {isFile ? fileName(filePath) : (selected ?? placeholder)}
        </span>
        {!isFile && <ChevronDown className="w-3.5 h-3.5 text-fg-muted shrink-0" />}
      </button>
      {selected && (
        <button
          type="button"
          onClick={(e) => onMenu(e, selected)}
          title={t("sidebar.databaseActions")}
          aria-label={t("sidebar.databaseActions")}
          className={iconBtn}
        >
          <MoreHorizontal className="w-3.5 h-3.5" />
        </button>
      )}
      {isOpen && (
        <div className="absolute left-0 right-0 top-full mt-1 z-40 max-h-[min(380px,60vh)] flex flex-col rounded-lg border border-line bg-raised shadow-pop overflow-hidden">
          <DatabaseList
            databases={databases}
            selected={selected}
            engine={engine}
            onPick={(name) => {
              close();
              onSelect(name);
            }}
            onMenu={(e, name) => {
              close();
              onMenu(e, name);
            }}
          />
        </div>
      )}
    </div>
  );
}
