import { dbService } from "../tauriDb";
import { qualifiedTable, SQL_LITERALS } from "../sqlLiterals";
import type { AddColumnSpec, ChangeColumnSpec, ColumnSpec, CreateTableSpec, DdlBuilder } from "./types";

export const SQLSERVER_DATA_TYPES = [
  "INT",
  "BIGINT",
  "SMALLINT",
  "TINYINT",
  "BIT",
  "DECIMAL",
  "NUMERIC",
  "MONEY",
  "FLOAT",
  "REAL",
  "NVARCHAR",
  "VARCHAR",
  "NCHAR",
  "CHAR",
  "DATE",
  "TIME",
  "DATETIME2",
  "DATETIMEOFFSET",
  "UNIQUEIDENTIFIER",
  "VARBINARY",
  "XML",
];

const rules = SQL_LITERALS.sqlserver;
const quote = rules.quoteIdentifier;

const TYPES_WITHOUT_LENGTH = [
  "INT",
  "BIGINT",
  "SMALLINT",
  "TINYINT",
  "BIT",
  "MONEY",
  "SMALLMONEY",
  "FLOAT",
  "REAL",
  "DATE",
  "DATETIME",
  "SMALLDATETIME",
  "UNIQUEIDENTIFIER",
  "XML",
  "JSON",
];

const DEFAULT_KEYWORDS = [
  "NULL",
  "CURRENT_TIMESTAMP",
  "GETDATE()",
  "GETUTCDATE()",
  "SYSDATETIME()",
  "SYSUTCDATETIME()",
  "NEWID()",
  "NEWSEQUENTIALID()",
];
const NUMBER = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?$/;
const STRING = /^N?'(?:[^']|'')*'$/i;
const CALL = /^[A-Za-z_][A-Za-z0-9_.$]*\([^;]*\)$/;

export function sqlServerDefault(value: string | undefined): string | null {
  const raw = value?.trim();
  if (!raw) return null;
  const upper = raw.toUpperCase();
  if (DEFAULT_KEYWORDS.includes(upper)) return upper;
  if (NUMBER.test(raw) || STRING.test(raw) || CALL.test(raw)) return raw;
  return rules.stringLiteral(raw);
}

function typeSql(column: ColumnSpec): string {
  const length = column.length?.trim();
  const type = column.dataType.trim();
  return length && !TYPES_WITHOUT_LENGTH.includes(type.toUpperCase()) ? `${type}(${length})` : type;
}

function columnSql(column: ColumnSpec): string {
  const fallback = sqlServerDefault(column.defaultValue);
  return [
    quote(column.name.trim()),
    typeSql(column),
    column.autoIncrement ? "IDENTITY(1,1)" : "",
    column.nullable && !column.primaryKey ? "NULL" : "NOT NULL",
    !column.autoIncrement && fallback ? `DEFAULT ${fallback}` : "",
  ]
    .filter(Boolean)
    .join(" ");
}

function createTable(spec: CreateTableSpec): string {
  const tableRef = qualifiedTable(rules, spec.database, spec.table);
  const columns = spec.columns.filter((column) => column.name.trim());
  const lines = columns.map((column) => `  ${columnSql(column)}`);
  const keys = columns.filter((column) => column.primaryKey).map((column) => quote(column.name.trim()));
  if (keys.length > 0) lines.push(`  PRIMARY KEY (${keys.join(", ")})`);
  for (const column of columns.filter((c) => c.unique && !c.primaryKey)) {
    lines.push(`  UNIQUE (${quote(column.name.trim())})`);
  }
  return `CREATE TABLE ${tableRef} (\n${lines.join(",\n")}\n);`;
}

function addColumn({ database, table, column }: AddColumnSpec): string {
  const tableRef = qualifiedTable(rules, database, table);
  const key = column.primaryKey ? " PRIMARY KEY" : column.unique ? " UNIQUE" : "";
  return `ALTER TABLE ${tableRef} ADD ${columnSql(column)}${key};`;
}

