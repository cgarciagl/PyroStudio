// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CreateTableModal } from "../CreateTableModal";
import { DatabaseOperationsTab } from "../DatabaseOperationsTab";
import { DatabaseReportsModal } from "../DatabaseReportsModal";
import { ExcelImportModal } from "../ExcelImportModal";
import { SqlExportModal } from "../SqlExportModal";
import { dbService } from "../../services/tauriDb";
import { useConnectionStore } from "../../stores/connectionStore";
import { useCapabilitiesStore } from "../../stores/capabilitiesStore";
import { usePreferenceStore } from "../../stores/preferenceStore";
import { useSchemaStore } from "../../stores/schemaStore";
import type { DbEngine } from "../../types/database";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("../../services/tauriDb", async (importOriginal) => {
  const { dbService: real } = await importOriginal<typeof import("../../services/tauriDb")>();
  const names = [...Object.keys(real), ...Object.getOwnPropertyNames(Object.getPrototypeOf(real))];
  return { dbService: Object.fromEntries(names.map((name) => [name, vi.fn(async () => null)])) };
});

const summary = {
  database: "shop",
  tables_exported: ["orders"],
  total_tables: 2,
  total_views: 0,
  total_routines: 0,
  total_triggers: 0,
  total_rows_exported: 1234,
  file_path: "/tmp/shop.sql",
  file_size_bytes: 2048,
  duration_ms: 900,
  consistent_snapshot: true,
  binlog_coordinates: "mysql-bin.000003:88",
  non_transactional_tables: ["legacy"],
};

