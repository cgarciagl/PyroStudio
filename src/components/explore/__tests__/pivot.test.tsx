// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import i18n from "../../../i18n";
import type { ColumnMetadata } from "../../../types/database";
import type { PivotData } from "../../../types/dataProfile";

vi.mock("../../../services/tauriDb", () => ({
  dbService: {
    sampleChartRows: vi.fn(),
    tablePivot: vi.fn(),
    cancelProfile: vi.fn(() => Promise.resolve()),
    cancelQuery: vi.fn(() => Promise.resolve(true)),
    saveExcelDialog: vi.fn(() => Promise.resolve("/tmp/t.xlsx")),
    exportDataset: vi.fn(() => Promise.resolve({ file_path: "/tmp/t.xlsx" })),
  },
}));

import { dbService } from "../../../services/tauriDb";
import { groupRows } from "../../../utils/pivot";
import { ResultPivotView } from "../ResultPivotView";
import { TablePivotView } from "../TablePivotView";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let host: HTMLDivElement;
const render = (node: React.ReactNode) => act(async () => root.render(node));
const click = async (el: Element | null | undefined) => {
  expect(el).toBeTruthy();
  await act(async () => (el as HTMLElement).click());
};
const wait = (ms = 300) => act(async () => void (await new Promise((resolve) => setTimeout(resolve, ms))));
const button = (text: RegExp) =>
  [...document.querySelectorAll("button")].find((b) => text.test((b.textContent || "").trim()) || text.test(b.getAttribute("aria-label") || ""));
const lines = () =>
  [...host.querySelectorAll("[data-pivot-grid] tr")].map((tr) => [...(tr as HTMLTableRowElement).cells].map((c) => c.textContent));
const meta = (name: string, type: string) => ({ name, data_type: type, column_type: type }) as ColumnMetadata;

const NAMES = ["id", "status", "sold", "total"];
const ROWS = [
  [1, "paid", "2025-03-01", 10],
  [2, "paid", "2026-03-01", 20.5],
  [3, "sent", "2026-04-01", 5],
  [4, null, "2026-05-01", 1000],
];

beforeEach(async () => {
  vi.clearAllMocks();
  await i18n.changeLanguage("es");
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

describe("pivot table of a query", () => {
  it("starts with a suggested table and changes its operation from the menu", async () => {
    await render(<ResultPivotView columns={NAMES} rows={ROWS} name="Consulta" />);
    expect(host.textContent).toContain("Probar con: Suma de total por status y sold · Año");
    await click(host.querySelector("[data-pivot-example]"));
    await wait(20);
    expect(lines()).toEqual([
      ["status", "2025", "2026", "Total"],
      ["paid", "10.00", "20.50", "30.50"],
      ["sent", "", "5.00", "5.00"],
      ["Sin valor", "", "1,000.00", "1,000.00"],
      ["Total", "10.00", "1,025.50", "1,035.50"],
    ].map((line) => line.map((cell) => expect.stringMatching(new RegExp(`^${cell.replace(/[.,]/g, "[.,  ]?")}$`)))));

    await click(button(/^Opciones de Suma de total$/));
    await click([...document.querySelectorAll("[role=menuitemradio]")].find((e) => e.textContent === "Promedio"));
    await wait(20);
    expect(lines()[1][3]).toMatch(/^15[.,]25$/);
  });

  it("adds a column with a click, and removes it", async () => {
    await render(<ResultPivotView columns={NAMES} rows={ROWS} name="Consulta" />);
    await click(host.querySelector('[data-pivot-field="status"]'));
    await wait(20);
    expect(lines().map((l) => l[1])).toEqual(["Número de filas", "2", "1", "1", "4"]);
    await click(button(/^Quitar status$/));
    expect(host.textContent).toContain("Arma tu tabla");
  });
});

describe("pivot table of a table", () => {
  const columns = [meta("id", "int"), meta("status", "varchar(20)"), meta("sold", "datetime"), meta("total", "decimal(10,2)"), meta("photo", "longblob")];
  const onShowRows = vi.fn();
  const view = (version = "0") => (
    <TablePivotView database="shop" table="orders" engine="mysql" columns={columns} version={version} onShowRows={onShowRows} />
  );
  beforeEach(() => {
    vi.mocked(dbService.sampleChartRows).mockResolvedValue({ scope: "full", columns: ["status"], rows: ROWS.map((r) => [r[1]]) });
    vi.mocked(dbService.tablePivot).mockImplementation(async ({ fields, measures }) => ({
      ...groupRows(NAMES, ROWS, { fields, measures }),
      expressions: fields.map((f) => (f.unit ? `YEAR(\`${f.column}\`)` : `\`${f.column}\``)),
    }));
  });
  const open = async () => {
    await render(view());
    await wait(20);
    await click(host.querySelector("[data-pivot-example]"));
    await wait();
  };

  it("reads once, turns without reading, and opens the rows behind a figure", async () => {
    await open();
    expect(host.querySelector('[data-pivot-field="photo"]')).toBeNull();
    expect(dbService.tablePivot).toHaveBeenCalledTimes(1);
    expect(vi.mocked(dbService.tablePivot).mock.calls[0][0]).toMatchObject({ measures: ["total"] });
    await click(button(/^Girar$/));
    await wait();
    expect(dbService.tablePivot).toHaveBeenCalledTimes(1);
    expect(lines()[1][0]).toBe("2025");
    await click(host.querySelector("tbody tr:last-of-type td"));
    expect(onShowRows).toHaveBeenLastCalledWith("(YEAR(`sold`)) = 2026 AND `status` = 'paid'");
    await click([...host.querySelectorAll("tbody tr:last-of-type td")][2]);
    expect(onShowRows).toHaveBeenLastCalledWith("(YEAR(`sold`)) = 2026 AND `status` IS NULL");

    await render(view("1"));
    await wait();
    expect(dbService.tablePivot).toHaveBeenCalledTimes(2);
  });

  it("stops the server when it is cancelled, and can read again", async () => {
    let finish: (data: PivotData) => void = () => {};
    vi.mocked(dbService.tablePivot).mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)));
    await open();
    expect(host.textContent).toContain("Sumando todas las filas");
    await click(button(/^Cancelar$/));
    const { operationId } = vi.mocked(dbService.tablePivot).mock.calls[0][0];
    expect(dbService.cancelQuery).toHaveBeenCalledWith(operationId);
    await act(async () => finish(groupRows(NAMES, [], { fields: [], measures: [] })));
    expect(host.textContent).toContain("Se canceló la lectura");
    await click(button(/^Volver a leer$/));
    await wait();
    expect(lines()).toHaveLength(5);
  });

  it("explains too many combinations, and saves the table as it is shown", async () => {
    vi.mocked(dbService.tablePivot).mockResolvedValueOnce({ groups: [], expressions: [], too_many: true, limit: 50000, execution_time_ms: 1 });
    await open();
    expect(host.textContent).toMatch(/más de 50.?000 combinaciones/);
    await click(button(/^Girar$/));
    await click(button(/^Volver a leer los datos$/));
    await wait();
    await click(button(/^Guardar en Excel$/));
    expect(dbService.exportDataset).toHaveBeenCalledWith(
      ["sold · Año", "paid", "sent", "Sin valor", "Total"],
      [["2025", 10, null, null, 10], ["2026", 20.5, 5, 1000, 1025.5], ["Total", 30.5, 5, 1000, 1035.5]],
      "/tmp/t.xlsx",
    );
  });
});
