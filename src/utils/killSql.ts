import type { DbEngine, KillThreadMode } from "../types/database";

/**
 * Statement that stops a server session or its running query. It must match
 * the backend's `build_kill_sql`, because the confirmation token is bound to it.
 */
export function killThreadSql(engine: DbEngine | null, threadId: number, mode: KillThreadMode): string {
  if (engine === "postgres") {
    return mode === "query" ? `SELECT pg_cancel_backend(${threadId})` : `SELECT pg_terminate_backend(${threadId})`;
  }
  if (engine === "oracle") {
    // The serial# is read from V$SESSION when the command runs.
    return mode === "query"
      ? `ALTER SYSTEM CANCEL SQL '${threadId},serial#'`
      : `ALTER SYSTEM KILL SESSION '${threadId},serial#' IMMEDIATE`;
  }
  if (engine === "firebird") {
    return mode === "query"
      ? `DELETE FROM MON$STATEMENTS WHERE MON$ATTACHMENT_ID = ${threadId} AND MON$STATE = 1`
      : `DELETE FROM MON$ATTACHMENTS WHERE MON$ATTACHMENT_ID = ${threadId}`;
  }
  return mode === "query" ? `KILL QUERY ${threadId}` : `KILL ${threadId}`;
}
