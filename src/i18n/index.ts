import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import esCommon from "./locales/es/common.json";
import esSettings from "./locales/es/settings.json";
import esModals from "./locales/es/modals.json";
import esShell from "./locales/es/shell.json";
import esConnection from "./locales/es/connection.json";
import esFavorites from "./locales/es/favorites.json";
import esQueryEditor from "./locales/es/queryEditor.json";
import esDataGrid from "./locales/es/dataGrid.json";
import esTableViewer from "./locales/es/tableViewer.json";
import esSchema from "./locales/es/schema.json";
import esObjects from "./locales/es/objects.json";
import esTransfer from "./locales/es/transfer.json";
import esBackup from "./locales/es/backup.json";
import esDiagnostics from "./locales/es/diagnostics.json";
import esCompare from "./locales/es/compare.json";
import esAi from "./locales/es/ai.json";
import esErrors from "./locales/es/errors.json";
import esMessages from "./locales/es/messages.json";
import esExplore from "./locales/es/explore.json";
import esLocalAnalysis from "./locales/es/localAnalysis.json";
import enCommon from "./locales/en/common.json";
import enSettings from "./locales/en/settings.json";
import enModals from "./locales/en/modals.json";
import enShell from "./locales/en/shell.json";
import enConnection from "./locales/en/connection.json";
import enFavorites from "./locales/en/favorites.json";
import enQueryEditor from "./locales/en/queryEditor.json";
import enDataGrid from "./locales/en/dataGrid.json";
import enTableViewer from "./locales/en/tableViewer.json";
import enSchema from "./locales/en/schema.json";
import enObjects from "./locales/en/objects.json";
import enTransfer from "./locales/en/transfer.json";
import enBackup from "./locales/en/backup.json";
import enDiagnostics from "./locales/en/diagnostics.json";
import enCompare from "./locales/en/compare.json";
import enAi from "./locales/en/ai.json";
import enErrors from "./locales/en/errors.json";
import enMessages from "./locales/en/messages.json";
import enExplore from "./locales/en/explore.json";
import enLocalAnalysis from "./locales/en/localAnalysis.json";
import ptCommon from "./locales/pt/common.json";
import ptSettings from "./locales/pt/settings.json";
import ptModals from "./locales/pt/modals.json";
import ptShell from "./locales/pt/shell.json";
import ptConnection from "./locales/pt/connection.json";
import ptFavorites from "./locales/pt/favorites.json";
import ptQueryEditor from "./locales/pt/queryEditor.json";
import ptDataGrid from "./locales/pt/dataGrid.json";
import ptTableViewer from "./locales/pt/tableViewer.json";
import ptSchema from "./locales/pt/schema.json";
import ptObjects from "./locales/pt/objects.json";
import ptTransfer from "./locales/pt/transfer.json";
import ptBackup from "./locales/pt/backup.json";
import ptDiagnostics from "./locales/pt/diagnostics.json";
import ptCompare from "./locales/pt/compare.json";
import ptAi from "./locales/pt/ai.json";
import ptErrors from "./locales/pt/errors.json";
import ptMessages from "./locales/pt/messages.json";
import ptExplore from "./locales/pt/explore.json";
import ptLocalAnalysis from "./locales/pt/localAnalysis.json";

export type AppLanguage = "es" | "en" | "pt" | "system";
export type ResolvedLanguage = "es" | "en" | "pt";

/** Interface languages, in the order the language pickers show them. */
export const INTERFACE_LANGUAGES: readonly ResolvedLanguage[] = ["es", "en", "pt"];

