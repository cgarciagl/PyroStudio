import React, { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Search, Table2, X } from "lucide-react";
import { ghostBtn, inputClass } from "../ui/styles";

interface CopilotTablePickerProps {
  tables: string[];
  selected: string[];
  onChange: (next: string[]) => void;
}

export const CopilotTablePicker: React.FC<CopilotTablePickerProps> = ({
  tables,
  selected,
  onChange,
}) => {
  const { t } = useTranslation("ai");
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const containerRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    inputRef.current?.focus();
    const handleOutside = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", handleOutside);
    return () => window.removeEventListener("mousedown", handleOutside);
  }, [open]);

  const filtered = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return tables;
    return tables.filter((name) => name.toLowerCase().includes(q));
  }, [tables, filter]);

  const toggle = (name: string) => {
    if (selected.includes(name)) {
      onChange(selected.filter((item) => item !== name));
    } else {
      onChange([...selected, name]);
    }
  };

  if (tables.length === 0) return null;

  return (
    <div ref={containerRef} className="relative">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        title={t("copilot.composer.focusTablesTitle")}
        className={`${ghostBtn} py-1 px-2 text-[11px] ${
          selected.length > 0 || open ? "text-fg bg-hover" : "text-fg-muted"
        }`}
      >
        <Table2 className="w-3 h-3" />
        <span>
          {selected.length > 0
            ? t("copilot.composer.focusTablesCount", { count: selected.length })
            : t("copilot.composer.focusTables")}
        </span>
      </button>

      {open && (
        <div
          className="absolute left-0 bottom-full mb-1.5 z-30 w-64 rounded-lg border border-line bg-surface shadow-pop p-2 space-y-1.5"
          data-copilot-table-picker
        >
          <div className="relative">
            <Search className="w-3 h-3 text-fg-subtle absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              ref={inputRef}
              type="search"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder={t("copilot.composer.filterTablesPlaceholder")}
              className={`${inputClass} pl-6 pr-6 py-1 text-xs [&::-webkit-search-cancel-button]:hidden`}
            />
            {filter && (
              <button
                type="button"
                onClick={() => setFilter("")}
                className="absolute right-1.5 top-1/2 -translate-y-1/2 text-fg-subtle hover:text-fg"
                aria-label={t("copilot.hub.clearSearchAria")}
              >
                <X className="w-3 h-3" />
              </button>
            )}
          </div>

          <div className="max-h-48 overflow-y-auto space-y-0.5">
            {filtered.length === 0 ? (
              <p className="py-3 text-center text-[11px] text-fg-muted">
                {t("copilot.composer.noTablesMatch")}
              </p>
            ) : (
              filtered.map((name) => {
                const isSelected = selected.includes(name);
                return (
                  <button
                    key={name}
                    type="button"
                    onClick={() => toggle(name)}
                    className={`w-full flex items-center gap-2 px-2 py-1 rounded text-left text-xs font-mono transition-colors ${
                      isSelected ? "bg-hover text-fg" : "text-fg-muted hover:bg-hover hover:text-fg"
                    }`}
                  >
                    <span
                      className={`w-3.5 h-3.5 rounded border flex items-center justify-center shrink-0 ${
                        isSelected ? "border-accent bg-accent-solid text-accent-fg" : "border-line-strong"
                      }`}
                    >
                      {isSelected && <Check className="w-2.5 h-2.5" />}
                    </span>
                    <span className="truncate">{name}</span>
                  </button>
                );
              })
            )}
          </div>

          {selected.length > 0 && (
            <div className="pt-1 border-t border-line flex justify-end">
              <button
                type="button"
                onClick={() => onChange([])}
                className="text-[11px] text-fg-muted hover:text-fg transition-colors"
              >
                {t("copilot.composer.clearFocusedTables")}
              </button>
            </div>
          )}
        </div>
      )}
    </div>
  );
};
