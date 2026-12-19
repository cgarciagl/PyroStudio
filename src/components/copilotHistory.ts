import { formatDecimal } from "../i18n/format";
import type {
  DbEngine,
  SqlDocumentationResult,
  SqlErrorFixResult,
  SqlExplanationResult,
  SqlGenerationResult,
  SqlOptimizationResult,
  SqlTestCasesResult,
} from "../types/database";
import { defaultName } from "../utils/defaultObjectNames";
import { SQL_LITERALS, qualifiedTable } from "../services/sqlLiterals";
import { uid } from "../utils/uid";

export const PROMPT_HISTORY_KEY = "pyro.copilot.promptHistory";
export const PROMPT_HISTORY_MAX = 20;

export interface PromptHistoryEntry {
  id: string;
  request: string;
  database?: string;
  timestamp: number;
  pinned?: boolean;
  durationMs?: number;
  result?: SqlGenerationResult;
}

export type ContextSource = "none" | "editor" | "last";

/** One natural-language request and its answer, kept as a short thread. */
export interface GenerationTurn {
  id: number;
  request: string;
  context: ContextSource;
  focusedTables?: string[];
  result?: SqlGenerationResult;
  error?: string;
  durationMs?: number;
  restoredFromHistory?: boolean;
}

function isValidResult(value: unknown): value is SqlGenerationResult {
  if (!value || typeof value !== "object") return false;
  const obj = value as Record<string, unknown>;
  return (
    typeof obj.generated_sql === "string" &&
    typeof obj.explanation === "string" &&
    Array.isArray(obj.tables_used)
  );
}

/** Keeps pinned entries at the top and evicts only unpinned entries beyond PROMPT_HISTORY_MAX. */
function normalizeHistory(entries: PromptHistoryEntry[]): PromptHistoryEntry[] {
  const pinned = entries.filter((e) => e.pinned);
  const unpinned = entries.filter((e) => !e.pinned);
  const remainingSlots = Math.max(0, PROMPT_HISTORY_MAX - pinned.length);
  return [...pinned, ...unpinned.slice(0, remainingSlots)];
}

/**
 * Loads recent copilot prompts and their saved AI responses from localStorage.
 * Migrates legacy `string[]` entries transparently so existing history is preserved.
 */
export function loadPromptHistory(storage: Pick<Storage, "getItem"> = localStorage): PromptHistoryEntry[] {
  try {
    const raw = storage.getItem(PROMPT_HISTORY_KEY);
    const parsed = raw ? JSON.parse(raw) : [];
    if (!Array.isArray(parsed)) return [];
    const entries: PromptHistoryEntry[] = [];
    for (const item of parsed) {
      if (typeof item === "string" && item.trim()) {
        entries.push({ id: `legacy-${entries.length}-${item.slice(0, 16)}`, request: item, timestamp: 0 });
      } else if (item && typeof item === "object") {
        const obj = item as Record<string, unknown>;
        if (typeof obj.request === "string" && obj.request.trim()) {
          entries.push({
            id: typeof obj.id === "string" && obj.id ? obj.id : uid(),
            request: obj.request,
            database: typeof obj.database === "string" ? obj.database : undefined,
            timestamp: typeof obj.timestamp === "number" ? obj.timestamp : 0,
            pinned: obj.pinned === true ? true : undefined,
            durationMs: typeof obj.durationMs === "number" ? obj.durationMs : undefined,
            result: isValidResult(obj.result) ? obj.result : undefined,
          });
        }
      }
    }
    return normalizeHistory(entries);
  } catch {
    return [];
  }
}

export function savePromptHistory(
  history: PromptHistoryEntry[],
  storage: Pick<Storage, "setItem"> = localStorage,
): void {
  try {
    storage.setItem(PROMPT_HISTORY_KEY, JSON.stringify(normalizeHistory(history)));
  } catch {
    // History is a convenience; ignore quota or privacy-mode failures.
  }
}

/**
 * Inserts or updates a history entry at the top of the list.
 * Preserves previously saved result and pin state on matching request + database
 * so a failed retry never erases a working cached answer.
 */
