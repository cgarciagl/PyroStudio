import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { ColumnMetadata, DbEngine } from "../../types/database";
import type { ChartRows, Timeline } from "../../types/dataProfile";
import { dbService } from "../../services/tauriDb";
import { recordFilter } from "../../utils/profileFilters";
import { errorText } from "../../utils/errors";
import { stopServer } from "../../utils/stopServer";
import { uid } from "../../utils/uid";
import { secondaryBtn } from "../ui/styles";
import {
  inferColumns,
  isDateType,
  isNumericType,
  neededColumns,
  suggestExplore,
  type ExploreColumn,
  type ExploreKind,
  type ExploreSelection,
} from "../../utils/exploreChart";
import { ChartKindButtons } from "./ChartKindButtons";
import { ExploreChart } from "./ExploreChart";
import { formatCount } from "./profileFormat";

const KINDS: ExploreKind[] = ["histogram", "scatter", "violin", "timeline", "correlation"];
const BINARY = /blob|binary(?!_)|bytea|^raw|^long raw|image|geometry|geography|json|xml|clob|\(max\)|sdo_/i;

/** What each column can be used for, from its declared type. */
export function chartColumns(columns: ColumnMetadata[]): ExploreColumn[] {
  return columns
    .filter((c) => !BINARY.test(c.column_type || c.data_type))
    .map((c) => {
      const type = c.column_type || c.data_type;
      return { name: c.name, kind: isDateType(type) ? "date" : isNumericType(type) ? "number" : "text" };
    });
}

const NO_ROWS = { columns: [], rows: [] };

interface TableChartViewProps {
  database: string;
  table: string;
  engine: DbEngine;
  columns: ColumnMetadata[];
  /** Columns to draw at first; empty lets the chart choose. */
  picked: string[];
  /** Changes when the data did. */
  version?: string;
  /** Opens the "Data" tab with the rows of this condition. */
  onShowRows: (filter: string) => void;
}

/**
 * "Chart" tab of a table. It draws a sample, so it takes the same on any size; only
 * the chart over time reads the whole table, because the server adds it up.
 */
export function TableChartView({ database, table, engine, columns, picked, version = "", onShowRows }: TableChartViewProps) {
  const { t } = useTranslation("explore");
  const declared = useMemo(() => chartColumns(columns), [columns]);
  const [selection, setSelection] = useState<ExploreSelection>(() => suggestExplore(declared, picked));
  const [data, setData] = useState<ChartRows | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Changes to read again, after cancelling or when asked.
  const [attempt, setAttempt] = useState(0);

  const isTimeline = selection.kind === "timeline";
  const needed = isTimeline ? [] : neededColumns(selection, declared);
  // The primary key tells which row a point is; binary keys cannot be written.
  const keys = useMemo(() => {
    const primary = columns.filter((c) => c.column_key === "PRI").map((c) => c.name);
    return primary.every((name) => declared.some((c) => c.name === name)) ? primary : [];
  }, [columns, declared]);
  const key = JSON.stringify(selection.kind === "scatter" ? [...new Set([...needed, ...keys])] : needed);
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
  }, [database, table, key, version, attempt]);

  const { date, measure } = selection;
  const [timeline, setTimeline] = useState<{ key: string; result: Timeline } | null>(null);
  const [isCancelled, setIsCancelled] = useState(false);
  const stopTimeline = useRef<(() => void) | null>(null);
  const timelineKey = JSON.stringify([date, measure, version, attempt]);
  const hasTimeline = timeline?.key === timelineKey;
  useEffect(() => {
    if (!isTimeline) return;
    setError(null);
    if (!date || hasTimeline) return;
    const operationId = `timeline-${uid()}`;
    let active = true;
    let isRunning = true;
    setIsCancelled(false);
    dbService
      .tableTimeline({ operationId, database, table, dateColumn: date, valueColumn: measure || undefined })
      .then((result) => active && setTimeline({ key: timelineKey, result }))
      .catch((err) => active && setError(errorText(err)))
      .finally(() => (isRunning = false));
    const stop = () => {
      active = false;
      void stopServer(operationId, () => isRunning);
    };
    stopTimeline.current = stop;
    return stop;
  }, [database, table, isTimeline, date, measure, timelineKey, hasTimeline]);

  // SQLite may declare its dates as text or numbers: the values say what they are.
  const known = useMemo(() => {
    if (!data) return declared;
    const seen = inferColumns(data.columns, data.rows);
    return declared.map((c) =>
      c.kind !== "date" && seen.find((s) => s.name === c.name)?.kind === "date" ? { ...c, kind: "date" as const } : c,
    );
  }, [declared, data]);

  const isReady = data !== null && needed.every((name) => data.columns.includes(name));
  // Without a date there is nothing to read: the chart says so.
  const totals = !date ? NO_ROWS : hasTimeline ? NO_ROWS : null;
  const rows = data ? formatCount(data.rows.length) : "";
  const scope = !data
    ? ""
    : data.scope === "sample"
      ? t("chart.sampleUsed", { rows })
      : data.scope === "first_rows"
        ? t("chart.firstRowsUsed", { rows })
        : t("chart.rowsUsed", { rows });

  const openRow = (index: number) => {
    if (!data) return;
    const valueOf = (name: string) => data.rows[index][data.columns.indexOf(name)];
    const filter = recordFilter(engine, columns, keys.length ? keys : needed, valueOf);
    if (filter) onShowRows(filter);
  };

  return (
    <ExploreChart
      name={table}
      keys={keys}
      onOpenRow={{ open: openRow, hint: t(keys.length ? "chart.clickPoint" : "chart.clickPointValues") }}
      days={isTimeline && hasTimeline ? timeline.result.days : undefined}
      loadingText={isTimeline ? (isCancelled ? t("chart.cancelled") : t("chart.readingAll")) : undefined}
      action={
        isTimeline && (
          <button
            type="button"
            className={secondaryBtn}
            onClick={() => {
              if (isCancelled) {
                setAttempt((n) => n + 1);
              } else {
                stopTimeline.current?.();
                setIsCancelled(true);
              }
            }}
          >
            {isCancelled ? t("chart.retry") : t("chart.cancelRead")}
          </button>
        )
      }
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
      data={isTimeline ? totals : isReady ? data : null}
      isLoading={isLoading && !isTimeline}
      error={error}
      onRefresh={() => setAttempt((n) => n + 1)}
      scope={
        !isTimeline
          ? scope
          : timeline?.result.truncated
            ? t("chart.latestDays", { count: timeline.result.days.length })
            : ""
      }
    />
  );
}

/** Changes the chart type keeping the columns that still make sense. */
export function withKind(selection: ExploreSelection, kind: ExploreKind, columns: ExploreColumn[]): ExploreSelection {
  const isMeasure = (name: string) => columns.some((c) => c.name === name && c.kind !== "text");
  const next = { ...selection, kind };
  if (kind === "violin" && !isMeasure(next.value)) next.value = selection.x;
  if (kind === "scatter" && isMeasure(selection.value) && ["histogram", "violin"].includes(selection.kind)) {
    if (selection.value === next.y) next.y = next.x;
    next.x = selection.value;
  }
  if ((kind === "histogram" || kind === "violin") && selection.kind === "scatter" && isMeasure(selection.x)) next.value = selection.x;
  return next;
}
