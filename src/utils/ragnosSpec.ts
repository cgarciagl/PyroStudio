/**
 * "Generar dataset Ragnos": editable state of the dialog and the spec (format v1)
 * it produces. Rust drafts the first version from the table (`ragnos_draft_spec`)
 * and validates every version against Ragnos' JSON Schema (`validate_ragnos_spec`).
 * Format: https://github.com/cgarciagl/Ragnos/blob/main/docs/spec/dataset-spec.md
 */

export const RAGNOS_FIELD_TYPES = [
  "text",
  "number",
  "money",
  "textarea",
  "htmltextarea",
  "date",
  "datetime",
  "dropdown",
  "multiselect",
  "switch",
  "pillbox",
  "fileupload",
  "imageupload",
  "hidden",
] as const;

export type RagnosFieldType = (typeof RAGNOS_FIELD_TYPES)[number];

/** A `fields[]` entry; only the properties PyroStudio drafts are typed. */
export interface RagnosField {
  name: string;
  label?: string;
  type?: RagnosFieldType;
  rules?: string;
  default?: string | number | boolean;
  options?: Record<string, string>;
  search?: { table: string; controller?: string };
  [extra: string]: unknown;
}

/**
 * `options` of a field in declared order. A plain JS object would move
 * integer-like keys ("10", "2") to the front, sorted; this keeps the order and
 * still serializes as the spec's `{value: label}` object (see `specText`).
 */
export class OrderedOptions {
  constructor(readonly pairs: [string, string][]) {}
  /** For `JSON.stringify` (validation only: Ragnos' schema ignores key order). */
  toJSON(): Record<string, string> {
    return Object.fromEntries(this.pairs);
  }
}

export interface RagnosDraftColumn {
  name: string;
  dataType: string;
  columnType: string;
  nullable: boolean;
  field: RagnosField;
  included: boolean;
  references?: string;
  /** `field.options` as [value, label] pairs in declared order. */
  optionList?: [string, string][];
}

export interface RagnosDraftWarning {
  code: string;
  params: Record<string, string>;
}

export interface RagnosDatasetDraft {
  spec: Record<string, unknown>;
  columns: RagnosDraftColumn[];
  primaryKeyColumns: string[];
  warnings: RagnosDraftWarning[];
}

export interface RagnosSpecIssue {
  path: string;
  /** Validator text (English); shown only when `code` has no translation. */
  message: string;
  code?: string;
  params?: Record<string, string>;
}

export interface RagnosMakeOutput {
  command: string;
  stdout: string;
  stderr: string;
  exitCode: number | null;
  timedOut: boolean;
}

export interface RagnosColumnState {
  name: string;
  included: boolean;
  label: string;
  type: RagnosFieldType;
  rules: string;
  /** Referenced table: the field is a `search` and has no type. */
  searchTable?: string;
  searchController: string;
  /** Properties of the drafted field the dialog does not edit (default...). */
  rest: Record<string, unknown>;
  /** Options of a dropdown/multiselect, in declared order. */
  options?: [string, string][];
  dataType: string;
}

export interface RagnosDialogState {
  schemaUrl?: string;
  generator?: { name: string; version: string };
  controller: string;
  title: string;
  table: string;
  primaryKey: string;
  autoIncrement: boolean;
  columns: RagnosColumnState[];
  grid: string[];
  sortField: string;
  sortDirection: "asc" | "desc";
  canInsert: boolean;
  canUpdate: boolean;
  canDelete: boolean;
  canImport: boolean;
  /** Comma-separated group names. */
  groups: string;
  menuEnabled: boolean;
  menuTitle: string;
  menuIcon: string;
  menuParent: string;
}

const EDITED_KEYS = new Set(["name", "label", "type", "rules", "search", "options"]);

