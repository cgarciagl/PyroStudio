import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { DbEngine } from "../../types/database";
import type { DataProfile } from "../../types/dataProfile";
import { dbService } from "../../services/tauriDb";
import { errorText } from "../../utils/errors";
import { Sparkles } from "lucide-react";
import { ghostBtn, secondaryBtn } from "../ui/styles";
import { ExplainProfileModal } from "./ExplainProfileModal";
import { InspectorLoading } from "../tableViewer/InspectorLoading";
import { DataProfilePanel } from "./DataProfilePanel";
import { useScopeText } from "./TableProfileView";

interface ResultProfileViewProps {
  columns: string[];
  rows: unknown[][];
  engine: DbEngine;
  /** Title of the query. */
  name: string;
  onOpenPython?: () => void;
  onChart: (column: string) => void;
}

/** "Profile" of the loaded rows of a query; the query is not run again. */
export function ResultProfileView({ columns, rows, engine, name, onOpenPython, onChart }: ResultProfileViewProps) {
  const { t } = useTranslation("explore");
  const [profile, setProfile] = useState<DataProfile | null>(null);
  const [error, setError] = useState<string | null>(null);
  const scope = useScopeText(profile);
  const [isExplaining, setIsExplaining] = useState(false);

  useEffect(() => {
    let active = true;
    setProfile(null);
    setError(null);
    dbService
      .profileRows(columns, rows)
      .then((result) => active && setProfile(result))
      .catch((err) => active && setError(errorText(err)));
    return () => {
      active = false;
    };
  }, [columns, rows]);

  if (error) return <p role="alert" className="p-6 text-xs text-danger">{error}</p>;
  if (!profile) return <InspectorLoading label={t("profile.loading")} />;
  return (
    <div className="h-full min-h-0 flex flex-col bg-surface">
      <div className="px-4 py-1 border-b border-line flex items-center justify-between gap-3 text-xs text-fg">
        {scope}
        <span className="flex items-center gap-1.5">
          {profile.rows > 0 && (
            <button type="button" className={ghostBtn} onClick={() => setIsExplaining(true)}>
              <Sparkles className="w-3.5 h-3.5" /> {t("ai.button")}
            </button>
          )}
          {onOpenPython && (
            <button type="button" className={secondaryBtn} onClick={onOpenPython}>{t("python.open")}</button>
          )}
        </span>
      </div>
      {isExplaining && <ExplainProfileModal profile={profile} name={name} onClose={() => setIsExplaining(false)} />}
      <DataProfilePanel profile={profile} engine={engine} onChart={onChart} />
    </div>
  );
}
