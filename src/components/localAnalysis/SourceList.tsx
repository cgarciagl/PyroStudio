import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, FileText, Loader2, MoreHorizontal, RefreshCw, Table2, Terminal, Trash2, Type } from "lucide-react";
import type { AnalysisSource } from "../../types/localAnalysis";
import { uiLocale } from "../../i18n/format";
import { iconBtn, menuIcon, menuItem, menuPanel } from "../ui/styles";

const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

/** Files whose types DuckDB guesses, so reading them as text makes sense. */
const isDelimited = (path: string) => /\.(csv|tsv|txt)(\.gz)?$/i.test(path);

/** "Tienda · shop.orders · hoy 10:32": where the rows are from and how old they are. */
export function useOriginText() {
  const { t } = useTranslation("localAnalysis");
  return (source: AnalysisSource): string => {
    const { origin } = source;
    if (!origin) return t("source.createdHere");
    if (source.live) return t("source.live", { file: fileName(origin.file ?? "") });
    const when = new Intl.DateTimeFormat(uiLocale(), { dateStyle: "short", timeStyle: "short" }).format(origin.takenAt);
    const from =
      origin.kind === "file"
        ? fileName(origin.file ?? "")
        : [origin.connection, origin.kind === "table" ? origin.table : t("source.aQuery")].filter(Boolean).join(" · ");
    return t("source.copied", { from, when });
  };
}

interface SourceListProps {
  sources: AnalysisSource[];
  /** Source with an operation running. */
  busySource: string | null;
  disabled: boolean;
  onPreview: (source: AnalysisSource) => void;
  onInsert: (text: string) => void;
  onRefresh: (source: AnalysisSource) => void;
  onAsText: (source: AnalysisSource, asText: boolean) => void;
  onRemove: (source: AnalysisSource) => void;
}

/** Files and tables of the analysis, with their columns and where they came from. */
export function SourceList({ sources, busySource, disabled, onPreview, onInsert, onRefresh, onAsText, onRemove }: SourceListProps) {
  const { t } = useTranslation("localAnalysis");
  const originText = useOriginText();
  const [expanded, setExpanded] = useState<string[]>([]);
  const [menu, setMenu] = useState<string | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!menu) return;
    const onMouseDown = (event: MouseEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) setMenu(null);
    };
    const onKeyDown = (event: KeyboardEvent) => event.key === "Escape" && setMenu(null);
    window.addEventListener("mousedown", onMouseDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [menu]);

  const choose = (action: () => void) => () => {
    setMenu(null);
    action();
  };

  return (
    <ul className="flex flex-col" data-analysis-sources>
      {sources.map((source) => {
        const isExpanded = expanded.includes(source.name);
        const origin = source.origin;
        const Icon = origin?.kind === "file" ? FileText : Table2;
        const details = [
          originText(source),
          origin?.filter ? t("source.filter", { filter: origin.filter }) : "",
          origin?.query ?? "",
        ].filter(Boolean);
        return (
          <li key={source.name} data-analysis-source={source.name} className="relative group">
            <div className="flex items-start gap-1 px-2 py-1.5 hover:bg-hover">
              <button
                type="button"
                aria-expanded={isExpanded}
                aria-label={t("source.columns", { name: source.name })}
                onClick={() =>
                  setExpanded((names) =>
                    isExpanded ? names.filter((name) => name !== source.name) : [...names, source.name],
                  )
                }
                className="p-0.5 text-fg-muted hover:text-fg"
              >
                {isExpanded ? <ChevronDown className="w-3.5 h-3.5" /> : <ChevronRight className="w-3.5 h-3.5" />}
              </button>
              <button
                type="button"
                disabled={disabled}
                onClick={() => onPreview(source)}
                title={details.join("\n")}
                className="flex-1 min-w-0 text-left"
              >
                <span className="flex items-center gap-1.5 text-xs text-fg">
                  {busySource === source.name ? (
                    <Loader2 className="w-3.5 h-3.5 shrink-0 animate-spin text-accent" />
                  ) : (
                    <Icon className="w-3.5 h-3.5 shrink-0 text-fg-muted" />
                  )}
                  <span className="truncate font-mono">{source.name}</span>
                  {origin?.rows != null && (
                    <span className="ml-auto shrink-0 text-[11px] text-fg-subtle tabular-nums">
                      {origin.rows.toLocaleString(uiLocale())}
                    </span>
                  )}
                </span>
                <span className="block truncate text-[11px] text-fg-muted">{originText(source)}</span>
              </button>
              <button
                type="button"
                aria-label={t("source.actions", { name: source.name })}
                aria-haspopup="menu"
                aria-expanded={menu === source.name}
                disabled={disabled}
                onClick={() => setMenu(menu === source.name ? null : source.name)}
                className={iconBtn}
              >
                <MoreHorizontal className="w-3.5 h-3.5" />
              </button>
            </div>

            {menu === source.name && (
              <div ref={menuRef} role="menu" className={`${menuPanel} right-2 top-8`}>
                <button type="button" role="menuitem" className={menuItem} onClick={choose(() => onPreview(source))}>
                  <Terminal className={menuIcon} /> {t("source.preview")}
                </button>
                {origin && (
                  <button type="button" role="menuitem" className={menuItem} onClick={choose(() => onRefresh(source))}>
                    <RefreshCw className={menuIcon} /> {t("source.refresh")}
                  </button>
                )}
                {origin?.kind === "file" && isDelimited(origin.file ?? "") && (
                  <button
                    type="button"
                    role="menuitem"
                    className={menuItem}
                    title={t("source.asTextHint")}
                    onClick={choose(() => onAsText(source, !origin.asText))}
                  >
                    <Type className={menuIcon} /> {origin.asText ? t("source.detectTypes") : t("source.asText")}
                  </button>
                )}
                <button type="button" role="menuitem" className={menuItem} onClick={choose(() => onRemove(source))}>
                  <Trash2 className={menuIcon} /> {t("source.remove")}
                </button>
              </div>
            )}

            {isExpanded && (
              <ul className="pb-1.5 pl-8 pr-2">
                {source.columns.map((column) => (
                  <li key={column.name}>
                    <button
                      type="button"
                      title={t("source.insertColumn")}
                      onClick={() => onInsert(column.name)}
                      className="w-full flex items-baseline justify-between gap-2 py-0.5 text-[11px] font-mono text-left hover:text-accent-text"
                    >
                      <span className="truncate">{column.name}</span>
                      <span className="shrink-0 max-w-[45%] truncate text-fg-subtle">{column.data_type.toLowerCase()}</span>
                    </button>
                  </li>
                ))}
                {(origin?.zeroDates?.length ?? 0) > 0 && (
                  <li className="pt-1 text-[11px] text-fg-muted">
                    {t("source.zeroDates", { columns: origin?.zeroDates.join(", ") })}
                  </li>
                )}
              </ul>
            )}
          </li>
        );
      })}
    </ul>
  );
}
