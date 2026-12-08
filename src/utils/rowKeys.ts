import type { PrimaryKeyCondition } from "../types/database";

/**
 * Whole-row key of a table without a primary key: every column with its
 * value and type, so engines can compare or skip types without `=` (Oracle
 * LOBs).
 */
export function wholeRowKey(
  columns: string[],
  row: readonly unknown[],
  columnTypes?: readonly (string | null | undefined)[],
): PrimaryKeyCondition[] {
  return columns.map((column, index) => {
    const columnType = columnTypes?.[index];
    return columnType
      ? { column, value: row[index] ?? null, columnType }
      : { column, value: row[index] ?? null };
  });
}
