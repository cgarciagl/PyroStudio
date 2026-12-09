import type { SqlGenerationResult } from "../types/database";
import { uid } from "../utils/uid";

export const PROMPT_HISTORY_KEY = "pyro.copilot.promptHistory";
export const PROMPT_HISTORY_MAX = 20;

export interface PromptHistoryEntry {
  id: string;
  request: string;
  database?: string;
  timestamp: number;
  result?: SqlGenerationResult;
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
            result: isValidResult(obj.result) ? obj.result : undefined,
          });
        }
      }
    }
    return entries.slice(0, PROMPT_HISTORY_MAX);
  } catch {
    return [];
  }
}

export function savePromptHistory(
  history: PromptHistoryEntry[],
  storage: Pick<Storage, "setItem"> = localStorage,
): void {
  try {
    storage.setItem(PROMPT_HISTORY_KEY, JSON.stringify(history.slice(0, PROMPT_HISTORY_MAX)));
  } catch {
    // History is a convenience; ignore quota or privacy-mode failures.
  }
}

/**
 * Inserts or updates a history entry at the top of the list.
 * If an existing entry matches by id (or by same request + database) and the incoming
 * entry has no result yet, any previously saved result is preserved so a failed retry
 * never erases a working cached answer.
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
    result: entry.result ?? existing?.result,
  };
  const rest = history.filter((item) => item !== existing && item.id !== entry.id);
  return [merged, ...rest].slice(0, PROMPT_HISTORY_MAX);
}
