import { SQL_LITERALS } from "../services/sqlLiterals";
import type { DbEngine } from "../types/database";

const literal = (value: string) => `'${value.replace(/'/g, "''")}'`;

/** Statement that takes the next value of a sequence (it advances it). */
export function sequenceNextValueSql(engine: DbEngine | null, database: string, sequence: string): string {
  const { quoteIdentifier: q } = SQL_LITERALS[engine ?? "mysql"];
  const qualified = `${q(database)}.${q(sequence)}`;
  switch (engine) {
    case "postgres":
    case "duckdb":
      // nextval takes the quoted name inside a string literal.
      return `SELECT nextval(${literal(qualified)}) AS next_val;`;
    case "oracle":
      return `SELECT ${qualified}.NEXTVAL AS next_val FROM DUAL;`;
    case "firebird":
      return `SELECT NEXT VALUE FOR ${q(sequence)} AS NEXT_VAL FROM RDB$DATABASE;`;
    default:
      return `SELECT NEXT VALUE FOR ${qualified} AS next_val;`;
  }
}

/** Statement opened when a sequence is clicked: shows its state without advancing it where the engine allows. */
export function sequenceStateSql(engine: DbEngine | null, database: string, sequence: string): string {
  const { quoteIdentifier: q } = SQL_LITERALS[engine ?? "mysql"];
  switch (engine) {
    case "postgres":
      return `SELECT * FROM ${q(database)}.${q(sequence)};`;
    case "duckdb":
      return `SELECT * FROM duckdb_sequences() WHERE schema_name = ${literal(database)} AND sequence_name = ${literal(sequence)};`;
    case "oracle":
      return `SELECT * FROM all_sequences WHERE sequence_owner = ${literal(database)} AND sequence_name = ${literal(sequence)};`;
    case "sqlserver":
      return `SELECT * FROM sys.sequences WHERE schema_id = SCHEMA_ID(${literal(database)}) AND name = ${literal(sequence)};`;
    case "firebird":
      return `SELECT GEN_ID(${q(sequence)}, 0) AS CURRENT_VAL FROM RDB$DATABASE;`;
    default:
      return `SELECT * FROM ${q(database)}.${q(sequence)};`;
  }
}