export function upsertPromptHistory(
  history: PromptHistoryEntry[],
  entry: PromptHistoryEntry,
): PromptHistoryEntry[] {
  const existing = history.find(
    (item) =>
      item.id === entry.id ||
      (item.request === entry.request && (item.database ?? "") === (entry.database ?? "")),
  );
  const merged: PromptHistoryEntry = {
    ...entry,
    pinned: entry.pinned ?? existing?.pinned,
    durationMs: entry.durationMs ?? existing?.durationMs,
    result: entry.result ?? existing?.result,
  };
  const rest = history.filter((item) => item !== existing && item.id !== entry.id);
  return normalizeHistory([merged, ...rest]);
}

export function togglePinPromptHistory(history: PromptHistoryEntry[], id: string): PromptHistoryEntry[] {
  const updated = history.map((item) =>
    item.id === id ? { ...item, pinned: item.pinned ? undefined : true } : item,
  );
  return normalizeHistory(updated);
}

/**
 * Filters history entries. By default, strictly returns entries for the active database;
 * searching other databases is opt-in via `includeOtherDatabases: true`.
 */
export function filterPromptHistory(
  history: PromptHistoryEntry[],
  options: {
    database: string;
    includeOtherDatabases?: boolean;
    query?: string;
  },
): PromptHistoryEntry[] {
  const { database, includeOtherDatabases = false, query = "" } = options;
  const normalizedQuery = query.trim().toLowerCase();

  return history.filter((entry) => {
    if (!includeOtherDatabases && database) {
      if (entry.database !== database) return false;
    }
    if (!normalizedQuery) return true;
    if (entry.request.toLowerCase().includes(normalizedQuery)) return true;
    if (entry.result?.generated_sql.toLowerCase().includes(normalizedQuery)) return true;
    if (entry.result?.tables_used?.some((t) => t.toLowerCase().includes(normalizedQuery))) return true;
    if (includeOtherDatabases && entry.database?.toLowerCase().includes(normalizedQuery)) return true;
    return false;
  });
}

export function formatRelativeTime(timestamp: number, language: string, now = Date.now()): string {
  if (!timestamp || timestamp <= 0) return "";
  const diffSec = Math.round((timestamp - now) / 1000);
  const abs = Math.abs(diffSec);
  try {
    const rtf = new Intl.RelativeTimeFormat(language || "es", { numeric: "auto", style: "short" });
    if (abs < 60) return rtf.format(diffSec, "second");
    if (abs < 3600) return rtf.format(Math.round(diffSec / 60), "minute");
    if (abs < 86400) return rtf.format(Math.round(diffSec / 3600), "hour");
    return rtf.format(Math.round(diffSec / 86400), "day");
  } catch {
    return "";
  }
}

export function formatDuration(ms?: number): string {
  if (ms === undefined || ms < 0) return "";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  return `${formatDecimal((ms / 1000), 1)} s`;
}

// ---------------------------------------------------------------------------
// Per-tab conversation thread persistence (in-memory across drawer close / tab switch)
// ---------------------------------------------------------------------------

const tabThreads = new Map<string, GenerationTurn[]>();

export function getTabCopilotThread(tabKey: string): GenerationTurn[] {
  return tabThreads.get(tabKey) ?? [];
}

export function setTabCopilotThread(tabKey: string, turns: GenerationTurn[]): void {
  if (turns.length === 0) {
    tabThreads.delete(tabKey);
  } else {
    tabThreads.set(tabKey, turns);
  }
}

// ---------------------------------------------------------------------------
// Cache for editor-query AI tools (explain, optimize, fix, tests, docs)
// ---------------------------------------------------------------------------

export type CacheableToolAction = "explain" | "optimize" | "fix" | "tests" | "docs";

export interface ToolResultMap {
  explain: SqlExplanationResult;
  optimize: SqlOptimizationResult;
  fix: SqlErrorFixResult;
  tests: SqlTestCasesResult;
  docs: SqlDocumentationResult;
}

const TOOL_CACHE_MAX = 30;
const toolCache = new Map<string, unknown>();

function toolCacheKey(database: string, action: CacheableToolAction, sql: string, extra = ""): string {
  return `${database}::${action}::${sql.trim()}::${extra.trim()}`;
}

export function getCachedToolResult<A extends CacheableToolAction>(
  database: string,
  action: A,
  sql: string,
  extra = "",
): ToolResultMap[A] | null {
  const key = toolCacheKey(database, action, sql, extra);
  return (toolCache.get(key) as ToolResultMap[A] | undefined) ?? null;
}

