import { formatDecimal } from "../../i18n/format";
import React, { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { CheckCircle2, FolderOpen, Loader2, RefreshCw, Square, XCircle } from "lucide-react";
import { dbService } from "../../services/tauriDb";
import type {
  GbakFileLocation,
  GbakProgressEvent,
  GbakRunResult,
  GbakStatus,
} from "../../types/database";
import { errorText } from "../../utils/errors";
import { ConfirmModal } from "../ConfirmModal";
import { Segmented, SelectControl, SettingGroup, SettingRow, Switch } from "../settings/controls";
import { iconBtn, inputClass, primaryBtn, secondaryBtn } from "../ui/styles";
import { formatBytes } from "./formatBytes";

const GBAK_PATH_KEY = "pyro.firebird.gbakPath";
const MAX_LOG_LINES = 200;
const PAGE_SIZES = [4096, 8192, 16384, 32768];

function newOperationId(): string {
  return `gbak-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
}

function defaultBackupName(database: string): string {
  const base = (database.split(/[\\/]/).pop() || "firebird").replace(/\.[^.]+$/, "");
  const stamp = new Date().toISOString().replace(/[-:]/g, "").replace("T", "_").slice(0, 15);
  return `${base.replace(/[^a-zA-Z0-9_-]/g, "_")}_${stamp}.fbk`;
}

/** Live gbak output and the final result of one run. */
const RunOutput: React.FC<{
  running: boolean;
  lines: string[];
  result: GbakRunResult | null;
  error: string | null;
}> = ({
  running,
  lines,
  result,
  error,
}) => {
  const { t } = useTranslation("backup");
  const logRef = useRef<HTMLPreElement>(null);
  useEffect(() => {
    if (logRef.current) logRef.current.scrollTop = logRef.current.scrollHeight;
  }, [lines]);
  return (
    <div className="space-y-2" role="status" data-result={running ? undefined : ""}>
      {result?.success && (
        <div className="flex items-start gap-2 p-3 rounded-lg border border-line bg-raised text-xs text-fg">
          <CheckCircle2 className="w-4 h-4 text-success shrink-0 mt-0.5" />
          <span>
            {t("firebird.success", { seconds: formatDecimal((result.durationMs / 1000), 1) })}
            {result.fileSize != null && ` · ${formatBytes(result.fileSize)}`}
          </span>
        </div>
      )}
      {(error || (result && !result.success)) && (
        <div className="flex items-start gap-2 p-3 rounded-lg border border-line bg-raised text-xs text-fg">
          <XCircle className="w-4 h-4 text-danger shrink-0 mt-0.5" />
          <span className="whitespace-pre-wrap break-words">
            {result?.cancelled ? t("firebird.cancelled") : error || result?.error}
          </span>
        </div>
      )}
      {lines.length > 0 && (
        <pre
          ref={logRef}
          aria-label={t("firebird.log")}
          className="max-h-48 overflow-y-auto p-3 rounded-lg border border-line bg-surface text-[11px] font-mono text-fg-muted whitespace-pre-wrap"
        >
          {lines.join("\n")}
        </pre>
      )}
    </div>
  );
};

/**
 * Firebird backup and restore with gbak (docs/FIREBIRD_PLAN.md, phase 5).
 * Self-contained: the MariaDB/MySQL backup state does not apply to Firebird.
 */
export const FirebirdGbakPanel: React.FC<{
  tab: "backup" | "restore";
  database: string;
  onBusyChange: (busy: boolean) => void;
  /** Footer of the dialog, where the main button goes as in the other engines. */
  footer: HTMLElement | null;
  onClose: () => void;
}> = ({ tab, database, onBusyChange, footer, onClose }) => {
  const { t } = useTranslation("backup");
  const [gbakPath, setGbakPath] = useState<string>(() => localStorage.getItem(GBAK_PATH_KEY) ?? "");
  const [status, setStatus] = useState<GbakStatus | null>(null);
  const [checking, setChecking] = useState(false);

  const [location, setLocation] = useState<GbakFileLocation>("local");
  const [backupFile, setBackupFile] = useState("");
  const [skipGc, setSkipGc] = useState(false);
  const [restoreFile, setRestoreFile] = useState("");
  const [targetDatabase, setTargetDatabase] = useState("");
  const [replace, setReplace] = useState(false);
  const [pageSize, setPageSize] = useState<number | null>(null);
  const [confirmReplace, setConfirmReplace] = useState(false);

  const [running, setRunning] = useState(false);
  const [lines, setLines] = useState<string[]>([]);
  const [result, setResult] = useState<GbakRunResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const operationRef = useRef<string | null>(null);
  const outputRef = useRef<HTMLDivElement>(null);

  const checkGbak = useCallback(async (path: string) => {
    setChecking(true);
    try {
      setStatus(await dbService.firebirdGbakStatus(path));
    } catch (err: unknown) {
      setStatus({ found: false, executable: null, version: null, error: errorText(err) });
    } finally {
      setChecking(false);
    }
  }, []);

  useEffect(() => {
    void checkGbak(localStorage.getItem(GBAK_PATH_KEY) ?? "");
  }, [checkGbak]);

  useEffect(() => {
    onBusyChange(running);
  }, [running, onBusyChange]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      const stop = await listen<GbakProgressEvent>("firebird-gbak-progress", (event) => {
        if (event.payload.operationId !== operationRef.current) return;
        setLines((previous) => [...previous.slice(-(MAX_LOG_LINES - 1)), event.payload.line]);
      });
      if (disposed) stop();
      else unlisten = stop;
    })().catch((err) => console.error("No se pudo escuchar el progreso de gbak:", err));
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // The output is above the form: bring it into view when a run starts and ends.
  useEffect(() => {
    if (running || result || error) outputRef.current?.scrollIntoView?.({ block: "nearest" });
  }, [running, result, error]);

  // Results belong to one tab: switching tabs starts clean.
  useEffect(() => {
    setLines([]);
    setResult(null);
    setError(null);
  }, [tab]);

  const saveGbakPath = (path: string) => {
    setGbakPath(path);
    if (path.trim()) localStorage.setItem(GBAK_PATH_KEY, path.trim());
    else localStorage.removeItem(GBAK_PATH_KEY);
  };

  const pickGbak = async () => {
    const path = await dbService.pickGbakExecutableDialog();
    if (path) {
      saveGbakPath(path);
      void checkGbak(path);
    }
  };

  const pickBackupFile = async () => {
    const path =
      tab === "backup"
        ? await dbService.saveFirebirdBackupDialog(defaultBackupName(database))
        : await dbService.openFirebirdBackupDialog();
    if (path) {
      if (tab === "backup") setBackupFile(path);
      else setRestoreFile(path);
    }
  };

  const run = async (action: (operationId: string) => Promise<GbakRunResult>) => {
    const operationId = newOperationId();
    operationRef.current = operationId;
    setLines([]);
    setResult(null);
    setError(null);
    setRunning(true);
    try {
      setResult(await action(operationId));
    } catch (err: unknown) {
      setError(errorText(err));
    } finally {
      setRunning(false);
    }
  };

  const startBackup = () =>
    run((operationId) =>
      dbService.firebirdGbakBackup({
        operationId,
        filePath: backupFile.trim(),
        location,
        gbakPath: gbakPath || null,
        skipGarbageCollection: skipGc,
      }),
    );

  const startRestore = () =>
    run((operationId) =>
      dbService.firebirdGbakRestore({
        operationId,
        backupPath: restoreFile.trim(),
        location,
        targetDatabase: targetDatabase.trim(),
        replace,
        pageSize,
        gbakPath: gbakPath || null,
      }),
    );

  const cancel = () => {
    if (operationRef.current) void dbService.cancelFirebirdGbak(operationRef.current);
  };

  const gbakReady = status?.found === true;
  const file = tab === "backup" ? backupFile : restoreFile;
  const missing = !status
    ? null
    : !gbakReady
      ? t("firebird.missing.gbak")
      : file.trim() === ""
        ? t(location === "server" ? "firebird.missing.serverPath" : tab === "backup" ? "firebird.missing.destination" : "footer.missing.file")
        : tab === "restore" && targetDatabase.trim() === ""
          ? t("footer.missing.target")
          : null;
  const canStart = gbakReady && !running && missing === null;
  // gbak answers with its own command-line switch; say which setting it is here.
  const targetExists = tab === "restore" && !replace && /already exists/i.test(result?.error ?? "");
  const failure = error ?? (targetExists ? t("firebird.targetExists", { target: targetDatabase.trim() }) : null);

  return (
    <div className="space-y-5">
      <div ref={outputRef} className="scroll-mt-14 empty:hidden">
        {(running || result || error) && <RunOutput running={running} lines={lines} result={result} error={failure} />}
      </div>

      <SettingGroup title={t("firebird.gbakTitle")}>
        <SettingRow
          title={t("firebird.gbakPath")}
          description={t("firebird.gbakSubtitle")}
          below={
            <>
              {status && (
                <p className="flex items-start gap-1.5 text-[11px] text-fg-muted break-all">
                  {gbakReady ? (
                    <CheckCircle2 className="w-3.5 h-3.5 text-success shrink-0" aria-label={t("firebird.gbakFound")} />
                  ) : (
                    <XCircle className="w-3.5 h-3.5 text-danger shrink-0" aria-label={t("firebird.gbakMissing")} />
                  )}
                  <span>{gbakReady ? `${status.executable} · ${status.version}` : status.error}</span>
                </p>
              )}
              <div className="flex gap-2">
                <input
                  className={inputClass}
                  value={gbakPath}
                  placeholder={t("firebird.gbakPathPlaceholder")}
                  aria-label={t("firebird.gbakPath")}
                  disabled={running}
                  onChange={(e) => saveGbakPath(e.target.value)}
                  onBlur={() => void checkGbak(gbakPath)}
                />
                <button type="button" className={secondaryBtn} onClick={() => void pickGbak()} disabled={running}>
                  <FolderOpen className="w-3.5 h-3.5" />
                  <span>{t("firebird.browse")}</span>
                </button>
              </div>
            </>
          }
        >
          <button
            type="button"
            className={iconBtn}
            onClick={() => void checkGbak(gbakPath)}
            disabled={running || checking}
            aria-label={t("firebird.recheck")}
            title={t("firebird.recheck")}
          >
            <RefreshCw className={`w-3.5 h-3.5 ${checking ? "animate-spin" : ""}`} />
          </button>
        </SettingRow>
      </SettingGroup>

      <fieldset disabled={running} className="space-y-5 min-w-0">
        <SettingGroup title={tab === "backup" ? t("firebird.backupFile") : t("firebird.restoreFile")}>
          {tab === "backup" && (
            <SettingRow title={t("firebird.sourceDatabase")}>
              <span className="font-mono text-xs text-fg break-all">{database}</span>
            </SettingRow>
          )}
          <SettingRow title={t("firebird.location")} description={t(`firebird.locations.${location}Hint`)}>
            <Segmented
              label={t("firebird.location")}
              value={location}
              options={[
                { value: "local", label: t("firebird.locations.local") },
                { value: "server", label: t("firebird.locations.server") },
              ]}
              onChange={setLocation}
            />
          </SettingRow>
          <div className="px-4 py-3 flex gap-2">
            <input
              id="gbak-file"
              className={`${inputClass} font-mono`}
              value={file}
              readOnly={location === "local"}
              aria-label={tab === "backup" ? t("firebird.backupFile") : t("firebird.restoreFile")}
              placeholder={location === "local" ? t("firebird.chooseFile") : t("firebird.serverPathPlaceholder")}
              onChange={(e) => (tab === "backup" ? setBackupFile(e.target.value) : setRestoreFile(e.target.value))}
            />
            {location === "local" && (
              <button type="button" className={secondaryBtn} onClick={() => void pickBackupFile()}>
                <FolderOpen className="w-3.5 h-3.5" />
                <span>{t("firebird.browse")}</span>
              </button>
            )}
          </div>
        </SettingGroup>

        {tab === "backup" ? (
          <SettingGroup title={t("firebird.groupOptions")}>
            <SettingRow title={t("firebird.skipGc")} description={t("firebird.skipGcHint")}>
              <Switch label={t("firebird.skipGc")} checked={skipGc} onChange={setSkipGc} />
            </SettingRow>
          </SettingGroup>
        ) : (
          <SettingGroup title={t("restoreTab.targetDbHeader")}>
            <SettingRow
              title={t("firebird.targetDatabase")}
              description={t("firebird.targetHint")}
              below={
                <input
                  id="gbak-target"
                  className={`${inputClass} font-mono`}
                  aria-label={t("firebird.targetDatabase")}
                  value={targetDatabase}
                  placeholder={t("firebird.targetPlaceholder")}
                  onChange={(e) => setTargetDatabase(e.target.value)}
                />
              }
            />
            <SettingRow title={t("firebird.replace")} description={t("firebird.replaceHint")}>
              <Switch label={t("firebird.replace")} checked={replace} onChange={setReplace} />
            </SettingRow>
            <SettingRow title={t("firebird.pageSize")}>
              <SelectControl
                label={t("firebird.pageSize")}
                value={pageSize ?? 0}
                options={[
                  { value: 0, label: t("firebird.pageSizeKeep") },
                  ...PAGE_SIZES.map((size) => ({ value: size, label: String(size) })),
                ]}
                onChange={(size) => setPageSize(size || null)}
              />
            </SettingRow>
          </SettingGroup>
        )}
      </fieldset>

      {footer &&
        createPortal(
          <>
            <p className="flex-1 min-w-0 text-[11px] text-fg-muted" aria-live="polite" data-backup-hint>
              {!running && missing}
            </p>
            {running ? (
              <button type="button" className={secondaryBtn} onClick={cancel}>
                <Square className="w-3.5 h-3.5" />
                <span>{t("firebird.cancel")}</span>
              </button>
            ) : (
              <button type="button" className={secondaryBtn} onClick={onClose}>
                {t("footer.close")}
              </button>
            )}
            <button
              type="button"
              className={primaryBtn}
              disabled={!canStart}
              data-backup-action
              onClick={() => {
                if (tab === "restore" && replace) setConfirmReplace(true);
                else void (tab === "backup" ? startBackup() : startRestore());
              }}
            >
              {running && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
              {tab === "backup"
                ? t(running ? "footer.generatingBackup" : "footer.startBackup")
                : t(running ? "footer.restoringDb" : "footer.startRestore")}
            </button>
          </>,
          footer,
        )}

      <ConfirmModal
        isOpen={confirmReplace}
        title={t("firebird.replaceTitle")}
        message={t("firebird.replaceMessage", { target: targetDatabase.trim() })}
        confirmText={t("footer.startRestore")}
        variant="danger"
        icon="alert"
        onClose={() => setConfirmReplace(false)}
        onConfirm={() => {
          setConfirmReplace(false);
          void startRestore();
        }}
      />
    </div>
  );
};
