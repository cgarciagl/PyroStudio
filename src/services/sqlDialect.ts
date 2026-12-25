import { MSSQL, MySQL, PLSQL, PostgreSQL, SQLDialect, SQLite, StandardSQL } from "@codemirror/lang-sql";
import { useConnectionStore } from "../stores/connectionStore";
import { connectionEngine, type DbEngine } from "../types/database";
import type { SqlFormatLanguage } from "./sqlFormat";
import { SQL_LITERALS, type SqlLiteralRules } from "./sqlLiterals";

const FirebirdSQL: SQLDialect = SQLDialect.define({
  ...StandardSQL.spec,
  keywords: `${StandardSQL.spec.keywords ?? ""} first skip rows fetch next offset only returning suspend execute block recreate generator gen_id computed sub_type octets int128 decfloat matching term position segment domain exception package body active inactive ascending descending starting containing similar rdb$database rdb$db_key rdb$get_context current_connection current_transaction`,
  doubleDollarQuotedStrings: false,
  charSetCasts: true,
});

const DuckDbSQL: SQLDialect = SQLDialect.define({
  ...PostgreSQL.spec,
  keywords: `${PostgreSQL.spec.keywords ?? ""} summarize pivot unpivot qualify asof semi anti positional exclude attach detach use pragma macro install sample struct map describe checkpoint export import copy`,
  types: `${PostgreSQL.spec.types ?? ""} hugeint uhugeint ubigint uinteger usmallint utinyint tinyint blob double struct map union`,
  builtin: `${PostgreSQL.spec.builtin ?? ""} read_csv read_parquet read_json read_text glob list_aggregate list_transform list_filter strftime strptime date_trunc regexp_extract string_agg arg_max arg_min median quantile_cont approx_count_distinct`,
});

/** SQL syntax details of each engine, kept in one place for the editor. */
export interface EngineSqlDialect extends SqlLiteralRules {
  engine: DbEngine;
  /** CodeMirror grammar for highlighting and autocompletion. */
  codeMirror: SQLDialect;
  formatterLanguage: SqlFormatLanguage;
  /** Query offered by a new editor tab. */
  starterQuery: string;
  /** Query describing the session (version, current database). */
  sessionInfoQuery: string;
}

export const SQL_DIALECTS: Record<DbEngine, EngineSqlDialect> = {
  mysql: {
    ...SQL_LITERALS.mysql,
    engine: "mysql",
    codeMirror: MySQL,
    formatterLanguage: "mariadb",
    starterQuery: "SELECT * FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() LIMIT 100;",
    sessionInfoQuery: "SELECT VERSION(), DATABASE(), USER();",
  },
  sqlite: {
    ...SQL_LITERALS.sqlite,
    engine: "sqlite",
    codeMirror: SQLite,
    formatterLanguage: "sqlite",
    starterQuery: "SELECT type, name, tbl_name FROM sqlite_master ORDER BY type, name;",
    sessionInfoQuery: "SELECT sqlite_version() AS version;",
  },
  postgres: {
    ...SQL_LITERALS.postgres,
    engine: "postgres",
    codeMirror: PostgreSQL,
    formatterLanguage: "postgresql",
    starterQuery:
      "SELECT table_name, table_type FROM information_schema.tables WHERE table_schema = current_schema() ORDER BY table_name LIMIT 100;",
    sessionInfoQuery: "SELECT version(), current_database(), current_schema(), current_user;",
  },
  oracle: {
    ...SQL_LITERALS.oracle,
    engine: "oracle",
    codeMirror: PLSQL,
    formatterLanguage: "plsql",
    starterQuery:
      "SELECT table_name, num_rows FROM all_tables WHERE owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') ORDER BY table_name FETCH FIRST 100 ROWS ONLY;",
    sessionInfoQuery:
      "SELECT banner_full, SYS_CONTEXT('USERENV', 'SERVICE_NAME'), SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA'), USER FROM v$version;",
  },
  firebird: {
    ...SQL_LITERALS.firebird,
    engine: "firebird",
    codeMirror: FirebirdSQL,
    formatterLanguage: "sql",
    starterQuery:
      "SELECT TRIM(RDB$RELATION_NAME) AS TABLE_NAME, CASE WHEN RDB$VIEW_BLR IS NOT NULL THEN 'VIEW' ELSE 'TABLE' END AS OBJECT_TYPE FROM RDB$RELATIONS WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 ORDER BY RDB$RELATION_NAME FETCH FIRST 100 ROWS ONLY;",
    sessionInfoQuery:
      "SELECT rdb$get_context('SYSTEM','ENGINE_VERSION') AS VERSION, CURRENT_USER, (SELECT TRIM(MON$DATABASE_NAME) FROM MON$DATABASE) AS DB_NAME FROM RDB$DATABASE;",
  },
  sqlserver: {
    ...SQL_LITERALS.sqlserver,
    engine: "sqlserver",
    codeMirror: MSSQL,
    formatterLanguage: "transactsql",
    starterQuery:
      "SELECT TOP (100) s.name AS schema_name, t.name AS table_name FROM sys.tables t JOIN sys.schemas s ON s.schema_id = t.schema_id ORDER BY s.name, t.name;",
    sessionInfoQuery:
      "SELECT @@VERSION AS version, DB_NAME() AS current_db, SCHEMA_NAME() AS current_schema, SUSER_SNAME() AS current_user_name;",
  },
  duckdb: {
    ...SQL_LITERALS.duckdb,
    engine: "duckdb",
    codeMirror: DuckDbSQL,
    formatterLanguage: "duckdb",
    starterQuery:
      "SELECT table_schema, table_name, table_type FROM information_schema.tables ORDER BY ALL LIMIT 100;",
    sessionInfoQuery: "SELECT version(), current_database(), current_schema();",
  },
};

