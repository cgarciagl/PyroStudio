import { MySQL, PLSQL, PostgreSQL, SQLite, type SQLDialect } from "@codemirror/lang-sql";
import { useConnectionStore } from "../stores/connectionStore";
import { connectionEngine, type DbEngine } from "../types/database";
import type { SqlFormatLanguage } from "./sqlFormat";
import { SQL_LITERALS, type SqlLiteralRules } from "./sqlLiterals";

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
};

/** Dialect of the active session, for code outside React components. */
export function activeSqlDialect(): EngineSqlDialect {
  return SQL_DIALECTS[connectionEngine(useConnectionStore.getState().connectionStatus.config)];
}

/** Dialect of the active session; re-renders when the session changes. */
export function useSqlDialect(): EngineSqlDialect {
  const engine = useConnectionStore((state) => connectionEngine(state.connectionStatus.config));
  return SQL_DIALECTS[engine];
}
