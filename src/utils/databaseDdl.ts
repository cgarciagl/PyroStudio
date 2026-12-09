import type { DbEngine } from "../types/database";

/**
 * Names accepted when creating a database (MariaDB) or schema (PostgreSQL,
 * whose schemas are PyroStudio's "database" level).
 */
export const DATABASE_NAME_PATTERN = /^[A-Za-z0-9_-]+$/;

const quote = (engine: DbEngine, name: string) =>
  engine === "postgres" || engine === "oracle"
    ? `"${name.replace(/"/g, '""')}"`
    : `\`${name.replace(/`/g, "``")}\``;

export function createDatabaseSql(
  engine: DbEngine,
  name: string,
  charset?: string,
  collation?: string,
  password?: string
): string {
  if (engine === "postgres") return `CREATE SCHEMA ${quote(engine, name)};`;
  if (engine === "oracle") {
    const pwd = (password ?? "").replace(/"/g, "");
    return `CREATE USER ${quote(engine, name)} IDENTIFIED BY "${pwd}"`;
  }
  const options = charset && collation ? ` CHARACTER SET ${charset} COLLATE ${collation}` : "";
  return `CREATE DATABASE ${quote(engine, name)}${options};`;
}

/** Drops the database with everything in it; on PostgreSQL, the schema with CASCADE; on Oracle, the user with CASCADE. */
export function dropDatabaseSql(engine: DbEngine, name: string): string {
  if (engine === "postgres") return `DROP SCHEMA ${quote(engine, name)} CASCADE;`;
  if (engine === "oracle") return `DROP USER ${quote(engine, name)} CASCADE`;
  return `DROP DATABASE ${quote(engine, name)};`;
}
