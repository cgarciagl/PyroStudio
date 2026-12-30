/**
 * Classifies result-set column types for the grid and record editors.
 *
 * Types come from every engine: MySQL (`INT(11)`, `TINYINT(1)`, `DECIMAL(10,2)`),
 * SQLite (declared types) and PostgreSQL, both wire names (`INT4`, `FLOAT8`,
 * `BOOL`, `INT4[]`) and catalog names (`integer`, `double precision`,
 * `integer[]`, `interval`, `int4range`, user enums...) and Oracle (`NUMBER(10)`,
 * `BINARY_DOUBLE`, `TIMESTAMP(6) WITH TIME ZONE`, `XMLTYPE`). A substring test
 * for "INT" alone would wrongly treat `INTERVAL`, `POINT`, ranges and arrays as
 * numbers, and number formatting would then mangle their text.
 */

function normalize(type: string | undefined | null): string {
  return (type ?? "").trim().toUpperCase();
}

/** PostgreSQL arrays (`INT4[]`, `_int4`) and Firebird arrays (`INTEGER ARRAY`). */
export function isArrayColumnType(type: string | undefined | null): boolean {
  const t = normalize(type);
  return t.endsWith("[]") || t.endsWith(" ARRAY") || t === "ARRAY" || /^_[A-Z0-9]/.test(t);
}

/** Whole words only, so `POINT`, `INTERVAL` or an enum named `hint` do not count. */
const INTEGER_TYPE = /(^|[^A-Z])U?(TINY|SMALL|MEDIUM|BIG|HUGE)?INT(EGER|128|[248])?($|[^A-Z])/;
const FRACTIONAL_TYPE = /(^|[^A-Z])(DECIMAL|DECFLOAT|DEC|NUMERIC|NUMBER|FLOAT[48]?|DOUBLE|REAL|SMALLMONEY|MONEY)($|[^A-Z])/;
/** Ranges such as `INT4RANGE` would pass the integer pattern. */
const NOT_A_NUMBER = /RANGE/;

/** Oracle `NUMBER(10)` / `NUMBER(10,0)`: whole numbers. */
const ORACLE_WHOLE_NUMBER = /^NUMBER\(\s*\d+\s*(,\s*0\s*)?\)$/;
/** Oracle IEEE floating point types. */
const ORACLE_FLOAT = /^BINARY_(DOUBLE|FLOAT)$/;

export function isIntegerColumnType(type: string | undefined | null): boolean {
  const t = normalize(type);
  if (!t || isArrayColumnType(t) || NOT_A_NUMBER.test(t)) return false;
  if (ORACLE_WHOLE_NUMBER.test(t)) return true;
  return INTEGER_TYPE.test(t) && !FRACTIONAL_TYPE.test(t);
}

export function isNumericColumnType(type: string | undefined | null): boolean {
  const t = normalize(type);
  if (!t || isArrayColumnType(t) || NOT_A_NUMBER.test(t)) return false;
  return INTEGER_TYPE.test(t) || FRACTIONAL_TYPE.test(t) || ORACLE_FLOAT.test(t);
}

/**
 * Types the grid shows but cannot write back: Oracle `XMLTYPE` (read through
 * `XMLSERIALIZE`), `LONG`/`LONG RAW`, `BFILE` (a file on the server),
 * spatial or object values (`SDO_GEOMETRY`, `ANYDATA`), Firebird `ARRAY`,
 * and SQL Server `ROWVERSION`, `SQL_VARIANT`, `HIERARCHYID`, `GEOGRAPHY`, `GEOMETRY`.
 */
const READ_ONLY_TYPES =
  /^(XMLTYPE|LONG|LONG RAW|BFILE|SDO_GEOMETRY|ANYDATA|UROWID|ROWID|ARRAY|ROWVERSION|SQL_VARIANT|HIERARCHYID|GEOGRAPHY|GEOMETRY)$/;

export function isReadOnlyColumnType(type: string | undefined | null): boolean {
  const t = normalize(type);
  return READ_ONLY_TYPES.test(t) || t.endsWith(" ARRAY");
}

export function isBooleanColumnType(type: string | undefined | null): boolean {
  const t = normalize(type);
  return t === "BOOLEAN" || t === "BOOL" || t === "BIT" || t.startsWith("TINYINT(1)");
}

export function isJsonColumnType(type: string | undefined | null): boolean {
  const t = normalize(type);
  return !isArrayColumnType(t) && t.includes("JSON");
}

/**
 * Number for a numeric cell's text, or null when showing it as a JavaScript
 * number would change it (PostgreSQL sends big `int8` and `numeric` as text).
 */
export function exactNumber(text: string): number | null {
  const trimmed = text.trim();
  const n = Number(trimmed);
  if (trimmed === "" || !Number.isFinite(n)) return null;
  if (/^[-+]?\d+$/.test(trimmed)) return Number.isSafeInteger(n) ? n : null;
  // Decimals: doubles hold 15 significant digits exactly.
  const mantissa = trimmed.replace(/^[-+]/, "").replace(/[eE].*$/, "").replace(".", "");
  const significant = mantissa.replace(/^0+/, "").replace(/0+$/, "");
  return significant.length <= 15 ? n : null;
}
