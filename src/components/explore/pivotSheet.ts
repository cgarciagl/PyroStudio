import type { PivotLayout, PivotTable } from "../../utils/pivot";
import { shownValues } from "../../utils/pivot";
import { fieldLabel, keyLabel, measureLabel, type ExploreT } from "./pivotFormat";

export type SheetCell = string | number | null;

/** The table as it is on screen, for a spreadsheet: a column for each field of the rows. */
export function pivotSheet(table: PivotTable, layout: PivotLayout, t: ExploreT): { columns: string[]; rows: SheetCell[][] } {
  const values = shownValues(layout);
  const labels = layout.rows.length || 1;
  const names = table.columns.map(({ keys, value }) => {
    const parts = keys
      ? keys.map((key, i) => keyLabel(key, layout.columns[i].unit, t))
      : layout.columns.length
        ? [t("pivot.total")]
        : [];
    if (values.length > 1 || !parts.length) parts.push(measureLabel(values[value], t));
    return parts.join(" · ");
  });
  // Adding up decimals leaves noise in the last digits.
  const clean = (value: number | null) => (value === null ? null : Number(value.toPrecision(15)));
  const line = (keys: string[], cells: (number | null)[]): SheetCell[] => [
    ...Array.from({ length: labels }, (_, i) => keys[i] ?? null),
    ...cells.map(clean),
  ];
  return {
    columns: [...(layout.rows.length ? layout.rows.map((f) => fieldLabel(f, t)) : [""]), ...names],
    rows: [
      ...table.rows.map((row) => line(row.keys.map((key, i) => keyLabel(key, layout.rows[i].unit, t)), row.cells())),
      line([t("pivot.total")], table.total),
    ],
  };
}
