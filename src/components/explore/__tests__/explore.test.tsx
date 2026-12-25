// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import i18n from "../../../i18n";
import type { ColumnMetadata } from "../../../types/database";
import type { ColumnProfile, DataProfile } from "../../../types/dataProfile";

vi.mock("../../../services/tauriDb", () => ({
  dbService: {
    sampleChartRows: vi.fn(),
    cancelProfile: vi.fn(() => Promise.resolve()),
    previewNotebook: vi.fn(),
    pickNotebookFolder: vi.fn(),
    createNotebook: vi.fn(),
    cancelExcelOperation: vi.fn(() => Promise.resolve()),
  },
}));
vi.mock("../../charts/EChart", () => ({
  EChart: ({ option }: { option: { series: { type: string }[] } }) => (
    <div data-chart={option.series[0].type} data-series={option.series.length} />
  ),
  baseOption: () => ({}),
  axisStyle: () => ({}),
  chartColors: () => ({ palette: ["#000"], muted: "", fg: "", surface: "" }),
}));

import { dbService } from "../../../services/tauriDb";
import ResultChart from "../../charts/ResultChart";
import { columnsToChart } from "../../DataGridCanvas";
import { CompactSelection } from "@glideapps/glide-data-grid";
import { DataProfilePanel } from "../DataProfilePanel";
import { PythonNotebookModal } from "../PythonNotebookModal";
import { chartColumns, TableChartView } from "../TableChartView";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let host: HTMLDivElement;
const render = (node: React.ReactNode) => act(async () => root.render(node));
const button = (text: string) =>
  [...document.querySelectorAll("button")].find((b) => b.textContent?.trim() === text);
const click = async (el: Element | null | undefined) => {
  expect(el).toBeTruthy();
  await act(async () => (el as HTMLElement).click());
};
const chart = () => host.querySelector("[data-chart]")?.getAttribute("data-chart");
const meta = (name: string, type: string) => ({ name, data_type: type, column_type: type }) as ColumnMetadata;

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

describe("TableChartView", () => {
  const columns = [meta("id", "int(11)"), meta("total", "decimal(10,2)"), meta("tax", "double"), meta("status", "varchar(20)"), meta("photo", "longblob")];

  it("classifies the declared types of the engines", () => {
    const types = ["int", "timestamp(6)", "NUMBER(10,2)", "point", "interval", "nvarchar(max)", "year", "datetime2", "BINARY_DOUBLE"];
    expect(chartColumns(types.map((t) => meta(t, t))).map((c) => `${c.name}:${c.kind}`)).toEqual([
      "int:number", "timestamp(6):date", "NUMBER(10,2):number", "point:text", "interval:text", "year:number", "datetime2:date", "BINARY_DOUBLE:number",
    ]);
  });

  it("reads only the columns it draws and changes chart with one click", async () => {
    vi.mocked(dbService.sampleChartRows).mockImplementation(async ({ columns: names }) => ({
      scope: "sample",
      columns: names,
      rows: Array.from({ length: 50 }, (_, i) => names.map(() => i)),
    }));
    await render(<TableChartView database="shop" table="orders" columns={columns} picked={["total"]} />);
    expect(vi.mocked(dbService.sampleChartRows).mock.calls[0][0].columns).toEqual(["total"]);
    expect(chart()).toBe("bar");
    expect(host.textContent).toContain("Muestra de 50 filas");

    await click(button("Dispersión"));
    expect(vi.mocked(dbService.sampleChartRows).mock.calls[1][0].columns).toEqual(["total", "tax"]);
    expect(chart()).toBe("scatter");
    await click(button("Violín"));
    expect(chart()).toBe("custom");
  });
});

describe("ResultChart", () => {
  const rows = Array.from({ length: 20 }, (_, i) => [i % 2 ? "a" : "b", i, i * 2]);

  it("opens the chart that fits the picked columns", async () => {
    await render(<ResultChart columns={["kind", "x", "y"]} rows={rows} picked={["x", "y"]} />);
    expect(chart()).toBe("scatter");
    await click(button("Violín"));
    expect(chart()).toBe("custom");
    await click(button("Líneas"));
    expect(chart()).toBe("line");
  });

  it("offers the histogram even without numbers", async () => {
    await render(<ResultChart columns={["kind"]} rows={[["a"], ["b"], ["a"]]} />);
    await click(button("Histograma"));
    expect(chart()).toBe("bar");
  });
});

