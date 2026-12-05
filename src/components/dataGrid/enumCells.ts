import type { GridCell, TextCell } from "@glideapps/glide-data-grid";

/** A text cell of an enum column, carrying the column's allowed values. */
export type EnumTextCell = TextCell & { readonly enumValues: readonly string[] };

export function withEnumValues(cell: TextCell, values: readonly string[]): EnumTextCell {
  return { ...cell, enumValues: values };
}

export function enumValuesOf(cell: GridCell): readonly string[] | undefined {
  const values = (cell as Partial<EnumTextCell>).enumValues;
  return Array.isArray(values) && values.length > 0 ? values : undefined;
}
