import type { DbEngine } from "../types/database";

/**
 * Names accepted when creating a database (MariaDB) or schema (PostgreSQL,
 * whose schemas are PyroStudio's "database" level).
 */
export const DATABASE_NAME_PATTERN = /^[A-Za-z0-9_-]+$/;

const quote = (engine: DbEngine, name: string) =>
  engine === "postgres" ? `"${name.replace(/"/g, '""')}"` : `\`${name.replace(/`/g, "``")}\``;

export function createDatabaseSql(
  engine: DbEngine,
  name: string,
  charset?: string,
  collation?: string
): string {
  if (engine === "postgres") return `CREATE SCHEMA ${quote(engine, name)};`;
  const options = charset && collation ? ` CHARACTER SET ${charset} COLLATE ${collation}` : "";
  return `CREATE DATABASE ${quote(engine, name)}${options};`;
}

/** Drops the database with everything in it; on PostgreSQL, the schema with CASCADE. */
export function dropDatabaseSql(engine: DbEngine, name: string): string {
  if (engine === "postgres") return `DROP SCHEMA ${quote(engine, name)} CASCADE;`;
  return `DROP DATABASE ${quote(engine, name)};`;
}
