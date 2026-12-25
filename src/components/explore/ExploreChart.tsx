import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Loader2 } from "lucide-react";
import { EChart } from "../charts/EChart";
import { usePreferenceStore } from "../../stores/preferenceStore";
import { formatDecimal } from "../../i18n/format";
import type { ExploreColumn, ExploreSelection } from "../../utils/exploreChart";
import { buildExplore } from "./exploreOptions";
import { formatCount } from "./profileFormat";

interface ExploreChartProps {
  /** Chart type buttons. */
  kinds: ReactNode;
  columns: ExploreColumn[];
  selection: ExploreSelection;
  onChange: (change: Partial<ExploreSelection>) => void;
  data: { columns: string[]; rows: unknown[][] } | null;
  isLoading?: boolean;
  error?: string | null;
  /** Which rows are drawn, in words. */
  scope?: string;
}

/** Histogram, scatter or violin of the chosen columns, ready without configuring anything. */
export function ExploreChart({
  kinds,
  columns,
  selection,
  onChange,
  data,
  isLoading = false,
  error,
  scope,
}: ExploreChartProps) {
  const { t } = useTranslation("explore");
  const theme = usePreferenceStore((s) => s.theme);
  const [hideOutliers, setHideOutliers] = useState(true);
  const result = useMemo(
    () => (data ? buildExplore({ selection, columns, data, hideOutliers, t }) : null),
    // The colors of the option come from the theme.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [data, selection, columns, hideOutliers, t, theme],
  );
  const measures = columns.filter((c) => c.kind !== "text");
  const isScatter = selection.kind === "scatter";
  const isText = columns.find((c) => c.name === selection.value)?.kind === "text";

  return (
    <div data-explore-chart className="h-full flex-1 flex flex-col min-h-0">
      <div className="px-3 py-1.5 flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[11px] text-fg-muted border-b border-line">
        {kinds}
        {isScatter ? (
          <>
            <ColumnSelect label={t("chart.x")} value={selection.x} columns={measures} onChange={(x) => onChange({ x })} />
            <ColumnSelect label={t("chart.y")} value={selection.y} columns={measures} onChange={(y) => onChange({ y })} />
          </>
        ) : (
          <ColumnSelect
            label={t("chart.value")}
            value={selection.value}
            columns={selection.kind === "violin" ? measures : columns}
            onChange={(value) => onChange({ value })}
          />
        )}
        {(isScatter || !isText) && (
          <ColumnSelect
            label={isScatter ? t("chart.colorBy") : t("chart.compareBy")}
            value={selection.group}
            columns={columns}
            none={t("chart.none")}
            onChange={(group) => onChange({ group })}
          />
        )}
        {(isScatter || !isText) && (
          <label className="flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              className="accent-accent"
              checked={hideOutliers}
              onChange={(e) => setHideOutliers(e.target.checked)}
            />
            {result?.hiddenOutliers
              ? t("chart.hidden", { count: result.hiddenOutliers })
              : t("chart.hideOutliers")}
          </label>
        )}
        <span className="ml-auto flex items-center gap-3">
          {result?.correlation != null && (
            <span className="text-fg">{t("chart.correlation", { value: formatDecimal(Math.round(result.correlation * 100) / 100 || 0, 2) })}</span>
          )}
          {result?.shownLabels && <span>{t("chart.hiddenLabels", { shown: result.shownLabels })}</span>}
          {isLoading && data && <Loader2 className="w-3.5 h-3.5 animate-spin" aria-label={t("chart.loading")} />}
          <span>{scope ?? (data ? t("chart.rowsUsed", { rows: formatCount(data.rows.length) }) : "")}</span>
        </span>
      </div>
      <div className="flex-1 min-h-0 p-3">
        {error ? (
          <Message role="alert">{t("chart.error")}: {error}</Message>
        ) : !result ? (
          <Message role="status">{t("chart.loading")}</Message>
        ) : result.option ? (
          <EChart option={result.option} />
        ) : (
          <Message>{t(`chart.${result.problem ?? "empty"}`)}</Message>
        )}
      </div>
    </div>
  );
}

function Message({ children, role }: { children: ReactNode; role?: string }) {
  return (
    <div role={role} className="h-full flex items-center justify-center p-6 text-center text-xs text-fg-muted">
      <span>{children}</span>
    </div>
  );
}

function ColumnSelect({
  label,
  value,
  columns,
  none,
  onChange,
}: {
  label: string;
  value: string;
  columns: ExploreColumn[];
  none?: string;
  onChange: (name: string) => void;
}) {
  const isListed = columns.some((c) => c.name === value);
  return (
    <label className="flex items-center gap-1.5">
      {label}
      <select
        value={isListed ? value : ""}
        onChange={(e) => onChange(e.target.value)}
        className="max-w-[11rem] bg-canvas border border-line text-fg rounded px-1.5 py-0.5 focus:outline-none"
      >
        {(none || !isListed) && <option value="">{none ?? "—"}</option>}
        {columns.map((c) => (
          <option key={c.name} value={c.name}>{c.name}</option>
        ))}
      </select>
    </label>
  );
}
