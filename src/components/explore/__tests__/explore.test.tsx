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
    tableTimeline: vi.fn(),
    copyChartImage: vi.fn(() => Promise.resolve()),
    saveChartImage: vi.fn(),
    cancelProfile: vi.fn(() => Promise.resolve()),
    cancelQuery: vi.fn(() => Promise.resolve(true)),
    previewNotebook: vi.fn(),
    pickNotebookFolder: vi.fn(),
    createNotebook: vi.fn(),
    cancelExcelOperation: vi.fn(() => Promise.resolve()),
  },
}));
vi.mock("../../../services/aiService", () => ({ aiService: { explainProfileAi: vi.fn() } }));
vi.mock("../../charts/EChart", () => ({
  chartPng: () => "data:image/png;base64,UE5H",
  EChart: ({ option, chartRef, onItemClick }: {
    option: { series: { type: string; data: unknown[] }[] };
    chartRef?: { current: unknown };
    onItemClick?: (index: number, series: number) => void;
  }) => {
    if (chartRef) chartRef.current = {};
    return (
      <button
        data-chart={option.series[0].type}
        data-points={JSON.stringify(option.series[0].data)}
        onClick={() => onItemClick?.(0, 0)}
      />
    );
  },
  baseOption: () => ({}),
  axisStyle: () => ({}),
  chartColors: () => ({ palette: ["#000"], muted: "", fg: "", surface: "" }),
}));

import { aiService } from "../../../services/aiService";
import { dbService } from "../../../services/tauriDb";
import { useAiStore } from "../../../stores/aiStore";
import ResultChart from "../../charts/ResultChart";
import { columnsToChart } from "../../DataGridCanvas";
import { CompactSelection } from "@glideapps/glide-data-grid";
import { ExplainProfileModal } from "../ExplainProfileModal";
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
    await render(<TableChartView database="shop" table="orders" engine="mysql" onShowRows={vi.fn()} columns={columns} picked={["total"]} />);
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

describe("points of the scatter plot", () => {
  const rows = [[1.5, 10, 7], [2.5, 20, 8]];

  it("opens the record of a table by its primary key", async () => {
    const columns = [{ ...meta("id", "int"), column_key: "PRI" }, meta("x", "decimal(10,2)"), meta("y", "int")];
    vi.mocked(dbService.sampleChartRows).mockResolvedValue({ scope: "sample", columns: ["x", "y", "id"], rows });
    const onShowRows = vi.fn();
    await render(<TableChartView database="shop" table="orders" engine="mysql" columns={columns} picked={["x", "y"]} onShowRows={onShowRows} />);
    expect(vi.mocked(dbService.sampleChartRows).mock.calls[0][0].columns).toEqual(["x", "y", "id"]);
    await click(host.querySelector("[data-chart]"));
    expect(onShowRows).toHaveBeenCalledWith("`id` = 7");
  });

  it("without a primary key, shows the rows with the same values", async () => {
    const columns = [meta("x", "decimal(10,2)"), meta("y", "int")];
    vi.mocked(dbService.sampleChartRows).mockResolvedValue({ scope: "sample", columns: ["x", "y"], rows });
    const onShowRows = vi.fn();
    await render(<TableChartView database="shop" table="orders" engine="mysql" columns={columns} picked={["x", "y"]} onShowRows={onShowRows} />);
    await click(host.querySelector("[data-chart]"));
    expect(onShowRows).toHaveBeenCalledWith("`x` = 1.5 AND `y` = 10");
  });

  it("goes to the row of a query, counting the rows without a point", async () => {
    const onOpenRow = vi.fn();
    await render(<ResultChart columns={["x", "y"]} rows={[[null, 1], [1.5, 10], [2, 20]]} picked={["x", "y"]} onOpenRow={onOpenRow} />);
    await click(host.querySelector("[data-chart]"));
    expect(onOpenRow).toHaveBeenCalledWith(1, expect.objectContaining({ kind: "scatter", x: "x", y: "y" }));
  });
});