/** First rows of a table: Oracle and Firebird use FETCH FIRST, SQL Server uses TOP (n). */
export function previewSelectSql(dialect: EngineSqlDialect, tableRef: string, rows = 100): string {
  if (dialect.engine === "sqlserver") {
    return `SELECT TOP (${rows}) * FROM ${tableRef};`;
  }
  return dialect.engine === "oracle" || dialect.engine === "firebird"
    ? `SELECT * FROM ${tableRef} FETCH FIRST ${rows} ROWS ONLY;`
    : `SELECT * FROM ${tableRef} LIMIT ${rows};`;
}

/** Sample statement offered by the slow query analyzer for a database. */
export function sampleAnalyzeSql(engine: DbEngine, database: string): string {
  const db = (database || "test").replace(/'/g, "''");
  switch (engine) {
    case "oracle":
      return `SELECT * FROM all_tables WHERE owner = '${db}' ORDER BY num_rows DESC NULLS LAST FETCH FIRST 50 ROWS ONLY;`;
    case "firebird":
      return "SELECT TRIM(RDB$RELATION_NAME) AS TABLE_NAME FROM RDB$RELATIONS WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 ORDER BY RDB$RELATION_NAME FETCH FIRST 50 ROWS ONLY;";
    case "sqlserver":
      return `SELECT TOP (50) o.name AS table_name FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id WHERE s.name = N'${db}' AND o.type = 'U' ORDER BY o.name;`;
    case "postgres":
    case "duckdb":
      return `SELECT * FROM information_schema.tables WHERE table_schema = '${db}' ORDER BY table_name LIMIT 50;`;
    case "sqlite":
      return "SELECT * FROM sqlite_master WHERE type = 'table' ORDER BY name LIMIT 50;";
    default:
      return `SELECT * FROM information_schema.TABLES WHERE TABLE_SCHEMA = '${db}' ORDER BY DATA_LENGTH DESC LIMIT 50;`;
  }
}

/** Dialect of the active session, for code outside React components. */
export function activeSqlDialect(): EngineSqlDialect {
  return SQL_DIALECTS[connectionEngine(useConnectionStore.getState().connectionStatus.config)];
}

/** Dialect of the active session; re-renders when the session changes. */
export function useSqlDialect(): EngineSqlDialect {
  const engine = useConnectionStore((state) => connectionEngine(state.connectionStatus.config));
  return SQL_DIALECTS[engine];
}
