import React, { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { useTranslation } from "react-i18next";
import {
  CheckCircle2,
  Code2,
  FolderOpen,
  Info,
  Keyboard,
  Network,
  Palette,
  RotateCcw,
  Search,
  ShieldCheck,
  Sparkles,
  Table2,
  X,
  type LucideIcon,
} from "lucide-react";
import { useUIStore, type SettingsSection } from "../stores/uiStore";
import { AiSettingsForm } from "./AiSettingsForm";
import { SaveTunnelScriptModal, type TunnelScriptKind } from "./SaveTunnelScriptModal";
import { ShortcutsTable, useShortcuts } from "./ShortcutsModal";
import { WorkspaceSettings } from "./WorkspaceSettings";
import { Highlight, SettingGroup, SettingRow } from "./settings/controls";
import { GridPreview } from "./settings/GridPreview";
import type { PendingForm } from "./settings/pendingForm";
import { matchesQuery } from "./settings/searchText";
import { useSettingItems, type SettingItem } from "./settings/useSettingItems";
import { ghostBtn, iconBtn, secondaryBtn } from "./ui/styles";

interface SettingsModalProps {
  isOpen: boolean;
  onClose: () => void;
}

const NAVIGATION: { group: "app" | "work" | "services"; sections: [SettingsSection, LucideIcon][] }[] = [
  { group: "app", sections: [["appearance", Palette], ["shortcuts", Keyboard], ["about", Info]] },
  { group: "work", sections: [["editor", Code2], ["grid", Table2], ["safety", ShieldCheck]] },
  { group: "services", sections: [["workspace", FolderOpen], ["ai", Sparkles], ["tunnel", Network]] },
];
const SECTION_ORDER = NAVIGATION.flatMap((n) => n.sections.map(([id]) => id));

/** Sections with drafts of their own and a Save button. */
type DraftSection = "ai" | "workspace";

/** Rows of a section grouped by heading, keeping their order. */
function byGroup(items: SettingItem[]): [string | undefined, SettingItem[]][] {
  const groups = new Map<string | undefined, SettingItem[]>();
  for (const item of items) groups.set(item.group, [...(groups.get(item.group) ?? []), item]);
  return [...groups];
}

export const SettingsModal: React.FC<SettingsModalProps> = ({ isOpen, onClose }) =>
  isOpen ? <SettingsDialog onClose={onClose} /> : null;

const SettingsDialog: React.FC<{ onClose: () => void }> = ({ onClose }) => {
  const { t } = useTranslation(["settings", "common"]);
  const initialSection = useUIStore((s) => s.settingsModalInitialTab);
  const showConfirm = useUIStore((s) => s.showConfirm);

  const [section, setSection] = useState<SettingsSection>(initialSection);
  const [query, setQuery] = useState("");
  const [savedNotice, setSavedNotice] = useState(false);
  const [tunnelScript, setTunnelScript] = useState<TunnelScriptKind | null>(null);
  const [version, setVersion] = useState(__APP_VERSION__);
  const [dirty, setDirty] = useState<Record<DraftSection, boolean>>({ ai: false, workspace: false });
  // Forms with drafts stay mounted once visited, so changing section keeps what was typed.
  const [visited, setVisited] = useState<Set<SettingsSection>>(() => new Set([initialSection]));

  const dialogRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const noticeTimer = useRef<number | undefined>(undefined);
  const aiRef = useRef<PendingForm>(null);
  const workspaceRef = useRef<PendingForm>(null);
  const titleId = useId();
  const descriptionId = useId();

  const goTo = useCallback((next: SettingsSection) => {
    setQuery("");
    setSection(next);
    setVisited((v) => (v.has(next) ? v : new Set(v).add(next)));
  }, []);

  useEffect(() => goTo(initialSection), [initialSection, goTo]);

  useEffect(() => {
    contentRef.current?.scrollTo?.({ top: 0 });
  }, [section, query]);

  useEffect(() => {
    let isMounted = true;
    void getVersion()
      .then((v) => {
        if (isMounted) setVersion(v);
      })
      .catch(() => {
        // En navegador/Vite se conserva la versión de package.json inyectada por Vite.
      });
    return () => {
      isMounted = false;
      window.clearTimeout(noticeTimer.current);
    };
  }, []);

  useEffect(() => {
    previousFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const frame = window.requestAnimationFrame(() => {
      const dialog = dialogRef.current;
      const target = dialog?.querySelector<HTMLElement>('[data-settings-navigation] button[aria-current="page"]');
      (target ?? dialog)?.focus();
    });
    return () => {
      window.cancelAnimationFrame(frame);
      if (previousFocusRef.current?.isConnected && !previousFocusRef.current.hasAttribute("disabled")) {
        previousFocusRef.current.focus();
      }
    };
  }, []);

  const onSaved = useCallback(() => {
    setSavedNotice(true);
    window.clearTimeout(noticeTimer.current);
    noticeTimer.current = window.setTimeout(() => setSavedNotice(false), 2000);
  }, []);
  const onAiDirty = useCallback((ai: boolean) => setDirty((d) => (d.ai === ai ? d : { ...d, ai })), []);
  const onWorkspaceDirty = useCallback(
    (workspace: boolean) => setDirty((d) => (d.workspace === workspace ? d : { ...d, workspace })),
    [],
  );

  /** Closes the dialog and runs `next`, asking first when a form has unsaved changes. */
  const leave = (next?: () => void) => {
    const exit = () => {
      onClose();
      next?.();
    };
    const pending = (["ai", "workspace"] as const).filter((s) => dirty[s]);
    if (pending.length === 0) {
      exit();
      return;
    }
    showConfirm({
      title: t("settings:pending.title"),
      message: t("settings:pending.message", { sections: pending.map((s) => t(`settings:tabs.${s}`)).join(", ") }),
      variant: "warning",
      icon: "alert",
      confirmText: t("settings:pending.save"),
      cancelText: t("settings:pending.keep"),
      defaultAction: "confirm",
      secondaryAction: { text: t("settings:pending.discard"), danger: true, onClick: exit },
      onConfirm: () => {
        void (async () => {
          for (const s of pending) {
            const form = s === "ai" ? aiRef.current : workspaceRef.current;
            // The form explained the problem: stay, on the section that has it.
            if (form && !(await form.save())) {
              goTo(s);
              return;
            }
          }
          exit();
        })();
      },
    });
  };
  const leaveRef = useRef(leave);
  leaveRef.current = leave;

  // Escape también debe funcionar si el foco quedó fuera del panel
  // (p. ej. el botón enfocado se deshabilitó). Solo atiende el diálogo superior.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const panel = dialogRef.current;
      if (!panel || panel.contains(document.activeElement)) return;
      const dialogs = document.querySelectorAll('[role="dialog"][aria-modal="true"]');
      if (dialogs[dialogs.length - 1] !== panel) return;
      e.preventDefault();
      leaveRef.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const items = useSettingItems({ version, onSaved, leave, saveTunnelScript: setTunnelScript });
  const searching = query.trim() !== "";
  const allShortcuts = useShortcuts("");
  const foundShortcuts = useShortcuts(query);

  const found = useMemo(
    () =>
      searching
        ? items.filter((i) => matchesQuery(query, i.title, i.description, i.keywords, i.group, t(`settings:tabs.${i.section}`)))
        : [],
    [items, query, searching, t],
  );
  const countIn = (s: SettingsSection) =>
    s === "shortcuts" ? foundShortcuts.length : found.filter((i) => i.section === s).length;

  const sectionItems = items.filter((i) => i.section === section && !i.linkOnly);
  const resettable = sectionItems.filter((i) => i.reset?.changed);

  const confirmReset = () =>
    showConfirm({
      title: t("settings:reset.title", { section: t(`settings:tabs.${section}`) }),
      message: t("settings:reset.message"),
      details: resettable.map((i) => `${i.title}: ${i.reset!.from} → ${i.reset!.to}`).join("\n"),
      variant: "warning",
      icon: "alert",
      confirmText: t("settings:reset.confirm"),
      defaultAction: "cancel",
      onConfirm: () => {
        resettable.forEach((i) => i.reset!.run());
        onSaved();
      },
    });

  const renderRow = (item: SettingItem) => (
    <SettingRow
      key={item.id}
      title={<Highlight text={item.title} query={query} />}
      description={item.description && <Highlight text={item.description} query={query} />}
      badge={
        item.reset?.changed && (
          <span
            className="ml-2 inline-flex items-center gap-1 text-[11px] font-normal text-accent-text"
            title={t("settings:changedTitle", { value: item.reset.to })}
          >
            <span className="w-1.5 h-1.5 rounded-full bg-accent" />
            {t("settings:changed")}
          </span>
        )
      }
    >
      {item.linkOnly ? (
        <button type="button" className={secondaryBtn} onClick={() => goTo(item.section)}>
          {t("settings:search.goTo")}
        </button>
      ) : (
        item.control
      )}
    </SettingRow>
  );

  const hasOwnForm = section === "ai" || section === "workspace";
  const showForm = (s: DraftSection) => !searching && section === s;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-4 bg-black/60 animate-in fade-in duration-150 pyro-settings-overlay"
      onClick={(e) => { if (e.target === e.currentTarget) leave(); }}
    >
      <div
        ref={dialogRef}
        className="pyro-settings-modal w-full max-w-[960px] h-[min(680px,90vh)] bg-surface border border-line rounded-xl shadow-modal overflow-hidden flex zoom-in-95"
        data-settings-layout
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          e.stopPropagation();
          if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "f") {
            e.preventDefault();
            searchRef.current?.focus();
            searchRef.current?.select();
            return;
          }
          if (e.key === "Escape") {
            e.preventDefault();
            // The first Escape leaves the search; the next one, the dialog.
            if (searching) setQuery("");
            else leave();
            return;
          }
          if (e.key !== "Tab") return;
          const focusables = Array.from(e.currentTarget.querySelectorAll<HTMLElement>(
            'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
          )).filter((el) => el.offsetParent !== null);
          if (!focusables.length) {
            e.preventDefault();
            e.currentTarget.focus();
          } else if (!e.currentTarget.contains(document.activeElement)) {
            e.preventDefault();
            (e.shiftKey ? focusables[focusables.length - 1] : focusables[0]).focus();
          } else if (e.shiftKey && document.activeElement === focusables[0]) {
            e.preventDefault();
            focusables[focusables.length - 1].focus();
          } else if (!e.shiftKey && document.activeElement === focusables[focusables.length - 1]) {
            e.preventDefault();
            focusables[0].focus();
          }
        }}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={descriptionId}
      >
        {/* Title, search and sections */}
        <div className="pyro-settings-side w-60 shrink-0 flex flex-col border-r border-line">
          <div className="px-4 pt-4 pb-2 space-y-3 shrink-0">
            <h2 id={titleId} className="text-sm font-semibold text-fg">{t("settings:title")}</h2>
            <p id={descriptionId} className="sr-only">{t("settings:subtitle")}</p>
            <div className="relative">
              <Search className="w-3.5 h-3.5 text-fg-subtle absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                ref={searchRef}
                type="text"
                data-settings-search
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={t("settings:search.placeholder")}
                aria-label={t("settings:search.placeholder")}
                className="w-full pl-8 pr-8 py-1.5 rounded-md text-xs bg-canvas border border-line-strong text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent transition-colors"
              />
              {query && (
                <button
                  type="button"
                  onClick={() => {
                    setQuery("");
                    searchRef.current?.focus();
                  }}
                  aria-label={t("settings:search.clear")}
                  title={t("settings:search.clear")}
                  className="absolute right-1 top-1/2 -translate-y-1/2 p-1 rounded text-fg-muted hover:text-fg"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              )}
            </div>
          </div>
          <nav
            className="pyro-settings-nav flex-1 min-h-0 overflow-y-auto px-2.5 pb-3"
            data-settings-navigation
            aria-label={t("settings:navAriaLabel")}
          >
            {NAVIGATION.map(({ group, sections }) => (
              <div key={group} className="pyro-settings-nav-group">
                <div className="px-2.5 pt-3 pb-1 text-[11px] text-fg-subtle">{t(`settings:groups.${group}`)}</div>
                {sections.map(([id, Icon]) => {
                  const isCurrent = !searching && section === id;
                  const hits = searching ? countIn(id) : 0;
                  return (
                    <button
                      key={id}
                      type="button"
                      data-section={id}
                      aria-current={isCurrent ? "page" : undefined}
                      onClick={() => goTo(id)}
                      className={`w-full flex items-center gap-2.5 px-2.5 py-1.5 rounded-md text-xs text-left border-l-2 transition-colors ${
                        isCurrent
                          ? "border-accent text-fg font-medium"
                          : `border-transparent hover:text-fg hover:bg-hover ${searching && hits === 0 ? "text-fg-subtle" : "text-fg-muted"}`
                      }`}
                    >
                      <Icon className="w-4 h-4 shrink-0" />
                      <span className="flex-1">{t(`settings:tabs.${id}`)}</span>
                      {hits > 0 && <span className="text-[11px] text-accent-text tabular-nums">{hits}</span>}
                      {(id === "ai" || id === "workspace") && dirty[id] && (
                        <span
                          role="img"
                          aria-label={t("settings:pending.dot")}
                          title={t("settings:pending.dot")}
                          className="w-1.5 h-1.5 rounded-full bg-accent"
                        />
                      )}
                    </button>
                  );
                })}
              </div>
            ))}
          </nav>
          <p className="pyro-settings-note px-5 py-3 text-[11px] text-fg-subtle shrink-0">{!hasOwnForm && t("settings:autosave")}</p>
        </div>

        {/* Section or search results */}
        <div className="flex-1 min-w-0 flex flex-col">
          <div className="flex items-center gap-2 pl-6 pr-4 pt-3.5 pb-3 shrink-0">
            <h3 className="flex-1 min-w-0 truncate text-[15px] font-semibold text-fg">
              {searching ? t("settings:search.results", { query: query.trim() }) : t(`settings:tabs.${section}`)}
            </h3>
            <span role="status" aria-live="polite" className="text-[11px] text-success">
              {savedNotice && (
                <span className="flex items-center gap-1">
                  <CheckCircle2 className="w-3 h-3" /> {t("common:status.saved")}
                </span>
              )}
            </span>
            {!searching && resettable.length > 0 && (
              <button type="button" className={ghostBtn} onClick={confirmReset}>
                <RotateCcw className="w-3.5 h-3.5" /> {t("settings:reset.button")}
              </button>
            )}
            <button type="button" onClick={() => leave()} className={iconBtn} aria-label={t("settings:closeLabel")} title={t("settings:closeLabel")}>
              <X className="w-4 h-4" />
            </button>
          </div>

          {visited.has("ai") && (
            <div className="flex-1 min-h-0" hidden={!showForm("ai")}>
              <AiSettingsForm ref={aiRef} onDirtyChange={onAiDirty} onSaved={onSaved} />
            </div>
          )}
          {visited.has("workspace") && (
            <div className="flex-1 min-h-0 overflow-y-auto px-6 pb-6" hidden={!showForm("workspace")}>
              <WorkspaceSettings ref={workspaceRef} onDirtyChange={onWorkspaceDirty} />
            </div>
          )}

          {(searching || !hasOwnForm) && (
            <div ref={contentRef} className="pyro-settings-content flex-1 min-h-0 overflow-y-auto px-6 pb-6 space-y-5">
              {searching ? (
                <>
                  {SECTION_ORDER.filter((s) => found.some((i) => i.section === s)).map((s) => (
                    <SettingGroup key={s} title={t(`settings:tabs.${s}`)}>
                      {found.filter((i) => i.section === s).map(renderRow)}
                    </SettingGroup>
                  ))}
                  {foundShortcuts.length > 0 && <ShortcutsTable shortcuts={foundShortcuts} />}
                  {found.length === 0 && foundShortcuts.length === 0 && (
                    <p className="py-10 text-center text-xs text-fg-muted">{t("settings:search.empty", { query: query.trim() })}</p>
                  )}
                </>
              ) : (
                <>
                  {section === "grid" && <GridPreview />}
                  {section === "tunnel" && <p className="text-xs text-fg-muted leading-relaxed">{t("settings:tunnel.hint")}</p>}
                  {section === "shortcuts" ? (
                    <ShortcutsTable shortcuts={allShortcuts} />
                  ) : (
                    byGroup(sectionItems).map(([group, rows]) => (
                      <SettingGroup key={group ?? section} title={group}>
                        {rows.map(renderRow)}
                      </SettingGroup>
                    ))
                  )}
                </>
              )}
            </div>
          )}
        </div>
      </div>
      <SaveTunnelScriptModal
        isOpen={tunnelScript !== null}
        onClose={() => setTunnelScript(null)}
        kind={tunnelScript ?? "mysql"}
      />
    </div>
  );
};
