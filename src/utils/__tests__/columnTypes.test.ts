import { describe, expect, it } from "vitest";
import {
  exactNumber,
  isArrayColumnType,
  isBooleanColumnType,
  isIntegerColumnType,
  isJsonColumnType,
  isNumericColumnType,
} from "../columnTypes";

describe("column type classification", () => {
  it.each([
    "INT(11)", "bigint unsigned", "TINYINT(4)", "DECIMAL(10,2)", "double", "FLOAT",
    "INTEGER", "UNSIGNED BIG INT", "REAL",
    "INT4", "INT8", "FLOAT8", "NUMERIC", "integer", "smallint", "double precision", "numeric(12,2)", "real",
  ])("%s is numeric", (type) => {
    expect(isNumericColumnType(type)).toBe(true);
  });

  it.each([
    "INTERVAL", "interval", "POINT", "point", "INT4[]", "integer[]", "_int4", "int4range",
    "INT8RANGE", "hint_level", "timestamp with time zone", "inet", "uuid", "VARCHAR(20)", "", undefined,
  ])("%s is not numeric", (type) => {
    expect(isNumericColumnType(type)).toBe(false);
  });

  it("tells integers from fractional numbers", () => {
    expect(isIntegerColumnType("INT4")).toBe(true);
    expect(isIntegerColumnType("bigint")).toBe(true);
    expect(isIntegerColumnType("numeric(12,2)")).toBe(false);
    expect(isIntegerColumnType("double precision")).toBe(false);
  });

  it("recognizes booleans, json and arrays of every engine", () => {
    expect(isBooleanColumnType("TINYINT(1)")).toBe(true);
    expect(isBooleanColumnType("BOOL")).toBe(true);
    expect(isBooleanColumnType("boolean")).toBe(true);
    expect(isBooleanColumnType("TINYINT(4)")).toBe(false);
    expect(isJsonColumnType("jsonb")).toBe(true);
    expect(isJsonColumnType("JSON")).toBe(true);
    expect(isJsonColumnType("jsonb[]")).toBe(false);
    expect(isArrayColumnType("text[]")).toBe(true);
    expect(isArrayColumnType("TEXT")).toBe(false);
  });

  it("keeps big integers and long decimals out of JavaScript numbers", () => {
    expect(exactNumber("42")).toBe(42);
    expect(exactNumber("-1.5")).toBe(-1.5);
    expect(exactNumber("9007199254740991")).toBe(9007199254740991);
    expect(exactNumber("9007199254740993")).toBeNull();
    expect(exactNumber("123456789012345678901234567890.123456789")).toBeNull();
    expect(exactNumber("0.1234567890123456789")).toBeNull();
    expect(exactNumber("abc")).toBeNull();
  });
});
