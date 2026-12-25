import { dbService } from "../tauriDb";
import { SQL_LITERALS, qualifiedTable } from "../sqlLiterals";
import type { DesignColumn, DesignedSchema, DesignTable } from "../../types/database";
import { postgresDefault, postgresDefaultModel } from "./postgresDdl";
import type { AddColumnSpec, ColumnSpec, CreateTableSpec, DdlBuilder } from "./types";
import i18n from "../../i18n";

export const DUCKDB_DATA_TYPES = [
  "BIGINT",
  "INTEGER",
  "SMALLINT",
  "TINYINT",
  "HUGEINT",
  "DECIMAL",
  "DOUBLE",
  "FLOAT",
  "BOOLEAN",
  "VARCHAR",
  "DATE",
  "TIME",
  "TIMESTAMP",
  "TIMESTAMPTZ",
  "INTERVAL",
  "UUID",
  "JSON",
  "BLOB",
  "VARCHAR[]",
  "INTEGER[]",
];

const rules = SQL_LITERALS.duckdb;
const quote = rules.quoteIdentifier;

/** Catalog type for the column dialog: only DECIMAL has a size, and lists, structs and enums stay whole. */
export function parseDuckDbType(columnType: string): { base: string; length: string } {
  const type = columnType.trim();
  const decimal = /^DECIMAL\(([^)]*)\)$/i.exec(type);
  if (decimal) return { base: "DECIMAL", length: decimal[1].trim() };
  return { base: /^TIMESTAMP WITH TIME ZONE$/i.test(type) ? "TIMESTAMPTZ" : type, length: "" };
}

/** DuckDB keeps the size of a DECIMAL and ignores the length of a text. */
function typeSql(column: ColumnSpec): string {
  const type = column.dataType.trim();
  const length = column.length?.trim();
  return length && /^(DECIMAL|NUMERIC)$/i.test(type) ? `${type}(${length})` : type;
}

/** Sequence of an auto-numbered column, with the name the backend gives it. */
function sequenceOf(database: string, table: string, column: string): string {
  return qualifiedTable(rules, database || "main", `${table}_${column}_seq`);
}

function columnSql(database: string, table: string, column: ColumnSpec): string {
  const name = column.name.trim();
  const fallback = column.autoIncrement
    ? `nextval(${rules.stringLiteral(sequenceOf(database, table, name))})`
    : postgresDefault(column.defaultValue);
  return [
    quote(name),
    typeSql(column),
    fallback ? `DEFAULT ${fallback}` : "",
    column.nullable && !column.primaryKey ? "" : "NOT NULL",
  ]
    .filter(Boolean)
    .join(" ");
}

function createSequence(database: string, table: string, column: ColumnSpec): string {
  return column.autoIncrement
    ? `CREATE SEQUENCE IF NOT EXISTS ${sequenceOf(database, table, column.name.trim())};`
    : "";
}

function columnComment(table: string, column: ColumnSpec): string {
  return column.comment?.trim()
    ? `COMMENT ON COLUMN ${table}.${quote(column.name.trim())} IS ${rules.stringLiteral(column.comment)};`
    : "";
}

function createTable(spec: CreateTableSpec): string {
  const table = qualifiedTable(rules, spec.database, spec.table);
  const columns = spec.columns.filter((column) => column.name.trim());
  const lines = columns.map((column) => `  ${columnSql(spec.database, spec.table, column)}`);
  const keys = columns.filter((column) => column.primaryKey).map((column) => quote(column.name.trim()));
  if (keys.length > 0) lines.push(`  PRIMARY KEY (${keys.join(", ")})`);
  for (const column of columns.filter((c) => c.unique && !c.primaryKey)) {
    lines.push(`  UNIQUE (${quote(column.name.trim())})`);
  }
  return [
    ...columns.map((column) => createSequence(spec.database, spec.table, column)),
    `CREATE TABLE ${table} (\n${lines.join(",\n")}\n);`,
    spec.comment?.trim() ? `COMMENT ON TABLE ${table} IS ${rules.stringLiteral(spec.comment)};` : "",
    ...columns.map((column) => columnComment(table, column)),
  ]
    .filter(Boolean)
    .join("\n");
}

