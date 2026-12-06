import React, { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, AlertTriangle, ArrowDown, ArrowUp, Blocks, Check, Copy, Eye, FolderOpen, Hammer, Plus, Save, Terminal, X } from "lucide-react";
import { dbService } from "../services/tauriDb";
import { Modal, Spinner } from "./ui/Modal";
import { fieldLabel, ghostBtn, iconBtn, inputClass, primaryBtn, secondaryBtn, sectionLabel, selectClass } from "./ui/styles";
import { errorText } from "../utils/errors";
import {
  RAGNOS_FIELD_TYPES,
  buildSpec,
  makeCommand,
  moveGridColumn,
  selectableColumns,
  setIncluded,
  setPrimaryKey,
  specFileName,
  specText,
  stateFromDraft,
  type RagnosColumnState,
  type RagnosDatasetDraft,
  type RagnosDialogState,
  type RagnosMakeOutput,
  type RagnosSpecIssue,
} from "../utils/ragnosSpec";

interface RagnosDatasetModalProps {
  target: { database: string; table: string };
  onClose: () => void;
}

const PROJECT_DIR_KEY = "pyro_ragnos_project_dir";
const PHP_PATH_KEY = "pyro_ragnos_php";

const readSetting = (key: string): string => {
  try {
    return localStorage.getItem(key) ?? "";
  } catch {
    return "";
  }
};
const writeSetting = (key: string, value: string) => {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* storage unavailable: the setting is just not remembered */
  }
};

const checkbox = "rounded border-line-strong text-accent-text focus:ring-0 bg-raised";

