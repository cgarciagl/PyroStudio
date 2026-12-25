/** Totals per day, added up by week, month, quarter or year. */

import type { TimelineDay } from "../types/dataProfile";
import { toNumber } from "./chartData";
import { toTime, type TimeUnit } from "./exploreChart";

const DAY_MS = 86_400_000;
/** A chart with more points than this is not readable (nor are its empty periods). */
const MAX_PERIODS = 5_000;

export interface TimelinePoint {
  /** First day of the period, in milliseconds. */
  start: number;
  rows: number;
  value: number | null;
}

/** Totals per day of rows that are already loaded. */
export function daysOfRows(dates: unknown[], values: unknown[] | null): TimelineDay[] {
  const days = new Map<number, TimelineDay>();
  dates.forEach((date, i) => {
    const time = toTime(date);
    if (time === null) return;
    const start = Math.floor(time / DAY_MS) * DAY_MS;
    let day = days.get(start);
    if (!day) {
      day = { day: new Date(start).toISOString().slice(0, 10), rows: 0, values: 0, sum: 0 };
      days.set(start, day);
    }
    day.rows += 1;
    const value = values ? toNumber(values[i]) : null;
    if (value !== null) {
      day.values += 1;
      day.sum += value;
    }
  });
  return [...days].sort((a, b) => a[0] - b[0]).map(([, day]) => day);
}

/** Weeks start on Monday. */
export function periodStart(time: number, unit: Exclude<TimeUnit, "auto">): number {
  const date = new Date(time);
  const [year, month] = [date.getUTCFullYear(), date.getUTCMonth()];
  switch (unit) {
    case "day":
      return Math.floor(time / DAY_MS) * DAY_MS;
    case "week":
      return (Math.floor(time / DAY_MS) - ((date.getUTCDay() + 6) % 7)) * DAY_MS;
    case "month":
      return Date.UTC(year, month, 1);
    case "quarter":
      return Date.UTC(year, month - (month % 3), 1);
    case "year":
      return Date.UTC(year, 0, 1);
  }
}

function nextPeriod(start: number, unit: Exclude<TimeUnit, "auto">): number {
  const date = new Date(start);
  const [year, month] = [date.getUTCFullYear(), date.getUTCMonth()];
  if (unit === "day" || unit === "week") return start + (unit === "day" ? 1 : 7) * DAY_MS;
  return unit === "year" ? Date.UTC(year + 1, 0, 1) : Date.UTC(year, month + (unit === "month" ? 1 : 3), 1);
}

/** The period that gives a readable number of points. */
export function autoUnit(days: TimelineDay[]): Exclude<TimeUnit, "auto"> {
  const times = days.map((d) => toTime(d.day) ?? 0);
  const span = times.length ? (times[times.length - 1] - times[0]) / DAY_MS : 0;
  return span <= 92 ? "day" : span <= 731 ? "week" : span <= 366 * 15 ? "month" : "year";
}

/** Points of the chart. Periods without rows count as zero, and have no average. */
export function buildTimeline(
  days: TimelineDay[],
  unit: Exclude<TimeUnit, "auto">,
  operation: "count" | "sum" | "avg",
): TimelinePoint[] {
  const periods = new Map<number, { rows: number; values: number; sum: number }>();
  for (const day of days) {
    const time = toTime(day.day);
    if (time === null) continue;
    const start = periodStart(time, unit);
    const total = periods.get(start) ?? { rows: 0, values: 0, sum: 0 };
    total.rows += day.rows;
    total.values += day.values;
    total.sum += day.sum;
    periods.set(start, total);
  }
  const valueOf = (p?: { rows: number; values: number; sum: number }) =>
    operation === "count" ? (p?.rows ?? 0) : operation === "sum" ? (p?.sum ?? 0) : p?.values ? p.sum / p.values : null;
  const starts = [...periods.keys()].sort((a, b) => a - b);
  const point = (start: number): TimelinePoint => ({
    start,
    rows: periods.get(start)?.rows ?? 0,
    value: valueOf(periods.get(start)),
  });
  const all: number[] = [];
  for (let at = starts[0]; at <= starts[starts.length - 1]; at = nextPeriod(at, unit)) {
    all.push(at);
    // One wrong date (year 1, year 9999) would add thousands of empty periods.
    if (all.length > MAX_PERIODS) return starts.map(point);
  }
  return all.map(point);
}
