import { describe, expect, it } from "vitest";
import { killThreadSql } from "../killSql";

describe("killThreadSql", () => {
  it("names the serial# for Oracle, like build_kill_sql", () => {
    expect(killThreadSql("oracle", 42, "query")).toBe("ALTER SYSTEM CANCEL SQL '42,serial#'");
    expect(killThreadSql("oracle", 42, "connection")).toBe("ALTER SYSTEM KILL SESSION '42,serial#' IMMEDIATE");
  });

  it("keeps the other engines", () => {
    expect(killThreadSql("mysql", 7, "query")).toBe("KILL QUERY 7");
    expect(killThreadSql("postgres", 7, "connection")).toBe("SELECT pg_terminate_backend(7)");
  });
});
