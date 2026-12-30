import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import i18n from "../i18n";
import { useConnectionStore } from "../stores/connectionStore";
import { useSchemaStore } from "../stores/schemaStore";
import { useUIStore } from "../stores/uiStore";
import { keyedTitle } from "../utils/tabTitle";
import { uid } from "../utils/uid";
import { isSessionReady } from "./sessionRestore";

/** Queries sent from the browser that wait for a connection to open in. */
let waiting: string[] = [];

/**
 * Opens the queries that arrived, each in a tab of its own and never running it: the text
 * comes from a web page. Without a connection they wait, and the user is told.
 */
export function openBrowserQueries() {
  if (waiting.length === 0) return;
  const { isConnecting, connectionStatus } = useConnectionStore.getState();
  if (!isSessionReady()) {
    // Already connecting: the query opens as soon as the tabs of the session are back.
    if (isConnecting || connectionStatus.is_connected) return;
    useUIStore.getState().showAlert({
      title: i18n.t("messages:browserQuery.waitingTitle"),
      message: i18n.t("messages:browserQuery.waitingMessage"),
      variant: "info",
      icon: "info",
    });
    return;
  }
  const { selectedDatabase, databases } = useSchemaStore.getState();
  const queries = waiting;
  waiting = [];
  for (const sql of queries) {
    useUIStore.getState().openTab({
      id: `query-${uid()}`,
      ...keyedTitle("messages:browserQuery.tabTitle"),
      type: "query",
      database: selectedDatabase || databases[0]?.name,
      queryContent: sql,
      isModified: true,
    });
  }
}

async function takeBrowserQueries() {
  const queries = await invoke<string[]>("take_browser_queries");
  if (!queries?.length) return;
  waiting.push(...queries);
  openBrowserQueries();
}

/** Follows the queries sent from the browser; returns the function that stops it. */
export function startBrowserQueries(): () => void {
  const take = () =>
    void takeBrowserQueries().catch((error) => console.error("Could not read the queries of the browser:", error));
  const listener = listen("browser-query-arrived", take);
  // One may have started the program: ask once the event can no longer be missed.
  listener.then(take).catch(() => {});
  return () => void listener.then((stop) => stop()).catch(() => {});
}
