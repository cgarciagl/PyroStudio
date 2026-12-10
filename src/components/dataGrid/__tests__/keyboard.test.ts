import { describe, it, expect, vi } from "vitest";
import { resolveGridShortcut, dispatchGridKeyDown, isEditableTarget } from "../keyboard";

const key = (k: string, mods: Partial<Record<"ctrlKey" | "metaKey" | "shiftKey" | "altKey", boolean>> = {}) => ({
  key: k,
  ctrlKey: false,
  metaKey: false,
  shiftKey: false,
  altKey: false,
  ...mods,
});
const idle = { stagedChangeCount: 0, hasSelectedCell: false, gridSelection: undefined };
const pending = { ...idle, stagedChangeCount: 2 };

describe("resolveGridShortcut", () => {
  it("applies and discards only when there are staged changes", () => {
    expect(resolveGridShortcut(key("s", { ctrlKey: true }), pending)).toBe("apply");
    expect(resolveGridShortcut(key("S", { metaKey: true }), pending)).toBe("apply");
    expect(resolveGridShortcut(key("s", { ctrlKey: true }), idle)).toBeNull();
    expect(resolveGridShortcut(key("Escape"), pending)).toBe("discard");
    expect(resolveGridShortcut(key("Escape"), idle)).toBeNull();
  });
  it("copies as TSV with Ctrl/Cmd+Shift+C", () => {
    expect(resolveGridShortcut(key("C", { ctrlKey: true, shiftKey: true }), idle)).toBe("copyTsv");
    expect(resolveGridShortcut(key("c", { ctrlKey: true }), idle)).toBeNull();
  });
  it("inspects and sets NULL only with a selection", () => {
    expect(resolveGridShortcut(key(" "), idle)).toBeNull();
    expect(resolveGridShortcut(key(" "), { ...idle, hasSelectedCell: true })).toBe("inspect");
    expect(resolveGridShortcut(key("n", { altKey: true }), idle)).toBeNull();
    expect(resolveGridShortcut(key("n", { altKey: true }), { ...idle, hasSelectedCell: true })).toBe("setNull");
  });
});

describe("dispatchGridKeyDown propagation (#28)", () => {
  it("prevents default and stops propagation so Ctrl+S does not also save the query", () => {
    const preventDefault = vi.fn();
    const stopPropagation = vi.fn();
    const apply = vi.fn();
    dispatchGridKeyDown(
      { target: null, key: "s", ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, preventDefault, stopPropagation },
      pending,
      { apply, discard: vi.fn(), copyTsv: vi.fn(), inspect: vi.fn(), setNull: vi.fn() },
    );
    expect(apply).toHaveBeenCalled();
    expect(preventDefault).toHaveBeenCalled();
    expect(stopPropagation).toHaveBeenCalled();
  });
});

describe("isEditableTarget", () => {
  const makeTarget = (tagName: string, matchingSelectors: string[] = []) =>
    ({
      tagName,
      isContentEditable: false,
      closest: (sel: string) => (matchingSelectors.includes(sel) ? {} : null),
    }) as unknown as HTMLElement;

  it("treats canvas as non-editable so Escape can discard staged changes", () => {
    expect(isEditableTarget(makeTarget("CANVAS"))).toBe(false);
  });

  it("treats inputs, selects, Glide overlay editors (.gdg-clip-region), and dialogs as editable", () => {
    expect(isEditableTarget(makeTarget("INPUT"))).toBe(true);
    expect(isEditableTarget(makeTarget("SELECT"))).toBe(true);
    expect(isEditableTarget(makeTarget("DIV", [".gdg-clip-region"]))).toBe(true);
    expect(isEditableTarget(makeTarget("DIV", ["[role='dialog']"]))).toBe(true);
  });
});
