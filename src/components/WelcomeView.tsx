import React, { useState, useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import {
  Plus,
  Copy,
  Edit2,
  Trash2,
  Loader2,
  AlertCircle,
  AlertTriangle,
  RotateCcw,
  ChevronDown,
  ChevronRight,
  Folder,
  FolderOpen,
  FolderSync,
  Search,
  X,
  Database,
  FileCode2,
  ArrowRight,
  Command,
  FileSearch,
  FlaskConical,
  LayoutGrid,
  List,
  ArrowLeftRight,
} from "lucide-react";
import { connectionEngine, isFileEngine, type SavedConnection, type ConnectionConfig, type EnvironmentTag } from "../types/database";
import { connectionStorage } from "../services/connectionStorage";
import { useWorkspaceStore } from "../stores/workspaceStore";
import { folderNames, groupByFolder } from "../utils/connectionFolders";
import { configFromProfile } from "../utils/connectionConfig";
import { useUIStore } from "../stores/uiStore";
import { showLocalAnalysis } from "../stores/localAnalysisStore";
import { recentWorkStorage, type RecentWorkData } from "../services/recentWorkStorage";
import { usePreferenceStore } from "../stores/preferenceStore";
import { ConfirmModal } from "./ConfirmModal";
import { EngineChip, EngineMark, engineLabel } from "./connection/EngineChip";
import {
  TransportBadge,
  TransportIcon,
  canToggleHttpTunnel,
  connectionAddress,
  withHttpTunnelToggled,
} from "./connectionTransport";
import { getMissingPasswordHint, MissingPasswordIcon, useMissingCredentials } from "./missingCredential";
import { dangerGhostBtn, ghostBtn, iconBtn, inputClass, primaryBtn, secondaryBtn, sectionLabel } from "./ui/styles";
import { errorText } from "../utils/errors";

const VIEW_MODE_KEY = "pyro_home_connection_view_v1";
const COLLAPSED_FOLDERS_KEY = "pyro_collapsed_connection_folders_v1";
/** Below this many connections everything is in sight and a recents section only repeats it. */
const MIN_CONNECTIONS_FOR_RECENTS = 5;
const MAX_RECENTS = 4;
const ROW_SELECTOR = "[data-connection-row]";

const ENV_DOTS: Record<EnvironmentTag, string> = {
  local: "bg-success",
  development: "bg-info",
  staging: "bg-warning",
  production: "bg-danger",
};

/** "hace 5 min", "ayer", "5 min ago", "yesterday"… for the last time a connection was used. */
function formatLastUsed(timestamp: number | undefined, lang: string, nowLabel: string): string {
  if (!timestamp) return "";
  const relativeFormatter = new Intl.RelativeTimeFormat(lang, { numeric: "always", style: "short" });
  const dayFormatter = new Intl.RelativeTimeFormat(lang, { numeric: "auto", style: "short" });
  const minutes = Math.round((timestamp - Date.now()) / 60000);
  if (minutes > -1) return nowLabel;
  if (minutes > -60) return relativeFormatter.format(minutes, "minute");
  const hours = Math.round(minutes / 60);
  if (hours > -24) return relativeFormatter.format(hours, "hour");
  const days = Math.round(hours / 24);
  if (days > -7) return dayFormatter.format(days, "day");
  if (days > -60) return relativeFormatter.format(Math.round(days / 7), "week");
  return relativeFormatter.format(Math.round(days / 30), "month");
}

const matchesQuery = (p: SavedConnection, terms: string[]): boolean => {
  const haystack = [p.name, p.host, p.user, p.database, p.folder, p.tunnel?.url, p.ssh_tunnel?.ssh_host, String(p.port), engineLabel(connectionEngine(p))]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
  return terms.every((t) => haystack.includes(t));
};

const Kbd: React.FC<{ children: React.ReactNode }> = ({ children }) => (
  <kbd className="inline-flex items-center justify-center min-w-[18px] h-[18px] px-1 rounded border border-line text-[10px] font-mono text-fg-muted leading-none">
    {children}
  </kbd>
);

interface WelcomeViewProps {
  onOpenConnectModal: (target?: SavedConnection | "new") => void;
  isConnected: boolean;
  databasesCount: number;
  onQuickConnect?: (config: ConnectionConfig) => Promise<void>;
  profilesVersion?: number;
  onRestoreSession?: () => void;
  onNewQuery?: () => void;
}

export const WelcomeView: React.FC<WelcomeViewProps> = ({
  onOpenConnectModal,
  isConnected,
  databasesCount,
  onQuickConnect,
  profilesVersion,
  onNewQuery,
}) => {
  const { t, i18n } = useTranslation("shell");
  const envMeta = (env: string | undefined) => {
    const key = (env && env in ENV_DOTS ? env : "local") as EnvironmentTag;
    return { dot: ENV_DOTS[key], label: t(`welcome.env.${key}`) };
  };
  const [savedProfiles, setSavedProfiles] = useState<SavedConnection[]>(() => connectionStorage.getSavedConnections());
  const [connectingProfileId, setConnectingProfileId] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [lastFailedProfile, setLastFailedProfile] = useState<SavedConnection | null>(null);
  const [profileToDelete, setProfileToDelete] = useState<{ id: string; name: string } | null>(null);
  const [prodProfileToConfirm, setProdProfileToConfirm] = useState<SavedConnection | null>(null);
  const [recentWork, setRecentWork] = useState<RecentWorkData>(recentWorkStorage.getRecentWork());
  const [query, setQuery] = useState("");
  const [viewMode, setViewMode] = useState<"cards" | "list">(() =>
    localStorage.getItem(VIEW_MODE_KEY) === "list" ? "list" : "cards",
  );
  const changeViewMode = (mode: "cards" | "list") => {
    setViewMode(mode);
    try {
      localStorage.setItem(VIEW_MODE_KEY, mode);
    } catch {
      /* per-viewer convenience only */
    }
  };

  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  const refreshProfiles = () => {
    setSavedProfiles(connectionStorage.getSavedConnections());
    setRecentWork(recentWorkStorage.getRecentWork());
  };

  // Folder UI state (collapsed folders are a per-computer preference).
  const [collapsedFolders, setCollapsedFolders] = useState<string[]>(() => {
    try {
      return JSON.parse(localStorage.getItem(COLLAPSED_FOLDERS_KEY) || "[]");
    } catch {
      return [];
    }
  });
  const [dropTarget, setDropTarget] = useState<string | null>(null);
  const [editingFolder, setEditingFolder] = useState<string | null>(null);
  const [folderDraft, setFolderDraft] = useState("");

  const toggleFolder = (key: string) =>
    setCollapsedFolders((prev) => {
      const next = prev.includes(key) ? prev.filter((k) => k !== key) : [...prev, key];
      try {
        localStorage.setItem(COLLAPSED_FOLDERS_KEY, JSON.stringify(next));
      } catch {
        /* per-viewer convenience only */
      }
      return next;
    });

  const moveConnection = async (id: string, folder: string | null) => {
    try {
      setSavedProfiles(await connectionStorage.moveToFolder(id, folder));
    } catch (e) {
      setErrorMessage(e instanceof Error ? e.message : String(e));
    }
  };

  const commitFolderRename = async (from: string) => {
    const to = folderDraft.trim();
    setEditingFolder(null);
    if (!to || to === from) return;
    try {
      setSavedProfiles(await connectionStorage.renameFolder(from, to));
    } catch (e) {
      setErrorMessage(e instanceof Error ? e.message : String(e));
    }
  };

  const missingCredentials = useMissingCredentials(savedProfiles);

  const workspaceVersion = useWorkspaceStore((s) => s.version);
  const workspaceStatus = useWorkspaceStore((s) => s.status);
  const workspaceLoadState = useWorkspaceStore((s) => s.loadState);

  useEffect(() => {
    refreshProfiles();
  }, [isConnected, profilesVersion, workspaceVersion]);

  // A failed quick-connect error is stale once any connection succeeds
  // (e.g. after fixing the profile in the connection modal).
  useEffect(() => {
    if (isConnected) {
      setErrorMessage(null);
      setLastFailedProfile(null);
    }
  }, [isConnected]);

  const terms = useMemo(() => query.trim().toLowerCase().split(/\s+/).filter(Boolean), [query]);
  const isSearching = terms.length > 0;
  const hasFolders = folderNames(savedProfiles).length > 0;
  const groups = useMemo(
    () =>
      groupByFolder(isSearching ? savedProfiles.filter((p) => matchesQuery(p, terms)) : savedProfiles),
    [savedProfiles, terms, isSearching],
  );
  const matchCount = groups.reduce((n, g) => n + g.connections.length, 0);

  // Focus the search box on arrival without scrolling the page.
  useEffect(() => {
    if (!isConnected && savedProfiles.length > 0) searchRef.current?.focus({ preventScroll: true });
  }, [isConnected, savedProfiles.length > 0]);

  // "/" focuses the search box, like other launchers, unless the user is typing elsewhere.
  useEffect(() => {
    if (isConnected) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "/" || e.ctrlKey || e.metaKey || e.altKey) return;
      const target = e.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable='true'], [role='dialog']")) return;
      e.preventDefault();
      searchRef.current?.focus();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isConnected]);

  const handleConnectClick = async (profile: SavedConnection) => {
    if (!onQuickConnect) {
      onOpenConnectModal(profile);
      return;
    }

    setConnectingProfileId(profile.id);
    setErrorMessage(null);
    setLastFailedProfile(null);

    try {
      await onQuickConnect(configFromProfile(profile));
      if (savedProfiles.some((p) => p.id === profile.id)) connectionStorage.markConnected(profile.id);
    } catch (err: unknown) {
      const msg =
        errorText(err, t("welcome.connectErrorFallback"));
      const hint =
        !profile.password && missingCredentials.has(profile.id) ? ` — ${getMissingPasswordHint()}` : "";
      setErrorMessage(t("welcome.connectErrorMessage", { name: profile.name, message: msg, hint }));
      setLastFailedProfile(profile);
    } finally {
      setConnectingProfileId(null);
    }
  };

  const { confirmProductionActions } = usePreferenceStore();

  const handleInitiateConnect = (profile: SavedConnection) => {
    if (connectingProfileId) return;
    if (profile.environment === "production" && confirmProductionActions) {
      setProdProfileToConfirm(profile);
      return;
    }
    void handleConnectClick(profile);
  };

  const handleConfirmProdConnect = () => {
    if (!prodProfileToConfirm) return;
    const p = prodProfileToConfirm;
    setProdProfileToConfirm(null);
    void handleConnectClick(p);
  };

  const executeDeleteProfile = async () => {
    if (!profileToDelete) return;
    try {
      await connectionStorage.removeConnection(profileToDelete.id);
    } catch (e) {
      setErrorMessage(e instanceof Error ? e.message : String(e));
    }
    setProfileToDelete(null);
    refreshProfiles();
  };

  const duplicateProfile = async (profile: SavedConnection) => {
    try {
      await connectionStorage.duplicateConnectionAsync(profile.id);
    } catch (e) {
      setErrorMessage(e instanceof Error ? e.message : String(e));
    }
    refreshProfiles();
  };

  /** Flip a saved connection between direct and HTTP tunnel, keeping the tunnel settings. */
  const toggleTunnel = async (profile: SavedConnection) => {
    if (!canToggleHttpTunnel(profile)) return;
    try {
      await connectionStorage.persistConnection(withHttpTunnelToggled(profile));
    } catch (e) {
      setErrorMessage(e instanceof Error ? e.message : String(e));
    }
    refreshProfiles();
  };

  // --- Keyboard navigation: search ↓ list rows ↑ search -------------------
  const rowButtons = () => Array.from(listRef.current?.querySelectorAll<HTMLButtonElement>(ROW_SELECTOR) ?? []);

  const handleSearchKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      rowButtons()[0]?.focus();
    } else if (e.key === "Enter" && isSearching) {
      e.preventDefault();
      const first = groups[0]?.connections[0];
      if (first) handleInitiateConnect(first);
    } else if (e.key === "Escape" && query) {
      e.preventDefault();
      setQuery("");
    }
  };

  const handleRowKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>, profile: SavedConnection) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "ArrowLeft" || e.key === "ArrowRight") {
      e.preventDefault();
      const rows = rowButtons();
      const idx = rows.indexOf(e.currentTarget);
      let next: HTMLButtonElement | undefined;
      if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        next = rows[idx + (e.key === "ArrowRight" ? 1 : -1)];
      } else {
        // Move to the nearest card in the previous/next visual row (works for list and grid).
        const down = e.key === "ArrowDown";
        const cur = e.currentTarget.getBoundingClientRect();
        let best = Infinity;
        for (const r of rows) {
          const box = r.getBoundingClientRect();
          const dy = down ? box.top - cur.top : cur.top - box.top;
          if (dy <= 1) continue;
          const score = dy * 10000 + Math.abs(box.left - cur.left);
          if (score < best) {
            best = score;
            next = r;
          }
        }
      }
      if (next) next.focus();
      else if (e.key === "ArrowUp") searchRef.current?.focus();
    } else if (e.key === "F2") {
      e.preventDefault();
      onOpenConnectModal(profile);
    } else if ((e.key === "t" || e.key === "T") && !e.ctrlKey && !e.metaKey && !e.altKey) {
      if (canToggleHttpTunnel(profile)) {
        e.preventDefault();
        void toggleTunnel(profile);
      }
    } else if (e.key === "Delete") {
      e.preventDefault();
      setProfileToDelete({ id: profile.id, name: profile.name });
    }
  };

  // --- Pieces ---------------------------------------------------------------
  const workspaceUnavailable = workspaceStatus && workspaceStatus.availability !== "local" && workspaceStatus.availability !== "available";
  const workspaceAvailable = workspaceStatus?.availability === "available";
  const openWorkspaceSettings = () => useUIStore.getState().openSettingsModal("workspace");

  const lastConnection = recentWork.lastConnection;
  const resumeProfile = lastConnection ? savedProfiles.find((p) => p.id === lastConnection.profileId) : undefined;
  // A connection that was not saved, or was deleted since, is remembered without its password.
  const lastProfile: SavedConnection | undefined =
    resumeProfile ??
    (lastConnection
      ? {
          id: lastConnection.profileId,
          name: lastConnection.profileName,
          engine: lastConnection.engine,
          filePath: lastConnection.filePath,
          host: lastConnection.host || "127.0.0.1",
          port: lastConnection.port || 3306,
          user: lastConnection.user || "root",
          environment: lastConnection.environment,
          database: lastConnection.database,
          createdAt: lastConnection.connectedAt,
        }
      : undefined);
  const resumeEnv = resumeProfile?.environment || lastConnection?.environment || "local";
  const recentProfiles =
    isSearching || savedProfiles.length < MIN_CONNECTIONS_FOR_RECENTS
      ? []
      : savedProfiles
          .filter((profile) => profile.lastConnectedAt)
          .sort((a, b) => (b.lastConnectedAt || 0) - (a.lastConnectedAt || 0))
          .slice(0, MAX_RECENTS);

  // Among the recents that connection is already one click away.
  const showResume = !isSearching && !recentProfiles.some((profile) => profile.id === resumeProfile?.id);

  const resumeLastConnection = () => {
    if (lastProfile) handleInitiateConnect(lastProfile);
  };

  /** Actions of a connection: out of sight until the pointer or the focus is on it. */
  const renderActions = (profile: SavedConnection) => (
    <div data-row-actions className="z-10 flex items-center invisible group-hover:visible group-focus-within:visible">
      {canToggleHttpTunnel(profile) && (
        <button
          type="button"
          tabIndex={-1}
          title={profile.tunnel?.enabled ? t("welcome.switchToDirect") : t("welcome.switchToHttp")}
          aria-label={
            profile.tunnel?.enabled
              ? t("welcome.useDirectAria", { name: profile.name })
              : t("welcome.useHttpAria", { name: profile.name })
          }
          onClick={() => void toggleTunnel(profile)}
          className={iconBtn}
        >
          <ArrowLeftRight className="w-3.5 h-3.5" />
        </button>
      )}
      <button
        type="button"
        tabIndex={-1}
        title={t("welcome.duplicateConnectionTitle")}
        aria-label={t("welcome.duplicateAria", { name: profile.name })}
        onClick={() => void duplicateProfile(profile)}
        className={iconBtn}
      >
        <Copy className="w-3.5 h-3.5" />
      </button>
      <button
        type="button"
        tabIndex={-1}
        title={t("welcome.editConnectionTitle")}
        aria-label={t("welcome.editAria", { name: profile.name })}
        onClick={() => onOpenConnectModal(profile)}
        className={iconBtn}
      >
        <Edit2 className="w-3.5 h-3.5" />
      </button>
      <button
        type="button"
        tabIndex={-1}
        title={t("welcome.deleteConnectionTitle")}
        aria-label={t("welcome.deleteAria", { name: profile.name })}
        onClick={() => setProfileToDelete({ id: profile.id, name: profile.name })}
        className={dangerGhostBtn}
      >
        <Trash2 className="w-3.5 h-3.5" />
      </button>
    </div>
  );

  const renderConnection = (profile: SavedConnection) => {
    const isConnecting = connectingProfileId === profile.id;
    const env = envMeta(profile.environment);
    const isProd = profile.environment === "production";
    const isCard = viewMode === "cards";
    const lastUsed = formatLastUsed(profile.lastConnectedAt, i18n.language, t("welcome.now"));

    const address = (
      <span className="flex items-center gap-1.5 min-w-0 text-[11px] font-mono text-fg-muted">
        <TransportIcon connection={profile} className="w-3 h-3 shrink-0" />
        <span className="truncate" title={connectionAddress(profile)}>
          {connectionAddress(profile)}
          {profile.database && <span className="text-fg-subtle"> · {profile.database}</span>}
        </span>
      </span>
    );
    const environment = (
      <span data-connection-env className={`flex items-center gap-1.5 text-[11px] ${isProd ? "font-medium text-danger" : "text-fg-muted"}`}>
        <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${env.dot}`} aria-hidden />
        {env.label}
      </span>
    );
    const status = isConnecting ? (
      <span className="inline-flex items-center gap-1.5 text-[11px] text-fg-muted">
        <Loader2 className="w-3 h-3 animate-spin text-accent" />
        {t("welcome.connecting")}
      </span>
    ) : (
      <span data-row-end className="relative flex items-center justify-end text-[11px] text-fg-subtle tabular-nums whitespace-nowrap">
        <span className="group-hover:invisible group-focus-within:invisible">{lastUsed}</span>
        {renderActions(profile)}
      </span>
    );

    return (
      <li
        key={profile.id}
        draggable={hasFolders}
        onDragStart={(e) => {
          e.dataTransfer.setData("application/x-pyro-connection", profile.id);
          e.dataTransfer.effectAllowed = "move";
        }}
        data-home-connection={isCard ? "card" : "row"}
        data-env={profile.environment || "local"}
        data-connecting={isConnecting || undefined}
        className={`group relative ${isCard ? "" : "flex items-center gap-3 px-3 py-2 transition-colors hover:bg-hover focus-within:bg-hover"}`}
      >
        <EngineMark connection={profile} className={isCard ? undefined : "w-7 h-7 text-[11px]"} />
        {/* The button covers the whole card, so any point of it connects. */}
        <button
          type="button"
          data-connection-row
          onClick={() => handleInitiateConnect(profile)}
          onKeyDown={(e) => handleRowKeyDown(e, profile)}
          aria-busy={isConnecting}
          aria-label={t("welcome.connectAria", { name: profile.name, env: env.label })}
          className="flex-1 min-w-0 text-left focus-visible:outline-none after:absolute after:inset-0 after:content-[''] focus-visible:after:ring-2 focus-visible:after:ring-inset focus-visible:after:ring-accent"
        >
          <span className="flex items-center gap-1.5 min-w-0">
            <span className={`truncate font-semibold text-fg ${isCard ? "text-sm" : "text-xs"}`} title={profile.name}>{profile.name}</span>
            {!isCard && <TransportBadge connection={profile} />}
            {missingCredentials.has(profile.id) && <MissingPasswordIcon />}
          </span>
          {isCard ? <span className="block truncate text-[11px] text-fg-muted">{engineLabel(connectionEngine(profile))}</span> : address}
        </button>
        {isCard ? (
          <>
            <ArrowRight data-connect-cue className="w-4 h-4 text-accent-text" aria-hidden />
            <div data-connection-address className="min-w-0">{address}</div>
            <div data-connection-foot className="flex items-center justify-between gap-2">
              {environment}
              {status}
            </div>
          </>
        ) : (
          <>
            <span className="hidden md:block w-32 truncate text-[11px] text-fg-muted">{engineLabel(connectionEngine(profile))}</span>
            <span className="hidden sm:block w-24">{environment}</span>
            {status}
          </>
        )}
      </li>
    );
  };

  const renderFolderHeader = (folder: string | null, key: string, count: number, isCollapsed: boolean) => {
    const isEditing = editingFolder === key && folder !== null;
    const isNamed = folder !== null;
    return (
      <div
        data-home-folder-header
        data-collapsed={isCollapsed ? "true" : undefined}
        onClick={() => {
          if (!isEditing && !isSearching) toggleFolder(key);
        }}
        className={`group/folder flex items-center gap-2 px-1 py-1 select-none ${
          !isEditing && !isSearching ? "cursor-pointer" : ""
        }`}
      >
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            toggleFolder(key);
          }}
          disabled={isSearching}
          aria-expanded={!isCollapsed}
          className="flex items-center gap-1.5 rounded text-fg-muted hover:text-fg disabled:pointer-events-none shrink-0"
          title={isCollapsed ? t("welcome.expandFolder") : t("welcome.collapseFolder")}
        >
          {isCollapsed ? <ChevronRight className="w-3.5 h-3.5" /> : <ChevronDown className="w-3.5 h-3.5" />}
          {isCollapsed ? (
            <Folder className={`w-3.5 h-3.5 ${isNamed ? "text-accent-text" : "text-fg-subtle"}`} />
          ) : (
            <FolderOpen className={`w-3.5 h-3.5 ${isNamed ? "text-accent-text" : "text-fg-subtle"}`} />
          )}
        </button>
        {isEditing ? (
          <input
            autoFocus
            value={folderDraft}
            onClick={(e) => e.stopPropagation()}
            onChange={(e) => setFolderDraft(e.target.value)}
            onBlur={() => void commitFolderRename(folder)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void commitFolderRename(folder);
              if (e.key === "Escape") setEditingFolder(null);
            }}
            aria-label={t("welcome.folderNameAria")}
            className="px-1.5 py-0.5 text-xs bg-surface border border-accent rounded text-fg focus:outline-none"
          />
        ) : (
          <span
            className={`text-xs font-semibold truncate ${isNamed ? "text-fg" : "text-fg-muted"}`}
            onDoubleClick={(e) => {
              if (folder === null) return;
              e.stopPropagation();
              setEditingFolder(key);
              setFolderDraft(folder);
            }}
            title={folder !== null ? t("welcome.doubleClickRename") : undefined}
          >
            {folder ?? t("welcome.noFolder")}
          </span>
        )}
        <span className="text-[11px] tabular-nums text-fg-subtle">{count}</span>
        <span className="flex-1 h-px bg-line transition-colors group-hover/folder:bg-line-strong" aria-hidden />
      </div>
    );
  };

  // --- Layout ---------------------------------------------------------------
  return (
    <div className="pyro-view pyro-home flex-1 overflow-y-auto bg-canvas">
      <div className={`mx-auto w-full ${isConnected ? "max-w-[1440px]" : "max-w-[1480px]"} px-5 py-6 sm:px-10 sm:py-8 flex flex-col gap-5`}>
        {/* Brand + workspace */}
        {isConnected && (
        <header className="flex items-center gap-3">
          <img
            src="/logo.png"
            alt=""
            className="w-9 h-9 rounded-lg object-cover shrink-0"
            onError={(e) => {
              (e.currentTarget as HTMLElement).style.display = "none";
            }}
          />
          <div className="min-w-0">
            <h1 className="text-sm font-semibold text-fg leading-tight">Pyro Studio</h1>
            <p className="text-[11px] text-fg-subtle">MariaDB · MySQL · PostgreSQL · SQL Server · Oracle · Firebird · SQLite · DuckDB · v{__APP_VERSION__}</p>
          </div>
          {workspaceAvailable && (
            <button
              type="button"
              onClick={openWorkspaceSettings}
              className={`${ghostBtn} ml-auto max-w-[45%]`}
              title={t("welcome.manageWorkspaceTitle")}
            >
              <FolderSync className="w-3.5 h-3.5 shrink-0" />
              <span className="truncate">{workspaceStatus?.name ?? t("welcome.workspaceFallback")}</span>
            </button>
          )}
        </header>
        )}

        {workspaceUnavailable && (
          <div role="status" className="flex items-center gap-2.5 px-3 py-2 rounded-lg border border-line bg-surface text-xs">
            <AlertTriangle className="w-4 h-4 text-warning shrink-0" />
            <p className="flex-1 text-fg">
              {t("welcome.workspaceUnavailable", { name: workspaceStatus?.name ?? "" })}{" "}
              <span className="text-fg-muted">{t("welcome.workspaceUnavailableDetail")}</span>
            </p>
            <button type="button" onClick={openWorkspaceSettings} className={ghostBtn}>
              {t("welcome.recover")}
            </button>
          </div>
        )}

        {errorMessage && (
          <div
            role="alert"
            aria-live="assertive"
            data-home-error
            className="sticky top-3 z-20 flex items-start gap-2.5 px-3 py-2.5 rounded-lg border border-danger/40 bg-surface shadow-pop text-xs"
          >
            <AlertCircle className="w-4 h-4 mt-px text-danger shrink-0" />
            <p className="flex-1 min-w-0 font-mono text-[11px] leading-relaxed text-fg break-words select-text">
              {errorMessage}
            </p>
            {lastFailedProfile && (
              <button
                type="button"
                onClick={() => {
                  onOpenConnectModal(lastFailedProfile);
                  setErrorMessage(null);
                }}
                className={`${ghostBtn} shrink-0`}
              >
                {t("welcome.editConnection")}
              </button>
            )}
            <button type="button" onClick={() => setErrorMessage(null)} className={`${iconBtn} shrink-0`} aria-label={t("welcome.dismissAlertAria")}>
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        )}

        {isConnected ? (
          <section className="rounded-lg border border-line bg-surface p-5 flex flex-col gap-4">
            <div className="flex items-center gap-2.5">
              <span className="w-2 h-2 rounded-full bg-success shrink-0" aria-hidden />
              <p className="text-xs text-fg">
                {t("welcome.connected")} <span className="text-fg-muted">{t("welcome.databasesCount", { count: databasesCount })}</span>
              </p>
            </div>
            <p className="text-xs text-fg-muted">
              {t("welcome.connectedSubtitle")}
            </p>
            <div className="flex flex-wrap items-center gap-2">
              {onNewQuery && (
                <button type="button" onClick={onNewQuery} className={primaryBtn}>
                  <FileCode2 className="w-3.5 h-3.5" />
                  {t("welcome.newQuery")}
                </button>
              )}
              <button type="button" onClick={showLocalAnalysis} className={ghostBtn} title={t("dbTools.localAnalysis.hint")}>
                <FileSearch className="w-3.5 h-3.5" />
                {t("dbTools.localAnalysis.label")}
              </button>
              <button type="button" onClick={() => useUIStore.getState().toggleCommandPalette()} className={ghostBtn}>
                <Command className="w-3.5 h-3.5" />
                {t("welcome.commandPalette")}
                <span className="ml-1 flex gap-0.5">
                  <Kbd>Ctrl</Kbd>
                  <Kbd>P</Kbd>
                </span>
              </button>
            </div>
          </section>
        ) : (
          <div className="pyro-home-shell">
            <header data-home-header className="pyro-home-header">
              <h1>{t("welcome.connectionsHeading")}</h1>
              {savedProfiles.length > 0 && <span className="text-xs text-fg-subtle tabular-nums">{savedProfiles.length}</span>}
              <div className="pyro-home-header-actions">
                {workspaceAvailable && (
                  <button type="button" onClick={openWorkspaceSettings} className={`${ghostBtn} max-w-[220px]`} title={t("welcome.manageWorkspaceTitle")}>
                    <FolderSync className="w-3.5 h-3.5 shrink-0" />
                    <span className="truncate">{workspaceStatus?.name ?? t("welcome.workspaceFallback")}</span>
                  </button>
                )}
                <button type="button" data-home-panel="tools" onClick={() => useUIStore.getState().toggleCommandPalette()} className={ghostBtn} title={t("welcome.commandPaletteTitle")}>
                  <Command className="w-3.5 h-3.5" />
                  <span className="hidden md:inline">{t("welcome.commands")}</span>
                  <span className="ml-1 hidden md:flex gap-0.5"><Kbd>Ctrl</Kbd><Kbd>P</Kbd></span>
                </button>
                <button type="button" onClick={showLocalAnalysis} className={ghostBtn} title={t("dbTools.localAnalysis.hint")} aria-label={t("dbTools.localAnalysis.label")}>
                  <FileSearch className="w-3.5 h-3.5" />
                  <span className="hidden md:inline">{t("dbTools.localAnalysis.label")}</span>
                </button>
                <button type="button" onClick={() => useUIStore.getState().requestDemo()} className={ghostBtn} title={t("welcome.tryDemoTitle")}>
                  <FlaskConical className="w-3.5 h-3.5" />
                  <span className="hidden md:inline">{t("welcome.tryDemo")}</span>
                </button>
                <button type="button" onClick={() => onOpenConnectModal("new")} className={primaryBtn}>
                  <Plus className="w-3.5 h-3.5" />
                  {t("welcome.newConnection")}
                </button>
              </div>
            </header>

            <div className="pyro-home-main">
            {showResume && lastConnection && lastProfile && (
              <section data-home-panel="resume" aria-label={t("welcome.resumeTitle")} className="pyro-home-resume">
                <span className={`w-2 h-2 rounded-full shrink-0 ${envMeta(resumeEnv).dot}`} title={envMeta(resumeEnv).label} aria-hidden />
                <div className="flex-1 min-w-0">
                  <div className="flex items-center gap-2 min-w-0 text-xs">
                    <span className="text-fg-muted shrink-0">{t("welcome.resumeTitle")}</span>
                    <span className="font-medium text-fg truncate">{lastProfile.name}</span>
                    <EngineChip connection={lastProfile} />
                  </div>
                  <div className="mt-0.5 text-[11px] text-fg-muted font-mono truncate">
                    {connectionAddress(lastProfile)}
                    {!isFileEngine(connectionEngine(lastProfile)) && lastConnection.database && ` · ${lastConnection.database}`}
                    {recentWork.recentTables.length > 0 && (
                      <span className="text-fg-subtle"> · {recentWork.recentTables.slice(0, 3).map((tb) => tb.table).join(", ")}</span>
                    )}
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => {
                    recentWorkStorage.clearAll();
                    setRecentWork(recentWorkStorage.getRecentWork());
                  }}
                  className={ghostBtn}
                  title={t("welcome.forgetSessionTitle")}
                >
                  {t("welcome.forget")}
                </button>
                <button type="button" onClick={resumeLastConnection} disabled={!!connectingProfileId} className={secondaryBtn}>
                  {connectingProfileId && connectingProfileId === lastConnection.profileId ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <RotateCcw className="w-3.5 h-3.5" />
                  )}
                  {t("welcome.resume")}
                </button>
              </section>
            )}
            {savedProfiles.length === 0 ? (
              workspaceLoadState !== "ready" && workspaceLoadState !== "error" ? (
                <div className="py-12 flex justify-center items-center">
                  <Loader2 className="w-5 h-5 text-accent animate-spin" />
                </div>
              ) : (
                <section className="rounded-lg border border-dashed border-line-strong px-6 py-10 flex flex-col items-center text-center gap-3">
                  <Database className="w-6 h-6 text-fg-subtle" />
                  <div className="space-y-1">
                    <h2 className="text-sm font-medium text-fg">{t("welcome.emptyTitle")}</h2>
                    <p className="text-xs text-fg-muted max-w-sm">
                      {t("welcome.emptyDescription")}
                    </p>
                  </div>
                  <button type="button" onClick={() => onOpenConnectModal("new")} className={`${primaryBtn} mt-1`}>
                    <Plus className="w-3.5 h-3.5" />
                    {t("welcome.newConnection")}
                  </button>
                  <button type="button" onClick={() => useUIStore.getState().requestDemo()} className={ghostBtn}>
                    <FlaskConical className="w-3.5 h-3.5" />
                    {t("welcome.orTryDemo")}
                  </button>
                </section>
              )
            ) : (
              <section aria-label={t("welcome.savedConnectionsAria")} className="flex flex-col gap-4">
                <div className="flex items-center gap-2">
                  <div className="relative flex-1">
                    <Search className="absolute left-2.5 top-1/2 -translate-y-1/2 w-3.5 h-3.5 text-fg-subtle pointer-events-none" />
                    <input
                      ref={searchRef}
                      type="search"
                      value={query}
                      onChange={(e) => setQuery(e.target.value)}
                      onKeyDown={handleSearchKeyDown}
                      placeholder={t("welcome.searchPlaceholder", { count: savedProfiles.length })}
                      aria-label={t("welcome.searchAria")}
                      spellCheck={false}
                      className={`${inputClass} pl-8 pr-8 py-2 [&::-webkit-search-cancel-button]:hidden`}
                    />
                    <span className="absolute right-2 top-1/2 -translate-y-1/2 flex">
                      {query ? (
                        <button
                          type="button"
                          onClick={() => {
                            setQuery("");
                            searchRef.current?.focus();
                          }}
                          className="p-0.5 rounded text-fg-subtle hover:text-fg"
                          aria-label={t("welcome.clearSearchAria")}
                        >
                          <X className="w-3.5 h-3.5" />
                        </button>
                      ) : (
                        <Kbd>/</Kbd>
                      )}
                    </span>
                  </div>
                  <div role="group" aria-label={t("welcome.viewModeAria")} className="flex shrink-0 rounded-md border border-line bg-surface p-0.5">
                    {([["cards", LayoutGrid, t("welcome.viewCards")], ["list", List, t("welcome.viewList")]] as const).map(([mode, Icon, label]) => (
                      <button
                        key={mode}
                        type="button"
                        onClick={() => changeViewMode(mode)}
                        aria-pressed={viewMode === mode}
                        title={t("welcome.viewModeTitle", { mode: label.toLowerCase() })}
                        className={`p-1.5 rounded ${viewMode === mode ? "bg-raised text-fg" : "text-fg-subtle hover:text-fg"}`}
                      >
                        <Icon className="w-3.5 h-3.5" />
                      </button>
                    ))}
                  </div>
                </div>

                <div ref={listRef} className="flex flex-col gap-6">
                  {recentProfiles.length > 0 && (
                    <section data-home-panel="recent" aria-label={t("welcome.recentAria")}>
                      <h2 className={`${sectionLabel} px-1 mb-1.5`}>{t("welcome.recentTitle")}</h2>
                      <ul
                        data-home-connections={viewMode}
                        className={viewMode === "list" ? "rounded-lg border border-line bg-surface overflow-hidden divide-y divide-line" : undefined}
                      >
                        {recentProfiles.map(renderConnection)}
                      </ul>
                    </section>
                  )}
                  {matchCount === 0 ? (
                    <div className="rounded-lg border border-line bg-surface px-4 py-8 text-center">
                      <p className="text-xs text-fg">{t("welcome.noMatches", { query: query.trim() })}</p>
                      <p className="mt-1 text-[11px] text-fg-muted">{t("welcome.noMatchesHint")}</p>
                    </div>
                  ) : (
                    groups.map((group) => {
                      const key = group.folder ?? "";
                      const isCollapsed = !isSearching && collapsedFolders.includes(key);
                      return (
                        <div
                          key={key || "__none__"}
                          data-home-folder-group={hasFolders ? "true" : undefined}
                          data-drop-target={dropTarget === key ? "true" : undefined}
                          className={
                            `rounded-lg transition-colors ${dropTarget === key ? "bg-accent-soft ring-1 ring-accent" : ""}`
                          }
                          onDragOver={(e) => {
                            if (!e.dataTransfer.types.includes("application/x-pyro-connection")) return;
                            e.preventDefault();
                            setDropTarget(key);
                          }}
                          onDragLeave={(e) => {
                            if (e.currentTarget.contains(e.relatedTarget as Node | null)) return;
                            setDropTarget((t) => (t === key ? null : t));
                          }}
                          onDrop={(e) => {
                            e.preventDefault();
                            setDropTarget(null);
                            const id = e.dataTransfer.getData("application/x-pyro-connection");
                            if (id) void moveConnection(id, group.folder);
                          }}
                        >
                          {hasFolders ? (
                            renderFolderHeader(group.folder, key, group.connections.length, isCollapsed)
                          ) : (isSearching || recentProfiles.length > 0) && (
                            <div className={`${sectionLabel} px-1 mb-1.5`}>
                              {isSearching
                                ? t("welcome.searchCount", { matches: matchCount, total: savedProfiles.length })
                                : t("welcome.allConnections")}
                            </div>
                          )}
                          {!isCollapsed && (
                            <div
                              data-home-folder-body={hasFolders ? "true" : undefined}
                              className={hasFolders ? "pt-1.5" : undefined}
                            >
                              <ul
                                data-home-connections={viewMode}
                                className={
                                  viewMode === "list"
                                    ? "rounded-lg border border-line bg-surface overflow-hidden divide-y divide-line"
                                    : undefined
                                }
                              >
                                {group.connections.map(renderConnection)}
                              </ul>
                            </div>
                          )}
                        </div>
                      );
                    })
                  )}
                </div>

                <p className="hidden sm:flex flex-wrap items-center gap-x-3 gap-y-1 px-1 text-[11px] text-fg-subtle">
                  <span className="inline-flex items-center gap-1"><Kbd>↑</Kbd><Kbd>↓</Kbd> {t("welcome.kbdNavigate")}</span>
                  <span className="inline-flex items-center gap-1"><Kbd>Enter</Kbd> {t("welcome.kbdConnect")}</span>
                  <span className="inline-flex items-center gap-1"><Kbd>F2</Kbd> {t("welcome.kbdEdit")}</span>
                  <span className="inline-flex items-center gap-1"><Kbd>{t("welcome.kbdDelKey")}</Kbd> {t("welcome.kbdDelete")}</span>
                  {hasFolders && <span>{t("welcome.dragToFolderHint")}</span>}
                </p>
              </section>
            )}
            </div>
          </div>
        )}
      </div>

      <ConfirmModal
        isOpen={!!profileToDelete}
        title={t("welcome.deleteConfirmTitle")}
        message={t("welcome.deleteConfirmMessage", { name: profileToDelete?.name })}
        details={t("welcome.deleteConfirmDetails")}
        confirmText={t("welcome.deleteConfirmButton")}
        variant="danger"
        onConfirm={executeDeleteProfile}
        onClose={() => setProfileToDelete(null)}
      />

      <ConfirmModal
        isOpen={!!prodProfileToConfirm}
        title={t("welcome.prodConfirmTitle")}
        message={t("welcome.prodConfirmMessage", { name: prodProfileToConfirm?.name })}
        details={t("welcome.prodConfirmDetails")}
        confirmText={t("welcome.prodConfirmButton")}
        variant="danger"
        icon="alert"
        onConfirm={handleConfirmProdConnect}
        onClose={() => setProdProfileToConfirm(null)}
      />
    </div>
  );
};