describe("chart over time of a table", () => {
  const columns = [meta("id", "int"), meta("sold", "datetime"), meta("total", "decimal(10,2)")];
  const day = (text: string, rows: number, sum: number) => ({ day: text, rows, values: rows, sum });

  it("adds up the whole table on the server, once per column", async () => {
    vi.mocked(dbService.tableTimeline).mockResolvedValue({
      days: [day("2026-01-01", 2, 10), day("2026-01-03", 1, 5)],
      truncated: false,
    });
    await render(<TableChartView database="shop" table="orders" engine="mysql" onShowRows={vi.fn()} columns={columns} picked={["sold", "total"]} />);
    expect(dbService.sampleChartRows).not.toHaveBeenCalled();
    expect(vi.mocked(dbService.tableTimeline).mock.calls[0][0]).toMatchObject({ dateColumn: "sold", valueColumn: "total" });
    // The day without sales is a zero.
    expect(host.querySelector("[data-chart]")?.getAttribute("data-points")).toBe("[10,0,5]");
    expect(host.textContent).toContain("3 filas con fecha");
    expect(dbService.tableTimeline).toHaveBeenCalledTimes(1);
  });

  it("can be cancelled and read again", async () => {
    vi.mocked(dbService.tableTimeline).mockReturnValue(new Promise(() => {}));
    await render(<TableChartView database="shop" table="orders" engine="mysql" onShowRows={vi.fn()} columns={columns} picked={["sold"]} />);
    await click(button("Cancelar"));
    // The server stops too, not only the window.
    expect(dbService.cancelQuery).toHaveBeenCalledTimes(1);
    expect(host.textContent).toContain("Se canceló la lectura.");
    await click(button("Volver a leer"));
    expect(dbService.tableTimeline).toHaveBeenCalledTimes(2);
  });

  it("reads again when the data changed or when asked, with the same columns", async () => {
    const view = (version: string) => (
      <TableChartView database="shop" table="orders" engine="mysql" onShowRows={vi.fn()} columns={columns} picked={["total"]} version={version} />
    );
    vi.mocked(dbService.sampleChartRows).mockResolvedValue({ scope: "full", columns: ["total"], rows: [[1], [2], [3]] });
    await render(view("1"));
    await render(view("2"));
    expect(dbService.sampleChartRows).toHaveBeenCalledTimes(2);
    await click(host.querySelector('[aria-label="Volver a leer los datos"]') as HTMLElement);
    expect(dbService.sampleChartRows).toHaveBeenCalledTimes(3);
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

  it("goes from the correlation map to the scatter plot of a pair", async () => {
    await render(<ResultChart columns={["kind", "x", "y"]} rows={rows} />);
    await click(button("Correlaciones"));
    expect(chart()).toBe("custom");
    await click(host.querySelector("[data-chart]"));
    expect(chart()).toBe("scatter");
    expect(host.textContent).toContain("Correlación: 1.00");
  });

  it("copies the chart and saves it with the name of the query", async () => {
    vi.mocked(dbService.saveChartImage).mockResolvedValue("/tmp/chart.png");
    await render(<ResultChart columns={["kind", "x", "y"]} rows={rows} picked={["x"]} name="Ventas" />);
    await click(host.querySelector('[aria-label="Copiar imagen"]'));
    expect(dbService.copyChartImage).toHaveBeenCalledWith("UE5H");
    expect(host.textContent).toContain("Imagen copiada");
    await click(host.querySelector('[aria-label="Guardar imagen"]'));
    expect(dbService.saveChartImage).toHaveBeenCalledWith("UE5H", "Ventas Histograma");
    expect(host.textContent).toContain("/tmp/chart.png");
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

describe("ExplainProfileModal", () => {
  const profile: DataProfile = { scope: "full", rows: 0, estimated_rows: 0, execution_time_ms: 1, columns: [] };

  it("shows what it sends, and sends only that", async () => {
    useAiStore.setState((s) => ({ config: { ...s.config, enabled: true, provider: "mock" } }));
    vi.mocked(aiService.explainProfileAi).mockResolvedValue("**Todo** en orden");
    await render(<ExplainProfileModal profile={profile} name="orders" onClose={vi.fn()} />);
    const shown = document.querySelector("[data-explain-profile] pre")?.textContent;
    expect(aiService.explainProfileAi).not.toHaveBeenCalled();
    await click(button("Enviar y explicar"));
    expect(vi.mocked(aiService.explainProfileAi).mock.calls[0][0]).toBe(shown);
    expect(document.querySelector("[data-explain-profile] strong")?.textContent).toBe("Todo");
  });

  it("asks to set up the AI when it is off", async () => {
    useAiStore.setState((s) => ({ config: { ...s.config, enabled: false } }));
    await render(<ExplainProfileModal profile={profile} name="orders" onClose={vi.fn()} />);
    expect(button("Enviar y explicar")).toBeUndefined();
    expect(button("Abrir ajustes de IA")).toBeTruthy();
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

  it("masks the chosen columns of a query", async () => {
    vi.mocked(dbService.pickNotebookFolder).mockResolvedValue("/tmp/out");
    vi.mocked(dbService.createNotebook).mockResolvedValue({ notebook_path: "/tmp/out/q.ipynb", data: null });
    const query = { database: "shop", name: "Consulta", query: "SELECT 1", resultColumns: ["id", "contacto"], resultRules: [] };
    await render(<PythonNotebookModal origin={query} onClose={vi.fn()} />);
    await click([...document.querySelectorAll("label")].find((l) => l.textContent?.includes("Enmascarar"))?.querySelector("input"));
    // Asking to mask without choosing anything must not write the data as it is.
    expect((button("Elegir carpeta y crear") as HTMLButtonElement).disabled).toBe(true);
    await click(button("contacto"));
    await click(button("Elegir carpeta y crear"));
    expect(vi.mocked(dbService.createNotebook).mock.calls[0][0].masking?.rules).toEqual([
      { table: "Consulta", column: "contacto", strategy: "hash" },
    ]);
  });
});
