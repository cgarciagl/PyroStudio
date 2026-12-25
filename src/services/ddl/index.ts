import { useConnectionStore } from "../../stores/connectionStore";
import { connectionEngine, type DbEngine } from "../../types/database";
import { DUCKDB_DDL } from "./duckdbDdl";
import { FIREBIRD_DDL } from "./firebirdDdl";
import { MYSQL_DDL } from "./mysqlDdl";
import { ORACLE_DDL } from "./oracleDdl";
import { POSTGRES_DDL } from "./postgresDdl";
import { SQLITE_DDL } from "./sqliteDdl";
import { SQLSERVER_DDL } from "./sqlServerDdl";
import type { DdlBuilder } from "./types";

export type { AddColumnSpec, ChangeColumnSpec, ColumnSpec, CreateTableSpec, DdlBuilder } from "./types";
export * from "./columnPresets";

export const DDL_BUILDERS: Record<DbEngine, DdlBuilder> = {
  mysql: MYSQL_DDL,
  sqlite: SQLITE_DDL,
  postgres: POSTGRES_DDL,
  oracle: ORACLE_DDL,
  firebird: FIREBIRD_DDL,
  sqlserver: SQLSERVER_DDL,
  duckdb: DUCKDB_DDL,
};

/** DDL builder of the active session's engine. */
export function useDdlBuilder(): DdlBuilder {
  const engine = useConnectionStore((state) => connectionEngine(state.connectionStatus.config));
  return DDL_BUILDERS[engine];
}
