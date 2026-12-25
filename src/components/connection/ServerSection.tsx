import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertCircle,
  Check,
  ChevronDown,
  Database,
  Eye,
  EyeOff,
  Loader2,
  RefreshCw,
  ShieldCheck,
} from "lucide-react";
import { menuItem, menuPanel, secondaryBtn } from "../ui/styles";
import { monoInput, labelCls, sectionTitle } from "./formConstants";
import type { ConnectionForm } from "./useConnectionForm";

/** Servidor, usuario, contraseña y base de datos. */
export function ServerSection({
  isEditingExisting,
  host,
  setHost,
  port,
  setPort,
  user,
  setUser,
  password,
  setPassword,
  database,
  setDatabase,
  role,
  setRole,
  legacyCharset,
  setLegacyCharset,
  showPassword,
  setShowPassword,
  hasSavedPassword,
  workspaceActive,
  isFileEngine,
  transport,
  engine,
  pgDatabases,
  isLoadingPgDatabases,
  pgDatabasesError,
  handleFetchPgDatabases,
}: Pick<
  ConnectionForm,
  | "isEditingExisting"
  | "host"
  | "setHost"
  | "port"
  | "setPort"
  | "user"
  | "setUser"
  | "password"
  | "setPassword"
  | "database"
  | "setDatabase"
  | "role"
  | "setRole"
  | "legacyCharset"
  | "setLegacyCharset"
  | "showPassword"
  | "setShowPassword"
  | "hasSavedPassword"
  | "workspaceActive"
  | "isFileEngine"
  | "transport"
  | "engine"
  | "pgDatabases"
  | "isLoadingPgDatabases"
  | "pgDatabasesError"
  | "handleFetchPgDatabases"
>) {
  // PostgreSQL connects to one database; its schemas are listed in the tree.
  const isPostgres = engine === "postgres";
  // Oracle connects to one service; its schemas are listed in the tree.
  const isOracle = engine === "oracle";
  // Firebird connects to one database file path or alias (D2).
  const isFirebird = engine === "firebird";
  const { t } = useTranslation("connection");
  const [isPgListOpen, setIsPgListOpen] = useState(false);
  const pgPickerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!isPgListOpen) return;
    const handleOutside = (e: MouseEvent) => {
      if (pgPickerRef.current && !pgPickerRef.current.contains(e.target as Node)) {
        setIsPgListOpen(false);
      }
    };
    document.addEventListener("mousedown", handleOutside);
    return () => {
      document.removeEventListener("mousedown", handleOutside);
    };
  }, [isPgListOpen]);

  useEffect(() => {
    if (pgDatabases.length === 0) setIsPgListOpen(false);
  }, [pgDatabases.length]);

  const handleBrowsePgDatabases = async () => {
    const dbs = await handleFetchPgDatabases();
    if (dbs && dbs.length > 0) {
      setIsPgListOpen(true);
    }
  };

  const activePgDb = database.trim() || "postgres";

  return (
    <>
    {!isFileEngine && (
    <section className="space-y-3">
      <div className={sectionTitle}>
        {transport === "http" ? t("server.titleHttp") : t("server.title")}
      </div>
      <div className="grid grid-cols-3 gap-3">
        <div className="col-span-2 space-y-1">
          <label className={labelCls}>{t("server.host")}</label>
          <input
            type="text"
            required
            value={host}
            onChange={(e) => setHost(e.target.value)}
            placeholder="127.0.0.1"
            className={monoInput}
          />
        </div>
        <div className="space-y-1">
          <label className={labelCls}>{t("server.port")}</label>
          <input
            type="number"
            required
            value={port}
            onChange={(e) => setPort(parseInt(e.target.value, 10) || 3306)}
            className={monoInput}
          />
        </div>
      </div>

      <div className="grid grid-cols-2 gap-3">
        <div className="space-y-1">
          <label className={labelCls}>{t("server.user")}</label>
          <input
            type="text"
            required
            value={user}
            onChange={(e) => setUser(e.target.value)}
            placeholder="root"
            className={monoInput}
          />
        </div>
        <div className="space-y-1">
          <label className={`${labelCls} flex items-center justify-between gap-2`}>
            <span className="flex items-center gap-1.5 min-w-0">
              <span>{t("server.password")}</span>
              {hasSavedPassword && !password && (
                <span className="flex items-center gap-0.5 text-[11px] font-normal" title={t("server.savedTooltip")}>
                  <ShieldCheck className="w-3 h-3 text-success" /> {t("server.savedBadge")}
                </span>
              )}
              {!hasSavedPassword && !password && isEditingExisting && (
                <span
                  className="flex items-center gap-0.5 text-[11px] font-normal truncate"
                  title={
                    workspaceActive
                      ? t("server.pendingWorkspaceTooltip")
                      : t("server.unsavedTooltip")
                  }
                >
                  <AlertCircle className="w-3 h-3 text-warning shrink-0" />{" "}
                  {workspaceActive ? t("server.pendingWorkspace") : t("server.unsaved")}
                </span>
              )}
            </span>
            <button
              type="button"
              onClick={() => setShowPassword(!showPassword)}
              className="text-fg-muted hover:text-fg"
              title={showPassword ? t("server.hide") : t("server.show")}
            >
              {showPassword ? <EyeOff className="w-3 h-3" /> : <Eye className="w-3 h-3" />}
            </button>
          </label>
          <input
            type={showPassword ? "text" : "password"}
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            placeholder={hasSavedPassword ? t("server.passwordUnchangedPlaceholder") : "••••••••"}
            className={monoInput}
          />
        </div>
      </div>

      <div className="space-y-1">
        <label className={labelCls}>
          {isPostgres
            ? t("server.postgresDatabase")
            : isOracle
              ? t("server.oracleService")
              : isFirebird
                ? t("server.firebirdDatabase")
                : t("server.initialDatabase")}{" "}
          {!isFirebird && <span className="font-normal">{t("server.optional")}</span>}
        </label>
        {isPostgres ? (
          <div
            ref={pgPickerRef}
            className="space-y-1.5"
            onKeyDown={(e) => {
              // Escape closes the list, not the whole form.
              if (e.key !== "Escape" || !isPgListOpen) return;
              e.stopPropagation();
              setIsPgListOpen(false);
            }}
          >
            <div className="flex items-center gap-2">
              <div className="relative flex-1 min-w-0">
                <input
                  type="text"
                  value={database}
                  onChange={(e) => setDatabase(e.target.value)}
                  placeholder="postgres"
                  className={`${monoInput} ${pgDatabases.length > 0 ? "pr-7" : ""}`}
                />
                {pgDatabases.length > 0 && (
                  <button
                    type="button"
                    onClick={() => setIsPgListOpen((prev) => !prev)}
                    aria-label={t("server.toggleDatabaseList")}
                    title={t("server.toggleDatabaseList")}
                    className="absolute right-1.5 top-1/2 -translate-y-1/2 p-1 rounded text-fg-muted hover:text-fg hover:bg-hover transition-colors"
                  >
                    <ChevronDown
                      className={`w-3.5 h-3.5 transition-transform ${isPgListOpen ? "rotate-180" : ""}`}
                    />
                  </button>
                )}
                {isPgListOpen && pgDatabases.length > 0 && (
                  <div
                    role="listbox"
                    aria-label={t("server.availableDatabasesAria")}
                    className={`${menuPanel} left-0 right-0 max-h-48 overflow-y-auto`}
                  >
                    {pgDatabases.map((dbName) => {
                      const isSelected = activePgDb === dbName;
                      return (
                        <button
                          key={dbName}
                          type="button"
                          role="option"
                          aria-selected={isSelected}
                          onClick={() => {
                            setDatabase(dbName);
                            setIsPgListOpen(false);
                          }}
                          className={`${menuItem} justify-between font-mono ${
                            isSelected ? "bg-accent-soft text-accent-text font-medium" : ""
                          }`}
                        >
                          <span className="flex items-center gap-2 min-w-0">
                            <Database className="w-3.5 h-3.5 text-fg-muted shrink-0" />
                            <span className="truncate">{dbName}</span>
                          </span>
                          {isSelected && <Check className="w-3.5 h-3.5 text-accent shrink-0" />}
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>
              <button
                type="button"
                onClick={handleBrowsePgDatabases}
                disabled={isLoadingPgDatabases || !host.trim()}
                title={t("server.listDatabasesTooltip")}
                className={`${secondaryBtn} shrink-0`}
              >
                {isLoadingPgDatabases ? (
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                ) : pgDatabases.length > 0 ? (
                  <RefreshCw className="w-3.5 h-3.5 text-fg-muted" />
                ) : (
                  <Database className="w-3.5 h-3.5 text-fg-muted" />
                )}
                <span>
                  {pgDatabases.length > 0
                    ? t("server.refreshDatabases")
                    : t("server.listDatabases")}
                </span>
              </button>
            </div>
            {pgDatabasesError && (
              <div className="flex items-start gap-1.5 text-[11px] text-danger">
                <AlertCircle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
                <span className="break-words">{pgDatabasesError}</span>
              </div>
            )}
            {!pgDatabasesError && pgDatabases.length > 0 && !isPgListOpen && (
              <p className="text-[11px] text-fg-muted">
                {t("server.databasesFound", { count: pgDatabases.length })}
              </p>
            )}
          </div>
        ) : (
          <input
            type="text"
            required={isFirebird}
            value={database}
            onChange={(e) => setDatabase(e.target.value)}
            placeholder={
              isOracle
                ? "FREEPDB1"
                : isFirebird
                  ? t("server.firebirdDatabasePlaceholder")
                  : t("server.initialDatabasePlaceholder")
            }
            className={monoInput}
          />
        )}
      </div>

      {isFirebird && (
        <div className="grid grid-cols-2 gap-3">
          <div className="space-y-1">
            <label className={labelCls}>
              {t("server.firebirdRole")}{" "}
              <span className="font-normal">{t("server.optional")}</span>
            </label>
            <input
              type="text"
              value={role}
              onChange={(e) => setRole(e.target.value)}
              placeholder="RDB$ADMIN"
              className={monoInput}
            />
          </div>
          <div className="space-y-1">
            <label className={labelCls}>{t("server.firebirdLegacyCharset")}</label>
            <select
              value={legacyCharset}
              onChange={(e) => setLegacyCharset(e.target.value)}
              className={monoInput}
            >
              <option value="WIN1252">WIN1252 (Latin-1 / Windows)</option>
              <option value="ISO8859_1">ISO8859_1 (Latin-1)</option>
              <option value="WIN1250">WIN1250 (Central Europe)</option>
              <option value="WIN1251">WIN1251 (Cyrillic)</option>
              <option value="ISO8859_15">ISO8859_15 (Latin-9)</option>
              <option value="UTF8">UTF8</option>
            </select>
          </div>
        </div>
      )}
    </section>
    )}
    </>
  );
}