function addColumn({ database, table, column }: AddColumnSpec): string {
  const tableRef = qualifiedTable(rules, database, table);
  return [
    createSequence(database, table, column),
    `ALTER TABLE ${tableRef} ADD COLUMN ${columnSql(database, table, column)}${column.unique && !column.primaryKey ? " UNIQUE" : ""};`,
    column.primaryKey ? `ALTER TABLE ${tableRef} ADD PRIMARY KEY (${quote(column.name.trim())});` : "",
    columnComment(tableRef, column),
  ]
    .filter(Boolean)
    .join("\n");
}

/** A column of the dialogs as the designer model stores it. */
function designed(definition: ColumnSpec): DesignColumn {
  const fallback = postgresDefaultModel(definition.defaultValue);
  const isKey = !!definition.primaryKey;
  const isNumbered = !!definition.autoIncrement;
  return {
    name: definition.name.trim(),
    column_type: typeSql(definition),
    nullable: definition.nullable && !isKey && !isNumbered,
    primary_key: isKey,
    auto_increment: isNumbered,
    default_value: isNumbered ? null : fallback.value,
    default_is_expression: !isNumbered && fallback.isExpression,
    comment: definition.comment?.trim() ?? "",
  };
}

/**
 * Changes go through the schema designer engine: DuckDB refuses most of them while
 * the table has indexes or others reference it, and the designer sets those aside
 * and puts them back, or rebuilds the table.
 */
async function migrationOf(database: string, table: string, change: (table: DesignTable) => DesignTable) {
  const schema = await dbService.getDesignSchema(database);
  if (!schema.tables.some((t) => t.name === table)) {
    throw new Error(i18n.t("schema:ddl.tableNotFound", { table }));
  }
  const desired: DesignedSchema = {
    ...schema,
    tables: schema.tables.map((t) => (t.name === table ? change(t) : t)),
  };
  return { desired, migration: await dbService.generateSchemaMigration(database, desired) };
}

const changedColumn = (database: string, table: string, column: string, definition: ColumnSpec) =>
  migrationOf(database, table, (current) => {
    if (!current.columns.some((c) => c.name === column)) {
      throw new Error(i18n.t("schema:ddl.columnNotFound", { column }));
    }
    const next = designed({ ...definition, name: definition.name.trim() || column });
    return {
      ...current,
      columns: current.columns.map((c) =>
        c.name === column
          ? {
              ...c,
              ...next,
              original_name: column,
              primary_key: c.primary_key,
              nullable: next.nullable && !c.primary_key,
            }
          : c,
      ),
    };
  });

export const DUCKDB_DDL: DdlBuilder = {
  engine: "duckdb",
  dataTypes: DUCKDB_DATA_TYPES,
  createTable,
  addColumn,
  applyAddColumn: async ({ database, table, column }) => {
    const name = column.name.trim();
    const { desired, migration } = await migrationOf(database, table, (current) => ({
      ...current,
      columns: [...current.columns, designed(column)],
    }));
    await dbService.applySchemaMigration(database, desired, migration.up_sql);
    if (column.unique && !column.primaryKey) {
      await dbService.createIndex({
        database,
        table,
        index_name: `${table}_${name}_key`,
        index_type: "UNIQUE",
        columns: [name],
      });
    }
  },
  describeColumnChange: ({ database, table, column, definition }) => {
    const tableRef = qualifiedTable(rules, database, table);
    const newName = definition.name.trim() || column;
    const rename =
      newName !== column ? `ALTER TABLE ${tableRef} RENAME COLUMN ${quote(column)} TO ${quote(newName)};\n` : "";
    return `${rename}ALTER TABLE ${tableRef} ALTER COLUMN ${quote(newName)} TYPE ${typeSql(definition)};`;
  },
  planColumnChange: async ({ database, table, column, definition }) => {
    const { migration } = await changedColumn(database, table, column, definition);
    return migration.up.map((statement) => statement.sql);
  },
  applyColumnChange: async ({ database, table, column, definition }) => {
    const { desired, migration } = await changedColumn(database, table, column, definition);
    if (migration.has_changes) await dbService.applySchemaMigration(database, desired, migration.up_sql);
  },
  previewsColumnChanges: true,
  changesAutoIncrement: true,
};
