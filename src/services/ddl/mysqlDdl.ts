import { dbService } from "../tauriDb";
import { SQL_LITERALS } from "../sqlLiterals";
import type { AddColumnSpec, ChangeColumnSpec, ColumnSpec, CreateTableSpec, DdlBuilder } from "./types";
import i18n from "../../i18n";

export const MYSQL_DATA_TYPES = [
  "BIGINT",
  "INT",
  "SMALLINT",
  "TINYINT",
  "VARCHAR",
  "CHAR",
  "TEXT",
  "MEDIUMTEXT",
  "LONGTEXT",
  "DECIMAL",
  "FLOAT",
  "DOUBLE",
  "BOOLEAN",
  "DATETIME",
  "TIMESTAMP",
  "DATE",
  "TIME",
  "JSON",
  "BLOB",
  "ENUM",
];

/** Types written without a length even if one was typed. */
const TYPES_WITHOUT_LENGTH = ["TEXT", "MEDIUMTEXT", "LONGTEXT", "DATETIME", "TIMESTAMP", "DATE", "JSON", "BLOB", "BOOLEAN"];

const TEXT_TYPES = ["VARCHAR", "CHAR", "TEXT", "MEDIUMTEXT", "LONGTEXT", "TINYTEXT", "ENUM", "SET"];

const quote = (name: string): string => `\`${name.replace(/`/g, "``")}\``;

/** MariaDB/MySQL single-quoted text escaping backslashes, quotes, and control chars. */
const quotedText = (text: string): string => SQL_LITERALS.mysql.stringLiteral(text);

export const isTextType = (dataType: string): boolean => TEXT_TYPES.includes(dataType.toUpperCase());

function typeSql(column: ColumnSpec): string {
  const length = column.length?.trim();
  return length && !TYPES_WITHOUT_LENGTH.includes(column.dataType)
    ? `${column.dataType}(${length})`
    : column.dataType;
}

/** `value` is used as given: callers decide whether surrounding spaces matter. */
function defaultSql(value: string | undefined): string {
  if (!value?.trim()) return "";
  const trimmed = value.trim();
  const upper = trimmed.toUpperCase();
  if (upper === "NULL") return "DEFAULT NULL";
  // Same rules as the schema designer: timestamp keywords keep their precision
  // and an expression in parentheses (`(uuid())`) is written as SQL.
  const timestamp = upper.match(/^(?:CURRENT_TIMESTAMP|NOW|LOCALTIMESTAMP)(?:\((\d*)\))?$/);
  if (timestamp) return timestamp[1] ? `DEFAULT CURRENT_TIMESTAMP(${timestamp[1]})` : "DEFAULT CURRENT_TIMESTAMP";
  if (trimmed.startsWith("(") && trimmed.endsWith(")") && !trimmed.includes(";")) {
    return `DEFAULT ${trimmed}`;
  }
  return `DEFAULT ${quotedText(value)}`;
}

/** `TYPE [CHARACTER SET] [COLLATE] NULL|NOT NULL [DEFAULT] [AUTO_INCREMENT]`. */
function definitionParts(column: ColumnSpec): string[] {
  const textType = isTextType(column.dataType);
  return [
    typeSql(column),
    textType && column.charset?.trim() ? `CHARACTER SET ${column.charset.trim()}` : "",
    textType && column.collation?.trim() ? `COLLATE ${column.collation.trim()}` : "",
    column.nullable ? "NULL" : "NOT NULL",
    defaultSql(column.defaultValue),
    column.autoIncrement ? "AUTO_INCREMENT" : "",
  ];
}

const commentSql = (comment: string | undefined): string =>
  comment?.trim() ? `COMMENT ${quotedText(comment)}` : "";

const statement = (parts: string[]): string => parts.filter(Boolean).join(" ") + ";";

function createTable(spec: CreateTableSpec): string {
  const columns = spec.columns.filter((column) => column.name.trim());
  const lines = columns.map((column) =>
    [`  ${quote(column.name.trim())}`, ...definitionParts(column), commentSql(column.comment)]
      .filter(Boolean)
      .join(" "),
  );
  const keys = columns.filter((column) => column.primaryKey).map((column) => quote(column.name.trim()));
  if (keys.length > 0) lines.push(`  PRIMARY KEY (${keys.join(", ")})`);
  for (const column of columns.filter((c) => c.unique && !c.primaryKey)) {
    lines.push(`  UNIQUE KEY (${quote(column.name.trim())})`);
  }
  const tableComment = spec.comment?.trim() ? ` COMMENT=${quotedText(spec.comment)}` : "";
  return `CREATE TABLE ${quote(spec.database)}.${quote(spec.table)} (\n${lines.join(",\n")}\n)${tableOptions(spec.engine, spec.collation)}${tableComment};`;
}

/** Engine/charset names are plain identifiers: anything else would be injected SQL. */
const OPTION_TOKEN = /^[A-Za-z0-9_]+$/;

/**
 * ENGINE / CHARSET / COLLATE clauses (#55): optional values are omitted instead of
 * emitting `ENGINE=undefined`, and the charset is the collation's own (`latin1_swedish_ci`
 * → `latin1`) instead of always `utf8mb4`, which MySQL rejects (error 1253).
 */
export function tableOptions(engine?: string, collation?: string): string {
  const parts: string[] = [];
  const cleanEngine = engine?.trim();
  if (cleanEngine) {
    if (!OPTION_TOKEN.test(cleanEngine)) throw new Error(i18n.t("schema:ddl.invalidEngine", { engine: cleanEngine }));
    parts.push(`ENGINE=${cleanEngine}`);
  }
  const cleanCollation = collation?.trim();
  if (cleanCollation) {
    if (!OPTION_TOKEN.test(cleanCollation)) throw new Error(i18n.t("schema:ddl.invalidCollation", { collation: cleanCollation }));
    const charset = cleanCollation.toLowerCase() === "binary" ? "binary" : cleanCollation.split("_")[0];
    parts.push(`DEFAULT CHARSET=${charset} COLLATE=${cleanCollation}`);
  } else {
    parts.push("DEFAULT CHARSET=utf8mb4");
  }
  return ` ${parts.join(" ")}`;
}

function addColumn({ database, table, column, position = "END" }: AddColumnSpec): string {
  const positionSql = position === "FIRST" ? "FIRST" : position === "END" ? "" : `AFTER ${quote(position)}`;
  return statement([
    `ALTER TABLE ${quote(database)}.${quote(table)}`,
    `ADD COLUMN ${quote(column.name.trim())}`,
    ...definitionParts(column),
    column.primaryKey ? "PRIMARY KEY" : column.unique ? "UNIQUE" : "",
    commentSql(column.comment),
    positionSql,
  ]);
}

function changeColumn({ database, table, column, definition }: ChangeColumnSpec): string {
  return statement([
    `ALTER TABLE ${quote(database)}.${quote(table)}`,
    `CHANGE COLUMN ${quote(column)} ${quote(definition.name.trim() || column)}`,
    ...definitionParts(definition),
    commentSql(definition.comment),
  ]);
}

export const MYSQL_DDL: DdlBuilder = {
  engine: "mysql",
  dataTypes: MYSQL_DATA_TYPES,
  createTable,
  addColumn,
  describeColumnChange: changeColumn,
  planColumnChange: async (spec) => [changeColumn(spec)],
  applyColumnChange: async (spec, statements) => {
    for (const sql of statements) await dbService.executeConfirmedQuery(sql, spec.database);
  },
  previewsColumnChanges: false,
  changesAutoIncrement: true,
};
