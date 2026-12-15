/**
 * T-SQL batch splitter for SQL Server (docs/SQLSERVER_PLAN.md, D5).
 *
 * Mirrors `src-tauri/src/db/sqlserver/sql.rs` so the editor's statement
 * extraction and the backend's script runner agree on every batch boundary:
 * - Splits on standalone lines containing `GO` (case-insensitive), optionally
 *   followed by a repeat count (`GO 3`) and/or a trailing `--` or `/* ... *\/`
 *   comment.
 * - Ignores `GO` inside `'...'` / `N'...'` strings (with `''` escapes),
 *   `[...]` bracketed identifiers (with `]]` escapes), `"..."` quoted
 *   identifiers, `-- ...` line comments, and nested `/* ... *\/` block comments.
 */

import type { SqlStatementSegment } from "./sqlStatementExtractor";

interface LexerState {
  inSingle: boolean;
  inDouble: boolean;
  inBracket: boolean;
  blockCommentDepth: number;
}

function isOnlyTrailingComment(s: string): boolean {
  let rest = s.trimStart();
  while (rest.length > 0) {
    if (rest.startsWith("--")) return true;
    if (rest.startsWith("/*")) {
      const closeIdx = rest.indexOf("*/", 2);
      if (closeIdx === -1) return false;
      rest = rest.slice(closeIdx + 2).trimStart();
      continue;
    }
    return false;
  }
  return true;
}

/**
 * If `line` is a standalone `GO [count]` batch separator, returns the repeat
 * count (clamped to 1..1000); otherwise returns `null`.
 */
function parseGoLine(line: string): number | null {
  const trimmed = line.trim();
  if (trimmed.length < 2) return null;
  if (trimmed.slice(0, 2).toUpperCase() !== "GO") return null;

  const rest = trimmed.slice(2);
  if (rest.length === 0) return 1;

  const first = rest[0];
  if (!/\s/.test(first) && first !== ";" && !rest.startsWith("--") && !rest.startsWith("/*")) {
    return null;
  }

  let after = rest.trimStart();
  if (after.startsWith(";")) after = after.slice(1).trimStart();
  if (after.length === 0 || isOnlyTrailingComment(after)) return 1;

  const match = /^(\d+)(.*)$/.exec(after);
  if (!match) return null;

  const count = Number.parseInt(match[1], 10);
  if (!Number.isFinite(count) || count <= 0) return null;

  let tail = match[2].trimStart();
  if (tail.startsWith(";")) tail = tail.slice(1).trimStart();
  if (tail.length > 0 && !isOnlyTrailingComment(tail)) return null;

  return Math.min(count, 1000);
}

function advanceLexerState(line: string, state: LexerState): void {
  const len = line.length;
  let i = 0;

  while (i < len) {
    if (state.inSingle) {
      if (line[i] === "'") {
        if (i + 1 < len && line[i + 1] === "'") {
          i += 2;
          continue;
        }
        state.inSingle = false;
      }
      i += 1;
      continue;
    }
    if (state.inDouble) {
      if (line[i] === '"') {
        if (i + 1 < len && line[i + 1] === '"') {
          i += 2;
          continue;
        }
        state.inDouble = false;
      }
      i += 1;
      continue;
    }
    if (state.inBracket) {
      if (line[i] === "]") {
        if (i + 1 < len && line[i + 1] === "]") {
          i += 2;
          continue;
        }
        state.inBracket = false;
      }
      i += 1;
      continue;
    }
    if (state.blockCommentDepth > 0) {
      if (i + 1 < len && line[i] === "/" && line[i + 1] === "*") {
        state.blockCommentDepth += 1;
        i += 2;
        continue;
      }
      if (i + 1 < len && line[i] === "*" && line[i + 1] === "/") {
        state.blockCommentDepth -= 1;
        i += 2;
        continue;
      }
      i += 1;
      continue;
    }

    if (i + 1 < len && line[i] === "-" && line[i + 1] === "-") {
      break;
    }
    if (i + 1 < len && line[i] === "/" && line[i + 1] === "*") {
      state.blockCommentDepth = 1;
      i += 2;
      continue;
    }

    const ch = line[i];
    if (ch === "'") state.inSingle = true;
    else if (ch === '"') state.inDouble = true;
    else if (ch === "[") state.inBracket = true;
    i += 1;
  }
}

function hasExecutableSql(batch: string): boolean {
  const len = batch.length;
  let i = 0;
  let depth = 0;

  while (i < len) {
    if (depth > 0) {
      if (i + 1 < len && batch[i] === "/" && batch[i + 1] === "*") {
        depth += 1;
        i += 2;
      } else if (i + 1 < len && batch[i] === "*" && batch[i + 1] === "/") {
        depth -= 1;
        i += 2;
      } else {
        i += 1;
      }
      continue;
    }
    if (/\s/.test(batch[i])) {
      i += 1;
      continue;
    }
    if (i + 1 < len && batch[i] === "-" && batch[i + 1] === "-") {
      while (i < len && batch[i] !== "\n") i += 1;
      continue;
    }
    if (i + 1 < len && batch[i] === "/" && batch[i + 1] === "*") {
      depth = 1;
      i += 2;
      continue;
    }
    return true;
  }
  return false;
}

export function extractSqlServerStatements(sql: string): SqlStatementSegment[] {
  if (!sql || !sql.trim()) return [];

  const segments: SqlStatementSegment[] = [];
  const state: LexerState = {
    inSingle: false,
    inDouble: false,
    inBracket: false,
    blockCommentDepth: 0,
  };

  let batchStart = 0;
  let pos = 0;
  const len = sql.length;

  while (pos <= len) {
    const nlIdx = sql.indexOf("\n", pos);
    const lineEnd = nlIdx === -1 ? len : nlIdx;
    const rawLine = sql.slice(pos, lineEnd);
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;

    const isTopLevel =
      !state.inSingle &&
      !state.inDouble &&
      !state.inBracket &&
      state.blockCommentDepth === 0;

    if (isTopLevel) {
      const repeat = parseGoLine(line);
      if (repeat !== null) {
        const chunk = sql.slice(batchStart, pos).trim();
        if (chunk.length > 0 && hasExecutableSql(chunk)) {
          for (let r = 0; r < repeat; r += 1) {
            segments.push({
              text: chunk,
              start: batchStart,
              end: pos,
              index: segments.length,
            });
          }
        }
        batchStart = nlIdx === -1 ? len : nlIdx + 1;
        if (nlIdx === -1) break;
        pos = nlIdx + 1;
        continue;
      }
    }

    advanceLexerState(line, state);

    if (nlIdx === -1) break;
    pos = nlIdx + 1;
  }

  const tail = sql.slice(batchStart).trim();
  if (tail.length > 0 && hasExecutableSql(tail)) {
    segments.push({
      text: tail,
      start: batchStart,
      end: len,
      index: segments.length,
    });
  }

  return segments;
}
