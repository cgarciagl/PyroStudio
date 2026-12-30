import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Download, RefreshCw } from "lucide-react";
import { detectSystemLanguage, INTERFACE_LANGUAGES } from "../../i18n";
import { uiLocale } from "../../i18n/format";
import {
  CSV_PART_ROWS,
  DEFAULT_PREFERENCES,
  DEFAULT_SQL_FORMAT,
  FONT_SIZE_OPTIONS,
  LOG_LEVELS,
  LONG_TRANSACTION_MINUTES,
  MAX_UI_SCALE,
  MIN_UI_SCALE,
  PAGE_SIZE_OPTIONS,
  QUERY_TIMEOUT_OPTIONS,
  UI_SCALE_OPTIONS,
  usePreferenceStore,
  type AppLanguage,
  type SqlFormatOptions,
} from "../../stores/preferenceStore";
import { useUIStore, type SettingsSection } from "../../stores/uiStore";
import { useUpdaterStore } from "../../stores/updaterStore";
import { TUNNEL_SCRIPT_NAMES, type TunnelScriptKind } from "../SaveTunnelScriptModal";
import { FontSizeCombo } from "../ui/FontSizeCombo";
import { errorText } from "../../utils/errors";
import { primaryBtn, secondaryBtn } from "../ui/styles";
import { Segmented, SelectControl, Switch, type Option } from "./controls";

export interface SettingItem {
  id: string;
  section: SettingsSection;
  /** Heading the row is listed under inside its section. */
  group?: string;
  title: string;
  description?: string;
  /** Extra words the search also matches. */
  keywords?: string;
  control?: ReactNode;
  /** Only for settings that can be reset. */
  reset?: { changed: boolean; from: string; to: string; run: () => void };
  /** Lives in a section with its own form: the search offers a link to it. */
  linkOnly?: boolean;
}

interface Actions {
  version: string;
  /** Something was stored: show the "saved" notice. */
  onSaved: () => void;
  /** Leave Settings (asking first if there are unsaved drafts) and then run `next`. */
  leave: (next: () => void) => void;
  saveTunnelScript: (kind: TunnelScriptKind) => void;
}

const TUNNEL_ENGINES: [TunnelScriptKind, string][] = [
  ["mysql", "MariaDB / MySQL"],
  ["postgres", "PostgreSQL"],
  ["sqlite", "SQLite"],
  ["oracle", "Oracle"],
  ["sqlserver", "SQL Server"],
  ["firebird", "Firebird"],
];

