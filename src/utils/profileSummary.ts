/**
 * Text summary of a data profile for the AI. It has figures per column and never
 * rows, extreme values (they belong to one row) nor values of personal columns.
 */

import type { ColumnProfile, DataProfile, ProfileValue } from "../types/dataProfile";
import { inferMaskingStrategy } from "./maskingInference";
import { toTime } from "./exploreChart";

/** Labels are only sent for columns with few values, each on several rows. */
const MAX_LABELS = 12;
const MIN_ROWS_PER_LABEL = 5;
const PERSONAL_VALUE = /@|\d{7,}|(?:\d[\s().-]?){8,}/;

const share = (part: number, total: number) => (total ? `${Math.round((part / total) * 1000) / 10}%` : "0%");

function figure(value: ProfileValue): string {
  return typeof value === "number" ? String(Number(value.toPrecision(4))) : String(value).slice(0, 10);
}

function labels(column: ColumnProfile, present: number): string | null {
  const values = column.top_values;
  const fits =
    (column.kind === "text" || column.kind === "bool") &&
    column.distinct !== null &&
    column.distinct <= MAX_LABELS &&
    values.length > 0 &&
    values.every((v) => v.count >= MIN_ROWS_PER_LABEL && !v.truncated && v.value.length <= 40 && !PERSONAL_VALUE.test(v.value));
  return fits ? values.map((v) => `${JSON.stringify(v.value)} ${share(v.count, present)}`).join(", ") : null;
}

function describe(column: ColumnProfile, rows: number, table: string, now: number): string {
  const present = rows - column.nulls;
  const type = column.data_type || column.kind;
  const parts = [`empty ${share(column.nulls, rows)}`];
  if (column.distinct !== null) parts.push(`${column.approximate ? "about " : ""}${column.distinct} distinct values`);
  if (column.notes.length) parts.push(`notes: ${column.notes.join(", ")}`);

  if (inferMaskingStrategy(column.name, "", table)) {
    parts.push("looks personal, its values are not included");
  } else if ((column.kind === "number" || column.kind === "date") && column.p25 !== null && present >= MIN_ROWS_PER_LABEL) {
    parts.push(
      `quartiles ${figure(column.p25)} / ${figure(column.median)} / ${figure(column.p75)}`,
      `95% below ${figure(column.p95)}`,
    );
    if (column.mean !== null) parts.push(`average ${figure(column.mean)}`);
    if (column.std_dev !== null) parts.push(`standard deviation ${figure(column.std_dev)}`);
    if (column.kind === "number" && typeof column.min === "number" && column.min < 0) parts.push("has negative values");
    const [first, last] = [toTime(column.min), toTime(column.max)];
    if (first !== null && first < Date.UTC(1900, 0, 1)) parts.push("has dates before 1900");
    if (last !== null) parts.push(last > now ? "has dates in the future" : "no dates in the future");
    if (column.outliers) parts.push(`outliers ${share(column.outliers.count, present)} (${column.outliers.count} rows)`);
  } else {
    const list = labels(column, present);
    if (list) parts.push(`values: ${list}`);
  }
  return `- ${column.name} (${type}): ${parts.join("; ")}`;
}

export function profileSummary(profile: DataProfile, name: string, now = Date.now()): string {
  const scope = {
    full: "every row was read",
    loaded: "only the rows loaded on screen",
    first_rows: "only the first rows were read, they may not represent the rest",
    sample: "a sample taken from the whole table",
  }[profile.scope];
  const total = profile.estimated_rows ? `, out of about ${profile.estimated_rows}` : "";
  return [
    `Today: ${new Date(now).toISOString().slice(0, 10)}`,
    `Data: ${name}`,
    `Rows analyzed: ${profile.rows}${profile.scope === "full" ? "" : total} (${scope})`,
    "Columns:",
    ...profile.columns.map((c) => describe(c, profile.rows, name, now)),
  ].join("\n");
}
