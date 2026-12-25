import type { ColumnProfile, ProfileValue } from "../../types/dataProfile";
import { uiLocale } from "../../i18n/format";

/** At most four decimals for small values and two for the rest. */
export function formatProfileValue(value: ProfileValue): string {
  if (value === null) return "—";
  if (typeof value === "string") return value;
  const maximumFractionDigits = Math.abs(value) < 1 ? 4 : 2;
  return new Intl.NumberFormat(uiLocale(), { maximumFractionDigits }).format(value);
}

export const formatCount = (value: number): string => value.toLocaleString(uiLocale());

/** Percentage without its sign; tiny shares are never shown as zero. */
export function formatShare(part: number, total: number): string {
  if (!total || !part) return "0";
  const share = (part / total) * 100;
  const format = (n: number) => new Intl.NumberFormat(uiLocale(), { maximumFractionDigits: 1 }).format(n);
  if (share < 0.1) return `<${format(0.1)}`;
  // 99.96 % would be rounded to 100 %, as if there were no exception.
  return format(part < total ? Math.min(share, 99.9) : 100);
}

/** Few different values read better one by one than as ranges. */
export function showsValues(column: ColumnProfile): boolean {
  if (column.kind === "text" || column.kind === "bool") return column.top_values.length > 0;
  return column.distinct !== null && column.distinct <= 12 && column.top_values.length > 0;
}
