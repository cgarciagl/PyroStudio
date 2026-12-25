import type { TFunction } from "i18next";
import { uiLocale } from "../../i18n/format";
import type { PivotField, PivotUnit } from "../../types/dataProfile";
import type { PivotMeasure } from "../../utils/pivot";

export type ExploreT = TFunction<"explore">;

const formatters = new Map<string, Intl.DateTimeFormat>();
function formatDate(time: number, options: Intl.DateTimeFormatOptions): string {
  const id = uiLocale() + JSON.stringify(options);
  let format = formatters.get(id);
  if (!format) formatters.set(id, (format = new Intl.DateTimeFormat(uiLocale(), { ...options, timeZone: "UTC" })));
  return format.format(time);
}

/** `Date.UTC` reads the years 0 to 99 as 1900 to 1999. */
const utc = (year: number, month: number, day: number) => new Date(0).setUTCFullYear(year, month - 1, day);

const isMonth = (month: number) => month >= 1 && month <= 12;

/** Text of a value of a field, such as "Dec 2026" for 202612. */
export function keyLabel(key: unknown, unit: PivotUnit | undefined, t: ExploreT): string {
  if (key === null || key === undefined) return t("pivot.noValue");
  // An empty text is not the same as no value.
  if (!unit) return String(key).trim() || '""';
  const number = Number(key);
  switch (unit) {
    case "year":
      return String(number);
    case "quarter":
      return t("chart.quarterOf", { quarter: number % 10, year: Math.floor(number / 10) });
    case "month": {
      const [year, month] = [Math.floor(number / 100), number % 100];
      // MariaDB keeps dates such as 0000-00-00, with no month to name.
      return isMonth(month) ? formatDate(utc(year, month, 1), { month: "short", year: "numeric" }) : String(key);
    }
    case "day": {
      const [year, month, day] = [Math.floor(number / 10_000), Math.floor(number / 100) % 100, number % 100];
      return isMonth(month) && day
        ? formatDate(utc(year, month, day), { day: "2-digit", month: "short", year: "numeric" })
        : String(key);
    }
    case "month_of_year":
      return isMonth(number) ? formatDate(utc(2024, number, 1), { month: "long" }) : String(key);
    case "weekday":
      // January 1st, 2024 was a Monday.
      return formatDate(utc(2024, 1, number), { weekday: "long" });
  }
}

export const fieldLabel = (field: PivotField, t: ExploreT): string =>
  field.unit ? `${field.column} · ${t(`pivot.unit_${field.unit}`)}` : field.column;

export const measureLabel = (measure: PivotMeasure, t: ExploreT): string =>
  measure.column ? t(`pivot.of_${measure.operation}`, { column: measure.column }) : t("pivot.countRows");

const numbers = new Map<string, Intl.NumberFormat>();
export function formatFigure(value: number | null, decimals: number): string {
  if (value === null) return "";
  const id = uiLocale() + decimals;
  let format = numbers.get(id);
  if (!format) {
    const digits = { minimumFractionDigits: Math.min(decimals, 2), maximumFractionDigits: decimals };
    numbers.set(id, (format = new Intl.NumberFormat(uiLocale(), digits)));
  }
  return format.format(value);
}
