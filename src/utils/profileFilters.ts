/** WHERE conditions that show the rows behind a figure of the data profile. */

import type { DbEngine } from "../types/database";
import type { ColumnProfile, FrequentValue, HistogramBin, ProfileValue } from "../types/dataProfile";
import { SQL_LITERALS } from "../services/sqlLiterals";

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
