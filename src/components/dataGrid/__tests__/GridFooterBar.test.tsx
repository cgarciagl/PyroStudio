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
    canRefresh: true,
    canStop: false,
    onAddRecord: vi.fn(),
    onDeleteSelected: vi.fn(),
    onApplyChanges: vi.fn(),
    onDiscardChanges: vi.fn(),
    onPreviewSql: vi.fn(),
    onRefresh: vi.fn(),
    onStop: vi.fn(),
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
  it("renders the 6 Navicat-style action buttons with proper idle states", () => {
    const props = makeProps();
    const buttons = renderBar(props);
    expect(buttons).toHaveLength(6);

    const [addBtn, deleteBtn, applyBtn, discardBtn, refreshBtn, stopBtn] = buttons;
    expect(addBtn.disabled).toBe(false);
    expect(deleteBtn.disabled).toBe(true);
    expect(applyBtn.disabled).toBe(true);
    expect(discardBtn.disabled).toBe(true);
    expect(refreshBtn.disabled).toBe(false);
    expect(stopBtn.disabled).toBe(true);

    act(() => {
      addBtn.click();
      refreshBtn.click();
    });
    expect(props.onAddRecord).toHaveBeenCalledTimes(1);
    expect(props.onRefresh).toHaveBeenCalledTimes(1);
  });

  it("enables delete when rows are selected and apply/discard when changes are staged", () => {
    const props = makeProps({ selectedRowCount: 2, stagedChangeCount: 3 });
    const buttons = renderBar(props);
    // 6 icon buttons + 1 clickable pending count button on the right
    expect(buttons).toHaveLength(7);

    const [, deleteBtn, applyBtn, discardBtn, , , previewBtn] = buttons;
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

  it("disables add and delete in read-only mode", () => {
    const props = makeProps({ isEditingAllowed: false, selectedRowCount: 1 });
    const [addBtn, deleteBtn] = renderBar(props);
    expect(addBtn.disabled).toBe(true);
    expect(deleteBtn.disabled).toBe(true);
  });

  it("enables stop and disables refresh/add/delete while busy", () => {
    const props = makeProps({ isBusy: true, canStop: true, selectedRowCount: 1 });
    const [addBtn, deleteBtn, , , refreshBtn, stopBtn] = renderBar(props);
    expect(addBtn.disabled).toBe(true);
    expect(deleteBtn.disabled).toBe(true);
    expect(refreshBtn.disabled).toBe(true);
    expect(stopBtn.disabled).toBe(false);

    act(() => {
      stopBtn.click();
    });
    expect(props.onStop).toHaveBeenCalledTimes(1);
  });
});
