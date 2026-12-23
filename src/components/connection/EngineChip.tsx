import { connectionEngine, type DbEngine } from "../../types/database";
import { ENGINE_OPTIONS } from "./formConstants";

export const engineLabel = (engine: DbEngine): string =>
  ENGINE_OPTIONS.find((option) => option.id === engine)?.label ?? engine;

/** Outlined, uncolored chip with the engine of a connection. */
export function EngineChip({ connection }: { connection: { engine?: DbEngine } }) {
  return (
    <span
      data-engine-chip
      className="inline-flex items-center shrink-0 px-1.5 py-0.5 rounded border border-line-strong text-[11px] text-fg-muted leading-none whitespace-nowrap"
    >
      {engineLabel(connectionEngine(connection))}
    </span>
  );
}