/** "Generar dataset Ragnos": edits a dataset spec drafted from a table and saves it. */
export const RagnosDatasetModal: React.FC<RagnosDatasetModalProps> = ({ target, onClose }) => {
  const { t } = useTranslation("schema");
  const [draft, setDraft] = useState<RagnosDatasetDraft | null>(null);
  const [state, setState] = useState<RagnosDialogState | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [issues, setIssues] = useState<RagnosSpecIssue[] | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [projectDir, setProjectDir] = useState("");
  const [php, setPhp] = useState(() => readSetting(PHP_PATH_KEY));
  const [running, setRunning] = useState<"preview" | "create" | null>(null);
  const [output, setOutput] = useState<{ mode: "preview" | "create"; result: RagnosMakeOutput } | null>(null);
  const [gridToAdd, setGridToAdd] = useState("");

  useEffect(() => {
    let cancelled = false;
    dbService
      .ragnosDraftSpec(target.database, target.table)
      .then((result) => {
        if (cancelled) return;
        setDraft(result);
        setState(stateFromDraft(result));
      })
      .catch((err) => !cancelled && setLoadError(errorText(err)));
    return () => {
      cancelled = true;
    };
  }, [target.database, target.table]);

  const spec = useMemo(() => (state ? buildSpec(state) : null), [state]);
  const text = useMemo(() => (spec ? specText(spec) : ""), [spec]);
  const fileName = state ? specFileName(state) : "dataset.json";

  // Every change is validated against Ragnos' schema (debounced).
  useEffect(() => {
    if (!spec) return;
    let cancelled = false;
    setIssues(null);
    const timer = window.setTimeout(() => {
      dbService
        .validateRagnosSpec(spec)
        .then((result) => !cancelled && setIssues(result))
        .catch((err) => !cancelled && setIssues([{ path: "$", message: errorText(err) }]));
    }, 200);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [spec]);

  const isValid = issues !== null && issues.length === 0;

  const update = (patch: Partial<RagnosDialogState>) => setState((s) => (s ? { ...s, ...patch } : s));
  const updateColumn = (name: string, patch: Partial<RagnosColumnState>) =>
    setState((s) => (s ? { ...s, columns: s.columns.map((c) => (c.name === name ? { ...c, ...patch } : c)) } : s));

  const flash = (message: string) => {
    setActionError(null);
    setNotice(message);
    window.setTimeout(() => setNotice((current) => (current === message ? null : current)), 3000);
  };

  const handleCopy = async () => {
    if (!isValid) return;
    try {
      await navigator.clipboard.writeText(text);
      flash(t("ragnos.copied"));
    } catch (err) {
      setActionError(errorText(err));
    }
  };

  const handleCopyCommand = async () => {
    try {
      await navigator.clipboard.writeText(makeCommand(fileName));
      flash(t("ragnos.commandCopied"));
    } catch (err) {
      setActionError(errorText(err));
    }
  };

  const handleSave = async () => {
    if (!isValid) return;
    try {
      const path = await dbService.saveRagnosSpecDialog(text, t("ragnos.saveDialogTitle"));
      if (path) flash(t("ragnos.saved", { path }));
    } catch (err) {
      setActionError(errorText(err));
    }
  };

  const handlePickProject = async () => {
    try {
      const dir = await dbService.pickRagnosProjectDialog(projectDir || readSetting(PROJECT_DIR_KEY) || undefined, t("ragnos.projectDialogTitle"));
      if (dir) {
        setProjectDir(dir);
        writeSetting(PROJECT_DIR_KEY, dir);
        setActionError(null);
      }
    } catch (err) {
      setActionError(errorText(err));
    }
  };

  const handleRun = async (mode: "preview" | "create") => {
    if (!isValid || !projectDir) return;
    setRunning(mode);
    setActionError(null);
    writeSetting(PHP_PATH_KEY, php.trim());
    try {
      const result = await dbService.runRagnosMake({
        projectDir,
        specText: text,
        fileName,
        dryRun: mode === "preview",
        php: php.trim() || undefined,
      });
      setOutput({ mode, result });
    } catch (err) {
      setActionError(errorText(err));
    } finally {
      setRunning(null);
    }
  };

  const issueText = (issue: RagnosSpecIssue) =>
    issue.code ? t(`ragnos.issues.${issue.code}`, { ...issue.params, defaultValue: issue.message }) : issue.message;

  const footer = (
    <>
      <div className="mr-auto flex items-center gap-2 min-w-0 text-[11px]">
        {notice && (
          <span className="flex items-center gap-1 text-fg-muted truncate">
            <Check className="w-3.5 h-3.5 text-success shrink-0" />
            <span className="truncate">{notice}</span>
          </span>
        )}
        {actionError && (
          <span className="flex items-center gap-1 text-danger truncate" title={actionError}>
            <AlertCircle className="w-3.5 h-3.5 shrink-0" />
            <span className="truncate">{actionError}</span>
          </span>
        )}
      </div>
      <button type="button" onClick={onClose} className={secondaryBtn}>
        {t("ragnos.close")}
      </button>
      <button type="button" onClick={handleCopy} disabled={!isValid} className={secondaryBtn} data-ragnos-copy>
        <Copy className="w-3.5 h-3.5" />
        {t("ragnos.copyJson")}
      </button>
      <button type="button" onClick={handleSave} disabled={!isValid} className={primaryBtn} data-ragnos-save>
        <Save className="w-3.5 h-3.5" />
        {t("ragnos.save")}
      </button>
    </>
  );

  return (
    <Modal
      isOpen
      onClose={onClose}
      title={t("ragnos.title")}
      subtitle={`${target.database}.${target.table}`}
      icon={<Blocks className="w-4 h-4" />}
      size="xl"
      className="h-[90vh]"
      bodyClassName="flex-1 min-h-0 overflow-hidden"
      footer={state ? footer : undefined}
      closeOnBackdrop={false}
    >
      {!state && !loadError && (
        <div className="flex h-full items-center justify-center gap-2 text-xs text-fg-muted">
          <Spinner className="w-4 h-4" />
          {t("ragnos.loading")}
        </div>
      )}
      {loadError && (
        <div className="flex items-start gap-2 p-5 text-xs text-danger">
          <AlertCircle className="w-4 h-4 shrink-0" />
          <span>{loadError}</span>
        </div>
      )}
      {state && draft && (
        <div className="grid h-full grid-cols-1 lg:grid-cols-[minmax(0,1fr)_minmax(0,360px)]" data-ragnos-dialog>
          {/* Editor */}
          <div className="min-h-0 overflow-y-auto p-5 space-y-5">
            {draft.warnings.length > 0 && (
              <div className="space-y-1">
                {draft.warnings.map((w) => (
                  <p key={w.code} className="flex items-start gap-2 text-xs text-fg">
                    <AlertTriangle className="w-3.5 h-3.5 text-warning shrink-0 mt-px" />
                    <span>{t(`ragnos.warnings.${w.code}`, { ...w.params, defaultValue: w.code })}</span>
                  </p>
                ))}
              </div>
            )}

            <section className="space-y-3">
              <h3 className={sectionLabel}>{t("ragnos.sections.dataset")}</h3>
              <div className="grid grid-cols-2 gap-3">
                <label className="block">
                  <span className={fieldLabel}>{t("ragnos.controller")}</span>
                  <input value={state.controller} onChange={(e) => update({ controller: e.target.value })} className={`${inputClass} font-mono`} placeholder="Tienda/Productos" />
                  <span className="mt-1 block text-[11px] text-fg-subtle">{t("ragnos.controllerHint")}</span>
                </label>
                <label className="block">
                  <span className={fieldLabel}>{t("ragnos.datasetTitle")}</span>
                  <input value={state.title} onChange={(e) => update({ title: e.target.value })} className={inputClass} />
                </label>
                <label className="block">
                  <span className={fieldLabel}>{t("ragnos.primaryKey")}</span>
                  <select value={state.primaryKey} onChange={(e) => setState(setPrimaryKey(state, e.target.value, state.autoIncrement))} className={`${selectClass} font-mono`}>
                    {!state.columns.some((c) => c.name === state.primaryKey) && <option value={state.primaryKey}>{state.primaryKey}</option>}
                    {state.columns.map((c) => (
                      <option key={c.name} value={c.name}>
                        {c.name}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="flex items-center gap-2 self-end pb-1.5 text-xs text-fg">
                  <input type="checkbox" className={checkbox} checked={state.autoIncrement} onChange={(e) => setState(setPrimaryKey(state, state.primaryKey, e.target.checked))} />
                  {t("ragnos.autoIncrement")}
                </label>
              </div>
            </section>

            <section className="space-y-2">
              <h3 className={sectionLabel}>{t("ragnos.sections.fields")}</h3>
              <div className="overflow-x-auto rounded-lg border border-line">
                <table className="w-full table-fixed text-xs" data-ragnos-fields>
                  <thead className="bg-raised text-[11px] text-fg-muted">
                    <tr>
                      <th className="w-8 px-2 py-1.5" />
                      <th className="w-[22%] px-2 py-1.5 text-left font-medium">{t("ragnos.column")}</th>
                      <th className="w-[22%] px-2 py-1.5 text-left font-medium">{t("ragnos.label")}</th>
                      <th className="w-[20%] px-2 py-1.5 text-left font-medium">{t("ragnos.type")}</th>
                      <th className="px-2 py-1.5 text-left font-medium">{t("ragnos.rules")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {state.columns.map((c) => (
                      <tr key={c.name} className={`border-t border-line align-top ${c.included ? "" : "opacity-50"}`}>
                        <td className="px-2 py-1.5">
                          <input
                            type="checkbox"
                            className={checkbox}
                            checked={c.included}
                            onChange={(e) => setState(setIncluded(state, c.name, e.target.checked))}
                            aria-label={t("ragnos.include", { column: c.name })}
                          />
                        </td>
                        <td className="px-2 py-1.5">
                          <div className="font-mono text-fg truncate" title={c.name}>{c.name}</div>
                          <div className="text-[11px] text-fg-subtle truncate" title={c.dataType}>{c.dataType}</div>
                        </td>
                        <td className="px-2 py-1.5">
                          <input value={c.label} disabled={!c.included} onChange={(e) => updateColumn(c.name, { label: e.target.value })} className={inputClass} />
                        </td>
                        <td className="px-2 py-1.5">
                          {c.searchTable ? (
                            <div className="space-y-1">
                              <div className="text-[11px] text-fg-muted truncate" title={c.searchTable}>{t("ragnos.searchOf", { table: c.searchTable })}</div>
                              <input
                                value={c.searchController}
                                disabled={!c.included}
                                onChange={(e) => updateColumn(c.name, { searchController: e.target.value })}
                                className={`${inputClass} font-mono`}
                                placeholder={t("ragnos.searchControllerPlaceholder")}
                                title={t("ragnos.searchControllerHint")}
                              />
                            </div>
                          ) : (
                            <select value={c.type} disabled={!c.included} onChange={(e) => updateColumn(c.name, { type: e.target.value as RagnosColumnState["type"] })} className={selectClass}>
                              {RAGNOS_FIELD_TYPES.map((type) => (
                                <option key={type} value={type}>
                                  {type}
                                </option>
                              ))}
                            </select>
                          )}
                        </td>
                        <td className="px-2 py-1.5">
                          <input value={c.rules} disabled={!c.included} onChange={(e) => updateColumn(c.name, { rules: e.target.value })} className={`${inputClass} font-mono`} />
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </section>

            <section className="grid grid-cols-2 gap-5">
              <div className="space-y-2">
                <h3 className={sectionLabel}>{t("ragnos.sections.grid")}</h3>
                <p className="text-[11px] text-fg-subtle">{t("ragnos.gridHint")}</p>
                <ol className="space-y-1" data-ragnos-grid>
                  {state.grid.map((name, index) => (
                    <li key={name} className="flex items-center gap-1 rounded-md border border-line px-2 py-1 text-xs">
                      <span className="w-4 text-[11px] text-fg-subtle">{index + 1}</span>
                      <span className="flex-1 font-mono truncate">{name}</span>
                      <button type="button" className={iconBtn} disabled={index === 0} onClick={() => update({ grid: moveGridColumn(state.grid, index, -1) })} aria-label={t("ragnos.moveUp")}>
                        <ArrowUp className="w-3 h-3" />
                      </button>
                      <button type="button" className={iconBtn} disabled={index === state.grid.length - 1} onClick={() => update({ grid: moveGridColumn(state.grid, index, 1) })} aria-label={t("ragnos.moveDown")}>
                        <ArrowDown className="w-3 h-3" />
                      </button>
                      <button type="button" className={iconBtn} onClick={() => update({ grid: state.grid.filter((g) => g !== name) })} aria-label={t("ragnos.removeFromGrid")}>
                        <X className="w-3 h-3" />
                      </button>
                    </li>
                  ))}
                </ol>
                <div className="flex gap-1.5">
                  <select value={gridToAdd} onChange={(e) => setGridToAdd(e.target.value)} className={`${selectClass} font-mono`} aria-label={t("ragnos.addToGrid")}>
                    <option value="">{t("ragnos.addToGrid")}</option>
                    {selectableColumns(state)
                      .filter((n) => !state.grid.includes(n))
                      .map((n) => (
                        <option key={n} value={n}>
                          {n}
                        </option>
                      ))}
                  </select>
                  <button
                    type="button"
                    className={ghostBtn}
                    disabled={!gridToAdd}
                    onClick={() => {
                      update({ grid: [...state.grid, gridToAdd] });
                      setGridToAdd("");
                    }}
                  >
                    <Plus className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>

              <div className="space-y-4">
                <div className="space-y-2">
                  <h3 className={sectionLabel}>{t("ragnos.sections.sorting")}</h3>
                  <div className="flex gap-1.5">
                    <select value={state.sortField} onChange={(e) => update({ sortField: e.target.value })} className={`${selectClass} font-mono`} aria-label={t("ragnos.sortField")}>
                      <option value="">{t("ragnos.noSorting")}</option>
                      {selectableColumns(state).map((n) => (
                        <option key={n} value={n}>
                          {n}
                        </option>
                      ))}
                    </select>
                    <select value={state.sortDirection} disabled={!state.sortField} onChange={(e) => update({ sortDirection: e.target.value as "asc" | "desc" })} className={`${selectClass} w-28`} aria-label={t("ragnos.sortDirection")}>
                      <option value="asc">{t("ragnos.asc")}</option>
                      <option value="desc">{t("ragnos.desc")}</option>
                    </select>
                  </div>
                </div>

                <div className="space-y-2">
                  <h3 className={sectionLabel}>{t("ragnos.sections.access")}</h3>
                  <div className="grid grid-cols-2 gap-1.5 text-xs text-fg">
                    {(["canInsert", "canUpdate", "canDelete", "canImport"] as const).map((key) => (
                      <label key={key} className="flex items-center gap-2">
                        <input type="checkbox" className={checkbox} checked={state[key]} onChange={(e) => update({ [key]: e.target.checked } as Partial<RagnosDialogState>)} />
                        {t(`ragnos.access.${key}`)}
                      </label>
                    ))}
                  </div>
                  <label className="block">
                    <span className={fieldLabel}>{t("ragnos.groups")}</span>
                    <input value={state.groups} onChange={(e) => update({ groups: e.target.value })} className={inputClass} placeholder="admin, ventas" />
                    <span className="mt-1 block text-[11px] text-fg-subtle">{t("ragnos.groupsHint")}</span>
                  </label>
                </div>
              </div>
            </section>

            <section className="space-y-2">
              <label className="flex items-center gap-2 text-xs text-fg">
                <input type="checkbox" className={checkbox} checked={state.menuEnabled} onChange={(e) => update({ menuEnabled: e.target.checked })} />
                <span className={sectionLabel}>{t("ragnos.sections.menu")}</span>
              </label>
              {state.menuEnabled && (
                <div className="grid grid-cols-3 gap-3">
                  <label className="block">
                    <span className={fieldLabel}>{t("ragnos.menuTitle")}</span>
                    <input value={state.menuTitle} onChange={(e) => update({ menuTitle: e.target.value })} className={inputClass} />
                  </label>
                  <label className="block">
                    <span className={fieldLabel}>{t("ragnos.menuIcon")}</span>
                    <input value={state.menuIcon} onChange={(e) => update({ menuIcon: e.target.value })} className={`${inputClass} font-mono`} placeholder="bi-table" />
                  </label>
                  <label className="block">
                    <span className={fieldLabel}>{t("ragnos.menuParent")}</span>
                    <input value={state.menuParent} onChange={(e) => update({ menuParent: e.target.value })} className={inputClass} placeholder={t("ragnos.menuParentPlaceholder")} />
                  </label>
                </div>
              )}
            </section>
          </div>

          {/* Spec, validation, command and Ragnos project */}
          <div className="min-h-0 overflow-y-auto border-t lg:border-t-0 lg:border-l border-line p-5 space-y-4 bg-raised">
            <div className="space-y-1.5">
              <div className="flex items-center justify-between">
                <h3 className={sectionLabel}>{t("ragnos.sections.validation")}</h3>
                {issues === null ? (
                  <Spinner className="w-3.5 h-3.5" />
                ) : isValid ? (
                  <span className="flex items-center gap-1 text-[11px] text-fg-muted" data-ragnos-valid>
                    <Check className="w-3.5 h-3.5 text-success" />
                    {t("ragnos.valid")}
                  </span>
                ) : (
                  <span className="flex items-center gap-1 text-[11px] text-fg-muted">
                    <AlertCircle className="w-3.5 h-3.5 text-danger" />
                    {t("ragnos.invalid", { count: issues.length })}
                  </span>
                )}
              </div>
              {issues && issues.length > 0 && (
                <ul className="space-y-1 text-xs" data-ragnos-issues>
                  {issues.map((issue, i) => (
                    <li key={`${issue.path}-${i}`} className="flex gap-2">
                      <code className="shrink-0 font-mono text-danger">{issue.path}</code>
                      <span className="text-fg">{issueText(issue)}</span>
                    </li>
                  ))}
                </ul>
              )}
            </div>

            <div className="space-y-1.5">
              <h3 className={sectionLabel}>{t("ragnos.sections.command")}</h3>
              <div className="flex items-start gap-1 rounded-md border border-line bg-canvas px-2 py-1.5">
                <Terminal className="w-3.5 h-3.5 text-fg-muted shrink-0 mt-0.5" />
                <code className="flex-1 break-all font-mono text-[11px] text-fg" data-ragnos-command>
                  {makeCommand(fileName)}
                </code>
                <button type="button" className={iconBtn} onClick={handleCopyCommand} aria-label={t("ragnos.copyCommand")} title={t("ragnos.copyCommand")}>
                  <Copy className="w-3 h-3" />
                </button>
              </div>
              <p className="text-[11px] text-fg-subtle">{t("ragnos.commandHint")}</p>
            </div>

            <div className="space-y-1.5">
              <h3 className={sectionLabel}>{t("ragnos.sections.spec", { file: fileName })}</h3>
              <pre className="max-h-72 overflow-auto rounded-md border border-line bg-canvas p-2.5 font-mono text-[11px] leading-relaxed text-fg" data-ragnos-json>
                {text}
              </pre>
            </div>

            <div className="space-y-2">
              <h3 className={sectionLabel}>{t("ragnos.sections.project")}</h3>
              <p className="text-[11px] text-fg-subtle">{t("ragnos.projectHint")}</p>
              <div className="flex items-center gap-1.5">
                <code className="flex-1 truncate rounded-md border border-line bg-canvas px-2 py-1.5 font-mono text-[11px] text-fg-muted" title={projectDir}>
                  {projectDir || t("ragnos.noProject")}
                </code>
                <button type="button" className={ghostBtn} onClick={handlePickProject}>
                  <FolderOpen className="w-3.5 h-3.5" />
                  {t("ragnos.chooseProject")}
                </button>
              </div>
              <label className="block">
                <span className={fieldLabel}>{t("ragnos.php")}</span>
                <input value={php} onChange={(e) => setPhp(e.target.value)} className={`${inputClass} font-mono`} placeholder="php" />
              </label>
              <div className="flex justify-end gap-1.5">
                <button type="button" className={secondaryBtn} disabled={!isValid || !projectDir || running !== null} onClick={() => handleRun("preview")} data-ragnos-preview>
                  {running === "preview" ? <Spinner className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
                  {t("ragnos.preview")}
                </button>
                <button type="button" className={secondaryBtn} disabled={!isValid || !projectDir || running !== null} onClick={() => handleRun("create")} data-ragnos-create>
                  {running === "create" ? <Spinner className="w-3.5 h-3.5" /> : <Hammer className="w-3.5 h-3.5" />}
                  {t("ragnos.create")}
                </button>
              </div>
              {output && (
                <div className="space-y-1" data-ragnos-output>
                  <div className="flex items-center justify-between text-[11px] text-fg-muted">
                    <span>{output.mode === "preview" ? t("ragnos.previewOutput") : t("ragnos.createOutput")}</span>
                    <span>
                      {output.result.timedOut
                        ? t("ragnos.timedOut")
                        : t("ragnos.exitCode", { code: output.result.exitCode ?? "?" })}
                    </span>
                  </div>
                  <pre className="max-h-80 overflow-auto rounded-md border border-line bg-canvas p-2.5 font-mono text-[11px] leading-relaxed text-fg whitespace-pre-wrap">
                    {[output.result.stdout, output.result.stderr].filter(Boolean).join("\n") || t("ragnos.noOutput")}
                  </pre>
                </div>
              )}
            </div>
          </div>
        </div>
      )}
    </Modal>
  );
};
