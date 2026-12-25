/** Mirrors `src-tauri/src/db/profile` and `src-tauri/src/notebook.rs`. */

import type { ExportSummary, MaskingRequest } from "./database";

export type ProfileScope = "full" | "sample" | "first_rows" | "loaded";
export type ProfileKind = "number" | "date" | "bool" | "text" | "other" | "empty";
export type ProfileNote = "unique" | "constant" | "empty" | "mostly_null" | "outliers";
/** A number, or ISO text for dates. */
export type ProfileValue = number | string | null;

export interface HistogramBin {
  from: ProfileValue;
  to: ProfileValue;
  /** Whether values equal to `to` belong here. */
  includes_to: boolean;
  count: number;
}

export interface FrequentValue {
  value: string;
  truncated: boolean;
  count: number;
}

export interface ProfileOutliers {
  below: ProfileValue;
  above: ProfileValue;
  count: number;
}

export interface ColumnProfile {
  name: string;
  data_type: string;
  kind: ProfileKind;
  nulls: number;
  distinct: number | null;
  approximate: boolean;
  min: ProfileValue;
  max: ProfileValue;
  mean: number | null;
  std_dev: number | null;
  p25: ProfileValue;
  median: ProfileValue;
  p75: ProfileValue;
  p95: ProfileValue;
  histogram: HistogramBin[];
  top_values: FrequentValue[];
  outliers: ProfileOutliers | null;
  notes: ProfileNote[];
}

export interface DataProfile {
  scope: ProfileScope;
  rows: number;
  estimated_rows: number | null;
  execution_time_ms: number;
  columns: ColumnProfile[];
}

export interface ChartRows {
  scope: ProfileScope;
  columns: string[];
  rows: unknown[][];
}

/** Totals of one day of a table: `src-tauri/src/db/profile/timeline.rs`. */
export interface TimelineDay {
  day: string;
  rows: number;
  /** Rows with a value, to compute averages. */
  values: number;
  sum: number;
}

export interface Timeline {
  days: TimelineDay[];
  truncated: boolean;
}

export interface NotebookRequest {
  source: "file" | "tunnel";
  database: string;
  name: string;
  table?: string;
  query?: string;
  dateColumns?: string[];
  textColumns?: string[];
  withAnalysis: boolean;
  masking?: MaskingRequest;
}

export interface NotebookPreview {
  file_name: string;
  cells: { kind: "markdown" | "code"; source: string }[];
  live_unavailable: "not_a_tunnel" | "http_authentication" | null;
}

export interface NotebookSummary {
  notebook_path: string;
  data: ExportSummary | null;
}

/** How the dates of a pivot field are grouped; as in `src-tauri/src/db/profile/pivot.rs`. */
export type PivotUnit = "year" | "quarter" | "month" | "day" | "month_of_year" | "weekday";

export interface PivotField {
  column: string;
  unit?: PivotUnit;
}

/** Values of the fields, number of rows, and `[count, sum, min, max]` of each measure. */
export type PivotGroup = [keys: unknown[], rows: number, measures: (number | null)[][]];

export interface PivotData {
  groups: PivotGroup[];
  /** SQL of each field, to find the rows behind a figure. */
  expressions: string[];
  /** More combinations than `limit`: there are no groups. */
  too_many: boolean;
  limit: number;
  execution_time_ms: number;
}
