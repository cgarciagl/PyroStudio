import { useTranslation } from "react-i18next";
import { gridMetricsFor, usePreferenceStore } from "../../stores/preferenceStore";

const ROWS = [
  ["1041", "Laura Herrera", "Puebla", "1280.00"],
  ["1042", "Marco Vidal", "Oaxaca", "94.50"],
  ["1043", "Ana Souza", "Recife", "310.75"],
];

/** A few sample rows with the grid's current text size and row height. */
export function GridPreview() {
  const { t } = useTranslation("settings");
  const fontSize = usePreferenceStore((s) => s.gridFontSize);
  const density = usePreferenceStore((s) => s.gridDensity);
  const { row, header } = gridMetricsFor(density, fontSize);
  const cell = "px-2.5 py-0 text-left border-r border-line last:border-r-0 whitespace-nowrap";
  return (
    <section data-grid-preview>
      <h4 className="text-xs font-medium text-fg-muted mb-1.5">{t("grid.preview")}</h4>
      <div className="rounded-lg border border-line overflow-hidden bg-canvas">
        <table className="w-full border-collapse" style={{ fontSize }}>
          <thead>
            <tr className="bg-elevated" style={{ height: header }}>
              {["id", t("grid.sample.customer"), t("grid.sample.city"), t("grid.sample.total")].map((name) => (
                <th key={name} className={`${cell} font-semibold`}>{name}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {ROWS.map((cells) => (
              <tr key={cells[0]} className="border-t border-line" style={{ height: row }}>
                {cells.map((value) => (
                  <td key={value} className={cell}>{value}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="mt-1.5 text-[11px] text-fg-muted">{t("grid.viewHint")}</p>
    </section>
  );
}
