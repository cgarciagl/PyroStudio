import React, { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { computeSqlDiff } from "../copilotHistory";

interface SqlDiffPreviewProps {
  currentSql: string;
  proposedSql: string;
}

export const SqlDiffPreview: React.FC<SqlDiffPreviewProps> = ({ currentSql, proposedSql }) => {
  const { t } = useTranslation("ai");
  const lines = useMemo(() => computeSqlDiff(currentSql, proposedSql), [currentSql, proposedSql]);

  const stats = useMemo(() => {
    let added = 0;
    let removed = 0;
    for (const l of lines) {
      if (l.kind === "added") added++;
      else if (l.kind === "removed") removed++;
    }
    return { added, removed };
  }, [lines]);

  return (
    <div className="rounded-lg border border-line bg-canvas overflow-hidden" data-copilot-sql-diff>
      <div className="px-2.5 py-1.5 border-b border-line bg-raised flex items-center justify-between text-[11px] text-fg-muted">
        <span>{t("copilot.diff.title")}</span>
        <span className="font-mono tabular-nums flex items-center gap-2">
          <span className="text-success">+{stats.added}</span>
          <span className="text-danger">-{stats.removed}</span>
        </span>
      </div>
      <pre className="p-2.5 font-mono text-[11px] leading-relaxed overflow-x-auto max-h-56 overflow-y-auto select-text">
        {lines.map((line, i) => (
          <div
            key={i}
            className={
              line.kind === "added"
                ? "text-success"
                : line.kind === "removed"
                  ? "text-danger"
                  : "text-fg-muted"
            }
          >
            <span className="inline-block w-4 select-none opacity-70">
              {line.kind === "added" ? "+" : line.kind === "removed" ? "-" : " "}
            </span>
            {line.text || " "}
          </div>
        ))}
      </pre>
    </div>
  );
};