/** Dialog state from the draft Rust returns. */
export function stateFromDraft(draft: RagnosDatasetDraft): RagnosDialogState {
  const spec = draft.spec as Record<string, any>;
  const title = typeof spec.title === "string" ? spec.title : "";
  return {
    schemaUrl: typeof spec.$schema === "string" ? spec.$schema : undefined,
    generator: spec.generator,
    controller: String(spec.controller ?? ""),
    title,
    table: String(spec.table ?? ""),
    primaryKey: String(spec.primaryKey?.name ?? ""),
    autoIncrement: spec.primaryKey?.autoIncrement !== false,
    columns: draft.columns.map((column) => {
      const rest: Record<string, unknown> = {};
      for (const [key, value] of Object.entries(column.field)) {
        if (!EDITED_KEYS.has(key)) rest[key] = value;
      }
      return {
        name: column.name,
        included: column.included,
        label: column.field.label ?? "",
        type: (column.field.type as RagnosFieldType) ?? "text",
        rules: column.field.rules ?? "",
        searchTable: column.field.search?.table,
        searchController: column.field.search?.controller ?? "",
        rest,
        options:
          column.optionList && column.optionList.length > 0
            ? column.optionList.map(([value, label]) => [value, label] as [string, string])
            : column.field.options
              ? Object.entries(column.field.options)
              : undefined,
        dataType: column.dataType,
      };
    }),
    grid: Array.isArray(spec.grid) ? spec.grid.map(String) : [],
    sortField: "",
    sortDirection: "asc",
    canInsert: true,
    canUpdate: true,
    canDelete: true,
    canImport: false,
    groups: "",
    menuEnabled: false,
    menuTitle: title,
    menuIcon: "bi-table",
    menuParent: "",
  };
}

function fieldFrom(column: RagnosColumnState): RagnosField {
  const field: RagnosField = { name: column.name };
  if (column.label.trim() !== "") field.label = column.label.trim();
  if (!column.searchTable && column.type !== "text") field.type = column.type;
  if (column.rules.trim() !== "") field.rules = column.rules.trim();
  // Options only while the field is still a list, in declared order.
  if (column.options && !column.searchTable && (column.type === "dropdown" || column.type === "multiselect")) {
    field.options = new OrderedOptions(column.options) as unknown as Record<string, string>;
  }
  // Keep what the dialog does not edit.
  for (const [key, value] of Object.entries(column.rest)) {
    if (column.searchTable && key === "default") continue;
    field[key] = value;
  }
  if (column.searchTable) {
    const controller = column.searchController.trim();
    field.search = controller ? { table: column.searchTable, controller } : { table: column.searchTable };
  }
  return field;
}

/** The spec for the current dialog state, with the guide's key order. */
export function buildSpec(state: RagnosDialogState): Record<string, unknown> {
  const spec: Record<string, unknown> = {};
  if (state.schemaUrl) spec.$schema = state.schemaUrl;
  spec.ragnosSpec = 1;
  if (state.generator) spec.generator = state.generator;
  spec.controller = state.controller.trim();
  if (state.title.trim() !== "") spec.title = state.title.trim();
  spec.table = state.table;
  spec.primaryKey = { name: state.primaryKey, autoIncrement: state.autoIncrement };
  spec.fields = state.columns.filter((c) => c.included).map(fieldFrom);
  if (state.grid.length > 0) spec.grid = [...state.grid];
  if (state.sortField) spec.sorting = { field: state.sortField, direction: state.sortDirection };

  const access: Record<string, unknown> = {};
  const groups = state.groups
    .split(",")
    .map((g) => g.trim())
    .filter(Boolean);
  if (groups.length > 0) access.groups = groups;
  if (!state.canInsert) access.canInsert = false;
  if (!state.canUpdate) access.canUpdate = false;
  if (!state.canDelete) access.canDelete = false;
  if (state.canImport) access.canImport = true;
  if (Object.keys(access).length > 0) spec.access = access;

  if (state.menuEnabled) {
    const menu: Record<string, string> = { title: state.menuTitle.trim() };
    if (state.menuIcon.trim() !== "") menu.icon = state.menuIcon.trim();
    if (state.menuParent.trim() !== "") menu.parent = state.menuParent.trim();
    spec.menu = menu;
  }
  return spec;
}

