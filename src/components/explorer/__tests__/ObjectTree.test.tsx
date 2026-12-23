// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ObjectTree } from "../ObjectTree";
import { useSchemaStore } from "../../../stores/schemaStore";
import { useCapabilitiesStore } from "../../../stores/capabilitiesStore";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
const onSelectTable = vi.fn();

const render = (searchTerm = "") =>
  act(() => root.render(<ObjectTree database="tienda" searchTerm={searchTerm} onSelectTable={onSelectTable} onMenu={() => {}} />));
const groups = () => [...host.querySelectorAll("[data-tree-group]")].map((el) => el.getAttribute("data-tree-group"));

beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  onSelectTable.mockClear();
  useCapabilitiesStore.setState({ engine: "mysql", supportsFeature: () => true, isSupported: () => true });
  useSchemaStore.setState({
    tables: { tienda: [{ name: "clientes", table_type: "BASE TABLE" }, { name: "pedidos", table_type: "BASE TABLE" }] },
    routines: {},
    triggers: { tienda: [{ name: "trg_pedidos", table_name: "pedidos", timing: "BEFORE", event: "INSERT" }] },
    sequences: {},
    events: {},
  } as never);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("ObjectTree", () => {
  it("reúne los grupos vacíos en una sola línea", () => {
    render();
    expect(groups()).toEqual(["tables", "triggers"]);
    expect(host.querySelector("[data-empty-groups]")?.textContent).toMatch(/vistas, funciones/);
  });

  it("al filtrar deja solo los grupos con coincidencias, abiertos", () => {
    render("trg");
    expect(groups()).toEqual(["triggers"]);
    expect(host.textContent).toContain("trg_pedidos");
    expect(host.querySelector("[data-empty-groups]")).toBeNull();
  });

  it("avisa cuando nada coincide", () => {
    render("zzz");
    expect(groups()).toEqual([]);
    expect(host.textContent).toContain("zzz");
  });

  it("se recorre con las flechas y abre con Enter", () => {
    render();
    const press = (key: string) =>
      act(() => void document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true })));
    host.querySelector<HTMLElement>("[data-tree-row]")!.focus();
    press("ArrowDown");
    press("ArrowDown");
    press("Enter");
    expect(onSelectTable).toHaveBeenCalledWith("tienda", expect.objectContaining({ name: "pedidos" }));
  });

  it("la flecha izquierda pliega un grupo", () => {
    render();
    const header = host.querySelector<HTMLElement>("[data-tree-row]")!;
    header.focus();
    act(() => void header.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true, cancelable: true })));
    expect(header.getAttribute("aria-expanded")).toBe("false");
    expect(host.textContent).not.toContain("clientes");
  });
});
