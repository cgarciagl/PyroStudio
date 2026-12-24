// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../../../i18n";
import { GridFooterBar, type GridFooterBarProps } from "../GridFooterBar";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let host: HTMLDivElement | null = null;

function makeProps(overrides: Partial<GridFooterBarProps> = {}): GridFooterBarProps {
  return {
    isEditingAllowed: true,
    selectedRowCount: 0,
    stagedChangeCount: 0,
    isApplyingStaged: false,
    isBusy: false,
    canStop: false,
    onDeleteSelected: vi.fn(),
    onApplyChanges: vi.fn(),
    onDiscardChanges: vi.fn(),
    onPreviewSql: vi.fn(),
    onStop: vi.fn(),
    status: null,
    ...overrides,
  };
}

function renderBar(props: GridFooterBarProps) {
  act(() => {
    root!.render(<GridFooterBar {...props} />);
  });
  return Array.from(host!.querySelectorAll<HTMLButtonElement>("[data-grid-footer] button"));
}

beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => {
    root?.unmount();
  });
  host?.remove();
  root = null;
  host = null;
});

describe("GridFooterBar", () => {
  it("shows only the actions that apply, and the row status and pager it is given", () => {
    const buttons = renderBar(makeProps({ status: <span>1–100 de 30,000 filas</span>, pager: <i>pager</i> }));
    expect(buttons).toHaveLength(3);
    expect(buttons.every((button) => button.disabled)).toBe(true);
    expect(host!.textContent).toContain("1–100 de 30,000 filas");
    expect(host!.textContent).toContain("pager");
  });

  it("enables delete when rows are selected and apply/discard when changes are staged", () => {
    const props = makeProps({ selectedRowCount: 2, stagedChangeCount: 3 });
    const buttons = renderBar(props);
    // 3 icon buttons + 1 clickable pending count button
    expect(buttons).toHaveLength(4);

    const [deleteBtn, applyBtn, discardBtn, previewBtn] = buttons;
    expect(deleteBtn.disabled).toBe(false);
    expect(applyBtn.disabled).toBe(false);
    expect(discardBtn.disabled).toBe(false);

    act(() => {
      deleteBtn.click();
      applyBtn.click();
      discardBtn.click();
      previewBtn.click();
    });
    expect(props.onDeleteSelected).toHaveBeenCalledTimes(1);
    expect(props.onApplyChanges).toHaveBeenCalledTimes(1);
    expect(props.onDiscardChanges).toHaveBeenCalledTimes(1);
    expect(props.onPreviewSql).toHaveBeenCalledTimes(1);
  });

  it("hides the editing actions where editing is not allowed", () => {
    expect(renderBar(makeProps({ isEditingAllowed: false, selectedRowCount: 1 }))).toHaveLength(0);
  });

  it("offers stop and blocks delete while busy", () => {
    const props = makeProps({ isBusy: true, canStop: true, selectedRowCount: 1 });
    const [deleteBtn, , , stopBtn] = renderBar(props);
    expect(deleteBtn.disabled).toBe(true);

    act(() => {
      stopBtn.click();
    });
    expect(props.onStop).toHaveBeenCalledTimes(1);
  });
});