it("charts the selected columns only from one of them", () => {
  const selection = { rows: CompactSelection.empty(), columns: CompactSelection.fromSingleSelection(0).add(2) };
  const names = ["a", "b", "c"];
  expect(columnsToChart({ col: 2, colName: "c" }, selection, names)).toEqual(["a", "c"]);
  expect(columnsToChart({ col: 1, colName: "b" }, selection, names)).toEqual(["b"]);
  expect(columnsToChart(null, selection, names)).toEqual([]);
});

describe("DataProfilePanel", () => {
  const column: ColumnProfile = {
    name: "total", data_type: "decimal(10,2)", kind: "number", nulls: 5, distinct: 80, approximate: false,
    min: 0, max: 900, mean: 40, std_dev: 9, p25: 10, median: 30, p75: 60, p95: 90,
    histogram: [
      { from: 0, to: 50, includes_to: false, count: 60 },
      { from: 50, to: 100, includes_to: true, count: 34 },
    ],
    top_values: [], outliers: { below: null, above: 210, count: 1 }, notes: ["outliers"],
  };
  const profile: DataProfile = { scope: "full", rows: 100, estimated_rows: 100, execution_time_ms: 3, columns: [column] };

  it("shows the rows behind the outliers and the nulls", async () => {
    const onShowRows = vi.fn();
    await render(<DataProfilePanel profile={profile} engine="mysql" onShowRows={onShowRows} onChart={vi.fn()} />);
    const links = [...host.querySelectorAll("button")].filter((b) => b.textContent === "Ver esas filas");
    await click(links[0]);
    await click(links[1]);
    expect(onShowRows.mock.calls).toEqual([["`total` > 210"], ["`total` IS NULL"]]);
  });

  it("has nothing to filter on query results", async () => {
    await render(<DataProfilePanel profile={profile} engine="mysql" onChart={vi.fn()} />);
    expect(button("Ver esas filas")).toBeUndefined();
  });
});

describe("PythonNotebookModal", () => {
  const origin = { database: "shop", name: "customers", table: "customers", columns: [meta("id", "int"), meta("email", "varchar(90)")] };
  beforeEach(() => {
    vi.mocked(dbService.previewNotebook).mockResolvedValue({
      file_name: "customers.ipynb",
      cells: [{ kind: "code", source: "import pandas as pd" }],
      live_unavailable: "not_a_tunnel",
    });
  });

  it("previews, warns about Python and creates the notebook", async () => {
    vi.mocked(dbService.pickNotebookFolder).mockResolvedValue("/tmp/out");
    vi.mocked(dbService.createNotebook).mockResolvedValue({ notebook_path: "/tmp/out/customers.ipynb", data: null });
    await render(<PythonNotebookModal origin={origin} onClose={vi.fn()} />);
    expect(document.body.textContent).toContain("import pandas as pd");
    expect(document.body.textContent).toContain("hace falta Python con Jupyter");
    expect(document.querySelectorAll<HTMLInputElement>("input[type=radio]")[1].disabled).toBe(true);

    await click([...document.querySelectorAll("label")].find((l) => l.textContent?.includes("Enmascarar"))?.querySelector("input"));
    await click(button("Elegir carpeta y crear"));
    const [request, folder] = vi.mocked(dbService.createNotebook).mock.calls[0];
    expect(folder).toBe("/tmp/out");
    expect(request.masking?.rules.map((r) => r.column)).toEqual(["email"]);
    expect(document.body.textContent).toContain("/tmp/out/customers.ipynb");
  });

  it("writes nothing when no folder is chosen", async () => {
    vi.mocked(dbService.pickNotebookFolder).mockResolvedValue(null);
    await render(<PythonNotebookModal origin={origin} onClose={vi.fn()} />);
    await click(button("Elegir carpeta y crear"));
    expect(dbService.createNotebook).not.toHaveBeenCalled();
  });
});
