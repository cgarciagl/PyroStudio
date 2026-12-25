import { useConnectionStore } from "../stores/connectionStore";
import { connectionEngine, type DbEngine } from "../types/database";

/** How each engine writes identifiers and literals in generated SQL. */
export interface SqlLiteralRules {
  quoteIdentifier: (name: string) => string;
  /** Quoted, escaped string literal. */
  stringLiteral: (text: string) => string;
  /** Clause closing a single-row UPDATE/DELETE (SQLite builds usually reject `LIMIT` there). */
  singleRowLimit: string;
  /**
   * Left side of a key comparison. PostgreSQL compares values that look like
   * json, xml, geometric or composite text as text, since those types may have
   * no `=` operator; for text keys the cast is a no-op that keeps index use.
   */
  keyColumn?: (quotedColumn: string, value: unknown) => string;
  /**
   * Whole key condition for a column of a known type (`columnType` of the
   * key): a string to use, `null` to leave the column out of the key, or
   * `undefined` for the usual `column = value`.
   */
  keyCondition?: (quotedColumn: string, literal: string, columnType: string) => string | null | undefined;
  /** Boolean literal; `1`/`0` when absent (PostgreSQL rejects integers for booleans). */
  booleanLiteral?: (value: boolean) => string;
  /**
   * Single-row UPDATE/DELETE for engines without `LIMIT` there: receives the
   * statement up to `WHERE`, the target and the key filter (` WHERE ...`).
   */
  singleRowStatement?: (head: string, target: string, filter: string) => string;
  /** The engine stores `''` as NULL (Oracle): editors say so. */
  emptyStringIsNull?: boolean;
  /** Prefix inside `WHERE (c1, c2) IN (<prefix>(...), (...))` for composite-key batch deletes. */
  tupleInPrefix?: string;
  /**
   * The engine has no schemas (Firebird): the tree node is the database file
   * itself, so table names are never qualified with it.
   */
  noSchemas?: boolean;
}

/** MariaDB/MySQL string escapes, including backslash sequences. */
const mysqlStringLiteral = (text: string): string =>
  `'${text
    .replace(/\\/g, "\\\\")
    .replace(/'/g, "''")
    .replace(/\0/g, "\\0")
    .replace(/\n/g, "\\n")
    .replace(/\r/g, "\\r")
    .replace(/\x1a/g, "\\Z")}'`;

export const SQL_LITERALS: Record<DbEngine, SqlLiteralRules> = {
  mysql: {
    quoteIdentifier: (name) => `\`${name.replace(/`/g, "``")}\``,
    stringLiteral: mysqlStringLiteral,
    singleRowLimit: " LIMIT 1",
  },
  sqlite: {
    quoteIdentifier: (name) => `"${name.replace(/"/g, '""')}"`,
    // SQLite has no backslash escapes: only quotes are doubled.
    stringLiteral: (text) => `'${text.replace(/'/g, "''")}'`,
    singleRowLimit: "",
    tupleInPrefix: "VALUES ",
  },
  postgres: {
    quoteIdentifier: (name) => `"${name.replace(/"/g, '""')}"`,
    // Sessions run with standard_conforming_strings = on: only quotes are doubled.
    stringLiteral: (text) => `'${text.replace(/\0/g, "").replace(/'/g, "''")}'`,
    // PostgreSQL has no UPDATE … LIMIT: see singleRowStatement.
    singleRowLimit: "",
    booleanLiteral: (value) => (value ? "TRUE" : "FALSE"),
    keyColumn: (quotedColumn, value) =>
      typeof value === "string" && /^\s*[{["(<]/.test(value) ? `${quotedColumn}::text` : quotedColumn,
    // Like LIMIT 1 in MySQL: of identical rows (tables without a key) only one
    // changes. The key filter is repeated so partitions, which number their
    // ctid separately, cannot match a row of another partition.
    singleRowStatement: (head, target, filter) =>
      `${head}${filter} AND ctid = (SELECT ctid FROM ${target}${filter} LIMIT 1)`,
  },
  oracle: {
    quoteIdentifier: (name) => `"${name.replace(/"/g, '""')}"`,
    // No backslash escapes: only quotes are doubled.
    stringLiteral: (text) => `'${text.replace(/'/g, "''")}'`,
    singleRowLimit: "",
    // Like LIMIT 1: of identical rows (tables without a key) only one changes.
    singleRowStatement: (head, _target, filter) => `${head}${filter} AND ROWNUM = 1`,
    emptyStringIsNull: true,
    // LOBs have no `=`; BLOB, LONG, XMLType and JSON cannot be compared at all.
    keyCondition: (quotedColumn, literal, columnType) => {
      const type = columnType.toUpperCase();
      if (/^N?CLOB/.test(type)) return `DBMS_LOB.COMPARE(${quotedColumn}, TO_CLOB(${literal})) = 0`;
      if (/^(BLOB|LONG|XMLTYPE|JSON|BFILE|SDO_|ANYDATA)/.test(type)) return null;
      return undefined;
    },
  },
  firebird: {
    quoteIdentifier: (name) => `"${name.replace(/"/g, '""')}"`,
    stringLiteral: (text) => `'${text.replace(/\0/g, "").replace(/'/g, "''")}'`,
    singleRowLimit: " ROWS 1",
    booleanLiteral: (value) => (value ? "TRUE" : "FALSE"),
    noSchemas: true,
  },
  sqlserver: {
    quoteIdentifier: (name) => `[${name.replace(/\]/g, "]]")}]`,
    stringLiteral: (text) => `N'${text.replace(/\0/g, "").replace(/'/g, "''")}'`,
    singleRowLimit: "",
    booleanLiteral: (value) => (value ? "1" : "0"),
    singleRowStatement: (head, _target, filter) =>
      `${head.replace(/^(UPDATE|DELETE)\s+/i, "$1 TOP (1) ")}${filter}`,
  },
  duckdb: {
    quoteIdentifier: (name) => `"${name.replace(/"/g, '""')}"`,
    // No backslash escapes: only quotes are doubled.
    stringLiteral: (text) => `'${text.replace(/\0/g, "").replace(/'/g, "''")}'`,
    singleRowLimit: "",
    booleanLiteral: (value) => (value ? "TRUE" : "FALSE"),
    // Like LIMIT 1: of identical rows (tables without a key) only one changes.
    singleRowStatement: (head, target, filter) =>
      `${head}${filter} AND rowid = (SELECT rowid FROM ${target}${filter} LIMIT 1)`,
  },
};

/** `schema.table`, or just `table` without a schema (or on engines without schemas). */
export function qualifiedTable(rules: SqlLiteralRules, schema: string | undefined, table: string): string {
  const quotedTable = rules.quoteIdentifier(table);
  return schema && !rules.noSchemas ?`${rules.quoteIdentifier(schema)}.${quotedTable}` : quotedTable;
}

/** Literal rules of the active session; re-renders when the session changes. */
export function useSqlLiteralRules(): SqlLiteralRules {
  const engine = useConnectionStore((state) => connectionEngine(state.connectionStatus.config));
  return SQL_LITERALS[engine];
}
