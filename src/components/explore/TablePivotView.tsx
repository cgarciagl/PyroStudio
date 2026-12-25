import { useCallback, useEffect, useMemo, useState } from "react";
import type { ColumnMetadata, DbEngine } from "../../types/database";
import type { ChartRows } from "../../types/dataProfile";
import { dbService } from "../../services/tauriDb";
import { inferColumns } from "../../utils/exploreChart";
import { distinctCounts, suggestPivot, type PivotNeeds } from "../../utils/pivot";
import { groupFilter } from "../../utils/profileFilters";
import { uid } from "../../utils/uid";
import { PivotView, type PivotCell } from "./PivotView";
import { chartColumns } from "./TableChartView";

/** Types that no engine, or not all of them, can group by. */
const NOT_GROUPED = /\[\]|^(n?text|point|line|lseg|box|path|polygon|circle|multi\w+|hierarchyid|sql_variant|ts\w+|vector|long|bfile|rowversion|array)\b/i;

/** Columns read to know which of them are labels. */
const SAMPLED_COLUMNS = 12;

interface TablePivotViewProps {
  database: string;
  table: string;
  engine: DbEngine;
  columns: ColumnMetadata[];
  /** Changes when the data did. */
  version: number;
  /** Opens the "Data" tab with the rows of this condition. */
  onShowRows: (filter: string) => void;
}

/** "Pivot table" tab of a table: the server adds up every row, so the totals are exact. */
export function TablePivotView({ database, table, engine, columns, version, onShowRows }: TablePivotViewProps) {
  const declared = useMemo(() => {
    const isGrouped = (c: ColumnMetadata) => {
      const type = c.column_type || c.data_type;
      // MariaDB, PostgreSQL and SQLite do group their "text".
      return !NOT_GROUPED.test(type) || (/^text\b/i.test(type) && !type.includes("[]") && engine !== "sqlserver");
    };
    return chartColumns(columns.filter(isGrouped));
  }, [columns, engine]);

  // A sample tells the labels (few values) from the names, for the suggested table,
  // and which texts of SQLite are dates.
  const [sample, setSample] = useState<ChartRows | null>(null);
  const texts = JSON.stringify(declared.filter((c) => c.kind === "text").slice(0, SAMPLED_COLUMNS).map((c) => c.name));
  useEffect(() => {
    const names: string[] = JSON.parse(texts);
    if (!names.length) return;
    const operationId = `pivot-sample-${uid()}`;
    let active = true;
    dbService
      .sampleChartRows({ operationId, database, table, columns: names })
      .then((rows) => active && setSample(rows))
      // Without it there is no suggestion, nothing else.
      .catch(() => {});
    return () => {
      active = false;
      void dbService.cancelProfile(operationId).catch(() => {});
    };
  }, [database, table, texts]);

  const known = useMemo(() => {
    if (!sample || engine !== "sqlite") return declared;
    const seen = inferColumns(sample.columns, sample.rows);
    return declared.map((c) =>
      seen.find((s) => s.name === c.name)?.kind === "date" ? { ...c, kind: "date" as const } : c,
    );
  }, [declared, sample, engine]);
  const suggestion = useMemo(() => {
    const hasTexts = declared.some((c) => c.kind === "text");
    if (hasTexts && !sample) return null;
    const counts = sample ? distinctCounts(sample.columns, sample.rows) : new Map<string, number>();
    return suggestPivot(known, (name) => counts.get(name) ?? 0);
  }, [declared, known, sample]);

  const read = useCallback(
    (needs: PivotNeeds, operationId: string) => dbService.tablePivot({ operationId, database, table, ...needs }),
    [database, table],
  );
  const openCell = ({ source, keys }: PivotCell) => {
    const filter = groupFilter(
      engine,
      columns,
      keys.map(({ field, key }) => ({
        column: source.fields[field].column,
        hasUnit: Boolean(source.fields[field].unit),
        expression: source.data.expressions[field],
        key,
      })),
    );
    // The total of the table has no condition: it is every row.
    onShowRows(filter ?? "");
  };

  return (
    <PivotView
      name={table}
      columns={known}
      read={read}
      isRemote
      version={version}
      suggestion={suggestion}
      onOpenCell={openCell}
    />
  );
}
