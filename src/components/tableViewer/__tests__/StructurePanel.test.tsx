// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { StructurePanel } from "../StructurePanel";
import type { ColumnMetadata } from "../../../types/database";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const column = (extra: Partial<ColumnMetadata>) =>
  ({
    name: "id",
    ordinal_position: 1,
    column_default: null,
    is_nullable: false,
    data_type: "int",
    column_type: "int(11)",
    column_key: "",
    extra: "",
    comment: "",
    ...extra,
  }) as ColumnMetadata;

const columns = [
  column({ column_key: "PRI", extra: "auto_increment" }),
  column({ name: "email", ordinal_position: 2, column_type: "varchar(160)", column_key: "UNI", collation: "utf8mb4_bin", comment: "Correo principal" }),
  column({ name: "city", ordinal_position: 3, column_type: "varchar(80)", column_key: "MUL", is_nullable: true, character_set: "latin1" }),
  column({ name: "created", ordinal_position: 4, column_type: "datetime", column_default: "now()" }),
];

describe("StructurePanel", () => {
  let container: HTMLDivElement;
  let root: Root;
  const props = {
    columns,
    isLoading: false,
    primaryKeyColumns: ["id"],
    canOfferPrimaryKey: true,
    onAddPrimaryKey: vi.fn(),
    onEditColumn: vi.fn(),
    onDeleteColumn: vi.fn(),
  };
  const render = (overrides: Partial<typeof props> = {}) =>
    act(async () => root.render(<StructurePanel {...props} {...overrides} />));

  beforeEach(() => {
    container = document.createElement("div");
    root = createRoot(container);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    vi.clearAllMocks();
  });

  it("shows everything known about each column", async () => {
    await render();
    const rows = [...container.querySelectorAll("tbody tr")].map((row) => row.textContent ?? "");
    expect(rows[0]).toMatch(/1.*id.*int\(11\).*(Primaria|Primary).*No.*auto_increment/);
    expect(rows[1]).toMatch(/email.*Correo principal.*varchar\(160\).*utf8mb4_bin.*(Única|Unique)/);
    expect(rows[2]).toMatch(/city.*latin1.*(Índice|Index).*(Sí|Yes).*NULL/);
    expect(rows[3]).toMatch(/created.*datetime.*now\(\)/);
  });

  it("keeps edit and drop in view when the table is wider than its panel", async () => {
    await render();
    const wrapper = container.querySelector("[data-structure-table]")!;
    expect(wrapper.className).toContain("overflow-x-auto");
    const actions = container.querySelectorAll("tbody tr")[1].querySelector("td:last-child")!;
    expect(actions.className).toContain("sticky right-0");
    const [edit, drop] = actions.querySelectorAll("button");
    await act(async () => edit.click());
    await act(async () => drop.click());
    expect(props.onEditColumn).toHaveBeenCalledWith(columns[1]);
    expect(props.onDeleteColumn).toHaveBeenCalledWith("email");
  });

  it("offers a primary key only when the table lacks one and the engine can add it", async () => {
    await render();
    expect(container.querySelectorAll("button")).toHaveLength(8);
    await render({ primaryKeyColumns: [] });
    await act(async () => container.querySelector("button")!.click());
    expect(props.onAddPrimaryKey).toHaveBeenCalled();
    await render({ primaryKeyColumns: [], canOfferPrimaryKey: false });
    expect(container.querySelectorAll("button")).toHaveLength(8);
  });
});
