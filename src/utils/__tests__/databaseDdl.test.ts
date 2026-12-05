import { describe, expect, it } from "vitest";
import { createDatabaseSql, dropDatabaseSql, DATABASE_NAME_PATTERN } from "../databaseDdl";

describe("databaseDdl", () => {
  it("creates a MariaDB database with its collation and a PostgreSQL schema", () => {
    expect(createDatabaseSql("mysql", "shop", "utf8mb4", "utf8mb4_unicode_ci")).toBe(
      "CREATE DATABASE `shop` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;"
    );
    expect(createDatabaseSql("postgres", "Shop-1")).toBe('CREATE SCHEMA "Shop-1";');
  });

  it("drops a database, or a PostgreSQL schema with its objects", () => {
    expect(dropDatabaseSql("mysql", "shop")).toBe("DROP DATABASE `shop`;");
    expect(dropDatabaseSql("postgres", 'a"b')).toBe('DROP SCHEMA "a""b" CASCADE;');
  });

  it("rejects names with quotes or spaces", () => {
    expect(DATABASE_NAME_PATTERN.test("app_db-2")).toBe(true);
    expect(DATABASE_NAME_PATTERN.test('x"; DROP')).toBe(false);
  });
});