export function setCachedToolResult<A extends CacheableToolAction>(
  database: string,
  action: A,
  sql: string,
  value: ToolResultMap[A],
  extra = "",
): void {
  const key = toolCacheKey(database, action, sql, extra);
  if (toolCache.has(key)) toolCache.delete(key);
  toolCache.set(key, value);
  while (toolCache.size > TOOL_CACHE_MAX) {
    const oldest = toolCache.keys().next().value;
    if (oldest !== undefined) toolCache.delete(oldest);
    else break;
  }
}

export function clearToolCache(): void {
  toolCache.clear();
}

// ---------------------------------------------------------------------------
// Per-tab last tool results (survives editor edits & drawer close/reopen)
// ---------------------------------------------------------------------------

type PartialToolResults = Partial<ToolResultMap>;
const tabToolResults = new Map<string, PartialToolResults>();

export function getTabCopilotToolResult<A extends CacheableToolAction>(
  tabKey: string,
  action: A,
): ToolResultMap[A] | null {
  return (tabToolResults.get(tabKey)?.[action] as ToolResultMap[A] | undefined) ?? null;
}

export function setTabCopilotToolResult<A extends CacheableToolAction>(
  tabKey: string,
  action: A,
  value: ToolResultMap[A],
): void {
  const existing = tabToolResults.get(tabKey) ?? {};
  tabToolResults.set(tabKey, { ...existing, [action]: value });
}

// ---------------------------------------------------------------------------
// Multi-engine CREATE VIEW DDL & SELECT helpers
// ---------------------------------------------------------------------------

export function buildCreateViewDdl(
  engine: DbEngine,
  targetDb: string,
  viewName: string,
  selectSql: string,
  orReplace: boolean,
): string {
  const rules = SQL_LITERALS[engine];
  const cleanName = viewName.trim() || defaultName("viewPlaceholder");
  const cleanSql = selectSql.trim().replace(/;+\s*$/, "");
  const qualified =
    engine === "sqlite"
      ? rules.quoteIdentifier(cleanName)
      : qualifiedTable(rules, targetDb.trim() || undefined, cleanName);

  if (engine === "sqlite") {
    return orReplace
      ? `DROP VIEW IF EXISTS ${qualified};\nCREATE VIEW ${qualified} AS\n${cleanSql};`
      : `CREATE VIEW ${qualified} AS\n${cleanSql};`;
  }

  const head = orReplace ? "CREATE OR REPLACE VIEW" : "CREATE VIEW";
  return `${head} ${qualified} AS\n${cleanSql};`;
}

export function buildSelectViewSql(engine: DbEngine, viewName: string): string {
  const rules = SQL_LITERALS[engine];
  const q = rules.quoteIdentifier(viewName.trim() || defaultName("viewPlaceholder"));
  if (engine === "oracle") {
    return `SELECT * FROM ${q} FETCH FIRST 100 ROWS ONLY;`;
  }
  return `SELECT * FROM ${q} LIMIT 100;`;
}

// ---------------------------------------------------------------------------
// Lightweight line-by-line SQL diff (LCS) for comparing editor vs proposed SQL
// ---------------------------------------------------------------------------

export interface SqlDiffLine {
  kind: "same" | "added" | "removed";
  text: string;
}

export function computeSqlDiff(before: string, after: string): SqlDiffLine[] {
  const a = before.replace(/\r\n/g, "\n").split("\n");
  const b = after.replace(/\r\n/g, "\n").split("\n");
  const m = a.length;
  const n = b.length;

  // Guard against huge scripts: fall back to simple removed/added blocks.
  if (m * n > 40_000) {
    return [
      ...a.map((text): SqlDiffLine => ({ kind: "removed", text })),
      ...b.map((text): SqlDiffLine => ({ kind: "added", text })),
    ];
  }

  const dp: number[][] = Array.from({ length: m + 1 }, () => new Array<number>(n + 1).fill(0));
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }

  const out: SqlDiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (a[i] === b[j]) {
      out.push({ kind: "same", text: a[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      out.push({ kind: "removed", text: a[i] });
      i++;
    } else {
      out.push({ kind: "added", text: b[j] });
      j++;
    }
  }
  while (i < m) out.push({ kind: "removed", text: a[i++] });
  while (j < n) out.push({ kind: "added", text: b[j++] });
  return out;
}
