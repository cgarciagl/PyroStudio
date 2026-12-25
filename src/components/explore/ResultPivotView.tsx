import { useCallback, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { inferColumns } from "../../utils/exploreChart";
import { distinctCounts, groupRows, suggestPivot, type PivotNeeds } from "../../utils/pivot";
import { PivotView } from "./PivotView";
import { formatCount } from "./profileFormat";

/** Rows a query shows at most: with fewer, the result is complete. */
const RESULT_LIMIT = 5_000;

interface ResultPivotViewProps {
  columns: string[];
  rows: unknown[][];
  /** Title of the query. */
  name: string;
}

/** "Pivot table" of the loaded rows of a query; the query is not run again. */
export function ResultPivotView({ columns, rows, name }: ResultPivotViewProps) {
  const { t } = useTranslation("explore");
  const known = useMemo(() => inferColumns(columns, rows), [columns, rows]);
  const suggestion = useMemo(() => {
    const counts = distinctCounts(columns, rows);
    return suggestPivot(known, (column) => counts.get(column) ?? 0);
  }, [columns, rows, known]);
  const read = useCallback((needs: PivotNeeds) => groupRows(columns, rows, needs), [columns, rows]);
  const isCut = rows.length >= RESULT_LIMIT;
  return (
    <PivotView
      name={name}
      columns={known}
      read={read}
      version={rows}
      suggestion={suggestion}
      scope={
        isCut ? (
          <span title={t("pivot.rowsCutHint")}>
            {t("pivot.rowsCut", { rows: formatCount(rows.length) })}
            <span className="ml-2 text-fg-muted">{t("pivot.rowsCutHint")}</span>
          </span>
        ) : undefined
      }
    />
  );
}
