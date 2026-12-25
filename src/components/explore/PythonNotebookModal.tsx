import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { CheckCircle2, Loader2 } from "lucide-react";
import type { ColumnMetadata, ExportProgressEvent, MaskingRule } from "../../types/database";
import type { NotebookPreview, NotebookRequest, NotebookSummary } from "../../types/dataProfile";
import { dbService } from "../../services/tauriDb";
import { formatExportProgress } from "../../utils/exportProgress";
import { errorText } from "../../utils/errors";
import { suggestRulesForTable } from "../../utils/maskingInference";
import { Modal } from "../ui/Modal";
import { primaryBtn, secondaryBtn, sectionLabel } from "../ui/styles";
import { formatCount } from "./profileFormat";

export interface NotebookOrigin {
  database: string;
  /** Table name, or title of the query. */
  name: string;
  table?: string;
  query?: string;
  /** Columns of the table. */
  columns?: ColumnMetadata[];
  /** Columns of the query result, and the ones that look personal. */
  resultColumns?: string[];
  resultRules?: MaskingRule[];
  dateColumns?: string[];
  textColumns?: string[];
}

interface PythonNotebookModalProps {
  origin: NotebookOrigin;
  onClose: () => void;
}

/** "Open in Python": previews the notebook and writes it in the chosen folder. */
export function PythonNotebookModal({ origin: initialOrigin, onClose }: PythonNotebookModalProps) {
  // Callers may pass a new object on each render.
  const [origin] = useState(initialOrigin);
  const { t } = useTranslation("explore");
  const [source, setSource] = useState<NotebookRequest["source"]>("file");
  const [withAnalysis, setWithAnalysis] = useState(true);
  const [mask, setMask] = useState(false);
  const [preview, setPreview] = useState<NotebookPreview | null>(null);
  const [progress, setProgress] = useState<ExportProgressEvent | null>(null);
  const [isCreating, setIsCreating] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<NotebookSummary | null>(null);

  const suggested = useMemo(
    () => (origin.table && origin.columns ? suggestRulesForTable(origin.table, origin.columns) : (origin.resultRules ?? [])),
    [origin],
  );
  const columnNames = origin.table ? (origin.columns ?? []).map((c) => c.name) : (origin.resultColumns ?? []);
  const [masked, setMasked] = useState(() => suggested.map((r) => r.column));
  const rules = useMemo<MaskingRule[]>(
    () =>
      masked.map(
        (column) =>
          suggested.find((r) => r.column === column) ?? { table: origin.table ?? origin.name, column, strategy: "hash" },
      ),
    [masked, suggested, origin],
  );
  const request = useMemo<NotebookRequest>(
    () => ({
      source,
      database: origin.database,
      name: origin.name,
      table: origin.table,
      query: origin.query,
      dateColumns: origin.dateColumns,
      textColumns: origin.textColumns,
      withAnalysis,
      masking: source === "file" && mask && rules.length ? { rules } : undefined,
    }),
    [origin, source, withAnalysis, mask, rules],
  );

  useEffect(() => {
    let active = true;
    dbService
      .previewNotebook(request)
      .then((result) => {
        if (!active) return;
        setPreview(result);
        setError(null);
      })
      .catch((err) => active && setError(errorText(err)));
    return () => {
      active = false;
    };
  }, [request]);

  const create = async () => {
    setError(null);
    try {
      const folder = await dbService.pickNotebookFolder();
      if (!folder) return;
      setIsCreating(true);
      setDone(await dbService.createNotebook(request, folder, setProgress));
    } catch (err) {
      setError(errorText(err));
    } finally {
      setIsCreating(false);
      setProgress(null);
    }
  };

  const close = () => {
    if (isCreating) void dbService.cancelExcelOperation().catch(() => {});
    else onClose();
  };

  const unavailable = preview?.live_unavailable ?? null;
  return (
    <Modal
      isOpen
      onClose={close}
      closeOnBackdrop={!isCreating}
      title={t("python.open")}
      subtitle={t("python.subtitle", { name: origin.name })}
      size="lg"
      footer={
        done ? (
          <button type="button" className={primaryBtn} onClick={onClose}>{t("python.close")}</button>
        ) : (
          <>
            <span role="status" className="mr-auto text-[11px] text-fg-muted">
              {progress ? formatExportProgress(progress) : t("python.noSecrets")}
            </span>
            <button type="button" className={secondaryBtn} onClick={close}>{t("python.cancel")}</button>
            <button type="button" className={primaryBtn} onClick={() => void create()} disabled={isCreating || !preview || (mask && source === "file" && rules.length === 0)}>
              {isCreating && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
              {isCreating ? t("python.creating") : t("python.create")}
            </button>
          </>
        )
      }
    >
      {error && <p role="alert" className="mb-3 text-xs text-danger">{error}</p>}
      {done ? (
        <div data-notebook-done className="flex items-start gap-3 text-xs">
          <CheckCircle2 className="w-5 h-5 shrink-0 text-success" />
          <div className="min-w-0 space-y-1.5">
            <p className="text-sm font-medium text-fg">{t("python.done")}</p>
            <p className="font-mono text-fg break-all select-text">{done.notebook_path}</p>
            {done.data && (
              <p className="text-fg-muted">{t("python.doneRows", { rows: formatCount(done.data.total_rows) })}</p>
            )}
            <p className="text-fg-muted">{t("python.howToOpen")}</p>
          </div>
        </div>
      ) : (
        <div className="grid gap-5 md:grid-cols-2 text-xs">
          <fieldset disabled={isCreating} className="space-y-2 min-w-0">
            <legend className={`${sectionLabel} mb-2`}>{t("python.source")}</legend>
            <SourceOption
              title={t("python.sourceFile")}
              hint={t("python.sourceFileHint")}
              checked={source === "file"}
              onSelect={() => setSource("file")}
            />
            <SourceOption
              title={t("python.sourceTunnel")}
              hint={
                unavailable === "not_a_tunnel"
                  ? t("python.notATunnel")
                  : unavailable === "http_authentication"
                    ? t("python.httpAuth")
                    : t("python.sourceTunnelHint")
              }
              checked={source === "tunnel"}
              disabled={!preview || unavailable !== null}
              onSelect={() => setSource("tunnel")}
            />
            <label className="flex items-start gap-2 pt-2 text-fg cursor-pointer">
              <input
                type="checkbox"
                className="mt-0.5 accent-accent"
                checked={withAnalysis}
                onChange={(e) => setWithAnalysis(e.target.checked)}
              />
              {t("python.withAnalysis")}
            </label>
            {columnNames.length > 0 && source === "file" && (
              <div>
                <label className="flex items-start gap-2 text-fg cursor-pointer">
                  <input
                    type="checkbox"
                    className="mt-0.5 accent-accent"
                    checked={mask}
                    onChange={(e) => setMask(e.target.checked)}
                  />
                  {t("python.mask")}
                </label>
                {mask && (
                  <div role="group" aria-label={t("python.maskPick")} className="mt-1.5 ml-5">
                    <p className="text-[11px] text-fg-muted">
                      {suggested.length ? t("python.maskPick") : t("python.maskNone")}
                    </p>
                    <div className="mt-1.5 flex flex-wrap gap-1 max-h-32 overflow-y-auto">
                      {[...new Set(columnNames)].map((name) => {
                        const isMasked = masked.includes(name);
                        return (
                          <button
                            key={name}
                            type="button"
                            aria-pressed={isMasked}
                            onClick={() => setMasked(isMasked ? masked.filter((c) => c !== name) : [...masked, name])}
                            className={`px-1.5 py-0.5 rounded border font-mono text-[11px] transition-colors ${
                              isMasked ? "border-accent text-fg" : "border-line text-fg-muted hover:text-fg hover:bg-hover"
                            }`}
                          >
                            {name}
                          </button>
                        );
                      })}
                    </div>
                  </div>
                )}
              </div>
            )}
            <p className="pt-2 text-[11px] text-fg-muted">{t("python.needsPython")}</p>
          </fieldset>
          <div className="min-w-0">
            <p className={`${sectionLabel} mb-2 truncate`}>
              {preview ? t("python.preview", { file: preview.file_name }) : " "}
            </p>
            <div tabIndex={0} className="max-h-[24rem] overflow-auto space-y-2">
              {preview?.cells
                .filter((cell) => cell.kind === "code")
                .map((cell, i) => (
                  <pre
                    key={i}
                    className="p-2.5 rounded-md bg-canvas border border-line text-[11px] leading-relaxed text-fg whitespace-pre-wrap break-words select-text"
                  >
                    {cell.source}
                  </pre>
                ))}
            </div>
          </div>
        </div>
      )}
    </Modal>
  );
}

function SourceOption({
  title,
  hint,
  checked,
  disabled = false,
  onSelect,
}: {
  title: string;
  hint: string;
  checked: boolean;
  disabled?: boolean;
  onSelect: () => void;
}) {
  return (
    <label
      className={`flex items-start gap-2.5 p-3 rounded-lg border transition-colors ${
        checked ? "border-accent" : "border-line"
      } ${disabled ? "opacity-60" : "cursor-pointer hover:bg-hover"}`}
    >
      <input
        type="radio"
        name="notebook-source"
        className="mt-0.5 accent-accent"
        checked={checked}
        disabled={disabled}
        onChange={onSelect}
      />
      <span>
        <span className="block font-medium text-fg">{title}</span>
        <span className="block mt-0.5 text-fg-muted">{hint}</span>
      </span>
    </label>
  );
}