describe("schema dialogs", () => {
  let container: HTMLDivElement;
  let root: Root;
  const onClose = vi.fn();
  const $ = <T extends HTMLElement>(selector: string) => container.querySelector<T>(selector)!;
  const click = (element: HTMLElement) => act(async () => element.click());
  const button = (label: RegExp) => {
    const found = [...container.querySelectorAll<HTMLButtonElement>("button")].find((b) =>
      label.test(b.getAttribute("aria-label") ?? b.textContent?.trim() ?? ""),
    );
    if (!found) throw new Error(`No button ${label}`);
    return found;
  };
  const rows = () =>
    [...container.querySelectorAll("[data-setting-row]")].map((r) => r.querySelector(".font-medium")?.textContent ?? "").join("|");
  const type = (element: HTMLInputElement, value: string) =>
    act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(element, value);
      element.dispatchEvent(new Event("input", { bubbles: true }));
    });
  const escape = () =>
    act(async () => {
      ($("[role=dialog]") ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    });
  const render = async (engine: DbEngine, element: React.ReactElement, features: string[] = []) => {
    useCapabilitiesStore.setState({ engine, capabilities: { engine, features } as never });
    await act(async () => root.render(element));
  };

  beforeEach(() => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    useSchemaStore.setState({
      tables: { shop: [{ name: "orders", rows_count: 7 }, { name: "clients" }, { name: "v_sales", table_type: "VIEW" }] } as never,
      loadSchemaObjects: vi.fn(),
    });
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    container.remove();
    vi.clearAllMocks();
  });

  describe("SqlExportModal", () => {
    const modal = (table?: string) => <SqlExportModal isOpen onClose={onClose} database="shop" table={table} />;
    const openAdvanced = () => click($("[data-advanced] > button"));

    it("sends every option and shows the whole result", async () => {
      vi.mocked(dbService.saveSqlDialog).mockResolvedValue("/tmp/shop.sql");
      vi.mocked(dbService.exportSqlDump).mockResolvedValue(summary as never);
      await render("mysql", modal());
      await openAdvanced();
      expect(rows()).toMatch(/(Vistas|Views).*(Procedimientos|Procedures).*Triggers.*(Borrar cada|Drop each).*INSERT.*(replicación|Replication)/);
      for (const s of container.querySelectorAll<HTMLElement>("[role=switch]")) await click(s);
      await click(button(/^(Guardar archivo|Save .*file)/));
      expect(dbService.exportSqlDump).toHaveBeenCalledWith({
        database: "shop",
        tables: undefined,
        export_mode: "structure_and_data",
        include_drop_table: false,
        include_views: false,
        include_routines: false,
        include_triggers: false,
        insert_batch_size: 250,
        output_file_path: "/tmp/shop.sql",
        include_replication_coordinates: true,
      });
      for (const text of ["/tmp/shop.sql", "mysql-bin.000003:88", "legacy", "2 KB"]) {
        expect($("[data-result]").textContent).toContain(text);
      }
    });

    it("offers only options that change the file", async () => {
      await render("mysql", modal("orders"));
      await openAdvanced();
      expect(rows()).not.toMatch(/Vistas|Views|Procedimientos|Procedures/);
      expect(container.querySelectorAll("[role=switch]")).toHaveLength(3);
      await click(button(/^(Solo datos|Data only)$/i));
      expect(container.querySelectorAll("[role=switch]")).toHaveLength(1);
      await click(button(/^(Solo estructura|Structure only)$/i));
      expect(rows()).not.toMatch(/INSERT/);
      await render("postgres", modal("orders"));
      expect(rows()).not.toMatch(/replicación|Replication/);
    });

    it("copies one table to the clipboard", async () => {
      const writeText = vi.fn(async () => {});
      Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
      vi.mocked(dbService.exportSqlDump).mockResolvedValue({ ...summary, file_path: null, sql_preview: "SELECT 1;" } as never);
      await render("mysql", modal("orders"));
      await click(button(/^(Copiar SQL|Copy SQL)$/));
      expect(vi.mocked(dbService.exportSqlDump).mock.calls[0][0]).toMatchObject({ tables: ["orders"], output_file_path: undefined });
      expect(writeText).toHaveBeenCalledWith("SELECT 1;");
    });

    it("stays open while it exports", async () => {
      let finish = (_: unknown) => {};
      vi.mocked(dbService.exportSqlDump).mockReturnValue(new Promise((resolve) => (finish = resolve)) as never);
      await render("mysql", modal("orders"));
      await click(button(/^(Copiar SQL|Copy SQL)$/));
      await escape();
      expect(onClose).not.toHaveBeenCalled();
      await act(async () => finish({ ...summary, file_path: null }));
      await escape();
      expect(onClose).toHaveBeenCalled();
    });
  });

  describe("CreateTableModal", () => {
    const modal = <CreateTableModal isOpen onClose={onClose} database="shop" onTableCreated={vi.fn()} />;
    const all = ["storageEngines", "collations", "comments"];
    const fields = () => $("[data-create-table-columns] tbody tr").querySelectorAll("input, select").length;

    it("keeps every setting and column action", async () => {
      await render("mysql", modal, all);
      expect($("form").querySelectorAll("[data-create-table-body] > .grid :is(input, select)")).toHaveLength(4);
      expect(container.querySelectorAll("tbody tr")).toHaveLength(4);
      expect(fields()).toBe(8);
      expect(container.querySelectorAll("tbody tr")[1].querySelectorAll("input, select")).toHaveLength(9);
      const first = () => $<HTMLInputElement>("tbody input").value;
      await click(button(/Bajar columna|Move .*down/i));
      expect(first()).not.toBe("id");
      await click(button(/^(Agregar columna|Add column)$/));
      expect(container.querySelectorAll("tbody tr")).toHaveLength(5);
      await click(button(/Quitar columna|Remove column/i));
      expect(container.querySelectorAll("tbody tr")).toHaveLength(4);
    });

    it("hides what the engine does not have", async () => {
      await render("sqlite", modal);
      expect($("form").querySelectorAll("[data-create-table-body] > .grid :is(input, select)")).toHaveLength(1);
      expect(fields()).toBe(7);
    });

    it("shows on request the same SQL it runs", async () => {
      await render("mysql", modal, all);
      await type($<HTMLInputElement>("input[required]"), "invoices");
      expect($("[data-create-table-sql]")).toBeNull();
      await click($("[data-advanced] > button"));
      const sql = $("[data-create-table-sql]").textContent!;
      expect(sql).toContain("`invoices`");
      await act(async () => $("form").dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
      expect(dbService.executeConfirmedQuery).toHaveBeenCalledWith(sql.trim(), "shop");
    });

    it("runs the table and its comments one by one where the driver needs it", async () => {
      vi.mocked(dbService.confirmSqlExecution).mockResolvedValue("token");
      vi.mocked(dbService.executeScript).mockResolvedValue({ success: false, error: "no permission", statements: [], total_time_ms: 1 });
      const connection = useConnectionStore.getState().connectionStatus;
      useConnectionStore.setState({ connectionStatus: { ...connection, config: { engine: "firebird" } as never } });
      const submit = () => act(async () => $("form").dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
      await render("firebird", modal, all);
      await type($<HTMLInputElement>("input[required]"), "INVOICES");
      await submit();
      expect(dbService.executeConfirmedQuery).not.toHaveBeenCalled();
      expect(vi.mocked(dbService.executeScript).mock.calls[0]).toEqual([
        expect.stringMatching(/CREATE TABLE "INVOICES"[\s\S]*"ID" BIGINT[\s\S]*COMMENT ON COLUMN "INVOICES"\."ID"/), "shop", undefined, { confirmationToken: "token" },
      ]);
      expect(container.textContent).toContain("no permission");
      expect(onClose).not.toHaveBeenCalled();
      vi.mocked(dbService.executeScript).mockResolvedValue({ success: true, statements: [], total_time_ms: 1 });
      await submit();
      expect(onClose).toHaveBeenCalled();
      useConnectionStore.setState({ connectionStatus: connection });
    });

    it("closes the key templates before the dialog", async () => {
      await render("mysql", modal, all);
      const menu = button(/Plantillas|templates/i);
      await click(menu);
      expect(menu.getAttribute("aria-expanded")).toBe("true");
      const press = () =>
        act(async () => {
          menu.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
        });
      await press();
      expect(menu.getAttribute("aria-expanded")).toBe("false");
      expect(onClose).not.toHaveBeenCalled();
      await press();
      expect(onClose).toHaveBeenCalled();
    });
  });

  describe("DatabaseOperationsTab", () => {
    const statements = () =>
      [...container.querySelectorAll("[data-operations-controls] button.font-mono")].map((b) => b.textContent);

    it("explains each statement of the engine", async () => {
      const flush = ["FLUSH TABLES", "FLUSH PRIVILEGES", "FLUSH STATUS"];
      const expected: Partial<Record<DbEngine, string[]>> = {
        mysql: [...flush, "ANALYZE TABLE", "OPTIMIZE TABLE", "CHECK TABLE", "CHECKSUM"],
        postgres: ["ANALYZE", "VACUUM", "VACUUM FULL", "REINDEX"],
        oracle: ["GATHER STATS", "REBUILD INDEXES", "SHRINK SPACE", "VALIDATE"],
        firebird: ["SET STATISTICS", "REBUILD INDEXES"],
        sqlserver: ["UPDATE STATISTICS", "REBUILD INDEXES", "DBCC CHECKTABLE"],
      };
      for (const [engine, list] of Object.entries(expected)) {
        await render(engine as DbEngine, <DatabaseOperationsTab database="shop" />);
        expect(statements()).toEqual(list);
      }
    });

    it("runs on one table or on all of them, never on views", async () => {
      vi.mocked(dbService.executeTableOperation).mockResolvedValue({ table: "orders", operation: "ANALYZE", msg_type: "status", msg_text: "OK", duration_ms: 1 } as never);
      await render("mysql", <DatabaseOperationsTab database="shop" />);
      await click(button(/^ANALYZE TABLE$/));
      expect(vi.mocked(dbService.executeTableOperation).mock.calls).toEqual([["shop", "orders", "ANALYZE"]]);
      await click(button(/^(Todas|All) \(2\)$/));
      vi.mocked(dbService.executeTableOperation).mockClear();
      await click(button(/^CHECKSUM$/));
      expect(vi.mocked(dbService.executeTableOperation).mock.calls.map((call) => call[1])).toEqual(["orders", "clients"]);
      await click(button(/^FLUSH STATUS$/));
      expect(dbService.executeMaintenanceFlush).toHaveBeenCalledWith("STATUS");
    });

    it("confirms the heavy rewrite in safe mode", async () => {
      usePreferenceStore.setState({ safeModeEnabled: true });
      await render("mysql", <DatabaseOperationsTab database="shop" />);
      await click(button(/^OPTIMIZE TABLE$/));
      expect(dbService.executeTableOperation).not.toHaveBeenCalled();
    });
  });

  it("closes Import and Reports with Escape", async () => {
    await render("mysql", <ExcelImportModal isOpen onClose={onClose} database="shop" onImportComplete={vi.fn()} />);
    await escape();
    expect(onClose).toHaveBeenCalledTimes(1);
    await render("mysql", <DatabaseReportsModal isOpen onClose={onClose} database="shop" />);
    await escape();
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});
