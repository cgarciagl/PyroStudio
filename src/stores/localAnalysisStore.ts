import { create } from "zustand";
import { dbService } from "../services/tauriDb";
import type { QueryExecutionResult } from "../types/database";
import type { AnalysisImport, AnalysisSource, AnalysisState } from "../types/localAnalysis";
import { useUIStore } from "./uiStore";
import { keyedTitle } from "../utils/tabTitle";
import { errorText } from "../utils/errors";

export const LOCAL_ANALYSIS_TAB_ID = "local-analysis";
const SQL_KEY = "pyro_local_analysis_sql_v1";

/** What to bring from the open connection; the dialog completes the rest. */
export interface BringTarget {
  database?: string;
  table?: string;
  query?: string;
  name?: string;
}

type Task = "files" | "import" | "refresh" | "query" | "save" | "open" | "export" | "close" | "remove";

interface LocalAnalysisStore extends AnalysisState {
  isLoaded: boolean;
  sql: string;
  /** The app works on one thing at a time; `null` when idle. */
  task: Task | null;
  /** Source that is being refreshed or removed. */
  taskSource: string | null;
  /** Rows brought so far, during an import. */
  progressRows: number;
  result: QueryExecutionResult | null;
  /** Statement that gave `result`. */
  resultSql: string;
  /** Changes with every result, so its views start over. */
  resultId: number;
  error: string | null;
  notice: { key: "saved" | "exported"; file: string; rows?: number } | null;
  bring: BringTarget | null;

  load: () => Promise<void>;
  setSql: (sql: string) => void;
  addFiles: () => Promise<void>;
  setFileAsText: (source: AnalysisSource, asText: boolean) => Promise<void>;
  openBring: (target?: BringTarget) => void;
  closeBring: () => void;
  importRows: (request: AnalysisImport) => Promise<boolean>;
  refresh: (source: AnalysisSource) => Promise<void>;
  remove: (name: string) => Promise<void>;
  run: (sql: string) => Promise<void>;
  cancel: () => void;
  save: (defaultName: string) => Promise<void>;
  openCopy: () => Promise<void>;
  startOver: () => Promise<void>;
  exportResult: (defaultName: string) => Promise<void>;
}

/** Tables copied into an analysis that would be lost with the app. */
export function unsavedTables(state: Pick<LocalAnalysisStore, "path" | "sources">): number {
  return state.path ? 0 : state.sources.filter((source) => !source.live).length;
}

export const quoteAnalysisName = (name: string) =>
  /^[a-z_][a-z0-9_]*$/.test(name) ? name : `"${name.replace(/"/g, '""')}"`;

export const previewSql = (name: string) => `SELECT *\nFROM ${quoteAnalysisName(name)}\nLIMIT 100;`;

/** Opens the "Local analysis" tab; there is only one. */
export function showLocalAnalysis() {
  useUIStore.getState().openTab({
    id: LOCAL_ANALYSIS_TAB_ID,
    ...keyedTitle("shell:app.tabTitles.localAnalysis"),
    type: "local_analysis",
    database: "",
  });
}

function savedSql(): string {
  try {
    return localStorage.getItem(SQL_KEY) ?? "";
  } catch {
    return "";
  }
}

const EMPTY_RESULT = { result: null, resultSql: "", error: null, notice: null };

