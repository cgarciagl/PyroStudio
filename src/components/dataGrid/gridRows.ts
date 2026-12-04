import type { GridColumn } from "@glideapps/glide-data-grid";
import type { ForeignKeyMetadata, TableDataResult } from "../../types/database";
import { resolveRawColIndex } from "./selection";
import { evaluateFilterRuleClient, type FilterRule } from "../VisualFilterBuilder";

/** Glide column definitions: key/FK prefix, type, sort indicator and estimated width. */
export function buildGridColumns(params: {
  dataResult: TableDataResult | null;
  effectiveColumnNames: string[];
  activePkColumns: string[];
  fkByColumn: Map<string, ForeignKeyMetadata>;
  customWidths: Record<string, number>;
  sortColumn: string | null;
  sortDirection: "ASC" | "DESC" | null;
}): GridColumn[] {
  const { dataResult, effectiveColumnNames, activePkColumns, fkByColumn, customWidths, sortColumn, sortDirection } =
    params;
  if (!dataResult || !dataResult.columns) return [];
  const seenNames = new Map<string, number>();
  return effectiveColumnNames.map((col, visualCol) => {
    const rawIdx = resolveRawColIndex(visualCol, effectiveColumnNames, dataResult.columns);
    const occurrence = seenNames.get(col) ?? 0;
    seenNames.set(col, occurrence + 1);
    const colType = rawIdx !== -1 && dataResult.column_types?.[rawIdx] ? ` (${dataResult.column_types[rawIdx]})` : "";
    const isPk = activePkColumns.includes(col);
    const fk = fkByColumn.get(col.toLowerCase());

    let prefix = "";
    if (isPk) prefix = "🔑 ";
    else if (fk) prefix = "🔗 ";

    let sortIndicator = "";
    if (sortColumn === col) {
      sortIndicator = sortDirection === "ASC" ? " ▲" : " ▼";
    }

    // Auto estimate width based on header title + sampled cell contents
    let estimatedWidth = Math.max(140, (col.length + colType.length) * 9 + 50);
    if (dataResult.rows && dataResult.rows.length > 0 && rawIdx !== -1) {
      const sampleLimit = Math.min(50, dataResult.rows.length);
      for (let r = 0; r < sampleLimit; r++) {
        const val = dataResult.rows[r][rawIdx];
        if (val !== null && val !== undefined) {
          const strLen = String(val).length;
          estimatedWidth = Math.max(estimatedWidth, Math.min(650, strLen * 8.8 + 40));
        }
      }
    }

    // Duplicate names (JOIN results) get distinct ids; widths are saved by id
    // (useColumnLayout), so they must be read by id too.
    const id = occurrence === 0 ? col : `${col}#${occurrence + 1}`;
    return {
      title: `${prefix}${col}${colType}${sortIndicator}`,
      id,
      width: customWidths[id] ?? Math.round(estimatedWidth),
      hasMenu: true,
    };
  });
}

/** In-memory sort (query results): NULLs last, numeric-aware string compare. */
/** Order of two non-null cells: numbers numerically, text naturally. */
function compareValues(valA: unknown, valB: unknown): number {
  if (typeof valA === "number" && typeof valB === "number") return valA - valB;
  return String(valA).localeCompare(String(valB), undefined, {
    numeric: true,
    sensitivity: "base",
  });
}

/** Directional comparison that keeps NULLs last in both directions. */
function compareCells(valA: unknown, valB: unknown, desc: boolean): number {
  if (valA === valB) return 0;
  if (valA === null || valA === undefined) return 1;
  if (valB === null || valB === undefined) return -1;
  const cmp = compareValues(valA, valB);
  return desc ? -cmp : cmp;
}

export function sortRowsClient(
  rows: any[][],
  rawIdx: number,
  direction: "ASC" | "DESC",
): any[][] {
  return [...rows].sort((a, b) => compareCells(a[rawIdx], b[rawIdx], direction === "DESC"));
}

/**
 * Multi-column sort of the visual filter builder, evaluated in memory for query
 * results (#47). Rules whose column is not in the result are ignored.
 */
export function sortRowsByRules(
  rows: any[][],
  columns: string[],
  rules: { column: string; direction: "ASC" | "DESC" }[],
): any[][] {
  const keys = rules
    .map((rule) => ({ idx: columns.indexOf(rule.column.trim()), desc: rule.direction === "DESC" }))
    .filter((key) => key.idx !== -1);
  if (keys.length === 0) return rows;
  return [...rows].sort((a, b) => {
    for (const { idx, desc } of keys) {
      const cmp = compareCells(a[idx], b[idx], desc);
      if (cmp !== 0) return cmp;
    }
    return 0;
  });
}

/** Rows matching every enabled visual filter rule (evaluated in memory). */
export function filterRowsByRules(rows: any[][], columns: string[], rules: FilterRule[]): any[][] {
  const activeRules = rules.filter((r) => r.enabled && r.column.trim());
  if (activeRules.length === 0) return rows;
  return rows.filter((row) =>
    activeRules.every((rule) => {
      const colIdx = columns.indexOf(rule.column);
      if (colIdx === -1) return true;
      return evaluateFilterRuleClient(row[colIdx], rule);
    }),
  );
}

/** Rows where any cell contains the search term (case-insensitive). */
export function searchRows(rows: any[][], searchTerm: string): any[][] {
  if (!searchTerm.trim()) return rows;
  const term = searchTerm.toLowerCase();
  return rows.filter((row) =>
    row.some((val) => (val !== null && val !== undefined ? String(val).toLowerCase().includes(term) : false)),
  );
}

/** Normalizes a query result (or table page) passed in as external data. */
export function normalizeExternalData(ext: any): TableDataResult {
  return {
    columns: ext.columns || [],
    column_types: ext.column_types || [],
    rows: ext.rows || [],
    total_rows: ext.total_rows ?? (ext.rows ? ext.rows.length : 0),
    limit: ext.limit ?? (ext.rows ? ext.rows.length : 100),
    offset: ext.offset ?? 0,
    execution_time_ms: ext.execution_time_ms || 0,
  };
}
