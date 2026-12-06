import { describe, expect, it } from "vitest";
import {
  buildSpec,
  makeCommand,
  moveGridColumn,
  selectableColumns,
  setIncluded,
  setPrimaryKey,
  specFileName,
  specText,
  stateFromDraft,
  type RagnosDatasetDraft,
} from "../ragnosSpec";

const draft: RagnosDatasetDraft = {
  spec: {
    $schema: "https://example/schema.json",
    controller: "Customers",
    fields: [],
    generator: { name: "PyroStudio", version: "2.0.0" },
    grid: ["name", "active", "customer_type"],
    primaryKey: { autoIncrement: true, name: "id" },
    ragnosSpec: 1,
    table: "customers",
    title: "Customers",
  },
  columns: [
    { name: "id", dataType: "int", columnType: "int(11)", nullable: false, included: false, field: { name: "id", label: "Id", type: "number", rules: "required|integer" } },
    { name: "name", dataType: "varchar", columnType: "varchar(80)", nullable: false, included: true, field: { name: "name", label: "Nombre", rules: "required|max_length[80]" } },
    { name: "active", dataType: "tinyint", columnType: "tinyint(1)", nullable: false, included: true, field: { name: "active", label: "Active", type: "switch", rules: "permit_empty", default: 1 } },
    {
      name: "customer_type",
      dataType: "int",
      columnType: "int(11)",
      nullable: true,
      included: true,
      references: "customer_types",
      field: { name: "customer_type", label: "Customer type", rules: "permit_empty", search: { table: "customer_types" } },
    },
    {
      name: "size",
      dataType: "enum",
      columnType: "enum('s','l')",
      nullable: true,
      included: true,
      field: { name: "size", label: "Size", type: "dropdown", rules: "permit_empty|in_list[s,l]", options: { s: "S", l: "L" } },
    },
  ],
  primaryKeyColumns: ["id"],
  warnings: [],
};

describe("ragnosSpec", () => {
  it("rebuilds the drafted spec with the guide's key order", () => {
    const spec = buildSpec(stateFromDraft(draft));
    expect(Object.keys(spec)).toEqual(["$schema", "ragnosSpec", "generator", "controller", "title", "table", "primaryKey", "fields", "grid"]);
    expect(JSON.parse(JSON.stringify(spec.fields))).toEqual([
      { name: "name", label: "Nombre", rules: "required|max_length[80]" },
      { name: "active", label: "Active", type: "switch", rules: "permit_empty", default: 1 },
      { name: "customer_type", label: "Customer type", rules: "permit_empty", search: { table: "customer_types" } },
      { name: "size", label: "Size", type: "dropdown", rules: "permit_empty|in_list[s,l]", options: { s: "S", l: "L" } },
    ]);
    expect(Object.keys((spec.fields as object[])[0])).toEqual(["name", "label", "rules"]);
  });

  it("writes only non-default access, menu and sorting, plus the search controller", () => {
    const state = stateFromDraft(draft);
    state.columns[3].searchController = "Tienda/Tipos";
    state.columns[4].type = "text";
    Object.assign(state, {
      canDelete: false,
      canImport: true,
      groups: " admin, ventas ,",
      menuEnabled: true,
      menuTitle: "Clientes",
      menuIcon: "bi-people",
      menuParent: "Tienda",
      sortField: "name",
      sortDirection: "desc",
    });
    const spec = buildSpec(state);
    expect(spec.access).toEqual({ groups: ["admin", "ventas"], canDelete: false, canImport: true });
    expect(spec.menu).toEqual({ title: "Clientes", icon: "bi-people", parent: "Tienda" });
    expect(spec.sorting).toEqual({ field: "name", direction: "desc" });
    const fields = spec.fields as Record<string, unknown>[];
    expect(fields[2].search).toEqual({ table: "customer_types", controller: "Tienda/Tipos" });
    // Options go away when the field stops being a list.
    expect(fields[3]).toEqual({ name: "size", label: "Size", rules: "permit_empty|in_list[s,l]" });
  });

  it("keeps the key in or out of fields with autoIncrement", () => {
    let state = stateFromDraft(draft);
    state = setPrimaryKey(state, "id", false);
    expect((buildSpec(state).fields as { name: string }[])[0].name).toBe("id");
    state = setPrimaryKey(state, "name", false);
    expect(state.columns.find((c) => c.name === "id")?.included).toBe(true);
    state = setPrimaryKey(state, "id", true);
    expect(state.columns.find((c) => c.name === "id")?.included).toBe(false);
    expect(state.columns.find((c) => c.name === "name")?.included).toBe(true);
  });

  it("drops excluded fields from the grid and sorting", () => {
    let state = { ...stateFromDraft(draft), sortField: "active" };
    state = setIncluded(state, "active", false);
    expect(state.grid).toEqual(["name", "customer_type"]);
    expect(state.sortField).toBe("");
    expect(selectableColumns(state)).toEqual(["id", "name", "customer_type", "size"]);
  });

  it("moves grid columns", () => {
    expect(moveGridColumn(["a", "b", "c"], 2, -1)).toEqual(["a", "c", "b"]);
    expect(moveGridColumn(["a", "b"], 0, -1)).toEqual(["a", "b"]);
  });

  it("keeps numeric enum options in declared order in the saved text", () => {
    const numeric: RagnosDatasetDraft = {
      ...draft,
      columns: [
        draft.columns[0],
        {
          name: "scale",
          dataType: "enum",
          columnType: "enum('10','2','1')",
          nullable: false,
          included: true,
          // JSON.parse already reordered the object; optionList keeps the declared order.
          field: { name: "scale", label: "Scale", type: "dropdown", rules: "required|in_list[10,2,1]", options: { "1": "1", "2": "2", "10": "10" } },
          optionList: [["10", "10"], ["2", "2"], ["1", "1"]],
        },
      ],
      spec: { ...draft.spec, grid: ["scale"] },
    };
    const spec = buildSpec(stateFromDraft(numeric));
    const text = specText(spec);
    const parsedOrder = [...text.matchAll(/^ {8}"(\d+)": "\d+"/gm)].map((m) => m[1]);
    expect(parsedOrder).toEqual(["10", "2", "1"]);
    // Same layout as JSON.stringify(…, null, 2) and still valid JSON.
    expect(JSON.parse(text)).toEqual(JSON.parse(JSON.stringify(spec)));
    expect(specText({ a: [1, { b: "x" }], c: [], d: {} })).toBe(`${JSON.stringify({ a: [1, { b: "x" }], c: [], d: {} }, null, 2)}\n`);
    // Options go away when the type stops being a list.
    const state = stateFromDraft(numeric);
    state.columns[1].type = "text";
    expect((buildSpec(state).fields as Record<string, unknown>[])[0].options).toBeUndefined();
  });

  it("names the file and the command", () => {
    expect(specFileName({ controller: "Tienda/Productos", table: "products" })).toBe("productos.json");
    expect(makeCommand("productos.json")).toBe("php spark ragnos:make --from-spec=productos.json");
    expect(makeCommand("mis specs.json", true)).toBe('php spark ragnos:make --from-spec="mis specs.json" --dry-run');
    expect(specText({ a: 1 })).toBe('{\n  "a": 1\n}\n');
  });
});