export const resources = {
  es: {
    common: esCommon,
    settings: esSettings,
    modals: esModals,
    shell: esShell,
    connection: esConnection,
    favorites: esFavorites,
    queryEditor: esQueryEditor,
    dataGrid: esDataGrid,
    tableViewer: esTableViewer,
    schema: esSchema,
    objects: esObjects,
    transfer: esTransfer,
    backup: esBackup,
    diagnostics: esDiagnostics,
    compare: esCompare,
    ai: esAi,
    errors: esErrors,
    messages: esMessages,
    explore: esExplore,
    localAnalysis: esLocalAnalysis,
  },
  en: {
    common: enCommon,
    settings: enSettings,
    modals: enModals,
    shell: enShell,
    connection: enConnection,
    favorites: enFavorites,
    queryEditor: enQueryEditor,
    dataGrid: enDataGrid,
    tableViewer: enTableViewer,
    schema: enSchema,
    objects: enObjects,
    transfer: enTransfer,
    backup: enBackup,
    diagnostics: enDiagnostics,
    compare: enCompare,
    ai: enAi,
    errors: enErrors,
    messages: enMessages,
    explore: enExplore,
    localAnalysis: enLocalAnalysis,
  },
  pt: {
    common: ptCommon,
    settings: ptSettings,
    modals: ptModals,
    shell: ptShell,
    connection: ptConnection,
    favorites: ptFavorites,
    queryEditor: ptQueryEditor,
    dataGrid: ptDataGrid,
    tableViewer: ptTableViewer,
    schema: ptSchema,
    objects: ptObjects,
    transfer: ptTransfer,
    backup: ptBackup,
    diagnostics: ptDiagnostics,
    compare: ptCompare,
    ai: ptAi,
    errors: ptErrors,
    messages: ptMessages,
    explore: ptExplore,
    localAnalysis: ptLocalAnalysis,
  },
} as const;

/** Operating system locale reported by the Rust backend (see `loadSystemLocale`). */
let systemLocale: string | undefined;

/** Sets the OS locale used for the first-run default; exported for tests. */
export const setSystemLocale = (locale: string | null | undefined): void => {
  systemLocale = typeof locale === "string" && locale.trim() ? locale.trim() : undefined;
};

/**
 * Asks the backend for the operating system locale. The webview's `navigator.language`
 * is not enough: WKWebView on macOS reports the app bundle's localization and
 * WebKitGTK falls back to en-US when the locale is not installed. Call it before the
 * preferences apply the language. No-op outside Tauri (tests, browser preview).
 */
export const loadSystemLocale = async (): Promise<void> => {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return;
  try {
    setSystemLocale(await invoke<string | null>("get_system_locale"));
  } catch {
    /* older backend without the command: navigator.language decides */
  }
};

/**
 * Interface language that matches the operating system: Spanish or Portuguese when
 * the system's main language is one of them (any region), English for anything else.
 */
export const detectSystemLanguage = (): ResolvedLanguage => {
  const primary =
    systemLocale ??
    (typeof navigator !== "undefined"
      ? (navigator.languages?.find((l) => typeof l === "string" && l.trim()) ?? navigator.language)
      : undefined);
  const code = typeof primary === "string" ? primary.trim().toLowerCase() : "";
  if (code.startsWith("es")) return "es";
  if (code.startsWith("pt")) return "pt";
  return "en";
};

export const resolveLanguage = (language: AppLanguage): ResolvedLanguage => {
  if (language === "es" || language === "en" || language === "pt") return language;
  return detectSystemLanguage();
};

/**
 * Tells the Rust backend which language to use for its own messages (errors,
 * warnings, progress, dialog titles). No-op outside Tauri (tests, browser preview).
 */
const syncBackendLanguage = (language: ResolvedLanguage): void => {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return;
  try {
    void Promise.resolve(invoke("set_app_language", { language })).catch(() => {
      /* older backend without the command: keep its default language */
    });
  } catch {
    /* invoke unavailable */
  }
};

export const applyLanguageToDom = (language: AppLanguage): ResolvedLanguage => {
  const resolved = resolveLanguage(language);
  if (typeof document !== "undefined" && document.documentElement) {
    document.documentElement.lang = resolved;
    document.documentElement.setAttribute("data-lang", resolved);
  }
  if (i18n.isInitialized && i18n.language !== resolved) {
    void i18n.changeLanguage(resolved);
  }
  syncBackendLanguage(resolved);
  return resolved;
};

if (!i18n.isInitialized) {
  void i18n.use(initReactI18next).init({
    resources,
    // Until the preferences apply the saved choice, follow the operating system.
    lng: detectSystemLanguage(),
    fallbackLng: "en",
    defaultNS: "common",
    ns: ["common", "settings", "modals", "shell", "connection", "favorites", "queryEditor", "dataGrid", "tableViewer", "schema", "objects", "transfer", "backup", "diagnostics", "compare", "ai", "errors", "messages", "explore", "localAnalysis"],
    interpolation: {
      escapeValue: false,
    },
    react: {
      useSuspense: false,
    },
  });
}

export default i18n;
