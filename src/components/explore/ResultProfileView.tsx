import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { DbEngine } from "../../types/database";
import type { DataProfile } from "../../types/dataProfile";
import { dbService } from "../../services/tauriDb";
import { errorText } from "../../utils/errors";
import { InspectorLoading } from "../tableViewer/InspectorLoading";
import { DataProfilePanel } from "./DataProfilePanel";
import { useScopeText } from "./TableProfileView";

interface ResultProfileViewProps {
  columns: string[];
  rows: unknown[][];
  engine: DbEngine;
  onChart: (column: string) => void;
}

/** "Profile" of the loaded rows of a query; the query is not run again. */
export function ResultProfileView({ columns, rows, engine, onChart }: ResultProfileViewProps) {
  const { t } = useTranslation("explore");
  const [profile, setProfile] = useState<DataProfile | null>(null);
  const [error, setError] = useState<string | null>(null);
  const scope = useScopeText(profile);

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
      <p className="px-4 py-2 border-b border-line text-xs text-fg">{scope}</p>
      <DataProfilePanel profile={profile} engine={engine} onChart={onChart} />
    </div>
  );
}