export const useLocalAnalysisStore = create<LocalAnalysisStore>((set, get) => {
  /** Runs one operation; its error stays on screen. */
  const during = async <T>(task: Task, work: () => Promise<T>, source: string | null = null): Promise<T | undefined> => {
    if (get().task) return undefined;
    set({ task, taskSource: source, progressRows: 0, error: null, notice: null });
    try {
      return await work();
    } catch (error) {
      set({ error: errorText(error) });
      return undefined;
    } finally {
      set({ task: null, taskSource: null });
    }
  };

  /** Shows the first rows of what was just added, if the editor is free. */
  const preview = async (name: string | undefined) => {
    if (!name) return;
    if (!get().sql.trim()) get().setSql(previewSql(name));
    await get().run(previewSql(name));
  };

  return {
    path: null,
    sources: [],
    isLoaded: false,
    sql: savedSql(),
    task: null,
    taskSource: null,
    progressRows: 0,
    ...EMPTY_RESULT,
    resultId: 0,
    bring: null,

    load: async () => {
      if (get().isLoaded) return;
      try {
        set({ ...(await dbService.localAnalysisState()), isLoaded: true });
      } catch (error) {
        set({ error: errorText(error), isLoaded: true });
      }
    },

    setSql: (sql) => {
      set({ sql });
      try {
        localStorage.setItem(SQL_KEY, sql);
      } catch {
        /* the text is kept while the app is open */
      }
    },

    addFiles: async () => {
      const added = await during("files", async () => {
        const paths = await dbService.pickAnalysisFiles();
        if (paths.length === 0) return undefined;
        const before = new Set(get().sources.map((source) => source.name));
        const state = await dbService.addAnalysisFiles(paths);
        set(state);
        return state.sources.find((source) => !before.has(source.name))?.name;
      });
      await preview(added);
    },

    setFileAsText: async (source, asText) => {
      const name = await during(
        "refresh",
        async () => {
          const file = source.origin?.file;
          if (!file) return undefined;
          const path = (await dbService.canReadAnalysisFile(file)) ? file : (await dbService.pickAnalysisFiles())[0];
          if (!path) return undefined;
          set(await dbService.removeAnalysisSource(source.name));
          const before = new Set(get().sources.map((other) => other.name));
          const state = await dbService.addAnalysisFiles([path], asText);
          set(state);
          return state.sources.find((other) => !before.has(other.name))?.name;
        },
        source.name,
      );
      await preview(name);
    },

    openBring: (target = {}) => set({ bring: target, error: null }),
    closeBring: () => set({ bring: null }),

    importRows: async (request) => {
      const name = await during("import", async () => {
        const summary = await dbService.importToAnalysis(request, (progressRows) => set({ progressRows }));
        set({ ...summary.state, isLoaded: true, bring: null });
        return summary.name;
      });
      if (!name) return false;
      showLocalAnalysis();
      await preview(name);
      return true;
    },

    refresh: async (source) => {
      await during(
        "refresh",
        async () => {
          if (source.origin?.kind !== "file") {
            const summary = await dbService.refreshAnalysisSource(source.name, (progressRows) => set({ progressRows }));
            set(summary.state);
            return;
          }
          const file = source.origin.file ?? "";
          // After a restart the user has to point at the file again.
          const path = (await dbService.canReadAnalysisFile(file)) ? file : (await dbService.pickAnalysisFiles())[0];
          if (path) set(await dbService.refreshAnalysisFile(source.name, path));
        },
        source.name,
      );
    },

    remove: async (name) => {
      await during("remove", async () => set(await dbService.removeAnalysisSource(name)), name);
    },

    run: async (sql) => {
      await during("query", async () => {
        const result = await dbService.queryAnalysis(sql);
        set((state) => ({ result, resultSql: sql, resultId: state.resultId + 1 }));
        // The statement may have created or dropped tables.
        set(await dbService.localAnalysisState());
      });
    },

    cancel: () => void dbService.cancelAnalysis().catch(() => {}),

    save: async (defaultName) => {
      await during("save", async () => {
        const path = await dbService.saveAnalysisDialog(defaultName);
        if (!path) return;
        const state = await dbService.saveAnalysis(path);
        set({ ...state, notice: { key: "saved", file: state.path ?? path } });
      });
    },

    openCopy: async () => {
      await during("open", async () => {
        const path = await dbService.openAnalysisDialog();
        if (!path) return;
        const state = await dbService.openAnalysis(path);
        set({ ...EMPTY_RESULT, ...state });
      });
    },

    startOver: async () => {
      await during("close", async () => {
        const state = await dbService.closeAnalysis();
        get().setSql("");
        set({ ...EMPTY_RESULT, ...state });
      });
    },

    exportResult: async (defaultName) => {
      await during("export", async () => {
        const path = await dbService.saveAnalysisExportDialog(defaultName);
        if (!path) return;
        const done = await dbService.exportAnalysis(get().resultSql, path);
        set({ notice: { key: "exported", file: done.path, rows: done.rows } });
      });
    },
  };
});
