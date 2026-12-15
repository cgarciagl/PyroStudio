/**
 * SQL Statement Extractor & Resolver
 * Accurately parses multi-statement SQL scripts considering strings, backticks,
 * line comments (-- and #), and block comments (/* ... *\/).
 */

import { extractFirebirdStatements } from "./firebirdStatements";
import { extractOracleStatements } from "./oracleStatements";
import { extractSqlServerStatements } from "./sqlServerStatements";

export interface SqlStatementSegment {
  text: string;
  start: number;
  end: number;
  index: number;
  /**
   * The statement contains top-level `;` (a `BEGIN ... END` body or a statement
   * written under a custom `DELIMITER`), so it must be sent wrapped in a DELIMITER
   * block for the backend splitter to keep it whole.
   */
  needsDelimiter?: boolean;
}

export type ExecutionTargetMode = "auto" | "selection" | "statement" | "all";

export interface ExecutionTargetResult {
  sql: string;
  mode: "selection" | "statement" | "all";
  statementIndex?: number;
  totalStatements: number;
  hasSelection: boolean;
  preview: string;
}

const ROUTINE_HEAD = /^\s*CREATE\b[\s\S]*?\b(PROCEDURE|FUNCTION|TRIGGER|EVENT)\b/i;
const isWordChar = (ch: string) => /[A-Za-z0-9_$]/.test(ch);