function dropDefaultConstraintSql(tableRef: string, columnName: string): string {
  const objLit = rules.stringLiteral(tableRef);
  const colLit = rules.stringLiteral(columnName);
  const alterLit = rules.stringLiteral(`ALTER TABLE ${tableRef} DROP CONSTRAINT `);
  return (
    `DECLARE @df NVARCHAR(256);\n` +
    `SELECT @df = dc.name FROM sys.default_constraints dc\n` +
    `  JOIN sys.columns c ON c.object_id = dc.parent_object_id AND c.column_id = dc.parent_column_id\n` +
    `  WHERE dc.parent_object_id = OBJECT_ID(${objLit}) AND c.name = ${colLit};\n` +
    `IF @df IS NOT NULL EXEC(${alterLit} + QUOTENAME(@df));`
  );
}

function upsertColumnCommentSql(database: string, table: string, columnName: string, comment: string): string {
  const schema = database.trim() || "dbo";
  const schemaLit = rules.stringLiteral(schema);
  const tableLit = rules.stringLiteral(table);
  const colLit = rules.stringLiteral(columnName);
  const valLit = rules.stringLiteral(comment);
  return (
    `IF EXISTS (SELECT 1 FROM sys.extended_properties ep ` +
    `JOIN sys.columns c ON c.object_id = ep.major_id AND c.column_id = ep.minor_id ` +
    `WHERE ep.major_id = OBJECT_ID(${rules.stringLiteral(`[${schema}].[${table}]`)}) AND c.name = ${colLit} AND ep.name = N'MS_Description')\n` +
    `  EXEC sp_updateextendedproperty @name=N'MS_Description', @value=${valLit}, @level0type=N'SCHEMA', @level0name=${schemaLit}, @level1type=N'TABLE', @level1name=${tableLit}, @level2type=N'COLUMN', @level2name=${colLit};\n` +
    `ELSE\n` +
    `  EXEC sp_addextendedproperty @name=N'MS_Description', @value=${valLit}, @level0type=N'SCHEMA', @level0name=${schemaLit}, @level1type=N'TABLE', @level1name=${tableLit}, @level2type=N'COLUMN', @level2name=${colLit};`
  );
}

function columnChange({ database, table, column, definition }: ChangeColumnSpec): string[] {
  const tableRef = qualifiedTable(rules, database, table);
  const name = definition.name.trim() || column;
  const statements: string[] = [];
  if (name !== column) {
    const schemaPrefix = database ? `${database}.` : "";
    statements.push(
      `EXEC sp_rename ${rules.stringLiteral(`${schemaPrefix}${table}.${column}`)}, ${rules.stringLiteral(name)}, N'COLUMN';`,
    );
  }
  const fallback = sqlServerDefault(definition.defaultValue);
  statements.push(dropDefaultConstraintSql(tableRef, name));
  const nullable = definition.nullable && !definition.primaryKey ? "NULL" : "NOT NULL";
  statements.push(`ALTER TABLE ${tableRef} ALTER COLUMN ${quote(name)} ${typeSql(definition)} ${nullable};`);
  if (!definition.autoIncrement && fallback) {
    statements.push(`ALTER TABLE ${tableRef} ADD DEFAULT ${fallback} FOR ${quote(name)};`);
  }
  const comment = definition.comment?.trim();
  if (comment) {
    statements.push(upsertColumnCommentSql(database, table, name, comment));
  }
  return statements;
}

export const SQLSERVER_DDL: DdlBuilder = {
  engine: "sqlserver",
  dataTypes: SQLSERVER_DATA_TYPES,
  createTable,
  addColumn,
  describeColumnChange: (spec) => columnChange(spec).join("\n"),
  planColumnChange: async (spec) => columnChange(spec),
  applyColumnChange: async (spec, statements) => {
    for (const sql of statements) await dbService.executeConfirmedQuery(sql, spec.database);
  },
  previewsColumnChanges: true,
  changesAutoIncrement: false,
};
