import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./App.css";
import i18n, { loadSystemLocale } from "./i18n";
import { initPreferencesLanguage, initPreferencesTheme, initPreferencesUiScale } from "./stores/preferenceStore";
import { ErrorBoundary } from "./components/ErrorBoundary";

// Initialize saved theme immediately to prevent FOUC
initPreferencesTheme();
const uiScaleReady = initPreferencesUiScale();

if (!document.getElementById("portal")) {
  const portalDiv = document.createElement("div");
  portalDiv.id = "portal";
  portalDiv.style.cssText = "position: fixed; left: 0; top: 0; z-index: 9999;";
  document.body.appendChild(portalDiv);
}

/**
 * The Tauri window is created hidden (`visible: false`): wait for the saved webview
 * zoom and the first painted frame, then reveal it through Rust so maximized windows
 * on Windows do not hit tao's hidden-to-visible double-show flicker.
 */
function showWindowAfterFirstPaint() {
  const nextPaint = new Promise<void>((resolve) =>
    requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
  );
  void Promise.all([uiScaleReady, nextPaint]).then(() => {
    import("@tauri-apps/api/core")
      .then(({ invoke }) => invoke("show_main_window"))
      .catch(() => {
        /* not running inside Tauri (tests / browser preview) */
      });
  });
}

// The window stays hidden until the first paint, so waiting for the OS locale (one
// IPC round trip) costs no visible flash: the first screen is already in the right
// language on a first run, which follows the operating system.
void loadSystemLocale().then(() => {
  initPreferencesLanguage();
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <ErrorBoundary fallbackTitle={i18n.t("modals:errorBoundary.criticalTitle")}>
        <App />
      </ErrorBoundary>
    </React.StrictMode>,
  );
  showWindowAfterFirstPaint();
});
