import { describe, expect, it } from "vitest";
import { GridCellKind, type TextCell } from "@glideapps/glide-data-grid";
import { enumValuesOf, withEnumValues } from "../enumCells";
import { provideEnumEditor } from "../EnumCellEditor";

const text: TextCell = { kind: GridCellKind.Text, data: "ok", displayData: "ok", allowOverlay: true };

describe("enum cells", () => {
  it("carry their values and get the list editor", () => {
    const cell = withEnumValues(text, ["sad", "ok"]);
    expect(enumValuesOf(cell)).toEqual(["sad", "ok"]);
    expect(provideEnumEditor(cell)).toBeDefined();
  });

  it("leave other cells with their usual editor", () => {
    expect(enumValuesOf(text)).toBeUndefined();
    expect(provideEnumEditor(text)).toBeUndefined();
    expect(provideEnumEditor(withEnumValues(text, []))).toBeUndefined();
  });
});
