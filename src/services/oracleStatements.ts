/**
 * Oracle script splitting, as SQL*Plus and SQL Developer do it: SQL
 * statements end at `;` or at a line holding only `/`; PL/SQL units
 * (anonymous blocks, `CREATE [OR REPLACE] PROCEDURE|FUNCTION|PACKAGE|TRIGGER|TYPE`)
 * run until that `/` line, since their bodies contain `;`. Quotes,
 * `q'[...]'` literals and comments never end a statement. Mirrors
 * `split_script` in src-tauri/src/db/oracle/sql.rs.
 */
import type { SqlStatementSegment } from "./sqlStatementExtractor";

const PLSQL_OBJECTS = new Set(["PROCEDURE", "FUNCTION", "PACKAGE", "TRIGGER", "TYPE", "LIBRARY", "JAVA"]);
const CREATE_MODIFIERS = new Set([
  "OR",
  "REPLACE",
  "EDITIONABLE",
  "NONEDITIONABLE",
  "EDITIONING",
  "AND",
  "COMPILE",
  "RESOLVE",
  "NOFORCE",
  "FORCE",
]);

function stripLeadingComments(text: string): string {
  let rest = text.trimStart();
  for (;;) {
    if (rest.startsWith("--")) {
      const nl = rest.indexOf("\n");
      rest = nl === -1 ? "" : rest.slice(nl + 1).trimStart();
    } else if (rest.startsWith("/*")) {
      const close = rest.indexOf("*/");
      rest = close === -1 ? "" : rest.slice(close + 2).trimStart();
    } else {
      return rest;
    }
  }
}

/** Whether `text` starts a PL/SQL unit, whose body holds `;` of its own. */
export function isPlsqlUnit(text: string): boolean {
  const words = stripLeadingComments(text)
    .split(/[\s(;"]+/)
    .filter(Boolean)
    .slice(0, 6)
    .map((w) => w.toUpperCase());
  if (words[0] === "BEGIN" || words[0] === "DECLARE") return true;
  if (words[0] !== "CREATE") return false;
  const kind = words.slice(1).find((w) => !CREATE_MODIFIERS.has(w));
  return kind !== undefined && PLSQL_OBJECTS.has(kind);
}

const SQLPLUS_SET_OPTIONS = new Set([
  "DEFINE",
  "SQLBLANKLINES",
  "ECHO",
  "FEEDBACK",
  "SERVEROUTPUT",
  "TERMOUT",
  "VERIFY",
  "HEADING",
  "PAGESIZE",
  "LINESIZE",
  "TIMING",
  "LONG",
  "SCAN",
  "TRIMSPOOL",
  "ESCAPE",
]);

/** SQL*Plus settings and messages (`SET DEFINE OFF`, `PROMPT ...`), which only the client understands. */
export function isSqlplusCommand(line: string): boolean {
  const words = line
    .trim()
    .split(/\s+/)
    .slice(0, 2)
    .map((w) => w.replace(/;+$/, "").toUpperCase());
  if (["PROMPT", "REM", "REMARK", "SPOOL", "WHENEVER", "SHOW"].includes(words[0])) return true;
  return words[0] === "SET" && SQLPLUS_SET_OPTIONS.has(words[1] ?? "");
}

const Q_CLOSE: Record<string, string> = { "[": "]", "{": "}", "(": ")", "<": ">" };
const isWordChar = (ch: string | undefined) => !!ch && /[A-Za-z0-9_$#]/.test(ch);

export function extractOracleStatements(sql: string): SqlStatementSegment[] {
  const statements: SqlStatementSegment[] = [];
  if (!sql || !sql.trim()) return statements;
  const len = sql.length;
  let start = 0;
  let lineStart = true;

  const push = (endText: number, endIndex: number) => {
    let text = sql.slice(start, endText).trim();
    if (!isPlsqlUnit(text)) text = text.replace(/(\s*;)+$/, "").trim();
    if (stripLeadingComments(text).length > 0) {
      statements.push({ text, start, end: endIndex, index: statements.length });
    }
    start = endIndex;
  };

  for (let i = 0; i < len; i++) {
    const ch = sql[i];
    const next = sql[i + 1];
    // `/` alone on its line ends any statement, PL/SQL included.
    if (lineStart && ch === "/") {
      let j = i + 1;
      while (j < len && (sql[j] === " " || sql[j] === "\t" || sql[j] === "\r")) j++;
      if (j >= len || sql[j] === "\n") {
        push(i, Math.min(j + 1, len));
        i = j;
        lineStart = true;
        continue;
      }
    }
    if (ch === "\n") {
      lineStart = true;
      continue;
    }
    // SQL*Plus commands between statements are skipped, as the server would reject them.
    if (lineStart && !/\s/.test(ch) && stripLeadingComments(sql.slice(start, i)).length === 0) {
      const nl = sql.indexOf("\n", i);
      const end = nl === -1 ? len : nl;
      if (isSqlplusCommand(sql.slice(i, end))) {
        start = Math.min(end + 1, len);
        i = end;
        continue;
      }
    }
    if (!/\s/.test(ch)) lineStart = false;

    if (ch === "-" && next === "-") {
      const nl = sql.indexOf("\n", i);
      i = (nl === -1 ? len : nl) - 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      const close = sql.indexOf("*/", i + 2);
      i = close === -1 ? len : close + 1;
      continue;
    }
    // q'[...]' and nq'[...]'
    if ((ch === "q" || ch === "Q" || ((ch === "n" || ch === "N") && /[qQ]/.test(next ?? ""))) && !isWordChar(sql[i - 1])) {
      const quoteAt = ch === "q" || ch === "Q" ? i + 1 : i + 2;
      if (sql[quoteAt] === "'" && quoteAt + 1 < len) {
        const open = sql[quoteAt + 1];
        const closeCh = Q_CLOSE[open] ?? open;
        const close = sql.indexOf(`${closeCh}'`, quoteAt + 2);
        i = close === -1 ? len : close + 1;
        continue;
      }
    }
    if (ch === "'" || ch === '"') {
      let j = i + 1;
      while (j < len) {
        if (sql[j] === ch) {
          if (sql[j + 1] === ch) {
            j += 2;
            continue;
          }
          break;
        }
        j++;
      }
      i = j;
      continue;
    }
    if (ch === ";" && !isPlsqlUnit(sql.slice(start, i))) {
      push(i, i + 1);
    }
  }
  if (start < len) push(len, len);
  return statements;
}
