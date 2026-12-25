import type { DbEngine } from "../../types/database";
import { dbService } from "../tauriDb";

/** Their drivers take one statement per call, and column comments are statements of their own. */
const ONE_BY_ONE: ReadonlySet<DbEngine> = new Set(["firebird", "oracle"]);

/** Runs the DDL of a dialog the user confirmed, which may have several statements. */
export async function runConfirmedDdl(engine: DbEngine, sql: string, database: string): Promise<void> {
  if (!ONE_BY_ONE.has(engine)) {
    await dbService.executeConfirmedQuery(sql, database);
    return;
  }
  const confirmationToken = await dbService.confirmSqlExecution(sql);
  const result = await dbService.executeScript(sql, database, undefined, { confirmationToken });
  if (!result.success) throw new Error(result.error);
}
