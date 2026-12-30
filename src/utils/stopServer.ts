import { dbService } from "../services/tauriDb";

/** Stops a query on the server too. It may be about to start: insists for a moment. */
export async function stopServer(operationId: string, isRunning: () => boolean) {
  for (let i = 0; i < 10 && isRunning(); i++) {
    // An engine may not allow it (Oracle asks for a privilege): the query just ends.
    const isStopped = await dbService.cancelQuery(operationId).catch(() => true);
    if (isStopped) return;
    await new Promise((resolve) => setTimeout(resolve, 300));
  }
}
