import type { DbEngine } from "../types/database";
import { SQL_LITERALS } from "./sqlLiterals";

/**
 * Turns the error text of any engine into what the user needs to act: what
 * went wrong, on which name, where it is in the SQL and what it probably
 * should say. The original message is never altered; the panel still shows it.
 */

export type SqlErrorKind =
  | "unknownColumn"
  | "unknownTable"
  | "ambiguousColumn"
  | "syntax"
  | "incomplete"
  | "duplicate"
  | "notNull"
  | "parentMissing"
  | "childExists"
  | "foreignKey"
  | "permission";

export interface SqlErrorInsight {
  kind: SqlErrorKind;
  /** Column, table, token or constraint named by the server. */
  name?: string;
  /** Where the name appears in the SQL, when that is known for sure. */
  location?: { line: number; text: string; start: number; end: number };
  /** Name that was probably meant, and the SQL with it in place. */
  fix?: { replacement: string; sql: string };
}

interface Rule {
  kind: SqlErrorKind;
  engines?: DbEngine[];
  pattern: RegExp;
}

/** First match wins; the first non-empty group is the offending name. */
const RULES: Rule[] = [
  // Unknown column
  { kind: "unknownColumn", engines: ["mysql"], pattern: /unknown column '([^']+)'/i },
  { kind: "unknownColumn", engines: ["sqlite"], pattern: /no such column: ("[^"]+"|\S+)|has no column named (\S+)/i },
  { kind: "unknownColumn", engines: ["postgres"], pattern: /column "([^"]+)"(?: of relation "[^"]+")? does not exist|column ([^\s"]+) does not exist/i },
  { kind: "unknownColumn", engines: ["duckdb"], pattern: /referenced column "([^"]+)" not found|does not have a column (?:with name|named) "([^"]+)"/i },
  { kind: "unknownColumn", engines: ["sqlserver"], pattern: /invalid column name '([^']+)'/i },
  { kind: "unknownColumn", engines: ["oracle"], pattern: /ORA-00904: *((?:"[^"]+"\.?)+)/i },
  { kind: "unknownColumn", engines: ["firebird"], pattern: /column unknown[\s-]+(\S+)/i },
  // Unknown table or view
  { kind: "unknownTable", engines: ["mysql"], pattern: /table '([^']+)' doesn't exist/i },
  { kind: "unknownTable", engines: ["sqlite"], pattern: /no such table: (\S+)/i },
  { kind: "unknownTable", engines: ["postgres"], pattern: /relation "([^"]+)" does not exist/i },
  { kind: "unknownTable", engines: ["duckdb"], pattern: /table with name (.+?) does not exist/i },
  { kind: "unknownTable", engines: ["sqlserver"], pattern: /invalid object name '([^']+)'/i },
  { kind: "unknownTable", engines: ["oracle"], pattern: /ORA-00942:(?: table or view ((?:"[^"]+"\.?)+))?/i },
  { kind: "unknownTable", engines: ["firebird"], pattern: /table unknown[\s-]+(\S+)/i },
  // Ambiguous column
  { kind: "ambiguousColumn", pattern: /column '([^']+)' in .+ is ambiguous|ambiguous column name:? '?([^\s']+)|column reference "([^"]+)" is ambiguous|ORA-00918: *(?:((?:"?\w+"?\.?)+):)?|ambiguous field name between .+ and \S+ \S+[\s-]+(\S+)/i },
  // Constraints
  { kind: "notNull", pattern: /column '([^']+)' cannot be null|field '([^']+)' doesn't have a default value|NOT NULL constraint failed: (\S+)|null value in column "([^"]+)"|cannot insert the value NULL into column '([^']+)'|ORA-01400: [^(]*\(((?:"[^"]+"\.?)+)\)|validation error for column ((?:"[^"]+"\.?)+), value "\*\*\* null/i },
  { kind: "duplicate", pattern: /duplicate entry .* for key '([^']+)'|UNIQUE constraint failed: ([^\n]+)|duplicate key value violates unique constraint "([^"]+)"|violation of (?:PRIMARY|UNIQUE) KEY constraint '([^']+)'|cannot insert duplicate key row in object '[^']+' with unique index '([^']+)'|ORA-00001:[^(]*\(([^)]+)\)|violation of PRIMARY or UNIQUE KEY constraint "([^"]+)"/i },
  { kind: "parentMissing", pattern: /cannot add or update a child row|insert or update on table "[^"]+" violates foreign key|the (?:INSERT|UPDATE|MERGE) statement conflicted with the FOREIGN KEY|ORA-02291|foreign key reference target does not exist/i },
  { kind: "childExists", pattern: /cannot delete or update a parent row|update or delete on table "[^"]+" violates (?:RESTRICT setting of )?foreign key|the (?:DELETE|UPDATE) statement conflicted with the (?:SAME TABLE )?REFERENCE|ORA-02292|foreign key references are present/i },
  { kind: "foreignKey", pattern: /FOREIGN KEY constraint/i },
  // Permission
  { kind: "permission", pattern: /command denied to user|permission denied for|permission was denied|ORA-01031|ORA-41900|no permission for/i },
  // Syntax
  { kind: "incomplete", pattern: /incomplete input|syntax error at end of input|unexpected end of command|for the right syntax to use near ''/i },
  { kind: "syntax", engines: ["mysql"], pattern: /for the right syntax to use near '([\s\S]+)' at line \d+/i },
  { kind: "syntax", engines: ["sqlite"], pattern: /near "([^"]+)": syntax error/i },
  { kind: "syntax", engines: ["postgres", "duckdb"], pattern: /syntax error at or near "([^"]+)"/i },
  { kind: "syntax", engines: ["sqlserver"], pattern: /incorrect syntax near (?:the keyword )?'([^']+)'/i },
  { kind: "syntax", engines: ["firebird"], pattern: /token unknown - line \d+, column \d+\s+(?:-(?=\S))?(\S+)/i },
  { kind: "syntax", engines: ["oracle"], pattern: /ORA-(?:00900|00905|00906|00907|00911|00917|00921|00923|00933|00936|03048|03049)\b/i },
];

/** Keywords worth suggesting when one is misspelt (`SELEC`, `FORM`, `WHRE`). */
const KEYWORDS = [
  "SELECT", "FROM", "WHERE", "GROUP", "ORDER", "HAVING", "LIMIT", "INSERT", "INTO", "VALUES", "UPDATE",
  "DELETE", "CREATE", "ALTER", "TABLE", "INNER", "LEFT", "RIGHT", "JOIN", "UNION", "DISTINCT", "BETWEEN",
];

interface Identifier {
  name: string;
  /** Range of the name itself, without its quotes. */
  start: number;
  end: number;
  quoted: boolean;
}

/** Identifiers and keywords of a statement, skipping strings and comments. */
function identifiersOf(sql: string, engine: DbEngine): Identifier[] {
  const token =
    /'(?:[^']|'')*'|--[^\n]*|\/\*[\s\S]*?\*\/|"((?:[^"]|"")*)"|`([^`]*)`|\[([^\]\n]*)\]|([\p{L}_][\p{L}\p{N}_$#]*)|#[^\n]*/gu;
  const found: Identifier[] = [];
  for (const match of sql.matchAll(token)) {
    const quoted = match[1] ?? match[2] ?? match[3];
    if (match[1] !== undefined && engine === "mysql") continue; // a string there
    if (quoted !== undefined) {
      found.push({ name: quoted, start: match.index + 1, end: match.index + match[0].length - 1, quoted: true });
    } else if (match[4] !== undefined) {
      found.push({ name: match[4], start: match.index, end: match.index + match[0].length, quoted: false });
    }
  }
  return found;
}

const sameName = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** `"S"."T"`, `db.t`, `[dbo].[t]` → its parts without quotes. */
function nameParts(name: string): string[] {
  return name
    .split(".")
    .map((part) => part.replace(/^["'`[]+|["'`\],;:]+$/g, ""))
    .filter(Boolean);
}

function lastPart(name: string): string {
  const parts = nameParts(name);
  return parts[parts.length - 1] ?? name;
}

/** Edits (insert, delete, change, swap) between two names, ignoring case. */
export function editDistance(left: string, right: string): number {
  const a = left.toLowerCase();
  const b = right.toLowerCase();
  const rows = Array.from({ length: a.length + 1 }, (_, i) => [i, ...new Array<number>(b.length).fill(0)]);
  for (let j = 0; j <= b.length; j++) rows[0][j] = j;
  for (let i = 1; i <= a.length; i++) {
    for (let j = 1; j <= b.length; j++) {
      const cost = a[i - 1] === b[j - 1] ? 0 : 1;
      rows[i][j] = Math.min(rows[i - 1][j] + 1, rows[i][j - 1] + 1, rows[i - 1][j - 1] + cost);
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) {
        rows[i][j] = Math.min(rows[i][j], rows[i - 2][j - 2] + 1);
      }
    }
  }
  return rows[a.length][b.length];
}

/** The candidate most like `name`, or nothing when none is close enough. */
export function closestName(name: string, candidates: Iterable<string>): string | undefined {
  const limit = Math.max(1, Math.floor(name.length / 3));
  let best: string | undefined;
  let bestDistance = limit + 1;
  for (const candidate of new Set(candidates)) {
    if (Math.abs(candidate.length - name.length) > limit) continue;
    const distance = editDistance(name, candidate);
    if (distance < bestDistance && distance < name.length) {
      best = candidate;
      bestDistance = distance;
    }
  }
  return best;
}

/** Writes a name of the schema the way the statement needs it. */
function writeName(candidate: string, original: Identifier, engine: DbEngine): string {
  if (original.quoted) return candidate;
  const foldsUpper = engine === "oracle" || engine === "firebird";
  const plain = foldsUpper
    ? /^[A-Z][A-Z0-9_$#]*$/
    : engine === "postgres"
      ? /^[a-z_][a-z0-9_$]*$/
      : /^[\p{L}_][\p{L}\p{N}_]*$/u;
  if (!plain.test(candidate)) return SQL_LITERALS[engine].quoteIdentifier(candidate);
  return foldsUpper && original.name === original.name.toLowerCase() ? candidate.toLowerCase() : candidate;
}

const isQualifiedBy = (sql: string, identifiers: Identifier[], index: number, qualifier: string) => {
  const previous = identifiers[index - 1];
  return Boolean(
    previous &&
      sameName(previous.name, qualifier) &&
      /^["`\]]?\s*\.\s*["`[]?$/.test(sql.slice(previous.end, identifiers[index].start)),
  );
};

/** Columns of the tables the statement uses, or of the one behind `qualifier`. */
function columnCandidates(
  sql: string,
  identifiers: Identifier[],
  schema: Record<string, string[]>,
  qualifier?: string,
): string[] {
  const used: string[] = [];
  const qualified: string[] = [];
  for (const [table, columns] of Object.entries(schema)) {
    const tableName = lastPart(table);
    identifiers.forEach((identifier, index) => {
      if (!sameName(identifier.name, tableName)) return;
      used.push(...columns);
      if (!qualifier) return;
      const next = identifiers[index + 1];
      const afterAs = next && sameName(next.name, "as") ? identifiers[index + 2] : next;
      const isAlias =
        afterAs &&
        sameName(afterAs.name, qualifier) &&
        /^["`\]]?\s+(?:as\s+)?["`[]?$/i.test(sql.slice(identifier.end, afterAs.start));
      if (isAlias || sameName(tableName, qualifier)) qualified.push(...columns);
    });
  }
  return qualified.length > 0 ? qualified : used;
}

function locationOf(sql: string, start: number, end: number): SqlErrorInsight["location"] {
  const lineStart = sql.lastIndexOf("\n", start - 1) + 1;
  const nextBreak = sql.indexOf("\n", start);
  const lineEnd = nextBreak < 0 ? sql.length : nextBreak;
  return {
    line: sql.slice(0, start).split("\n").length,
    text: sql.slice(lineStart, lineEnd),
    start: start - lineStart,
    end: Math.min(end, lineEnd) - lineStart,
  };
}

/** Occurrences of the token a syntax error complains about. */
function syntaxTokens(message: string, sql: string, name: string, identifiers: Identifier[]): Identifier[] {
  // Firebird gives the exact place.
  const place = message.match(/token unknown - line (\d+), column (\d+)/i);
  if (place) {
    const lines = sql.split("\n");
    const offset = lines.slice(0, Number(place[1]) - 1).reduce((sum, line) => sum + line.length + 1, 0);
    const start = offset + Number(place[2]) - 1;
    if (sql.startsWith(name, start)) return [{ name, start, end: start + name.length, quoted: false }];
  }
  const word = identifiers.filter((identifier) => sameName(identifier.name, name));
  if (word.length > 0) return word;
  const first = sql.indexOf(name);
  if (first < 0 || sql.indexOf(name, first + 1) >= 0) return [];
  return [{ name, start: first, end: first + name.length, quoted: false }];
}

export function explainSqlError(
  message: string,
  engine: DbEngine,
  sql = "",
  schema: Record<string, string[]> = {},
): SqlErrorInsight | null {
  let rule: Rule | undefined;
  let match: RegExpMatchArray | null = null;
  for (const candidate of RULES) {
    if (candidate.engines && !candidate.engines.includes(engine)) continue;
    match = message.match(candidate.pattern);
    if (match) {
      rule = candidate;
      break;
    }
  }
  if (!rule || !match) return null;

  const { kind } = rule;
  const raw = match.slice(1).find(Boolean)?.trim();
  if (!raw) return { kind };

  if (kind === "syntax") {
    // MySQL quotes the rest of the statement: its beginning is the culprit.
    const rest = engine === "mysql" ? sql.indexOf(raw) : -1;
    const name = engine === "mysql" ? (raw.match(/^(?:[\p{L}\p{N}_$]+|\S)/u)?.[0] ?? raw) : raw;
    const identifiers = identifiersOf(sql, engine);
    const tokens =
      rest >= 0
        ? [{ name, start: rest, end: rest + name.length, quoted: false }]
        : syntaxTokens(message, sql, name, identifiers);
    if (tokens.length !== 1) return { kind, name };
    const [token] = tokens;
    const insight: SqlErrorInsight = { kind, name, location: locationOf(sql, token.start, token.end) };
    const isKeyword = KEYWORDS.some((keyword) => sameName(keyword, name));
    const keyword = !isKeyword && name.length >= 4 ? closestName(name, KEYWORDS) : undefined;
    if (keyword) {
      const replacement = name === name.toLowerCase() ? keyword.toLowerCase() : keyword;
      insight.fix = { replacement, sql: sql.slice(0, token.start) + replacement + sql.slice(token.end) };
    }
    return insight;
  }

  if (kind === "duplicate") return { kind, name: raw.replace(/"/g, "") };

  const parts = nameParts(raw);
  const name = lastPart(raw);
  if (kind !== "unknownColumn" && kind !== "unknownTable" && kind !== "ambiguousColumn") return { kind, name };

  const identifiers = identifiersOf(sql, engine);
  const qualifier = kind === "unknownColumn" ? parts[parts.length - 2] : undefined;
  const named = identifiers
    .map((identifier, index) => ({ identifier, index }))
    .filter(({ identifier }) => sameName(identifier.name, name));
  const matching = qualifier
    ? named.filter(({ index }) => isQualifiedBy(sql, identifiers, index, qualifier))
    : named;
  const targets = (matching.length > 0 ? matching : named).map(({ identifier }) => identifier);
  // Folded names (Oracle, Firebird) are shown as the user wrote them.
  const insight: SqlErrorInsight = { kind, name: targets[0]?.name ?? name };
  if (targets.length === 0) return insight;
  insight.location = locationOf(sql, targets[0].start, targets[0].end);
  if (kind === "ambiguousColumn") return insight;

  const candidates =
    kind === "unknownTable"
      ? Object.keys(schema).map((table) => lastPart(table))
      : columnCandidates(sql, identifiers, schema, qualifier);
  const meant = closestName(targets[0].name, candidates);
  if (!meant) return insight;
  const replacement = writeName(meant, targets[0], engine);
  if (replacement === targets[0].name) return insight;
  let fixed = sql;
  for (const target of [...targets].reverse()) {
    fixed = fixed.slice(0, target.start) + writeName(meant, target, engine) + fixed.slice(target.end);
  }
  insight.fix = { replacement, sql: fixed };
  return insight;
}
