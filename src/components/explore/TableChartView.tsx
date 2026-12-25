import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { ColumnMetadata } from "../../types/database";
import type { ChartRows } from "../../types/dataProfile";
import { dbService } from "../../services/tauriDb";
import { errorText } from "../../utils/errors";
import { uid } from "../../utils/uid";
import {
  inferColumns,
  neededColumns,
  suggestExplore,
  type ExploreColumn,
  type ExploreKind,
  type ExploreSelection,
} from "../../utils/exploreChart";
import { ChartKindButtons } from "./ChartKindButtons";
import { ExploreChart } from "./ExploreChart";
import { formatCount } from "./profileFormat";

const KINDS: ExploreKind[] = ["histogram", "scatter", "violin"];
const BINARY = /blob|binary(?!_)|bytea|^raw|^long raw|image|geometry|geography|json|xml|clob|\(max\)|sdo_/i;
const NUMBER = /int|serial|dec|numeric|number|float|double|real|money|^year/i;
const DATE = /^(date|timestamp|smalldatetime)/i;

/** What each column can be used for, from its declared type. */
export function chartColumns(columns: ColumnMetadata[]): ExploreColumn[] {
  return columns
    .filter((c) => !BINARY.test(c.column_type || c.data_type))
    .map((c) => {
      const type = c.column_type || c.data_type;
      // "point" and "interval" contain "int".
      const isNumber = NUMBER.test(type) && !/^(point|interval)/i.test(type);
      return { name: c.name, kind: DATE.test(type) ? "date" : isNumber ? "number" : "text" };
    });
}

interface TableChartViewProps {
  database: string;
  table: string;
  columns: ColumnMetadata[];
  /** Columns to draw at first; empty lets the chart choose. */
  picked: string[];
}

/** "Chart" tab of a table: draws a sample, so it takes the same on any size. */
export function TableChartView({ database, table, columns, picked }: TableChartViewProps) {
  const { t } = useTranslation("explore");
  const declared = useMemo(() => chartColumns(columns), [columns]);
  const [selection, setSelection] = useState<ExploreSelection>(() => suggestExplore(declared, picked));
  const [data, setData] = useState<ChartRows | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const needed = neededColumns(selection);
  const key = JSON.stringify(needed);
  useEffect(() => {
    const names: string[] = JSON.parse(key);
    if (!names.length) return;
    const operationId = `chart-${uid()}`;
    let active = true;
    setIsLoading(true);
    setError(null);
    dbService
      .sampleChartRows({ operationId, database, table, columns: names })
      .then((rows) => active && setData(rows))
      .catch((err) => active && setError(errorText(err)))
      .finally(() => active && setIsLoading(false));
    return () => {
      active = false;
      void dbService.cancelProfile(operationId).catch(() => {});
    };
  }, [database, table, key]);

  // SQLite keeps dates in text columns: the values say what they are.
  const known = useMemo(() => {
    if (!data) return declared;
    const seen = inferColumns(data.columns, data.rows);
    return declared.map((c) =>
      c.kind === "text" && seen.find((s) => s.name === c.name)?.kind === "date" ? { ...c, kind: "date" as const } : c,
    );
  }, [declared, data]);

  const isReady = data !== null && needed.every((name) => data.columns.includes(name));
  const rows = data ? formatCount(data.rows.length) : "";
  const scope = !data
    ? ""
    : data.scope === "sample"
      ? t("chart.sampleUsed", { rows })
      : data.scope === "first_rows"
        ? t("chart.firstRowsUsed", { rows })
        : t("chart.rowsUsed", { rows });

  return (
    <ExploreChart
      kinds={
        <ChartKindButtons
          kinds={KINDS}
          active={selection.kind}
          onChange={(kind) => setSelection((s) => withKind(s, kind as ExploreKind, known))}
        />
      }
      columns={known}
      selection={selection}
      onChange={(change) => setSelection((s) => ({ ...s, ...change }))}
      data={isReady ? data : null}
      isLoading={isLoading}
      error={error}
      scope={scope}
    />
  );
}

/** Changes the chart type keeping the columns that still make sense. */
export function withKind(selection: ExploreSelection, kind: ExploreKind, columns: ExploreColumn[]): ExploreSelection {
  const isMeasure = (name: string) => columns.some((c) => c.name === name && c.kind !== "text");
  const next = { ...selection, kind };
  if (kind === "violin" && !isMeasure(next.value)) next.value = selection.x;
  if (kind === "scatter" && isMeasure(selection.value) && selection.kind !== "scatter") {
    if (selection.value === next.y) next.y = next.x;
    next.x = selection.value;
  }
  if (kind !== "scatter" && selection.kind === "scatter" && isMeasure(selection.x)) next.value = selection.x;
  return next;
}
