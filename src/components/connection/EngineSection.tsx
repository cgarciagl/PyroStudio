import { useTranslation } from "react-i18next";
import { ENGINE_OPTIONS, sectionTitle } from "./formConstants";
import type { ConnectionForm } from "./useConnectionForm";

/** Motor de base de datos. */
export function EngineSection({ engine, selectEngine }: Pick<ConnectionForm, "engine" | "selectEngine">) {
  const { t } = useTranslation("connection");

  return (
    <>
    <section className="space-y-2.5">
      <div className={sectionTitle}>{t("engine.title")}</div>
      <div className="grid grid-cols-2 sm:grid-cols-4 gap-1 p-0.5 rounded-lg bg-canvas border border-line">
        {ENGINE_OPTIONS.map(({ id, label, Icon }) => (
          <button
            key={id}
            type="button"
            onClick={() => selectEngine(id)}
            aria-pressed={engine === id}
            className={`flex items-center justify-center gap-1.5 py-1.5 rounded-md text-xs transition-colors ${
              engine === id
                ? "bg-surface text-fg font-medium shadow-sm border border-line"
                : "text-fg-muted hover:text-fg border border-transparent"
            }`}
          >
            <Icon className="w-3.5 h-3.5" />
            {label}
          </button>
        ))}
      </div>
    </section>
    </>
  );
}
