import React, { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  CornerDownLeft,
  History,
  Pin,
  Search,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import {
  filterPromptHistory,
  formatRelativeTime,
  type PromptHistoryEntry,
} from "../copilotHistory";
import { ghostBtn, iconBtn, inputClass, menuIcon, menuItem } from "../ui/styles";

interface CopilotHistoryPanelProps {
  entries: PromptHistoryEntry[];
  database: string;
  onRestore: (entry: PromptHistoryEntry) => void;
  onReusePrompt: (prompt: string) => void;
  onTogglePin: (id: string) => void;
  onRemove: (id: string) => void;
  onClearUnpinned: () => void;
}

export const CopilotHistoryPanel: React.FC<CopilotHistoryPanelProps> = ({
  entries,
  database,
  onRestore,
  onReusePrompt,
  onTogglePin,
  onRemove,
  onClearUnpinned,
}) => {
  const { t, i18n } = useTranslation("ai");
  const [searchQuery, setSearchQuery] = useState("");
  const [includeOtherDatabases, setIncludeOtherDatabases] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const searchRef = useRef<HTMLInputElement>(null);

  const visibleEntries = useMemo(
    () => filterPromptHistory(entries, { database, includeOtherDatabases, query: searchQuery }),
    [entries, database, includeOtherDatabases, searchQuery],
  );

  const otherDbCount = useMemo(
    () => (database ? entries.filter((e) => e.database !== database).length : 0),
    [entries, database],
  );

  const hasUnpinned = useMemo(() => entries.some((e) => !e.pinned), [entries]);

  useEffect(() => {
    setActiveIndex(0);
  }, [searchQuery, includeOtherDatabases, visibleEntries.length]);

  useEffect(() => {
    searchRef.current?.focus();
  }, []);

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (visibleEntries.length === 0) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActiveIndex((idx) => (idx + 1) % visibleEntries.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActiveIndex((idx) => (idx - 1 + visibleEntries.length) % visibleEntries.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const target = visibleEntries[activeIndex];
      if (target) onRestore(target);
    }
  };

  return (
    <div
      className="rounded-lg border border-line bg-raised p-2 space-y-2"
      data-copilot-history
      onKeyDown={handleKeyDown}
    >
      {/* Search + optional cross-DB toggle */}
      <div className="flex flex-wrap items-center gap-2">
        <div className="relative flex-1 min-w-[140px]">
          <Search className="w-3.5 h-3.5 text-fg-subtle absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            ref={searchRef}
            type="search"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder={
              database && !includeOtherDatabases
                ? t("copilot.hub.searchHistoryInDbPlaceholder", { db: database })
                : t("copilot.hub.searchHistoryPlaceholder")
            }
            aria-label={t("copilot.hub.searchHistoryPlaceholder")}
            className={`${inputClass} pl-7 pr-6 py-1 text-xs [&::-webkit-search-cancel-button]:hidden`}
          />
          {searchQuery && (
            <button
              type="button"
              onClick={() => setSearchQuery("")}
              className="absolute right-1.5 top-1/2 -translate-y-1/2 p-0.5 text-fg-subtle hover:text-fg"
              aria-label={t("copilot.hub.clearSearchAria")}
            >
              <X className="w-3 h-3" />
            </button>
          )}
        </div>

        {otherDbCount > 0 && (
          <label className="flex items-center gap-1.5 text-[11px] text-fg-muted hover:text-fg cursor-pointer select-none shrink-0">
            <input
              type="checkbox"
              checked={includeOtherDatabases}
              onChange={(e) => setIncludeOtherDatabases(e.target.checked)}
              className="h-3.5 w-3.5 accent-[var(--color-accent)] cursor-pointer"
            />
            <span>{t("copilot.hub.includeOtherDbs")}</span>
          </label>
        )}
      </div>

      {/* Results list */}
      {visibleEntries.length === 0 ? (
        <div className="py-4 px-2 text-center space-y-1.5">
          <p className="text-xs text-fg-muted">
            {searchQuery
              ? t("copilot.hub.noHistoryMatches")
              : database && !includeOtherDatabases
                ? t("copilot.hub.noHistoryForDb", { db: database })
                : t("copilot.hub.noHistoryMatches")}
          </p>
          {!includeOtherDatabases && otherDbCount > 0 && (
            <button
              type="button"
              onClick={() => setIncludeOtherDatabases(true)}
              className={`${ghostBtn} mx-auto`}
            >
              {t("copilot.hub.searchOtherDbsAction", { count: otherDbCount })}
            </button>
          )}
        </div>
      ) : (
        <div className="space-y-0.5 max-h-60 overflow-y-auto" role="listbox" aria-label={t("copilot.hub.recent")}>
          {visibleEntries.map((entry, idx) => {
            const hasAnswer = Boolean(entry.result);
            const isHighlighted = idx === activeIndex;
            const relTime = formatRelativeTime(entry.timestamp, i18n.language);
            const metaParts: string[] = [];
            if (includeOtherDatabases && entry.database && entry.database !== database) {
              metaParts.push(entry.database);
            }
            if (hasAnswer) metaParts.push(t("copilot.hub.savedAnswer"));
            if (relTime) metaParts.push(relTime);

            return (
              <div
                key={entry.id}
                role="option"
                aria-selected={isHighlighted}
                onMouseEnter={() => setActiveIndex(idx)}
                className={`group flex items-center gap-1 rounded-md transition-colors ${
                  isHighlighted ? "bg-hover" : "hover:bg-hover"
                }`}
              >
                <button
                  type="button"
                  onClick={() => onRestore(entry)}
                  className={`${menuItem} rounded-md flex-1 min-w-0 hover:bg-transparent`}
                  title={hasAnswer ? t("copilot.hub.restoreAnswerTitle") : entry.request}
                >
                  {entry.pinned ? (
                    <Pin className={`${menuIcon} text-accent-text`} />
                  ) : hasAnswer ? (
                    <Sparkles className={`${menuIcon} text-accent-text`} />
                  ) : (
                    <History className={menuIcon} />
                  )}
                  <span className="min-w-0 flex-1 text-left">
                    <span className="block truncate text-xs text-fg">{entry.request}</span>
                    {metaParts.length > 0 && (
                      <span className="block truncate text-[11px] text-fg-subtle">
                        {metaParts.join(" · ")}
                      </span>
                    )}
                  </span>
                </button>
                <button
                  type="button"
                  onClick={() => onTogglePin(entry.id)}
                  title={entry.pinned ? t("copilot.hub.unpinTitle") : t("copilot.hub.pinTitle")}
                  aria-label={entry.pinned ? t("copilot.hub.unpinTitle") : t("copilot.hub.pinTitle")}
                  className={`${iconBtn} shrink-0 ${
                    entry.pinned
                      ? "text-accent-text opacity-100"
                      : "opacity-0 group-hover:opacity-100 focus:opacity-100"
                  }`}
                >
                  <Pin className="w-3 h-3" />
                </button>
                {hasAnswer && (
                  <button
                    type="button"
                    onClick={() => onReusePrompt(entry.request)}
                    title={t("copilot.hub.reusePromptTitle")}
                    aria-label={t("copilot.hub.reusePromptTitle")}
                    className={`${iconBtn} opacity-0 group-hover:opacity-100 focus:opacity-100 shrink-0`}
                  >
                    <CornerDownLeft className="w-3 h-3" />
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => onRemove(entry.id)}
                  title={t("copilot.hub.removeRecentTitle")}
                  aria-label={t("copilot.hub.removeRecentTitle")}
                  className={`${iconBtn} opacity-0 group-hover:opacity-100 focus:opacity-100 shrink-0 mr-1`}
                >
                  <X className="w-3 h-3" />
                </button>
              </div>
            );
          })}
        </div>
      )}

      {/* Footer actions */}
      {hasUnpinned && (
        <div className="pt-1 border-t border-line flex items-center justify-between gap-2">
          <span className="text-[11px] text-fg-subtle">{t("copilot.hub.historyNavHint")}</span>
          <button type="button" onClick={onClearUnpinned} className={ghostBtn}>
            <Trash2 className="w-3.5 h-3.5" />
            <span>{t("copilot.hub.clearRecent")}</span>
          </button>
        </div>
      )}
    </div>
  );
};
