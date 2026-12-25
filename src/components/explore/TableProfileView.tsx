import { Loader2, RefreshCw, Sparkles } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { DbEngine } from "../../types/database";
import type { DataProfile } from "../../types/dataProfile";
import { useState } from "react";
import { ghostBtn, secondaryBtn } from "../ui/styles";
import { DataProfilePanel } from "./DataProfilePanel";
import { ExplainProfileModal } from "./ExplainProfileModal";
import { formatCount } from "./profileFormat";
import { useTableProfile } from "./useTableProfile";

interface TableProfileViewProps {
  database: string;
  table: string;
  engine: DbEngine;
  onShowRows: (filter: string) => void;
  onChart: (column: string) => void;
  onOpenPython: () => void;
}

/** Which rows the profile describes, in words. */
export function useScopeText(profile: DataProfile | null): string {
  const { t } = useTranslation("explore");
  if (!profile) return "";
  const rows = formatCount(profile.rows);
  switch (profile.scope) {
    case "full":
      return t("profile.scopeFull", { rows });
    case "loaded":
      return t("profile.scopeLoaded", { rows });
    case "first_rows":
      return t("profile.scopeFirst", { rows });
    case "sample":
      return profile.estimated_rows && profile.estimated_rows > profile.rows
        ? t("profile.scopeSampleOf", { rows, total: formatCount(profile.estimated_rows) })
        : t("profile.scopeSample", { rows });
  }
}

/** "Profile" tab of a table: a sample first, the whole table only when asked. */
export function TableProfileView({ database, table, engine, onShowRows, onChart, onOpenPython }: TableProfileViewProps) {
  const { t } = useTranslation("explore");
  const { profile, isLoading, progress, error, cancelled, load, cancel } = useTableProfile(database, table, true);
  const scope = useScopeText(profile);
  const [isExplaining, setIsExplaining] = useState(false);

  return (
    <div data-table-profile className="flex-1 min-h-0 flex flex-col">
      <div
        data-inspector-actions
        className="px-4 py-1 border-b border-line bg-surface flex flex-wrap items-center gap-x-3 gap-y-1 text-xs"
      >
        {isLoading ? (
          <span role="status" className="flex items-center gap-2 text-fg-muted">
            <Loader2 className="w-3.5 h-3.5 animate-spin" />
            {progress === null ? t("profile.loading") : t("profile.loadingAll", { rows: formatCount(progress) })}
          </span>
        ) : (
          <span className="text-fg" title={profile?.scope === "first_rows" ? t("profile.scopeFirstHint") : undefined}>
            {scope}
          </span>
        )}
        <div className="ml-auto flex items-center gap-1.5">
          {isLoading ? (
            <button type="button" className={ghostBtn} onClick={cancel}>{t("profile.cancel")}</button>
          ) : (
            <>
              {profile && profile.scope !== "full" && (
                <button
                  type="button"
                  className={ghostBtn}
                  onClick={() => void load(true)}
                  title={t("profile.analyzeAllTitle")}
                >
                  {t("profile.analyzeAll")}
                </button>
              )}
              <button type="button" className={ghostBtn} onClick={() => void load(false)}>
                <RefreshCw className="w-3.5 h-3.5" /> {t("profile.refresh")}
              </button>
            </>
          )}
          {profile && profile.rows > 0 && !isLoading && (
            <button type="button" className={ghostBtn} onClick={() => setIsExplaining(true)}>
              <Sparkles className="w-3.5 h-3.5" /> {t("ai.button")}
            </button>
          )}
          <button type="button" className={secondaryBtn} onClick={onOpenPython}>{t("python.open")}</button>
        </div>
      </div>

      {isExplaining && profile && (
        <ExplainProfileModal profile={profile} name={table} onClose={() => setIsExplaining(false)} />
      )}
      {profile?.scope === "first_rows" && (
        <p className="px-4 py-1.5 border-b border-line text-[11px] text-fg-muted">{t("profile.scopeFirstHint")}</p>
      )}
      {error && (
        <div role="alert" className="px-4 py-2 border-b border-line text-xs">
          <span className="text-danger">{t("profile.errorTitle")}.</span>{" "}
          <span className="text-fg-muted">{error}</span>
        </div>
      )}

      {profile && profile.rows > 0 ? (
        <DataProfilePanel profile={profile} engine={engine} onShowRows={onShowRows} onChart={onChart} />
      ) : (
        !isLoading && (
          <div className="flex-1 flex flex-col items-center justify-center gap-3 p-6 text-xs text-fg-muted">
            {profile ? t("profile.noRows") : cancelled ? t("profile.cancelled") : null}
            {!profile && (
              <button type="button" className={secondaryBtn} onClick={() => void load(false)}>{t("profile.retry")}</button>
            )}
          </div>
        )
      )}
    </div>
  );
}
