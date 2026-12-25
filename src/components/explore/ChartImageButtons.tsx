import { useEffect, useState, type MutableRefObject } from "react";
import { useTranslation } from "react-i18next";
import { Check, Copy, Download } from "lucide-react";
import type { ECharts } from "echarts/core";
import { dbService } from "../../services/tauriDb";
import { useUIStore } from "../../stores/uiStore";
import { errorText } from "../../utils/errors";
import { chartPng } from "../charts/EChart";
import { iconBtn } from "../ui/styles";

interface ChartImageButtonsProps {
  chartRef: MutableRefObject<ECharts | null>;
  /** Suggested file name, without extension. */
  name: string;
}

/** Copies the chart as an image, or saves it as PNG, at double resolution. */
export function ChartImageButtons({ chartRef, name }: ChartImageButtonsProps) {
  const { t } = useTranslation("explore");
  const [done, setDone] = useState<{ text: string; copied: boolean } | null>(null);

  useEffect(() => {
    if (!done) return;
    const timer = setTimeout(() => setDone(null), 4000);
    return () => clearTimeout(timer);
  }, [done]);

  const run = async (action: (png: string) => Promise<typeof done>) => {
    if (!chartRef.current) return;
    try {
      const url = chartPng(chartRef.current);
      setDone(await action(url.slice(url.indexOf(",") + 1)));
    } catch (err) {
      useUIStore.getState().showAlert({
        title: t("chart.imageError"),
        message: errorText(err),
        variant: "warning",
        icon: "alert",
      });
    }
  };
  const copy = async (png: string) => {
    await dbService.copyChartImage(png);
    return { text: t("chart.copied"), copied: true };
  };
  const save = async (png: string) => {
    const path = await dbService.saveChartImage(png, name.trim());
    return path ? { text: t("chart.saved", { path }), copied: false } : null;
  };

  return (
    <span data-chart-image className="inline-flex items-center gap-0.5">
      <span role="status" className="max-w-[16rem] truncate text-fg" title={done?.text}>{done?.text}</span>
      <button
        type="button"
        className={iconBtn}
        title={t("chart.copyImage")}
        aria-label={t("chart.copyImage")}
        onClick={() => void run(copy)}
      >
        {done?.copied ? <Check className="w-3.5 h-3.5 text-success" /> : <Copy className="w-3.5 h-3.5" />}
      </button>
      <button
        type="button"
        className={iconBtn}
        title={t("chart.saveImage")}
        aria-label={t("chart.saveImage")}
        onClick={() => void run(save)}
      >
        <Download className="w-3.5 h-3.5" />
      </button>
    </span>
  );
}
