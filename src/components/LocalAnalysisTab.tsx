import React, { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import CodeMirror, { type EditorView } from "@uiw/react-codemirror";
import { PostgreSQL, sql } from "@codemirror/lang-sql";
import {
  AlertCircle,
  CheckCircle2,
  DatabaseZap,
  FileDown,
  FilePlus2,
  FolderOpen,
  Loader2,
  Play,
  RotateCcw,
  Save,
  Square,
} from "lucide-react";
import { quoteAnalysisName, previewSql, unsavedTables, useLocalAnalysisStore } from "../stores/localAnalysisStore";
import { usePreferenceStore } from "../stores/preferenceStore";
import { useUIStore } from "../stores/uiStore";
import { uiLocale } from "../i18n/format";
import type { AnalysisSource } from "../types/localAnalysis";
import { DataGridCanvas } from "./DataGridCanvas";
import { InspectorLoading } from "./tableViewer/InspectorLoading";
import { ResultPivotView } from "./explore/ResultPivotView";
import { ResultProfileView } from "./explore/ResultProfileView";
import { SourceList } from "./localAnalysis/SourceList";
import { editorZoomExtension } from "./queryEditor/editorZoom";
import { useEditorPreferences } from "./queryEditor/useEditorPreferences";
import { useElapsedTimer } from "./queryEditor/useElapsedTimer";
import { ghostBtn, primaryBtn, secondaryBtn, sectionLabel, tabClass } from "./ui/styles";

const ResultChart = React.lazy(() => import("./charts/ResultChart"));

/** Rows a query returns to the screen; exporting has no limit. */
const MAX_ROWS = 5000;

const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

/** SQL over files and copies of tables, in this computer. Works without a connection. */
export const LocalAnalysisTab: React.FC = () => {
  const { t } = useTranslation(["localAnalysis", "explore", "queryEditor"]);
  const store = useLocalAnalysisStore();
  const { path, sources, sql: text, task, result, resultSql, resultId, error, notice } = store;
  const theme = usePreferenceStore((s) => s.theme);
  const editorPrefs = useEditorPreferences();
  const editorRef = useRef<EditorView | null>(null);
  const [view, setView] = useState<"results" | "profile" | "chart" | "pivot">("results");
  const [chart, setChart] = useState<{ id: number; columns: string[] }>({ id: 0, columns: [] });
  const [isPivotOpen, setIsPivotOpen] = useState(false);
  const { elapsedMs, start, stop } = useElapsedTimer(100);
  const isBusy = task !== null;

  useEffect(() => {
    void useLocalAnalysisStore.getState().load();
  }, []);

  useEffect(() => {
    if (task) start();
    else stop();
  }, [task, start, stop]);

  useEffect(() => {
    setView("results");
    setIsPivotOpen(false);
    setChart((previous) => ({ id: previous.id + 1, columns: [] }));
  }, [resultId]);

  const isLight =
    theme === "light" ||
    (theme === "system" && !!window.matchMedia?.("(prefers-color-scheme: light)").matches);

  // DuckDB writes strings, identifiers and casts as PostgreSQL does.
  const extensions = useMemo(
    () => [
      sql({
        dialect: PostgreSQL,
        schema: Object.fromEntries(sources.map((source) => [source.name, source.columns.map((column) => column.name)])),
      }),
      editorZoomExtension,
    ],
    [sources],
  );

  const run = () => {
    if (isBusy) return;
    const selection = editorRef.current?.state.selection.main;
    const selected = selection && !selection.empty ? editorRef.current?.state.sliceDoc(selection.from, selection.to) : "";
    void store.run(selected?.trim() ? selected : text);
  };

  const insert = (name: string) => {
    const editor = editorRef.current;
    if (!editor) return;
    editor.dispatch(editor.state.replaceSelection(quoteAnalysisName(name)));
    editor.focus();
  };

  const onKeyDown = (event: React.KeyboardEvent) => {
    if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
      event.preventDefault();
      run();
    } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s" && !event.defaultPrevented) {
      event.preventDefault();
      if (!isBusy && !path && sources.length > 0) void store.save(t("copy.defaultName"));
    }
  };

  /** Asks first when tables brought here would be lost. */
  const leaving = (action: () => Promise<void>) => {
    const tables = unsavedTables(store);
    if (tables === 0) {
      void action();
      return;
    }
    useUIStore.getState().showConfirm({
      title: t("discard.title"),
      message: t("discard.message", { count: tables }),
      confirmText: t("discard.confirm"),
      variant: "warning",
      icon: "alert",
      onConfirm: () => void action(),
    });
  };

  const removeSource = (source: AnalysisSource) =>
    useUIStore.getState().showConfirm({
      title: t("remove.title", { name: source.name }),
      message: source.live ? t("remove.fileMessage") : t("remove.tableMessage"),
      confirmText: t("source.remove"),
      variant: "warning",
      icon: "trash",
      onConfirm: () => void store.remove(source.name),
    });

  const chartColumns = (columns: string[]) => {
    setChart((previous) => ({ id: previous.id + 1, columns }));
    setView("chart");
  };

  const addFilesButton = (className: string) => (
    <button type="button" className={className} disabled={isBusy} onClick={() => void store.addFiles()}>
      <FilePlus2 className="w-3.5 h-3.5" /> {t("toolbar.addFiles")}
    </button>
  );
  const bringButton = (className: string) => (
    <button type="button" className={className} disabled={isBusy} onClick={() => store.openBring()}>
      <DatabaseZap className="w-3.5 h-3.5" /> {t("toolbar.bringTable")}
    </button>
  );
  const openCopyButton = (className: string) => (
    <button type="button" className={className} disabled={isBusy} onClick={() => leaving(store.openCopy)}>
      <FolderOpen className="w-3.5 h-3.5" /> {t("toolbar.openCopy")}
    </button>
  );

  const errorPanel = error && !store.bring && (
    <div role="alert" className="flex items-start gap-2 border-b border-line bg-surface px-3 py-2 text-xs text-fg">
      <AlertCircle className="mt-px w-3.5 h-3.5 shrink-0 text-danger" />
      <pre className="max-h-48 min-w-0 overflow-auto whitespace-pre-wrap break-words font-mono select-text">{error}</pre>
    </div>
  );

  const busyLine = task && (
    <span role="status" className="flex items-center gap-1.5 tabular-nums">
      <Loader2 className="w-3.5 h-3.5 animate-spin text-accent" />
      {t(`tasks.${task}`)}
      {store.progressRows > 0 && ` ${t("tasks.rows", { rows: store.progressRows.toLocaleString(uiLocale()) })}`}
      {elapsedMs > 1000 && ` · ${(elapsedMs / 1000).toFixed(0)} s`}
    </span>
  );

  if (!store.isLoaded) return <InspectorLoading label={t("loading")} />;

  if (sources.length === 0 && !path && !result) {
    return (
      <div className="pyro-view flex h-full flex-col overflow-y-auto bg-canvas" data-local-analysis="empty">
        {errorPanel}
        <div className="m-auto flex max-w-xl flex-col items-center gap-4 p-8 text-center">
          <h1 className="text-sm font-semibold text-fg">{t("empty.title")}</h1>
          <p className="text-xs leading-relaxed text-fg-muted">{t("empty.description")}</p>
          <div className="flex flex-wrap justify-center gap-2">
            {addFilesButton(primaryBtn)}
            {bringButton(secondaryBtn)}
            {openCopyButton(secondaryBtn)}
          </div>
          <p className="text-[11px] text-fg-muted">{busyLine || t("empty.formats")}</p>
        </div>
      </div>
    );
  }

  return (
    <div className="pyro-view flex h-full min-h-0 flex-col bg-canvas" data-local-analysis onKeyDown={onKeyDown}>
      <div data-view-toolbar className="flex flex-wrap items-center gap-1 border-b border-line bg-surface px-3 py-1.5 text-xs">
        {isBusy ? (
          <button type="button" className={secondaryBtn} onClick={store.cancel}>
            <Square className="w-3.5 h-3.5" /> {t("toolbar.cancel")}
          </button>
        ) : (
          <button type="button" className={primaryBtn} onClick={run} disabled={!text.trim()} title={t("toolbar.runTitle")}>
            <Play className="w-3.5 h-3.5" /> {t("toolbar.run")}
          </button>
        )}
        <div className="mx-1 h-4 w-px bg-line" />
        {addFilesButton(ghostBtn)}
        {bringButton(ghostBtn)}
        <div className="mx-1 h-4 w-px bg-line" />
        <button
          type="button"
          className={ghostBtn}
          disabled={isBusy || sources.length === 0}
          title={t("toolbar.saveCopyTitle")}
          onClick={() => void store.save(path ? fileName(path) : t("copy.defaultName"))}
        >
          <Save className="w-3.5 h-3.5" /> {path ? t("toolbar.saveAs") : t("toolbar.saveCopy")}
        </button>
        {openCopyButton(ghostBtn)}
        <button type="button" className={ghostBtn} disabled={isBusy} onClick={() => leaving(store.startOver)}>
          <RotateCcw className="w-3.5 h-3.5" /> {t("toolbar.startOver")}
        </button>
        <span className="ml-auto flex min-w-0 items-center gap-1.5 text-[11px] text-fg-muted">
          {busyLine ||
            (notice ? (
              <span role="status" className="flex min-w-0 items-center gap-1.5" title={notice.file}>
                <CheckCircle2 className="w-3.5 h-3.5 shrink-0 text-success" />
                <span className="truncate">
                  {notice.key === "saved"
                    ? t("notice.saved", { file: fileName(notice.file) })
                    : t("notice.exported", { file: fileName(notice.file), rows: (notice.rows ?? 0).toLocaleString(uiLocale()) })}
                </span>
              </span>
            ) : (
              <span className="truncate" title={path ?? undefined}>
                {path ? t("copy.open", { file: fileName(path) }) : t("copy.unsaved")}
              </span>
            ))}
        </span>
      </div>

      <div className="flex min-h-0 flex-1">
        <aside className="flex w-64 shrink-0 flex-col overflow-y-auto border-r border-line bg-surface" aria-label={t("sources")}>
          <h2 className={`${sectionLabel} px-3 pt-2.5 pb-1`}>{t("sources")}</h2>
          <SourceList
            sources={sources}
            busySource={store.taskSource}
            disabled={isBusy}
            onPreview={(source) => {
              if (!text.trim()) store.setSql(previewSql(source.name));
              void store.run(previewSql(source.name));
            }}
            onInsert={insert}
            onRefresh={(source) => void store.refresh(source)}
            onAsText={(source, asText) => void store.setFileAsText(source, asText)}
            onRemove={removeSource}
          />
        </aside>

        <div className="flex min-w-0 flex-1 flex-col">
          <div data-sql-editor className="h-48 min-h-[80px] shrink-0 resize-y overflow-hidden border-b border-line bg-surface">
            <CodeMirror
              value={text}
              height="100%"
              theme={isLight ? "light" : "dark"}
              extensions={extensions}
              basicSetup={editorPrefs.basicSetup}
              style={editorPrefs.style}
              placeholder={t("editorPlaceholder")}
              onCreateEditor={(editor) => {
                editorRef.current = editor;
              }}
              onChange={store.setSql}
              className="h-full font-mono"
            />
          </div>

          {errorPanel}

          {result && result.columns.length > 0 && (
            <div className="flex flex-wrap items-center gap-1 border-b border-line bg-surface px-3 text-xs">
              <button type="button" title={resultSql} className={tabClass(view === "results")} onClick={() => setView("results")}>
                {t("results.tab", { rows: result.rows.length.toLocaleString(uiLocale()) })}
              </button>
              {result.rows.length > 0 && (
                <>
                  <button type="button" className={tabClass(view === "profile")} onClick={() => setView("profile")}>
                    {t("explore:profile.tab")}
                  </button>
                  <button type="button" className={tabClass(view === "chart")} onClick={() => setView("chart")}>
                    {t("queryEditor:editor.chartTab")}
                  </button>
                  <button
                    type="button"
                    className={tabClass(view === "pivot")}
                    onClick={() => {
                      setIsPivotOpen(true);
                      setView("pivot");
                    }}
                  >
                    {t("explore:pivot.tab")}
                  </button>
                </>
              )}
              <span className="ml-auto flex items-center gap-2 text-[11px] text-fg-muted">
                {result.rows.length >= MAX_ROWS && t("results.limited", { rows: MAX_ROWS.toLocaleString(uiLocale()) })}
                <span className="tabular-nums">{result.execution_time_ms} ms</span>
                <button
                  type="button"
                  className={ghostBtn}
                  disabled={isBusy}
                  title={t("results.exportTitle")}
                  onClick={() => void store.exportResult(t("results.fileName"))}
                >
                  <FileDown className="w-3.5 h-3.5" /> {t("results.export")}
                </button>
              </span>
            </div>
          )}

          {/* Kept mounted once opened: going to the rows and back keeps the table. */}
          {isPivotOpen && result && result.rows.length > 0 && (
            <div className={view === "pivot" ? "flex min-h-0 flex-1 flex-col" : "hidden"}>
              <ResultPivotView key={resultId} columns={result.columns} rows={result.rows} name={t("title")} />
            </div>
          )}

          <div className={view === "pivot" ? "hidden" : "relative min-h-0 flex-1 overflow-hidden"}>
            {!result ? (
              <p className="p-6 text-center text-xs text-fg-muted">{t("results.none")}</p>
            ) : result.columns.length === 0 ? (
              <p className="flex items-center gap-2 p-6 text-xs text-fg">
                <CheckCircle2 className="w-4 h-4 text-success" /> {result.message}
              </p>
            ) : view === "profile" ? (
              <ResultProfileView
                columns={result.columns}
                rows={result.rows}
                engine="postgres"
                name={t("title")}
                onChart={(column) => chartColumns([column])}
              />
            ) : view === "chart" ? (
              <React.Suspense fallback={<InspectorLoading label={t("queryEditor:editor.loadingChart")} />}>
                <ResultChart
                  key={chart.id}
                  columns={result.columns}
                  rows={result.rows}
                  picked={chart.columns}
                  name={t("title")}
                />
              </React.Suspense>
            ) : (
              <DataGridCanvas
                key={resultId}
                database=""
                externalData={result}
                isReadonly
                isExternalLoading={task === "query"}
                onCancel={store.cancel}
                onRefresh={() => void store.run(resultSql)}
                onChartColumns={chartColumns}
              />
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
