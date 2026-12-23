import { useCallback, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, ChevronDown, Edit2, Loader2, LogOut, Plus, Search } from "lucide-react";
import { inputClass, menuIcon, menuItem, menuSeparator } from "../ui/styles";
import { engineLabel } from "../connection/EngineChip";
import { connectionAddress, fileName } from "../connectionTransport";
import { connectionStorage } from "../../services/connectionStorage";
import { useConnectionStore } from "../../stores/connectionStore";
import { useUIStore } from "../../stores/uiStore";
import { useWorkspaceStore } from "../../stores/workspaceStore";
import { activeSavedConnectionId, connectionEngine, type EnvironmentTag, type SavedConnection } from "../../types/database";
import { useDismiss } from "./useDismiss";

const ENV_DOTS: Record<EnvironmentTag, string> = {
  local: "bg-success",
  development: "bg-info",
  staging: "bg-warning",
  production: "bg-danger",
};

const SEARCH_FROM = 7;

interface ConnectionSwitcherProps {
  /** Leaves the current connection and opens this one. */
  onSwitch: (profile: SavedConnection) => void;
  onDisconnect: () => void;
}

/** Current connection at the top of the explorer, with the saved ones one click away. */
export function ConnectionSwitcher({ onSwitch, onDisconnect }: ConnectionSwitcherProps) {
  const { t } = useTranslation("shell");
  const config = useConnectionStore((s) => s.connectionStatus.config);
  const isConnecting = useConnectionStore((s) => s.isConnecting);
  const openConnectModal = useUIStore((s) => s.openConnectModal);
  const profilesVersion = useUIStore((s) => s.profilesVersion);
  const workspaceVersion = useWorkspaceStore((s) => s.version);
  const [isOpen, setIsOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const ref = useRef<HTMLDivElement>(null);
  const close = useCallback(() => {
    setIsOpen(false);
    setFilter("");
  }, []);
  useDismiss(ref, isOpen, close);

  const profiles = useMemo(
    () =>
      [...connectionStorage.getSavedConnections()].sort((a, b) => (b.lastConnectedAt ?? 0) - (a.lastConnectedAt ?? 0)),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [isOpen, profilesVersion, workspaceVersion],
  );
  const activeId = activeSavedConnectionId(config);
  const active = profiles.find((p) => p.id === activeId);
  const savedName = config && ("savedConnectionName" in config ? config.savedConnectionName : undefined);
  const environment = config?.environment ?? active?.environment ?? "local";
  const term = filter.trim().toLowerCase();
  const matches = term
    ? profiles.filter((p) => `${p.name} ${engineLabel(connectionEngine(p))} ${connectionAddress(p)} ${p.folder ?? ""}`.toLowerCase().includes(term))
    : profiles;

  return (
    <div ref={ref} data-connection-switcher className="relative flex-1 min-w-0">
      <button
        type="button"
        onClick={() => (isOpen ? close() : setIsOpen(true))}
        disabled={isConnecting}
        aria-expanded={isOpen}
        title={t("sidebar.connection.switchTitle")}
        className="w-full flex items-center gap-2 px-2 py-1.5 rounded-md text-left hover:bg-hover focus:outline-none focus-visible:ring-1 focus-visible:ring-accent"
      >
        <span className={`w-2 h-2 rounded-full shrink-0 ${ENV_DOTS[environment]}`} aria-hidden />
        <span className="flex-1 min-w-0">
          <span className="block truncate text-xs font-semibold text-fg">{savedName || active?.name || fileName(config?.file_path) || config?.host}</span>
          <span className="block truncate text-[11px] text-fg-muted">
            {engineLabel(connectionEngine(config))} ·{" "}
            <span className={environment === "production" ? "font-semibold text-danger" : undefined}>{t(`welcome.env.${environment}`)}</span>
          </span>
        </span>
        {isConnecting ? (
          <Loader2 className="w-3.5 h-3.5 animate-spin text-fg-muted shrink-0" />
        ) : (
          <ChevronDown className="w-3.5 h-3.5 text-fg-muted shrink-0" />
        )}
      </button>

      {isOpen && (
        <div className="absolute left-0 top-full mt-1 z-40 w-full min-w-[260px] rounded-lg text-xs border border-line bg-raised shadow-pop overflow-hidden">
          {profiles.length >= SEARCH_FROM && (
            <div className="relative p-1.5 border-b border-line">
              <Search className="w-3.5 h-3.5 absolute left-3.5 top-1/2 -translate-y-1/2 text-fg-subtle pointer-events-none" />
              <input
                autoFocus
                type="text"
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
                placeholder={t("sidebar.connection.searchPlaceholder")}
                aria-label={t("sidebar.connection.searchPlaceholder")}
                className={`${inputClass} pl-7`}
              />
            </div>
          )}
          <div className="max-h-[min(320px,50vh)] overflow-y-auto py-1">
            {matches.map((profile) => (
              <button
                key={profile.id}
                type="button"
                data-connection-option={profile.id}
                aria-current={profile.id === activeId || undefined}
                onClick={() => {
                  close();
                  if (profile.id !== activeId) onSwitch(profile);
                }}
                className={`${menuItem} focus:outline-none focus-visible:bg-hover`}
              >
                <span
                  className={`w-2 h-2 rounded-full shrink-0 ${ENV_DOTS[profile.environment ?? "local"]}`}
                  title={t(`welcome.env.${profile.environment ?? "local"}`)}
                />
                <span className="flex-1 min-w-0">
                  <span className="block truncate">{profile.name}</span>
                  <span className="block truncate text-[11px] text-fg-muted">
                    {engineLabel(connectionEngine(profile))} · <span className="font-mono">{connectionAddress(profile)}</span>
                  </span>
                </span>
                {profile.id === activeId && <Check className="w-3.5 h-3.5 text-accent shrink-0" />}
              </button>
            ))}
            {matches.length === 0 && <p className="px-3 py-2 text-[11px] text-fg-muted">{t("sidebar.noMatches")}</p>}
          </div>
          <div className={menuSeparator} />
          <div className="pb-1">
            {active && (
              <button type="button" className={menuItem} onClick={() => { close(); openConnectModal(active); }}>
                <Edit2 className={menuIcon} />
                {t("sidebar.connection.edit")}
              </button>
            )}
            <button type="button" className={menuItem} onClick={() => { close(); openConnectModal("new"); }}>
              <Plus className={menuIcon} />
              {t("welcome.newConnection")}
            </button>
            <button type="button" className={menuItem} onClick={() => { close(); onDisconnect(); }}>
              <LogOut className={menuIcon} />
              {t("sidebar.connection.disconnect")}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