/** Every setting, in display order. Sections and the search both render this list. */
export function useSettingItems({ version, onSaved, leave, saveTunnelScript }: Actions): SettingItem[] {
  const { t } = useTranslation(["settings", "common", "queryEditor", "favorites"]);
  const p = usePreferenceStore();
  const updater = useUpdaterStore();
  const d = DEFAULT_PREFERENCES;
  // Kept by the system (the browsers are told where the program is), not by the preferences.
  const [browserLink, setBrowserLink] = useState(false);
  useEffect(() => {
    invoke<boolean>("get_browser_link").then((on) => setBrowserLink(on === true)).catch(() => {});
  }, []);
  const changeBrowserLink = async (enabled: boolean) => {
    try {
      await invoke("set_browser_link", { enabled });
      setBrowserLink(enabled);
      onSaved();
    } catch (error) {
      useUIStore.getState().showAlert({ title: t("settings:editor.browserLinkError"), message: errorText(error), variant: "danger", icon: "alert" });
    }
  };

  /** Builds the `reset` data and a setter that also shows the "saved" notice. */
  const bind = <T,>(value: T, original: T, set: (v: T) => void, format: (v: T) => string) => ({
    change: (v: T) => {
      set(v);
      onSaved();
    },
    reset: { changed: value !== original, from: format(value), to: format(original), run: () => set(original) },
  });
  const onOff = (v: boolean) => (v ? t("settings:on") : t("settings:off"));
  const labelOf = <T extends string | number | boolean>(options: Option<T>[]) => (v: T) =>
    options.find((o) => o.value === v)?.label ?? String(v);

  type Base = Pick<SettingItem, "id" | "section" | "group" | "title" | "description" | "keywords">;

  const toggle = (base: Base, value: boolean, original: boolean, set: (v: boolean) => void): SettingItem => {
    const { change, reset } = bind(value, original, set, onOff);
    return { ...base, reset, control: <Switch label={base.title} checked={value} onChange={change} /> };
  };
  const segmented = <T extends string | number | boolean>(
    base: Base, options: Option<T>[], value: T, original: T, set: (v: T) => void,
  ): SettingItem => {
    const { change, reset } = bind(value, original, set, labelOf(options));
    return { ...base, reset, control: <Segmented label={base.title} options={options} value={value} onChange={change} /> };
  };
  const select = <T extends string | number>(
    base: Base, options: Option<T>[], value: T, original: T, set: (v: T) => void,
  ): SettingItem => {
    // A size picked elsewhere may not be among the presets: list it too.
    const all = options.some((o) => o.value === value) ? options : [...options, { value, label: String(value) }];
    const { change, reset } = bind(value, original, set, labelOf(all));
    return { ...base, reset, control: <SelectControl label={base.title} options={all} value={value} onChange={change} /> };
  };
  const size = (
    base: Base, value: number, original: number, set: (v: number) => void,
    scale?: { min: number; max: number },
  ): SettingItem => {
    const unit = scale ? "%" : "px";
    const { change, reset } = bind(value, original, set, (v) => `${v} ${unit}`);
    return {
      ...base,
      reset,
      control: (
        <FontSizeCombo
          value={value}
          presets={scale ? UI_SCALE_OPTIONS : FONT_SIZE_OPTIONS}
          defaultSize={original}
          unit={unit}
          min={scale?.min}
          max={scale?.max}
          inputLabel={`${base.title}. ${scale ? t("settings:appearance.uiScaleInput", scale) : ""}`.trim()}
          onChange={change}
        />
      ),
    };
  };
  const button = (label: string, onClick: () => void, disabled = false) => (
    <button type="button" className={secondaryBtn} onClick={onClick} disabled={disabled}>
      {label}
    </button>
  );
  const format = <K extends keyof SqlFormatOptions>(
    key: K, title: string, options: Option<SqlFormatOptions[K] & (string | number | boolean)>[],
  ): SettingItem =>
    segmented(
      { id: `format.${key}`, section: "editor", group: t("settings:editor.format"), title, keywords: t("settings:editor.formatKeywords") },
      options,
      p.sqlFormat[key] as SqlFormatOptions[K] & (string | number | boolean),
      DEFAULT_SQL_FORMAT[key] as SqlFormatOptions[K] & (string | number | boolean),
      (v) => p.setSqlFormat({ [key]: v } as Partial<SqlFormatOptions>),
    );
  const link = (section: SettingsSection, id: string, title: string, description?: string): SettingItem => ({
    id: `${section}.${id}`, section, title, description, linkOnly: true,
  });

  const number = (n: number) => n.toLocaleString(uiLocale());
  const caseOptions: Option<"upper" | "lower" | "preserve">[] = [
    { value: "upper", label: t("queryEditor:sqlFormat.caseUpper") },
    { value: "lower", label: t("queryEditor:sqlFormat.caseLower") },
    { value: "preserve", label: t("queryEditor:sqlFormat.casePreserve") },
  ];
  const timeoutLabel = (sec: number) =>
    sec === 0
      ? t("settings:editor.timeoutNone")
      : sec % 60 === 0
        ? t("settings:editor.minutes", { value: sec / 60 })
        : t("settings:editor.seconds", { value: sec });

  const writing = t("settings:editor.writing");
  const running = t("settings:editor.running");
  const view = t("settings:grid.view");
  const before = t("settings:safety.before");
  const editing = t("settings:safety.editing");
  const updates = t("settings:about.updates");
  const help = t("settings:about.help");

  const updateBusy = updater.status === "checking" || updater.status === "downloading";
  const updateStatus = {
    checking: t("settings:about.updateChecking"),
    "up-to-date": t("settings:about.updateUpToDate"),
    available: updater.availableUpdate
      ? `${t("settings:about.updateAvailable")} v${updater.availableUpdate.version}`
      : undefined,
    downloading: t("settings:updateModal.downloading"),
    error: updater.error || t("settings:about.updateErrorFallback"),
  }[updater.status as string] ?? t("settings:about.updateIdle");

  return [
    // ── Appearance and language ──
    segmented(
      { id: "theme", section: "appearance", title: t("settings:appearance.theme"), description: t("settings:appearance.themeHint"), keywords: t("settings:appearance.themeKeywords") },
      [
        { value: "dark", label: t("settings:appearance.themes.dark") },
        { value: "light", label: t("settings:appearance.themes.light") },
        { value: "system", label: t("settings:appearance.themes.system") },
      ],
      p.theme, d.theme, p.setTheme,
    ),
    {
      // Not resettable: going back to the system language would be a surprise.
      id: "language",
      section: "appearance",
      title: t("settings:appearance.language"),
      description: t("settings:appearance.languageHint", { detected: t(`common:languages.${detectSystemLanguage()}`) }),
      keywords: "language idioma english espanol portugues",
      control: (
        <Segmented<AppLanguage>
          label={t("settings:appearance.language")}
          options={([...INTERFACE_LANGUAGES, "system"] as AppLanguage[]).map((l) => ({ value: l, label: t(`common:languages.${l}`) }))}
          value={p.language}
          onChange={(l) => {
            p.setLanguage(l);
            onSaved();
          }}
        />
      ),
    },
    size(
      { id: "uiScale", section: "appearance", title: t("settings:appearance.uiScale"), description: t("settings:appearance.uiScaleHint"), keywords: t("settings:appearance.uiScaleKeywords") },
      p.uiScale, d.uiScale, p.setUiScale, { min: MIN_UI_SCALE, max: MAX_UI_SCALE },
    ),

    // ── SQL editor ──
    size(
      { id: "editorFontSize", section: "editor", group: writing, title: t("settings:editor.fontSize"), description: t("settings:editor.fontSizeHint"), keywords: t("settings:editor.fontKeywords") },
      p.editorFontSize, d.editorFontSize, p.setEditorFontSize,
    ),
    toggle({ id: "lineNumbers", section: "editor", group: writing, title: t("settings:editor.lineNumbers") }, p.editorLineNumbers, d.editorLineNumbers, p.setEditorLineNumbers),
    toggle(
      { id: "autocomplete", section: "editor", group: writing, title: t("settings:editor.autocomplete"), description: t("settings:editor.autocompleteHint") },
      p.editorAutocomplete, d.editorAutocomplete, p.setEditorAutocomplete,
    ),
    {
      id: "snippets",
      section: "editor",
      group: writing,
      title: t("settings:editor.snippets"),
      description: t("settings:editor.snippetsHint"),
      control: button(t("settings:editor.manageSnippets"), () => leave(() => useUIStore.getState().openSnippetsModal())),
    },
    select(
      { id: "queryTimeout", section: "editor", group: running, title: t("settings:editor.timeout"), description: t("settings:editor.timeoutHint"), keywords: t("settings:editor.timeoutKeywords") },
      QUERY_TIMEOUT_OPTIONS.map((sec) => ({ value: sec, label: timeoutLabel(sec) })),
      p.queryTimeoutSec, d.queryTimeoutSec, p.setQueryTimeoutSec,
    ),
    format("keywordCase", t("queryEditor:sqlFormat.keywords"), caseOptions),
    format("functionCase", t("queryEditor:sqlFormat.functions"), caseOptions),
    format("indent", t("queryEditor:sqlFormat.indent"), [
      { value: "2", label: t("queryEditor:sqlFormat.indent2") },
      { value: "4", label: t("queryEditor:sqlFormat.indent4") },
      { value: "tab", label: t("queryEditor:sqlFormat.indentTab") },
    ]),
    format("listStyle", t("queryEditor:sqlFormat.columnLists"), [
      { value: "compact", label: t("queryEditor:sqlFormat.listCompact") },
      { value: "onePerLine", label: t("queryEditor:sqlFormat.listOnePerLine") },
    ]),
    format("logicalOperatorNewline", t("queryEditor:sqlFormat.andOr"), [
      { value: "before", label: t("queryEditor:sqlFormat.andOrBefore") },
      { value: "after", label: t("queryEditor:sqlFormat.andOrAfter") },
    ]),
    format("linesBetweenQueries", t("queryEditor:sqlFormat.linesBetween"), [1, 2, 3].map((n) => ({ value: n, label: String(n) }))),
    format("denseOperators", t("queryEditor:sqlFormat.operators"), [
      { value: false, label: "a = b" },
      { value: true, label: "a=b" },
    ]),
    {
      id: "browserLink", section: "editor", group: t("settings:editor.browser"),
      title: t("settings:editor.browserLink"), description: t("settings:editor.browserLinkHint"), keywords: t("settings:editor.browserLinkKeywords"),
      control: <Switch label={t("settings:editor.browserLink")} checked={browserLink} onChange={(on) => void changeBrowserLink(on)} />,
    },

    // ── Grid and export ──
    size(
      { id: "gridFontSize", section: "grid", group: view, title: t("settings:grid.fontSize"), description: t("settings:grid.fontSizeHint"), keywords: t("settings:editor.fontKeywords") },
      p.gridFontSize, d.gridFontSize, p.setGridFontSize,
    ),
    segmented(
      { id: "gridDensity", section: "grid", group: view, title: t("settings:grid.density"), keywords: t("settings:grid.densityKeywords") },
      (["compact", "normal", "comfortable"] as const).map((v) => ({ value: v, label: t(`settings:grid.densities.${v}`) })),
      p.gridDensity, d.gridDensity, p.setGridDensity,
    ),
    select(
      { id: "pageSize", section: "grid", group: view, title: t("settings:grid.pageSize"), keywords: t("settings:grid.pageSizeKeywords") },
      PAGE_SIZE_OPTIONS.map((n) => ({ value: n, label: number(n) })),
      p.defaultPageSize, d.defaultPageSize, p.setDefaultPageSize,
    ),
    toggle(
      { id: "infiniteScroll", section: "grid", group: view, title: t("settings:grid.infiniteScroll"), description: t("settings:grid.infiniteScrollHint"), keywords: t("settings:grid.infiniteScrollKeywords") },
      p.infiniteScroll, d.infiniteScroll, p.setInfiniteScroll,
    ),
    select(
      { id: "csvSplit", section: "grid", group: t("settings:grid.export"), title: t("settings:grid.csvSplit"), description: t("settings:grid.csvSplitHint"), keywords: t("settings:grid.csvKeywords") },
      CSV_PART_ROWS.map((n) => ({ value: n, label: n === 0 ? t("settings:grid.csvSingleFile") : t("settings:grid.csvRows", { rows: number(n) }) })),
      p.csvPartRows, d.csvPartRows, p.setCsvPartRows,
    ),

    // ── Safety ──
    toggle(
      { id: "safeMode", section: "safety", group: before, title: t("settings:safety.safeMode"), description: t("settings:safety.safeModeHint") },
      p.safeModeEnabled, d.safeModeEnabled, p.setSafeMode,
    ),
    toggle(
      { id: "production", section: "safety", group: before, title: t("settings:safety.production"), description: t("settings:safety.productionHint"), keywords: "prod" },
      p.confirmProductionActions, d.confirmProductionActions, p.setConfirmProductionActions,
    ),
    segmented(
      {
        id: "noPrimaryKey", section: "safety", group: editing, title: t("settings:safety.noPk"),
        description: p.noPrimaryKeyMode === "block" ? t("settings:safety.noPkBlockHint") : t("settings:safety.noPkAllowHint"),
        keywords: t("settings:safety.noPkKeywords"),
      },
      [
        { value: "use_all_columns", label: t("settings:safety.noPkAllow") },
        { value: "block", label: t("settings:safety.noPkBlock") },
      ],
      p.noPrimaryKeyMode, d.noPrimaryKeyMode, p.setNoPrimaryKeyMode,
    ),
    select(
      { id: "longTransaction", section: "safety", group: editing, title: t("settings:safety.longTx"), description: t("settings:safety.longTxHint"), keywords: t("settings:safety.longTxKeywords") },
      LONG_TRANSACTION_MINUTES.map((minutes) => ({ value: minutes, label: t("settings:safety.longTxOption", { minutes }) })),
      p.longTransactionMinutes, d.longTransactionMinutes, p.setLongTransactionMinutes,
    ),

    // ── Workspace and AI: their own forms; here only so the search finds them ──
    link("workspace", "current", t("settings:tabs.workspace"), t("settings:workspaceSettings.subtitle")),
    link("workspace", "create", t("settings:workspaceSettings.createTitle"), t("settings:workspaceSettings.createDescription")),
    link("workspace", "package", `${t("settings:workspaceSettings.exportButton")} · ${t("settings:workspaceSettings.importButton")}`, t("settings:workspaceSettings.exportTooltip")),
    link("workspace", "variables", t("favorites:envVars.title")),
    link("ai", "enabled", t("settings:aiSettings.enableAiTitle"), t("settings:aiSettings.enableAiDescription")),
    link("ai", "privacy", t("settings:aiSettings.privacyTitle"), t("settings:aiSettings.privacyOnDescription")),
    link("ai", "provider", `${t("settings:aiSettings.providerLabel")} · ${t("settings:aiSettings.modelLabel")}`, "Ollama · LM Studio · Google Gemini · OpenAI · OpenRouter · Anthropic Claude"),
    link("ai", "key", t("settings:aiSettings.apiKeyLabel"), t("settings:aiSettings.apiKeyHelpDefault")),
    link("ai", "advanced", `${t("settings:aiSettings.temperatureLabel")} · ${t("settings:aiSettings.maxTokensLabel")}`),

    // ── HTTP tunnel ──
    ...TUNNEL_ENGINES.map(([kind, engine]): SettingItem => ({
      id: `tunnel.${kind}`,
      section: "tunnel",
      group: t("settings:tunnel.title"),
      title: engine,
      description: TUNNEL_SCRIPT_NAMES[kind],
      keywords: t("settings:tunnel.keywords"),
      control: (
        <button type="button" className={secondaryBtn} onClick={() => saveTunnelScript(kind)} aria-label={`${t("settings:tunnel.save")} ${TUNNEL_SCRIPT_NAMES[kind]}`}>
          <Download className="w-3.5 h-3.5" /> {t("settings:tunnel.save")}
        </button>
      ),
    })),

    // ── Help and updates ──
    {
      id: "version",
      section: "about",
      group: updates,
      title: t("settings:about.version", { version }),
      description: updateStatus,
      keywords: updates,
      control: (
        <div className="flex flex-wrap items-center gap-2">
          {updater.status === "available" && updater.availableUpdate && (
            <button type="button" className={primaryBtn} onClick={() => leave(updater.openUpdateModal)}>
              {t("settings:about.updateNowButton", { version: updater.availableUpdate.version })}
            </button>
          )}
          <button type="button" className={secondaryBtn} disabled={updateBusy} onClick={() => void updater.checkForUpdatesManual()}>
            <RefreshCw className={`w-3.5 h-3.5 ${updater.status === "checking" ? "animate-spin" : ""}`} />
            {t("settings:about.checkUpdates")}
          </button>
        </div>
      ),
    },
    toggle(
      { id: "autoUpdates", section: "about", group: updates, title: t("settings:about.autoUpdates"), description: t("settings:about.autoUpdatesHint") },
      p.autoCheckUpdates, d.autoCheckUpdates, p.setAutoCheckUpdates,
    ),
    {
      id: "hints", section: "about", group: help, title: t("settings:about.hints"), description: t("settings:about.hintsHint"),
      control: button(t("settings:about.resetHints"), () => { p.resetHints(); onSaved(); }, p.seenHints.length === 0),
    },
    {
      id: "onboarding", section: "about", group: help, title: t("settings:about.onboarding"), description: t("settings:about.onboardingHint"),
      control: button(t("settings:about.openOnboarding"), () => leave(() => useUIStore.getState().openOnboarding())),
    },
    {
      id: "about", section: "about", group: help, title: t("settings:about.about"), description: t("settings:about.aboutHint"),
      control: button(t("settings:about.open"), () => leave(() => useUIStore.getState().openAboutModal())),
    },
    select(
      { id: "logLevel", section: "about", group: t("settings:about.diagnostics"), title: t("settings:about.logLevel"), description: t("settings:about.logLevelHint"), keywords: t("settings:about.logKeywords") },
      LOG_LEVELS.map((v) => ({ value: v, label: t(`settings:about.logLevels.${v}`) })),
      p.logLevel, d.logLevel, p.setLogLevel,
    ),
  ];
}
