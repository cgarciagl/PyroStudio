import { useTranslation } from "react-i18next";
import { groupDbTools, type DbTool } from "../dbTools";
import { sectionLabel } from "../ui/styles";

/** Every tool of the active database, grouped by purpose. */
export function ToolsPanel({ tools, database }: { tools: DbTool[]; database: string }) {
  const { t } = useTranslation("shell");
  return (
    <div className="space-y-3" data-explorer-tools>
      {groupDbTools(tools).map((group) => (
        <section key={group[0].group}>
          <h3 className={`${sectionLabel} px-2 pb-1`}>{t(`dbTools.groups.${group[0].group}`)}</h3>
          {group.map((tool) => (
            <button
              key={tool.id}
              type="button"
              data-tool={tool.id}
              onClick={() => tool.run(database)}
              title={tool.hint}
              className="w-full flex items-center gap-2 px-2 py-1.5 rounded text-xs text-left text-fg-muted hover:text-fg hover:bg-hover focus:outline-none focus-visible:bg-hover focus-visible:text-fg"
            >
              <tool.icon className="w-3.5 h-3.5 shrink-0" />
              <span className="truncate">{tool.label}</span>
            </button>
          ))}
        </section>
      ))}
    </div>
  );
}
