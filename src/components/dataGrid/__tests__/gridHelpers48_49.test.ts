import { describe, expect, it } from "vitest";
import { safeGenerateSql } from "../GridModals";
import { cellCopyText } from "../GridCellContextMenu";

describe("staged SQL preview (#48)", () => {
  it("shows a generation error instead of throwing during render", () => {
    expect(safeGenerateSql(() => ["UPDATE t SET a = 1"])).toEqual(["UPDATE t SET a = 1"]);
    expect(
      safeGenerateSql(() => {
        throw new Error("sin clave primaria");
      }),
    ).toEqual(["-- sin clave primaria"]);
  });
});

describe("cell copy text (#49)", () => {
  it("serializes JSON cells", () => {
    expect(cellCopyText({ a: 1 })).toBe('{"a":1}');
    expect(cellCopyText([1, 2])).toBe("[1,2]");
    expect(cellCopyText(null)).toBe("NULL");
    expect(cellCopyText(5)).toBe("5");
  });
});
