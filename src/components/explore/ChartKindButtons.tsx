import type { ElementType } from "react";
import { useTranslation } from "react-i18next";
import { BarChart3, ChartColumnIncreasing, ChartScatter, ChartSpline, Grid3x3, LineChart, PieChart } from "lucide-react";
import type { ExploreKind } from "../../utils/exploreChart";

export type ChartKind = "bar" | "line" | "pie" | ExploreKind;

/** Lucide has no violin: two mirrored density curves. */
function ViolinIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinejoin="round" className={className}>
      <path d="M12 2c0 4 6 5 6 10s-6 6-6 10c0-4-6-5-6-10s6-6 6-10z" />
    </svg>
  );
}

const ICONS: Record<ChartKind, ElementType> = {
  bar: BarChart3,
  line: LineChart,
  pie: PieChart,
  histogram: ChartColumnIncreasing,
  scatter: ChartScatter,
  violin: ViolinIcon,
  timeline: ChartSpline,
  correlation: Grid3x3,
};

interface ChartKindButtonsProps {
  kinds: ChartKind[];
  active: ChartKind;
  onChange: (kind: ChartKind) => void;
}

export function ChartKindButtons({ kinds, active, onChange }: ChartKindButtonsProps) {
  const { t } = useTranslation("explore");
  return (
    <div role="group" aria-label={t("chart.kind")} className="flex flex-wrap items-center gap-0.5">
      {kinds.map((kind) => {
        const Icon = ICONS[kind];
        return (
          <button
            key={kind}
            type="button"
            aria-pressed={active === kind}
            onClick={() => onChange(kind)}
            className={`inline-flex items-center gap-1.5 px-2 py-1 rounded-md transition-colors ${
              active === kind ? "bg-hover text-fg" : "text-fg-muted hover:text-fg hover:bg-hover"
            }`}
          >
            <Icon className="w-3.5 h-3.5" />
            {t(`chart.${kind}`)}
          </button>
        );
      })}
    </div>
  );
}
