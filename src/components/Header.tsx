import React, { useState, useRef, useEffect } from "react";
import { useTranslation } from "react-i18next";
import {
  Database,
  Unplug,
  RefreshCw,
  Terminal,
  Activity,
  ChevronDown,
  Search,
  Settings,
  PanelLeft,
  Sun,
  Moon,
  AlertCircle,
  Star,
  History,
} from "lucide-react";
import { connectionEngine, type ConnectionStatus, type EnvironmentTag } from "../types/database";
import { useAiStore } from "../stores/aiStore";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { fileName } from "./connectionTransport";
import { balanceToolColumns, groupDbTools, type DbTool } from "./dbTools";
import { useUIStore } from "../stores/uiStore";
import { usePreferenceStore } from "../stores/preferenceStore";
import { useEnvVariablesStore } from "../stores/envVariablesStore";
import {
  dangerGhostBtn,
  ghostBtn,
  iconBtn,
  menuIcon,
  primaryBtn,
  sectionLabel,
} from "./ui/styles";

interface HeaderProps {
  connectionStatus: ConnectionStatus;
  onOpenConnectModal: () => void;
  onDisconnect: () => void;
  onRefresh: () => void;
  onToggleSidebar?: () => void;
  isSidebarCollapsed?: boolean;
  onNewQuery?: () => void;
  onOpenSmartSearch?: () => void;
  /** Database-scoped tools; shown only while connected with a database selected. */
  dbTools?: DbTool[];
  activeDatabase?: string | null;
  isRefreshing: boolean;
}

const ENV_DOTS: Record<EnvironmentTag, string> = {
  local: "bg-emerald-500",
  development: "bg-sky-500",
  staging: "bg-amber-500",
  production: "bg-rose-500",
};

