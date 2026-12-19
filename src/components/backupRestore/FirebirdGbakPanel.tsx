import { formatDecimal } from "../../i18n/format";
import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { CheckCircle2, FolderOpen, Loader2, Play, RefreshCw, Square, XCircle } from "lucide-react";
import { dbService } from "../../services/tauriDb";
import type {
  GbakFileLocation,
  GbakProgressEvent,
  GbakRunResult,
  GbakStatus,
} from "../../types/database";
import { errorText } from "../../utils/errors";
import { ConfirmModal } from "../ConfirmModal";
import { cardClass, fieldLabel, inputClass, primaryBtn, secondaryBtn, selectClass } from "../ui/styles";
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
const RunOutput: React.FC<{ lines: string[]; result: GbakRunResult | null; error: string | null }> = ({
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
    <div className="space-y-2">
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
}> = ({ tab, database, onBusyChange }) => {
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
  const canStart =
    gbakReady && !running && file.trim() !== "" && (tab === "backup" || targetDatabase.trim() !== "");

  return (
    <div className="space-y-5">
      {/* gbak executable */}
      <div className={`${cardClass} p-4 space-y-3`}>
        <div className="flex items-start justify-between gap-3">
          <div>
            <h4 className="text-xs font-semibold text-fg">{t("firebird.gbakTitle")}</h4>
            <p className="text-[11px] text-fg-muted">{t("firebird.gbakSubtitle")}</p>
          </div>
          {checking ? (
            <Loader2 className="w-4 h-4 animate-spin text-fg-muted" />
          ) : gbakReady ? (
            <CheckCircle2 className="w-4 h-4 text-success" aria-label={t("firebird.gbakFound")} />
          ) : (
            <XCircle className="w-4 h-4 text-danger" aria-label={t("firebird.gbakMissing")} />
          )}
        </div>
        {status && (
          <p className="text-[11px] font-mono text-fg-muted break-all">
            {gbakReady ? `${status.executable} · ${status.version}` : status.error}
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
          <button
            type="button"
            className={secondaryBtn}
            onClick={() => void checkGbak(gbakPath)}
            disabled={running || checking}
            aria-label={t("firebird.recheck")}
            title={t("firebird.recheck")}
          >
            <RefreshCw className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {/* Where the .fbk file lives */}
      <div className="space-y-2">
        <span className={fieldLabel}>{t("firebird.location")}</span>
        <div className="grid grid-cols-2 gap-2">
          {(["local", "server"] as const).map((value) => (
            <label
              key={value}
              className={`p-3 rounded-lg border cursor-pointer text-xs ${
                location === value ? "border-accent bg-accent-soft" : "border-line bg-surface"
              }`}
            >
              <input
                type="radio"
                name="gbak-location"
                className="mr-2"
                checked={location === value}
                disabled={running}
                onChange={() => setLocation(value)}
              />
              <span className="font-semibold text-fg">{t(`firebird.locations.${value}`)}</span>
              <span className="block text-[11px] text-fg-muted mt-1">{t(`firebird.locations.${value}Hint`)}</span>
            </label>
          ))}
        </div>
      </div>

      <div className="space-y-2">
        <label className={fieldLabel} htmlFor="gbak-file">
          {tab === "backup" ? t("firebird.backupFile") : t("firebird.restoreFile")}
        </label>
        <div className="flex gap-2">
          <input
            id="gbak-file"
            className={`${inputClass} font-mono`}
            value={file}
            disabled={running}
            readOnly={location === "local"}
            placeholder={
              location === "local" ? t("firebird.chooseFile") : t("firebird.serverPathPlaceholder")
            }
            onChange={(e) => (tab === "backup" ? setBackupFile(e.target.value) : setRestoreFile(e.target.value))}
          />
          {location === "local" && (
            <button type="button" className={secondaryBtn} onClick={() => void pickBackupFile()} disabled={running}>
              <FolderOpen className="w-3.5 h-3.5" />
              <span>{t("firebird.browse")}</span>
            </button>
          )}
        </div>
      </div>

      {tab === "backup" ? (
        <div className="space-y-2">
          <p className="text-[11px] text-fg-muted">
            {t("firebird.sourceDatabase")} <span className="font-mono text-fg">{database}</span>
          </p>
          <label className="flex items-center gap-2 text-xs text-fg">
            <input type="checkbox" checked={skipGc} disabled={running} onChange={(e) => setSkipGc(e.target.checked)} />
            {t("firebird.skipGc")}
          </label>
        </div>
      ) : (
        <div className="space-y-3">
          <div className="space-y-1">
            <label className={fieldLabel} htmlFor="gbak-target">
              {t("firebird.targetDatabase")}
            </label>
            <input
              id="gbak-target"
              className={`${inputClass} font-mono`}
              value={targetDatabase}
              disabled={running}
              placeholder={t("firebird.targetPlaceholder")}
              onChange={(e) => setTargetDatabase(e.target.value)}
            />
            <p className="text-[11px] text-fg-muted">{t("firebird.targetHint")}</p>
          </div>
          <div className="flex flex-wrap items-center gap-4">
            <label className="flex items-center gap-2 text-xs text-fg">
              <input type="checkbox" checked={replace} disabled={running} onChange={(e) => setReplace(e.target.checked)} />
              {t("firebird.replace")}
            </label>
            <label className="flex items-center gap-2 text-xs text-fg">
              {t("firebird.pageSize")}
              <select
                className={`${selectClass.replace("w-full", "w-auto")}`}
                value={pageSize ?? ""}
                disabled={running}
                onChange={(e) => setPageSize(e.target.value ? Number(e.target.value) : null)}
              >
                <option value="">{t("firebird.pageSizeKeep")}</option>
                {PAGE_SIZES.map((size) => (
                  <option key={size} value={size}>
                    {size}
                  </option>
                ))}
              </select>
            </label>
          </div>
        </div>
      )}

      <div className="flex items-center gap-2">
        <button
          type="button"
          className={primaryBtn}
          disabled={!canStart}
          onClick={() => {
            if (tab === "restore" && replace) setConfirmReplace(true);
            else void (tab === "backup" ? startBackup() : startRestore());
          }}
        >
          {running ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Play className="w-3.5 h-3.5" />}
          <span>{tab === "backup" ? t("firebird.startBackup") : t("firebird.startRestore")}</span>
        </button>
        {running && (
          <button type="button" className={secondaryBtn} onClick={cancel}>
            <Square className="w-3.5 h-3.5" />
            <span>{t("firebird.cancel")}</span>
          </button>
        )}
      </div>

      <RunOutput lines={lines} result={result} error={error} />

      <ConfirmModal
        isOpen={confirmReplace}
        title={t("firebird.replaceTitle")}
        message={t("firebird.replaceMessage", { target: targetDatabase.trim() })}
        confirmText={t("firebird.startRestore")}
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
