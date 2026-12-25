import type { DbEngine } from "./database";

/** Where the rows of a source came from; `takenAt` is when they were read. */
export interface AnalysisOrigin {
  kind: "file" | "table" | "query";
  takenAt: number;
  rows: number | null;
  file: string | null;
  asText: boolean;
  connection: string | null;
  connectionKey: string | null;
  engine: DbEngine | null;
  database: string | null;
  table: string | null;
  query: string | null;
  columns: string[];
  filter: string | null;
  /** Columns whose zero dates (0000-00-00) became empty. */
  zeroDates: string[];
}

export interface AnalysisSource {
  name: string;
  columns: { name: string; data_type: string }[];
  /** Read from the file on every query, instead of copied. */
  live: boolean;
  /** Missing in the tables created here with SQL. */
  origin: AnalysisOrigin | null;
}

export interface AnalysisState {
  /** Local copy in use; `null` while the analysis has not been saved. */
  path: string | null;
  sources: AnalysisSource[];
}

/** Rows to bring from the open connection: a table or a query. */
export interface AnalysisImport {
  name: string;
  database: string;
  table?: string;
  columns?: string[];
  filter?: string;
  query?: string;
}
