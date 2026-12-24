import React from "react";
import { useTranslation } from "react-i18next";
import { useConnectionStore } from "../../stores/connectionStore";
import type { ConnectionConfig, ConnectionInfo } from "../../types/database";

interface DatabaseScopeBarProps {
  /** Base de datos sobre la que opera la herramienta. */
  database: string;
  /** Nombre de la herramienta (p. ej. «Asesor de índices»). */
  tool: string;
  /** Acciones alineadas a la derecha. */
  children?: React.ReactNode;
  /** Atributos data-* adicionales para el CSS de cada vista. */
  [dataAttr: `data-${string}`]: string | boolean | undefined;
}

function describeConnection(config: ConnectionConfig | ConnectionInfo | undefined, noConnectionLabel: string) {
  if (!config) return { label: noConnectionLabel, environment: undefined };
  const c = config as ConnectionConfig & ConnectionInfo;
  const name = c.savedConnectionName || c.saved_connection_name;
  const user = c.user || c.username;
  const endpoint = c.file_path || `${user ? `${user}@` : ""}${c.host}:${c.port}`;
  return { label: name ? `${name} · ${endpoint}` : endpoint, environment: c.environment };
}

/**
 * Header of a diagnostic tool: its name and the database it works on, in one
 * line. The connection is already in the explorer and the status bar, so it is
 * only a tooltip here; a production environment is always spelled out.
 */
export const DatabaseScopeBar: React.FC<DatabaseScopeBarProps> = ({ database, tool, children, ...dataAttrs }) => {
  const { t } = useTranslation("modals");
  const { connectionStatus } = useConnectionStore();
  const { label, environment } = describeConnection(
    connectionStatus.connection_info || connectionStatus.config,
    t("scopeBar.noConnection"),
  );
  const isProd = environment === "production";

  return (
    <div
      {...dataAttrs}
      data-database-scope
      data-environment={environment || "none"}
      className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 min-h-8 shrink-0"
    >
      <div className="flex items-baseline gap-2 min-w-0" title={label}>
        <h2 className="text-sm font-semibold text-fg whitespace-nowrap">{tool}</h2>
        <span className="text-xs text-fg-muted font-mono truncate">{database}</span>
        {isProd && (
          <span className="flex items-center gap-1 text-[11px] font-medium text-danger">
            <span className="w-1.5 h-1.5 rounded-full bg-danger" />
            {environment}
          </span>
        )}
      </div>
      {children && (
        <div className="flex flex-wrap items-center justify-end gap-2 [&_button]:whitespace-nowrap">{children}</div>
      )}
    </div>
  );
};
