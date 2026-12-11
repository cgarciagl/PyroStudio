/**
 * Firebird SQL statement splitter with `SET TERM` support.
 *
 * Mirrors `src-tauri/src/db/firebird/sql.rs` so the editor and backend split
 * Firebird scripts identically (comments, `'...'`, `q'{...}'`, `"..."`,
 * `SET TERM <new> <old>`, and standalone PSQL units).
 */

import type { SqlStatementSegment } from "./sqlStatementExtractor";

const PSQL_OBJECTS = new Set(["PROCEDURE", "FUNCTION", "TRIGGER", "PACKAGE"]);

function stripLeadingComments(sql: string): string {
  let rest = sql.trimStart();
  while (true) {
    if (rest.startsWith("--")) {
      const nl = rest.indexOf("\n");
      rest = nl === -1 ? "" : rest.slice(nl + 1).trimStart();
    } else if (rest.startsWith("/*")) {
      const end = rest.indexOf("*/");
      rest = end === -1 ? "" : rest.slice(end + 2).trimStart();
    } else {
      return rest;
    }
  }
}

function leadingWords(sql: string, count: number): string[] {
  return stripLeadingComments(sql)
    .split(/[\s(;"']+/)
    .filter(Boolean)
    .slice(0, count)
    .map((w) => w.toUpperCase());
}

export function isFirebirdPsqlUnit(sql: string): boolean {
  const words = leadingWords(sql, 5);
  if (words[0] === "EXECUTE") return words[1] === "BLOCK";
  if (words[0] === "CREATE") {
    const obj = words.slice(1).find((w) => w !== "OR" && w !== "ALTER");
    return obj !== undefined && PSQL_OBJECTS.has(obj);
  }
  if (words[0] === "RECREATE" || words[0] === "ALTER") {
    return words[1] !== undefined && PSQL_OBJECTS.has(words[1]);
  }
  return false;
}

function qStringClosing(open: string): string {
  switch (open) {
    case "{":
      return "}";
    case "[":
      return "]";
    case "(":
      return ")";
    case "<":
      return ">";
    default:
      return open;
  }
}

function parseSetTerm(stmt: string): string | null {
  const rest = stripLeadingComments(stmt);
  const match = rest.match(/^SET\s+TERM\s+(\S+)/i);
  return match ? match[1] : null;
}

const isIdentChar = (ch: string) => /[A-Za-z0-9_$]/.test(ch);

export function extractFirebirdStatements(script: string): SqlStatementSegment[] {
  const statements: SqlStatementSegment[] = [];
  if (!script || !script.trim()) return statements;

  let term = ";";
  const len = script.length;
  let i = 0;
  let start = 0;
  let psqlMode: boolean | null = null;
  let beginDepth = 0;

  while (i < len) {
    const ch = script[i];
    const next = i + 1 < len ? script[i + 1] : "";

    // 1. Line comment `-- ... \n`
    if (ch === "-" && next === "-") {
      i += 2;
      while (i < len && script[i] !== "\n") i++;
      continue;
    }

    // 2. Block comment `/* ... */`
    if (ch === "/" && next === "*") {
      i += 2;
      while (i + 1 < len && !(script[i] === "*" && script[i + 1] === "/")) i++;
      i = Math.min(i + 2, len);
      continue;
    }

    // 3. Firebird Q-string `q'<delim>...<close>'`
    if ((ch === "q" || ch === "Q") && next === "'") {
      const prevIdent = i > 0 && isIdentChar(script[i - 1]);
      if (!prevIdent && i + 2 < len) {
        const open = script[i + 2];
        const close = qStringClosing(open);
        i += 3;
        while (i < len) {
          if (script[i] === close && script[i + 1] === "'") {
            i += 2;
            break;
          }
          i++;
        }
        continue;
      }
    }

    // 4. Single-quoted string `'...'` with `''` escape
    if (ch === "'") {
      i++;
      while (i < len) {
        if (script[i] === "'") {
          i++;
          if (script[i] === "'") {
            i++;
            continue;
          }
          break;
        }
        i++;
      }
      continue;
    }

    // 5. Double-quoted identifier `"..."` with `""` escape
    if (ch === '"') {
      i++;
      while (i < len) {
        if (script[i] === '"') {
          i++;
          if (script[i] === '"') {
            i++;
            continue;
          }
          break;
        }
        i++;
      }
      continue;
    }

    // 6. Track BEGIN / CASE / END depth in default `;` mode for PSQL units
    if (term === ";" && /[A-Za-z_]/.test(ch)) {
      const wordStart = i;
      while (i < len && isIdentChar(script[i])) i++;
      const word = script.slice(wordStart, i).toUpperCase();
      if (psqlMode === null) {
        const candidate = script.slice(start, i);
        const words = leadingWords(candidate, 5);
        if (words.length >= 2) {
          if (isFirebirdPsqlUnit(candidate)) {
            psqlMode = true;
          } else if (
            !(words[0] === "CREATE" || words[0] === "RECREATE" || words[0] === "ALTER" || words[0] === "EXECUTE") ||
            (words[0] === "CREATE" && words.length >= 4 && !isFirebirdPsqlUnit(candidate))
          ) {
            psqlMode = false;
          }
        }
      }
      if (psqlMode === true) {
        if (word === "BEGIN" || word === "CASE") {
          beginDepth++;
        } else if (word === "END" && beginDepth > 0) {
          beginDepth--;
        }
      }
      continue;
    }

    // 7. Terminator match
    if (script.startsWith(term, i) && !(term === ";" && psqlMode === true && beginDepth > 0)) {
      const raw = script.slice(start, i).trim();
      const segStart = start;
      i += term.length;
      const segEnd = i;
      start = i;
      psqlMode = null;
      beginDepth = 0;

      if (!raw || !stripLeadingComments(raw)) continue;
      const newTerm = parseSetTerm(raw);
      if (newTerm !== null) {
        term = newTerm;
        continue;
      }
      statements.push({
        text: raw,
        start: segStart,
        end: segEnd,
        index: statements.length,
        ...(term !== ";" && raw.includes(";") ? { needsDelimiter: true } : {}),
      });
      continue;
    }

    i++;
  }

  const tail = script.slice(start).trim();
  if (tail && stripLeadingComments(tail) && parseSetTerm(tail) === null) {
    statements.push({
      text: tail,
      start,
      end: len,
      index: statements.length,
    });
  }

  return statements;
}
