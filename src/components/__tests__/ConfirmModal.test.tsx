// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../../i18n";
import { ConfirmModal, type ConfirmModalProps } from "../ConfirmModal";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let host: HTMLDivElement;

function focusedText(props: Partial<ConfirmModalProps>) {
  act(() => {
    root.render(
      <ConfirmModal
        isOpen
        onClose={vi.fn()}
        onConfirm={vi.fn()}
        title="Eliminar"
        message="¿Seguro?"
        confirmText="Eliminar tabla"
        cancelText="Cancelar"
        {...props}
      />,
    );
  });
  return document.activeElement?.textContent;
}

beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("ConfirmModal", () => {
  it("never leaves Enter on a destructive action", () => {
    expect(focusedText({ variant: "danger" })).toBe("Cancelar");
    expect(focusedText({ variant: "warning" })).toBe("Cancelar");
  });

  it("starts on the main action when it is the safe one", () => {
    expect(focusedText({ variant: "info" })).toBe("Eliminar tabla");
  });

  it("lets a warning start on its main action", () => {
    expect(focusedText({ variant: "warning", defaultAction: "confirm" })).toBe("Eliminar tabla");
  });
});
