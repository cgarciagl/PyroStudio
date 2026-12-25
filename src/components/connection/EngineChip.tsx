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

/** Two letters per engine: recognizable at a glance, without borrowing anyone's logo. */
const ENGINE_MARKS: Record<DbEngine, string> = {
  mysql: "My",
  postgres: "Pg",
  sqlserver: "Ms",
  oracle: "Or",
  firebird: "Fb",
  sqlite: "Sl",
  duckdb: "Dk",
};

/** Neutral tile that opens a connection card; the engine's full name goes next to it. */
export function EngineMark({ connection, className = "w-9 h-9 text-xs" }: { connection: { engine?: DbEngine }; className?: string }) {
  return (
    <span
      data-engine-mark
      aria-hidden
      className={`inline-flex items-center justify-center shrink-0 rounded-md border border-line bg-canvas font-semibold text-fg-muted transition-colors group-hover:text-fg group-focus-within:text-fg ${className}`}
    >
      {ENGINE_MARKS[connectionEngine(connection)]}
    </span>
  );
}
