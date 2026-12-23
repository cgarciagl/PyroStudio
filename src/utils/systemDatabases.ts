import type { DbEngine } from "../types/database";

const SYSTEM_DATABASES: Partial<Record<DbEngine, ReadonlySet<string>>> = {
  mysql: new Set(["information_schema", "mysql", "performance_schema", "sys"]),
  postgres: new Set(["information_schema", "pg_catalog", "pg_toast"]),
  sqlserver: new Set(["information_schema", "sys", "guest"]),
};

/** Databases (or schemas) that belong to the server itself, not to the user. */
export function isSystemDatabase(name: string, engine: DbEngine | null | undefined): boolean {
  return SYSTEM_DATABASES[engine ?? "mysql"]?.has(name.toLowerCase()) ?? false;
}

/** Keeps the order but moves the server's own databases to a list of their own. */
export function splitSystemDatabases<T extends { name: string }>(databases: readonly T[], engine: DbEngine | null | undefined) {
  const user: T[] = [];
  const system: T[] = [];
  for (const db of databases) (isSystemDatabase(db.name, engine) ? system : user).push(db);
  return { user, system };
}