/** `JSON.stringify(value, null, 2)` that writes `OrderedOptions` in their own order. */
function toJson(value: unknown, indent: string): string {
  const inner = `${indent}  `;
  if (value instanceof OrderedOptions) {
    if (value.pairs.length === 0) return "{}";
    const body = value.pairs.map(([k, v]) => `${inner}${JSON.stringify(k)}: ${JSON.stringify(v)}`);
    return `{\n${body.join(",\n")}\n${indent}}`;
  }
  if (Array.isArray(value)) {
    if (value.length === 0) return "[]";
    return `[\n${value.map((v) => inner + toJson(v, inner)).join(",\n")}\n${indent}]`;
  }
  if (value !== null && typeof value === "object") {
    const entries = Object.entries(value).filter(([, v]) => v !== undefined);
    if (entries.length === 0) return "{}";
    const body = entries.map(([k, v]) => `${inner}${JSON.stringify(k)}: ${toJson(v, inner)}`);
    return `{\n${body.join(",\n")}\n${indent}}`;
  }
  return JSON.stringify(value) ?? "null";
}

/** Text saved to disk and copied to the clipboard (spec format, declared option order). */
export function specText(spec: Record<string, unknown>): string {
  return `${toJson(spec, "")}\n`;
}

/** `Tienda/Productos` → `productos.json`. */
export function specFileName(state: Pick<RagnosDialogState, "controller" | "table">): string {
  const last = state.controller.split("/").filter(Boolean).pop() || state.table || "dataset";
  const clean = last.toLowerCase().replace(/[^a-z0-9_-]/g, "_");
  return `${clean || "dataset"}.json`;
}

/** Command to paste in the Ragnos project folder. */
export function makeCommand(fileName: string, dryRun = false): string {
  const quoted = /\s/.test(fileName) ? `"${fileName}"` : fileName;
  return `php spark ragnos:make --from-spec=${quoted}${dryRun ? " --dry-run" : ""}`;
}

/** Includes or leaves out a column, keeping grid and sort order consistent. */
export function setIncluded(state: RagnosDialogState, name: string, included: boolean): RagnosDialogState {
  const columns = state.columns.map((c) => (c.name === name ? { ...c, included } : c));
  if (included) return { ...state, columns };
  const keepKey = name === state.primaryKey;
  return {
    ...state,
    columns,
    grid: keepKey ? state.grid : state.grid.filter((g) => g !== name),
    sortField: state.sortField === name && !keepKey ? "" : state.sortField,
  };
}

/**
 * Changes the key or its auto-increment flag. The guide: with autoIncrement the
 * key is not in `fields`; without it, it is.
 */
export function setPrimaryKey(state: RagnosDialogState, primaryKey: string, autoIncrement: boolean): RagnosDialogState {
  const columns = state.columns.map((c) => {
    if (c.name === primaryKey) return { ...c, included: !autoIncrement };
    // The previous key returns to the form when it stops being the key.
    if (c.name === state.primaryKey && c.name !== primaryKey && !c.included) return { ...c, included: true };
    return c;
  });
  return { ...state, primaryKey, autoIncrement, columns };
}

/** Moves a grid column one place up (-1) or down (+1). */
export function moveGridColumn(grid: string[], index: number, delta: -1 | 1): string[] {
  const target = index + delta;
  if (target < 0 || target >= grid.length) return grid;
  const next = [...grid];
  [next[index], next[target]] = [next[target], next[index]];
  return next;
}

/** Names that may appear in the grid or in sorting: included fields and the key. */
export function selectableColumns(state: RagnosDialogState): string[] {
  const names = state.columns.filter((c) => c.included).map((c) => c.name);
  if (state.primaryKey && !names.includes(state.primaryKey)) names.unshift(state.primaryKey);
  return names;
}