export const Header: React.FC<HeaderProps> = ({
  connectionStatus,
  onOpenConnectModal,
  onDisconnect,
  onRefresh,
  onToggleSidebar,
  isSidebarCollapsed,
  onNewQuery,
  onOpenSmartSearch,
  dbTools = [],
  activeDatabase,
  isRefreshing,
}) => {
  const { t } = useTranslation("shell");
  const { openSmartSearch } = useAiStore();
  const capabilities = useCapabilitiesStore((state) => state.capabilities);
  const { openSettingsModal, openAboutModal } = useUIStore();
  const { theme, toggleTheme } = usePreferenceStore();
  const [isToolsOpen, setIsToolsOpen] = useState(false);
  const toolsMenuRef = useRef<HTMLDivElement>(null);

  const isProd = connectionStatus.config?.environment === "production";
  const serverVersion =
    capabilities?.version.normalized_display ?? connectionStatus.server_info?.version ?? "";
  /** Where the session points: the database file, or host and port. */
  const sessionEndpoint = connectionStatus.config?.file_path
    ? fileName(connectionStatus.config.file_path)
    : `${connectionStatus.config?.host}:${connectionStatus.config?.port}`;
  const envTag = (connectionStatus.config?.environment || "local") as EnvironmentTag;
  const envBadge = { dot: ENV_DOTS[envTag], label: t(`header.env.${envTag}`) };

  // Only risky environments get a persistent top stripe.
  const envTopBorder = connectionStatus.is_connected
    ? envTag === "production"
      ? "border-t-2 border-t-rose-600"
      : envTag === "staging"
      ? "border-t-2 border-t-amber-500"
      : ""
    : "";

  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (toolsMenuRef.current && !toolsMenuRef.current.contains(e.target as Node)) {
        setIsToolsOpen(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setIsToolsOpen(false);
      }
    };
    document.addEventListener("mousedown", handleClickOutside);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handleClickOutside);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, []);

  const toolGroups =
    connectionStatus.is_connected && activeDatabase ? groupDbTools(dbTools) : [];
  const totalTools = toolGroups.reduce((sum, group) => sum + group.length, 0);
  const useTwoColumns = toolGroups.length > 1 && totalTools > 6;
  const toolColumns = useTwoColumns ? balanceToolColumns(toolGroups) : [toolGroups];
  const agentTool =
    connectionStatus.is_connected && activeDatabase
      ? dbTools.find((tool) => tool.id === "agent")
      : undefined;

  const themeToggle = (
    <button
      onClick={toggleTheme}
      title={theme === "light" ? t("header.switchToDark") : t("header.switchToLight")}
      className={iconBtn}
    >
      {theme === "light" ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
    </button>
  );
  const environments = useEnvVariablesStore((s) => s.environments);
  const activeEnv = useEnvVariablesStore((s) => s.active);
  const envNames = Object.keys(environments);
  const envSelector =
    envNames.length > 0 ? (
      <select
        value={activeEnv ?? ""}
        onChange={(e) => useEnvVariablesStore.getState().setActive(e.target.value || null)}
        title={t("header.envSelectorTitle")}
        aria-label={t("header.envSelectorAria")}
        className="h-7 px-2 text-xs rounded-md bg-transparent border border-transparent hover:border-line text-fg-muted hover:text-fg focus:outline-none focus:border-accent cursor-pointer"
      >
        <option value="">{t("header.noVariables")}</option>
        {envNames.map((name) => (
          <option key={name} value={name}>
            {`$ ${name}`}
          </option>
        ))}
      </select>
    ) : null;

  const settingsButton = (
    <button onClick={() => openSettingsModal()} title={t("header.settingsTitle")} className={iconBtn}>
      <Settings className="w-4 h-4" />
    </button>
  );

  return (
    <header
      className={`pyro-app-header h-12 px-3 flex items-center justify-between gap-3 select-none border-b bg-surface border-line text-fg ${envTopBorder}`}
    >
      {/* Brand */}
      <div className="flex items-center gap-2 min-w-0">
        {connectionStatus.is_connected && onToggleSidebar && (
          <button
            onClick={onToggleSidebar}
            title={isSidebarCollapsed ? t("header.showSidebarTitle") : t("header.hideSidebarTitle")}
            className={`${iconBtn} ${isSidebarCollapsed ? "text-accent" : ""}`}
          >
            <PanelLeft className="w-4 h-4" />
          </button>
        )}
        <button
          type="button"
          onClick={openAboutModal}
          title={t("header.aboutTitle")}
          className="flex items-center gap-2 rounded px-1 hover:bg-hover"
        >
          <img
            src="/logo.png"
            alt=""
            className="w-6 h-6 rounded object-cover"
            onError={(e) => {
              (e.currentTarget as HTMLElement).style.display = "none";
            }}
          />
          <span className="pyro-brand font-semibold text-sm">
            Pyro <span className="text-accent">Studio</span>
          </span>
        </button>
      </div>

      {/* Active session */}
      {connectionStatus.is_connected && connectionStatus.server_info && (
        <div
          className="hidden md:flex items-center gap-2 text-xs text-fg-muted min-w-0"
          title={`${sessionEndpoint} — ${serverVersion} — ${connectionStatus.server_info.ping_ms} ms`}
        >
          <span className="relative flex h-2 w-2 shrink-0">
            {isProd && (
              <span className={`animate-ping absolute inline-flex h-full w-full rounded-full ${envBadge.dot} opacity-60`} />
            )}
            <span className={`relative inline-flex rounded-full h-2 w-2 ${envBadge.dot}`} />
          </span>
          <span className="font-medium text-fg truncate max-w-[180px]">
            {connectionStatus.config?.savedConnectionName || sessionEndpoint}
          </span>
          {(connectionEngine(connectionStatus.config) === "postgres" ||
            (connectionEngine(connectionStatus.config) === "oracle" && !!connectionStatus.config?.database?.trim())) && (
            <span
              className="font-mono text-[11px] text-fg-subtle truncate max-w-[120px]"
              title={connectionStatus.config?.database?.trim() || "postgres"}
            >
              / {connectionStatus.config?.database?.trim() || "postgres"}
            </span>
          )}
          <span className={isProd ? "text-danger font-semibold" : ""}>{envBadge.label}</span>
          <span className="font-mono text-[11px]">{connectionStatus.server_info.ping_ms} ms</span>
          {connectionStatus.server_info.warnings?.length ? (
            <span title={connectionStatus.server_info.warnings.join("\n")} className="flex">
              <AlertCircle className="w-3.5 h-3.5 text-warning" />
            </span>
          ) : null}
        </div>
      )}

      {/* Actions */}
      <div className="flex items-center gap-1">
        {connectionStatus.is_connected ? (
          <>
            {onNewQuery && (
              <button onClick={onNewQuery} title={t("header.newQueryTitle")} className={`${primaryBtn} mr-1`}>
                <Terminal className="w-3.5 h-3.5" />
                <span className="hidden sm:inline">{t("header.newQuery")}</span>
              </button>
            )}

            {toolGroups.length > 0 && (
            <div className="relative" ref={toolsMenuRef}>
              <button
                onClick={() => setIsToolsOpen((prev) => !prev)}
                title={t("header.toolsTitle")}
                aria-expanded={isToolsOpen}
                aria-haspopup="menu"
                className={ghostBtn}
              >
                <Activity className="w-3.5 h-3.5" />
                <span className="hidden xl:inline">{t("header.tools")}</span>
                <ChevronDown className="w-3 h-3 opacity-60" />
              </button>
              {isToolsOpen && (
                <div
                  role="menu"
                  className={`fixed right-3 top-[52px] z-50 rounded-lg border border-line bg-raised shadow-lg text-xs max-h-[calc(100vh-4rem)] overflow-y-auto ${
                    useTwoColumns
                      ? "w-[min(560px,calc(100vw-1.5rem))] p-2"
                      : "w-[min(288px,calc(100vw-1.5rem))] p-1.5"
                  }`}
                >
                  <div className={useTwoColumns ? "grid grid-cols-1 sm:grid-cols-2 gap-x-2 gap-y-2" : "flex flex-col gap-2"}>
                    {toolColumns.map((columnGroups, colIndex) => (
                      <div key={colIndex} className="flex flex-col gap-2 min-w-0">
                        {columnGroups.map((group) => (
                          <div key={group[0].group} className="flex flex-col">
                            <div className={`${sectionLabel} px-2.5 pt-1 pb-0.5`}>
                              {t(`dbTools.groups.${group[0].group}`)}
                            </div>
                            {group.map((tool) => (
                              <button
                                key={tool.id}
                                type="button"
                                role="menuitem"
                                title={tool.hint}
                                onClick={() => {
                                  setIsToolsOpen(false);
                                  tool.run(activeDatabase!);
                                }}
                                className="w-full px-2.5 py-1.5 rounded-md text-left flex items-start gap-2.5 text-fg hover:bg-hover transition-colors"
                              >
                                <tool.icon className={`${menuIcon} mt-0.5`} />
                                <span className="flex flex-col min-w-0">
                                  <span className="truncate font-medium">{tool.label}</span>
                                  <span className="text-[11px] text-fg-muted truncate">{tool.hint}</span>
                                </span>
                              </button>
                            ))}
                          </div>
                        ))}
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>

            )}

            {agentTool && activeDatabase && (
              <button
                onClick={() => agentTool.run(activeDatabase)}
                title={t("header.dbAgentTitle")}
                aria-label={t("header.dbAgentTitle")}
                className={iconBtn}
              >
                <agentTool.icon className="w-4 h-4" />
              </button>
            )}

            <button
              onClick={() => useUIStore.getState().openFavoritesModal()}
              title={t("header.savedQueriesTitle")}
              className={iconBtn}
            >
              <Star className="w-4 h-4" />
            </button>
            <button
              onClick={() => useUIStore.getState().openHistoryModal()}
              title={t("header.historyTitle")}
              className={iconBtn}
            >
              <History className="w-4 h-4" />
            </button>
            <button
              onClick={() => onOpenSmartSearch?.() || openSmartSearch()}
              title={t("header.schemaSearchTitle")}
              className={iconBtn}
            >
              <Search className="w-4 h-4" />
            </button>
            <button
              onClick={onRefresh}
              disabled={isRefreshing}
              title={t("header.refreshTitle")}
              className={iconBtn}
            >
              <RefreshCw className={`w-4 h-4 ${isRefreshing ? "animate-spin" : ""}`} />
            </button>
            {envSelector}
            {themeToggle}
            {settingsButton}
            <div className="w-px h-4 bg-line mx-1" />
            <button onClick={onDisconnect} title={t("header.disconnectTitle")} className={dangerGhostBtn}>
              <Unplug className="w-4 h-4" />
            </button>
          </>
        ) : (
          <>
            {themeToggle}
            {settingsButton}
            <button onClick={onOpenConnectModal} className={`${primaryBtn} ml-1`}>
              <Database className="w-3.5 h-3.5" />
              <span>{t("header.connect")}</span>
            </button>
          </>
        )}
      </div>
    </header>
  );
};
