import React, { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertCircle,
  Check,
  ChevronDown,
  Database,
  Loader2,
  RefreshCw,
  Search,
} from "lucide-react";
import { dbService } from "../services/tauriDb";
import { errorText } from "../utils/errors";
import { iconBtn, menuItem, menuPanel } from "./ui/styles";

interface PostgresDatabaseSwitcherProps {
  currentDatabase: string;
  connectionKey: string;
  isSwitching: boolean;
  onSwitchDatabase: (dbName: string) => void | Promise<void>;
}

/**
 * Interactive root selector in the sidebar for PostgreSQL connections:
 * displays the currently connected database and lets the user discover and
 * switch to any other accessible database on the same server.
 */
export const PostgresDatabaseSwitcher: React.FC<PostgresDatabaseSwitcherProps> = ({
  currentDatabase,
  connectionKey,
  isSwitching,
  onSwitchDatabase,
}) => {
  const { t } = useTranslation("shell");
  const [isOpen, setIsOpen] = useState(false);
  const [databases, setDatabases] = useState<string[]>([]);
  const [serverCurrentDb, setServerCurrentDb] = useState<string | null>(null);
  const [hasLoaded, setHasLoaded] = useState(false);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const containerRef = useRef<HTMLDivElement>(null);
  const filterInputRef = useRef<HTMLInputElement>(null);

  // Reset cached list whenever the underlying connection or the active database
  // changes; otherwise the label keeps the previous database and selecting it
  // again to switch back would be ignored.
  useEffect(() => {
    setDatabases([]);
    setServerCurrentDb(null);
    setHasLoaded(false);
    setError(null);
    setFilter("");
    setIsOpen(false);
  }, [connectionKey, currentDatabase]);

  const loadDatabases = async () => {
    setIsLoading(true);
    setError(null);
    try {
      const result = await dbService.listPostgresDatabases();
      setDatabases(result.databases);
      setServerCurrentDb(result.current_database);
      setHasLoaded(true);
    } catch (err) {
      setError(errorText(err, t("sidebar.pgSwitchLoadError")));
    } finally {
      setIsLoading(false);
    }
  };

  useEffect(() => {
    if (!isOpen) return;
    if (!hasLoaded && !isLoading) {
      void loadDatabases();
    }
    const handleOutside = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setIsOpen(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setIsOpen(false);
    };
    document.addEventListener("mousedown", handleOutside);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handleOutside);
      document.removeEventListener("keydown", handleKeyDown);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isOpen]);

  useEffect(() => {
    if (isOpen && databases.length > 6) {
      filterInputRef.current?.focus();
    }
  }, [isOpen, databases.length]);

  const activeDb = serverCurrentDb || currentDatabase;

  const filteredDatabases = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return databases;
    return databases.filter((name) => name.toLowerCase().includes(q));
  }, [databases, filter]);

  const handleSelect = (dbName: string) => {
    setIsOpen(false);
    setFilter("");
    if (dbName === activeDb) return;
    void onSwitchDatabase(dbName);
  };

  return (
    <div ref={containerRef} data-pg-database-switcher className="relative mb-1">
      <button
        type="button"
        onClick={() => setIsOpen((prev) => !prev)}
        disabled={isSwitching}
        aria-expanded={isOpen}
        aria-haspopup="listbox"
        title={t("sidebar.pgSwitchTitle", { db: activeDb })}
        className="w-full flex items-center justify-between gap-2 px-2 py-1.5 rounded-md border border-line bg-surface hover:bg-hover text-xs text-fg transition-colors disabled:opacity-60 focus:outline-none focus:border-accent"
      >
        <span className="flex items-center gap-2 min-w-0">
          <Database className="w-3.5 h-3.5 text-accent shrink-0" />
          <span className="font-mono font-semibold truncate">{activeDb}</span>
        </span>
        {isSwitching ? (
          <Loader2 className="w-3.5 h-3.5 animate-spin text-fg-muted shrink-0" />
        ) : (
          <ChevronDown
            className={`w-3.5 h-3.5 text-fg-muted shrink-0 transition-transform ${
              isOpen ? "rotate-180" : ""
            }`}
          />
        )}
      </button>

      {isOpen && (
        <div
          role="listbox"
          aria-label={t("sidebar.pgSwitchAria")}
          className={`${menuPanel} left-0 right-0 min-w-0 p-0 overflow-hidden`}
        >
          <div className="flex items-center justify-between gap-2 px-2.5 py-1.5 border-b border-line">
            <span className="text-[11px] font-medium text-fg-muted truncate">
              {t("sidebar.pgServerDatabases")}
            </span>
            <button
              type="button"
              onClick={() => void loadDatabases()}
              disabled={isLoading}
              title={t("sidebar.pgRefreshDatabases")}
              aria-label={t("sidebar.pgRefreshDatabases")}
              className={`${iconBtn} p-1`}
            >
              <RefreshCw className={`w-3 h-3 ${isLoading ? "animate-spin" : ""}`} />
            </button>
          </div>

          {databases.length > 6 && (
            <div className="p-1.5 border-b border-line">
              <div className="relative">
                <Search className="w-3 h-3 absolute left-2 top-1/2 -translate-y-1/2 text-fg-subtle" />
                <input
                  ref={filterInputRef}
                  type="text"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                  placeholder={t("sidebar.pgFilterPlaceholder")}
                  className="w-full pl-6 pr-2 py-1 text-[11px] rounded border border-line bg-canvas text-fg placeholder:text-fg-subtle font-mono focus:outline-none focus:border-accent"
                />
              </div>
            </div>
          )}

          <div className="max-h-56 overflow-y-auto py-1">
            {isLoading && !hasLoaded ? (
              <div className="flex items-center justify-center gap-2 py-4 text-[11px] text-fg-muted">
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
                <span>{t("sidebar.pgLoadingDatabases")}</span>
              </div>
            ) : error ? (
              <div className="px-2.5 py-2 space-y-1.5">
                <div className="flex items-start gap-1.5 text-[11px] text-danger">
                  <AlertCircle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
                  <span className="break-words">{error}</span>
                </div>
                <button
                  type="button"
                  onClick={() => void loadDatabases()}
                  className="text-[11px] text-accent-text hover:underline"
                >
                  {t("sidebar.pgRetry")}
                </button>
              </div>
            ) : filteredDatabases.length === 0 ? (
              <div className="px-3 py-3 text-center text-[11px] text-fg-subtle">
                {t("sidebar.noMatches")}
              </div>
            ) : (
              filteredDatabases.map((dbName) => {
                const isCurrent = dbName === activeDb;
                return (
                  <button
                    key={dbName}
                    type="button"
                    role="option"
                    aria-selected={isCurrent}
                    onClick={() => handleSelect(dbName)}
                    className={`${menuItem} justify-between font-mono ${
                      isCurrent ? "bg-accent-soft text-accent-text font-medium" : ""
                    }`}
                  >
                    <span className="flex items-center gap-2 min-w-0">
                      <Database className="w-3.5 h-3.5 text-fg-muted shrink-0" />
                      <span className="truncate">{dbName}</span>
                    </span>
                    {isCurrent && <Check className="w-3.5 h-3.5 text-accent shrink-0" />}
                  </button>
                );
              })
            )}
          </div>
        </div>
      )}
    </div>
  );
};
