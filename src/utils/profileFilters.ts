/** WHERE conditions that show the rows behind a figure of the data profile. */

import type { ColumnMetadata, DbEngine } from "../types/database";
import type { ColumnProfile, FrequentValue, HistogramBin, ProfileValue } from "../types/dataProfile";
import { SQL_LITERALS } from "../services/sqlLiterals";
import { isDateType, isNumericType } from "./exploreChart";

function literal(engine: DbEngine, value: ProfileValue): string {
  if (typeof value !== "string") return String(value);
  const withTime = value.includes(" ");
  if (engine === "oracle") return `${withTime ? "TIMESTAMP" : "DATE"} '${value}'`;
  // The only spellings SQL Server reads the same whatever the session language.
  if (engine === "sqlserver") return `'${withTime ? value.replace(" ", "T") : value.replace(/-/g, "")}'`;
  return `'${value}'`;
}

const quoted = (engine: DbEngine, column: ColumnProfile) => SQL_LITERALS[engine].quoteIdentifier(column.name);

export function binFilter(engine: DbEngine, column: ColumnProfile, bin: HistogramBin): string {
  const name = quoted(engine, column);
  return `${name} >= ${literal(engine, bin.from)} AND ${name} ${bin.includes_to ? "<=" : "<"} ${literal(engine, bin.to)}`;
}

export function outlierFilter(engine: DbEngine, column: ColumnProfile): string | null {
  const name = quoted(engine, column);
  const parts = [
    column.outliers?.below != null ? `${name} < ${literal(engine, column.outliers.below)}` : null,
    column.outliers?.above != null ? `${name} > ${literal(engine, column.outliers.above)}` : null,
  ].filter(Boolean);
  return parts.length ? parts.join(" OR ") : null;
}

export function valueFilter(engine: DbEngine, column: ColumnProfile, item: FrequentValue): string | null {
  if (item.truncated) return null;
  const rules = SQL_LITERALS[engine];
  const name = quoted(engine, column);
  if (column.kind === "bool" && /^(true|false|0|1)$/.test(item.value)) {
    const flag = item.value === "true" || item.value === "1";
    return `${name} = ${rules.booleanLiteral?.(flag) ?? (flag ? "1" : "0")}`;
  }
  if (column.kind === "number") return `${name} = ${item.value}`;
  if (column.kind === "date" && engine === "oracle") return null;
  return `${name} = ${rules.stringLiteral(item.value)}`;
}

export function nullFilter(engine: DbEngine, column: ColumnProfile): string {
  return `${quoted(engine, column)} IS NULL`;
}

const FLOATING = /float|real|double/i;

/** Condition that finds a value of a chart; `null` when it cannot be written. */
function sameValue(engine: DbEngine, column: ColumnMetadata, value: unknown): string | null {
  const rules = SQL_LITERALS[engine];
  const name = rules.quoteIdentifier(column.name);
  const type = column.column_type || column.data_type;
  if (value === null || value === undefined) return `${name} IS NULL`;
  if (typeof value === "boolean") return `${name} = ${rules.booleanLiteral?.(value) ?? (value ? "1" : "0")}`;
  // Large integers, and every decimal of the tunnel, arrive as text.
  const number = typeof value === "number" ? value : /^-?\d+(\.\d+)?$/.test(String(value)) && isNumericType(type) ? String(value) : null;
  if (number !== null) {
    // The value shown of a floating point column may be rounded.
    if (!FLOATING.test(type) || Number.isInteger(Number(number))) return `${name} = ${number}`;
    const [exact, margin] = [Number(number), Math.abs(Number(number)) * 1e-6];
    return `${name} BETWEEN ${exact - margin} AND ${exact + margin}`;
  }
  const text = String(value);
  const date = /^(\d{4}-\d\d-\d\d)[ T](\d\d:\d\d:\d\d)(\.\d+)?$/.exec(text);
  if (date && engine !== "sqlite" && isDateType(type)) {
    // The whole second: the fraction shown may be rounded.
    const from = `${date[1]} ${date[2]}`;
    const to = new Date(Date.parse(`${date[1]}T${date[2]}Z`) + 1000).toISOString().slice(0, 19).replace("T", " ");
    return `${name} >= ${literal(engine, from)} AND ${name} < ${literal(engine, to)}`;
  }
  if (/^\d{4}-\d\d-\d\d$/.test(text) && isDateType(type)) return `${name} = ${literal(engine, text)}`;
  return `${name} = ${rules.stringLiteral(text)}`;
}

/** Condition for the rows behind a figure of a pivot table. */
export function groupFilter(
  engine: DbEngine,
  columns: ColumnMetadata[],
  parts: { column: string; hasUnit: boolean; expression: string; key: unknown }[],
): string | null {
  const conditions = parts.map(({ column, hasUnit, expression, key }) => {
    if (hasUnit) return key === null ? `(${expression}) IS NULL` : `(${expression}) = ${Number(key)}`;
    const known = columns.find((c) => c.name === column);
    return known ? sameValue(engine, known, key) : null;
  });
  return conditions.length && conditions.every(Boolean) ? conditions.join(" AND ") : null;
}

/** Condition that finds the row of a chart: `names` are the columns that identify it. */
export function recordFilter(
  engine: DbEngine,
  columns: ColumnMetadata[],
  names: string[],
  valueOf: (name: string) => unknown,
): string | null {
  const parts = names.map((name) => {
    const column = columns.find((c) => c.name === name);
    return column ? sameValue(engine, column, valueOf(name)) : null;
  });
  return parts.length && parts.every(Boolean) ? parts.join(" AND ") : null;
}