/** Removes comments so a segment made only of comments can be discarded. */
function stripComments(text: string): string {
  return text
    .replace(/\/\*[\s\S]*?\*\//g, " ")
    .replace(/(--|#)[^\r\n]*/g, " ")
    .trim();
}

/**
 * Splits SQL script into discrete statements, respecting quotes and comments,
 * `DELIMITER` directives and `BEGIN ... END` bodies of stored programs (#51).
 * Segments that only contain comments are not statements.
 */
export function extractSqlStatements(
  sql: string,
  options?: {
    backslashEscapes?: boolean;
    postgres?: boolean;
    oracle?: boolean;
    firebird?: boolean;
    sqlserver?: boolean;
  },
): SqlStatementSegment[] {
  // Oracle: `/` terminators and PL/SQL units (see oracleStatements.ts).
  if (options?.oracle) return extractOracleStatements(sql);
  // Firebird: `SET TERM` and PSQL units (see firebirdStatements.ts).
  if (options?.firebird) return extractFirebirdStatements(sql);
  // SQL Server: `GO [n]` batch separators (see sqlServerStatements.ts).
  if (options?.sqlserver) return extractSqlServerStatements(sql);
  // PostgreSQL: `$$`/`$tag$` bodies, backslash escapes only in E'...', no `#`
  // comments, backticks or DELIMITER directives.
  const postgres = options?.postgres ?? false;
  const backslashEscapes = postgres ? false : (options?.backslashEscapes ?? true);
  let inEscapeString = false;
  const statements: SqlStatementSegment[] = [];
  if (!sql || !sql.trim()) return statements;

  const len = sql.length;
  let inSingleQuote = false;
  let inDoubleQuote = false;
  let inBacktick = false;
  let inLineComment = false;
  let inBlockComment = false;
  let currentStart = 0;
  let delimiter = ";";
  // Stored program body: `;` inside BEGIN ... END does not end the statement.
  let inRoutine = false;
  let blockDepth = 0;
  let skipNextWord = false;
  // Whether the current statement has non-comment content yet: a DELIMITER directive
  // is only recognised at its start (checked in O(1), not by rescanning the text).
  let hasContent = false;

  const pushSegment = (endText: number, endIndex: number) => {
    const rawText = sql.slice(currentStart, endText).trim();
    if (stripComments(rawText).length > 0) {
      const needsDelimiter = delimiter !== ";" || inRoutine;
      statements.push({
        text: rawText,
        start: currentStart,
        end: endIndex,
        index: statements.length,
        ...(needsDelimiter && rawText.includes(";") ? { needsDelimiter: true } : {}),
      });
    }
    currentStart = endIndex;
    inRoutine = false;
    blockDepth = 0;
    skipNextWord = false;
    hasContent = false;
  };

  for (let i = 0; i < len; i++) {
    const ch = sql[i];
    const nextCh = i + 1 < len ? sql[i + 1] : "";

    // 1. Inside line comment
    if (inLineComment) {
      if (ch === "\n" || ch === "\r") {
        inLineComment = false;
      }
      continue;
    }

    // 2. Inside block comment
    if (inBlockComment) {
      if (ch === "*" && nextCh === "/") {
        inBlockComment = false;
        i++; // skip /
      }
      continue;
    }

    // 3. Inside single quote string
    if (inSingleQuote) {
      if ((backslashEscapes || inEscapeString) && ch === "\\") {
        i++; // skip escaped char
      } else if (ch === "'") {
        if (nextCh === "'") {
          i++; // skip doubled quote escape ('')
        } else {
          inSingleQuote = false;
        }
      }
      continue;
    }

    // 4. Inside double quote string
    if (inDoubleQuote) {
      if (backslashEscapes && ch === "\\") {
        i++; // skip escaped char
      } else if (ch === '"') {
        if (nextCh === '"') {
          i++; // skip doubled quote escape ("")
        } else {
          inDoubleQuote = false;
        }
      }
      continue;
    }

    // 5. Inside backticks (backslashes are literal in MySQL/MariaDB; only `` escapes)
    if (inBacktick) {
      if (ch === "`") {
        if (nextCh === "`") {
          i++; // skip doubled backtick escape (``)
        } else {
          inBacktick = false;
        }
      }
      continue;
    }

    // 6. DELIMITER directive at the start of a statement (comments may precede it)
    if (
      !postgres &&
      !hasContent &&
      (ch === "D" || ch === "d") &&
      /^DELIMITER[ \t]+\S/i.test(sql.slice(i, i + 64))
    ) {
      let lineEnd = sql.indexOf("\n", i);
      if (lineEnd === -1) lineEnd = len;
      const directive = sql.slice(i, lineEnd).trim();
      const next = directive.split(/\s+/)[1];
      if (next) delimiter = next;
      currentStart = lineEnd;
      i = lineEnd - 1;
      continue;
    }

    // 7. Check transitions into comments or quotes
    if (ch === "-" && nextCh === "-") {
      inLineComment = true;
      i++;
      continue;
    }
    if (ch === "#" && !postgres) {
      inLineComment = true;
      continue;
    }
    if (ch === "/" && nextCh === "*") {
      inBlockComment = true;
      i++;
      continue;
    }
    if (!/\s/.test(ch)) hasContent = true;
    if (postgres && ch === "$" && (i === 0 || !isWordChar(sql[i - 1]))) {
      const tag = /^\$(?:[A-Za-z_][A-Za-z0-9_]*)?\$/.exec(sql.slice(i, i + 64))?.[0];
      if (tag) {
        const close = sql.indexOf(tag, i + tag.length);
        i = close === -1 ? len - 1 : close + tag.length - 1;
        continue;
      }
    }
    if (ch === "'") {
      inSingleQuote = true;
      inEscapeString = postgres && i > 0 && /[Ee]/.test(sql[i - 1]) && (i < 2 || !isWordChar(sql[i - 2]));
      continue;
    }
    if (ch === '"') {
      inDoubleQuote = true;
      continue;
    }
    if (ch === "`" && !postgres) {
      inBacktick = true;
      continue;
    }

    // 8. Keywords that open/close stored program blocks (only with ";" as delimiter;
    //    a custom delimiter already keeps the body together).
    if (!postgres && delimiter === ";" && isWordChar(ch) && (i === 0 || !isWordChar(sql[i - 1]))) {
      let j = i;
      while (j < len && isWordChar(sql[j])) j++;
      const word = sql.slice(i, j).toUpperCase();
      if (skipNextWord) {
        skipNextWord = false;
      } else if (word === "BEGIN" && !inRoutine) {
        if (ROUTINE_HEAD.test(stripComments(sql.slice(currentStart, i)))) {
          inRoutine = true;
          blockDepth = 1;
        }
      } else if (inRoutine && (word === "BEGIN" || word === "CASE")) {
        blockDepth++;
      } else if (inRoutine && word === "END") {
        const following = /^\s*([A-Za-z_]+)/.exec(sql.slice(j))?.[1]?.toUpperCase();
        if (following === "IF" || following === "WHILE" || following === "LOOP" || following === "REPEAT") {
          skipNextWord = true; // END IF / END WHILE ... close blocks that are not counted
        } else {
          blockDepth = Math.max(0, blockDepth - 1);
          if (following === "CASE") skipNextWord = true;
        }
      }
      i = j - 1;
      continue;
    }

    // 9. Statement boundary: the active delimiter outside a stored program body
    if (delimiter === ";") {
      if (ch === ";" && !(inRoutine && blockDepth > 0)) {
        pushSegment(i, i + 1);
      }
    } else if (sql.startsWith(delimiter, i)) {
      pushSegment(i, i + delimiter.length);
      i += delimiter.length - 1;
    }
  }

  // Final trailing statement without delimiter
  if (currentStart < len) {
    pushSegment(len, len);
  }

  return statements;
}

/** Wraps a statement with inner `;` in a DELIMITER block the backend splitter keeps whole. */
export function wrapWithDelimiter(statement: string): string {
  const delimiter = ["$$", "//", ";;", "$$$"].find((d) => !statement.includes(d)) ?? "$$__PYRO__$$";
  return `DELIMITER ${delimiter}\n${statement}\n${delimiter}\nDELIMITER ;`;
}

const executableText = (segment: SqlStatementSegment) =>
  segment.needsDelimiter ? wrapWithDelimiter(segment.text) : segment.text;

/**
 * Determines which SQL should be executed based on user selection, cursor position,
 * and requested execution mode.
 */
export function resolveExecutionTarget({
  fullText,
  selectionText,
  cursorOffset,
  preferredMode = "auto",
  backslashEscapes = true,
  postgres = false,
  oracle = false,
  firebird = false,
  sqlserver = false,
}: {
  fullText: string;
  selectionText?: string | null;
  cursorOffset?: number | null;
  preferredMode?: ExecutionTargetMode;
  backslashEscapes?: boolean;
  postgres?: boolean;
  oracle?: boolean;
  firebird?: boolean;
  sqlserver?: boolean;
}): ExecutionTargetResult {
  const trimmedFull = (fullText || "").trim();
  const trimmedSelection = (selectionText || "").trim();
  const hasSelection = trimmedSelection.length > 0;

  // 1. Explicit selection mode or auto with active selection
  if ((preferredMode === "selection" && hasSelection) || (preferredMode === "auto" && hasSelection)) {
    return {
      sql: trimmedSelection,
      mode: "selection",
      totalStatements: 1,
      hasSelection: true,
      preview: createPreview(trimmedSelection),
    };
  }

  // 2. Explicit "all" mode
  if (preferredMode === "all") {
    const statements = extractSqlStatements(trimmedFull, {
      backslashEscapes,
      postgres,
      oracle,
      firebird,
      sqlserver,
    });
    return {
      sql: trimmedFull,
      mode: "all",
      totalStatements: statements.length || 1,
      hasSelection,
      preview: createPreview(trimmedFull),
    };
  }

  // 3. Statement mode (or auto without selection)
  const statements = extractSqlStatements(fullText, {
    backslashEscapes,
    postgres,
    oracle,
    firebird,
    sqlserver,
  });

  if (statements.length === 0) {
    return {
      sql: trimmedFull,
      mode: "all",
      totalStatements: 0,
      hasSelection: false,
      preview: "",
    };
  }

  if (statements.length === 1) {
    return {
      sql: executableText(statements[0]),
      mode: "statement",
      statementIndex: 0,
      totalStatements: 1,
      hasSelection: false,
      preview: createPreview(statements[0].text),
    };
  }

  // Multiple statements: locate which statement encompasses cursorOffset
  const offset = cursorOffset ?? 0;
  let matchedStatement = statements.find((s) => offset >= s.start && offset <= s.end);

  // If cursor is outside boundaries (e.g. between statements or at end of file),
  // prefer the nearest preceding statement instead of jumping back to statements[0].
  if (!matchedStatement) {
    for (let i = statements.length - 1; i >= 0; i--) {
      if (offset >= statements[i].end) {
        matchedStatement = statements[i];
        break;
      }
    }
    if (!matchedStatement) {
      matchedStatement = statements[0];
    }
  }

  return {
    sql: executableText(matchedStatement),
    mode: "statement",
    statementIndex: matchedStatement.index,
    totalStatements: statements.length,
    hasSelection: false,
    preview: createPreview(matchedStatement.text),
  };
}

function createPreview(sql: string, maxLen = 45): string {
  const singleLine = sql.replace(/\s+/g, " ").trim();
  if (singleLine.length <= maxLen) return singleLine;
  return singleLine.slice(0, maxLen) + "…";
}

/**
 * Determines whether a SQL query is a DDL (Data Definition Language) statement
 * that alters database schema, such as CREATE, ALTER, DROP, RENAME, or TRUNCATE.
 */
export function isDdlQuery(sql: string): boolean {
  if (!sql) return false;
  const cleaned = sql
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/(--|#)[^\r\n]*/g, "")
    // A statement sent wrapped in a DELIMITER block (#51) is still DDL.
    .replace(/^\s*DELIMITER[ \t]+\S+[ \t]*$/gim, "")
    .trim();
  return /^(CREATE|ALTER|DROP|RENAME|TRUNCATE)\b/i.test(cleaned);
}

