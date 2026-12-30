// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BackupRestoreModal } from "../BackupRestoreModal";
import { dbService } from "../../services/tauriDb";
import { useCapabilitiesStore } from "../../stores/capabilitiesStore";
import { useSchemaStore } from "../../stores/schemaStore";
import { useUIStore } from "../../stores/uiStore";
import type { DbEngine } from "../../types/database";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("../../services/tauriDb", async (importOriginal) => {
  const { dbService: real } = await importOriginal<typeof import("../../services/tauriDb")>();
  const mocked = Object.fromEntries(
    [...Object.keys(real), ...Object.getOwnPropertyNames(Object.getPrototypeOf(real))].map((name) => [name, vi.fn(async () => null)]),
  );
  return { dbService: mocked };
});

const summary = {
  backup_id: "b1",
  directory: "/backups/shop_manual_1",
  base_backup_dir: "/backups/base",
  database: "shop",
  compression: "zstd",
  total_tables: 2,
  total_views: 0,
  total_chunks: 3,
  total_rows: 10,
  total_compressed_bytes: 100,
  total_uncompressed_bytes: 400,
  duration_ms: 1500,
  consistent_snapshot: true,
  non_transactional_tables: [],
  warnings: [],
};

describe("BackupRestoreModal", () => {
  let container: HTMLDivElement;
  let root: Root;
  const $ = <T extends HTMLElement>(selector: string) => container.querySelector<T>(selector)!;
  const click = (element: HTMLElement) => act(async () => element.click());
  const button = (label: RegExp) => {
    const found = [...container.querySelectorAll<HTMLButtonElement>("button")].find((b) =>
      label.test(b.getAttribute("aria-label") ?? b.textContent?.trim() ?? ""),
    );
    if (!found) throw new Error(`No button ${label}`);
    return found;
  };
  /** Titles of the visible rows: what the user can set. */
  const rows = () =>
    [...container.querySelectorAll("[data-setting-row]")].map((r) => r.querySelector(".font-medium")?.textContent ?? "");
  const has = (...wanted: RegExp[]) => {
    const text = rows().join("|");
    for (const w of wanted) expect(text).toMatch(w);
  };
  const lacks = (...unwanted: RegExp[]) => {
    const text = rows().join("|");
    for (const w of unwanted) expect(text).not.toMatch(w);
  };
  const open = async (engine: DbEngine, tab: "backup" | "restore" = "backup") => {
    const features = engine === "mysql" || engine === "postgres" ? ["scheduledBackups"] : [];
    useCapabilitiesStore.setState({ engine, capabilities: { engine, features } as never });
    vi.mocked(dbService.getBackupProfiles).mockResolvedValue([]);
    vi.mocked(dbService.getBackupHistory).mockResolvedValue([]);
    useSchemaStore.setState({
      databases: [{ name: "shop" }, { name: "crm" }] as never,
      selectedDatabase: "shop",
      tables: { shop: [{ name: "orders" }, { name: "clients" }] } as never,
      loadDatabases: vi.fn(),
      loadSchemaObjects: vi.fn(),
    });
    await act(async () => root.render(<BackupRestoreModal />));
    await act(async () => useUIStore.getState().openBackupRestoreModal({ targetDatabase: "shop", tab }));
  };
  const sections = () => [...container.querySelectorAll("nav [data-section]")].map((s) => s.getAttribute("data-section"));
  const openAdvanced = () => click($("[data-advanced] > button"));

  const NAMES = {
    database: /Base de datos|Database/,
    tables: /Tablas|Tables/,
    content: /Contenido|Content/,
    format: /Formato|Format/,
    views: /Vistas|Views/,
    routines: /Procedimientos|Procedures/,
    triggers: /Triggers/,
    createDb: /Crear la base|Create the database/,
    dropTable: /Borrar cada tabla|Drop each table/,
    insert: /Filas por INSERT|Rows per INSERT/,
    replication: /replicación|Replication coordinates/,
    destination: /Carpeta de destino|Destination folder/,
    copyType: /Tipo de copia|Copy type/,
    base: /Respaldo base|Base backup/,
    compression: /Compresión|Compression/,
    level: /Nivel de compresión|Compression level/,
    chunk: /Filas por bloque|Rows per chunk/,
    binlog: /Binlog/,
  };

  beforeEach(() => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
  });
  afterEach(async () => {
    await act(async () => useUIStore.getState().closeBackupRestoreModal());
    await act(async () => root.unmount());
    container.remove();
    vi.clearAllMocks();
  });

  it("offers the sections each engine supports", async () => {
    await open("mysql");
    expect(sections()).toEqual(["backup", "restore", "profiles", "history", "verify"]);
    await open("postgres");
    expect(sections()).toEqual(["backup", "restore", "profiles", "history"]);
    for (const engine of ["sqlite", "oracle", "sqlserver", "firebird"] as const) {
      await open(engine);
      expect(sections()).toEqual(["backup", "restore"]);
    }
  });

  it("keeps every option of the SQL file, the rare ones under Advanced", async () => {
    await open("mysql");
    has(NAMES.database, NAMES.tables, NAMES.content, NAMES.format);
    lacks(NAMES.triggers, NAMES.insert);
    await openAdvanced();
    has(NAMES.views, NAMES.routines, NAMES.triggers, NAMES.createDb, NAMES.dropTable, NAMES.insert, NAMES.replication);
    lacks(NAMES.compression, NAMES.chunk);

    await click(button(/^(Solo datos|Data only)$/i));
    lacks(NAMES.views, NAMES.triggers, NAMES.dropTable);
    await click(button(/^(Solo estructura|Structure only)$/i));
    lacks(NAMES.insert);
  });

  it("shows only what each kind of folder copy uses", async () => {
    await open("mysql");
    await openAdvanced();
    await click(button(/^(Carpeta comprimida|Compressed folder)$/));
    has(NAMES.destination, NAMES.copyType, NAMES.compression, NAMES.level, NAMES.chunk, NAMES.views, NAMES.replication);
    lacks(NAMES.base, NAMES.createDb, NAMES.dropTable, NAMES.insert);

    await click(button(/^(Diferencial|Differential)$/));
    has(NAMES.base, NAMES.tables);
    lacks(NAMES.content);
    expect($("[data-backup-hint]").textContent).toMatch(/respaldo base|base backup/);
    expect($<HTMLButtonElement>("[data-backup-action]").disabled).toBe(true);

    await click(button(/^Incremental$/));
    has(NAMES.base, NAMES.binlog, NAMES.compression);
    lacks(NAMES.tables, NAMES.content, NAMES.level, NAMES.triggers);
    expect(dbService.checkBinlogRequirements).toHaveBeenCalled();
  });

  it("sends a folder backup with the names the backend reads and opens its verification", async () => {
    vi.mocked(dbService.pickBackupDirectoryDialog).mockResolvedValue("/backups");
    vi.mocked(dbService.executeDirectoryBackup).mockResolvedValue(summary as never);
    await open("mysql");
    await click(button(/^(Carpeta comprimida|Compressed folder)$/));
    await click(button(/^(Completa|Full)$/));
    await click(button(/^(Solo estructura|Structure only)$/i));
    await click($("[data-backup-action]"));
    expect(dbService.executeDirectoryBackup).toHaveBeenCalledWith({
      database: "shop",
      output_dir: "/backups",
      backup_type: "full",
      base_backup_dir: undefined,
      compression: "zstd",
      chunk_size_rows: 50000,
      zstd_level: 3,
      tables: undefined,
      structure_only: true,
      include_views: true,
      include_routines: true,
      include_triggers: true,
      include_replication_coordinates: false,
    });
    expect($("[data-result]").textContent).toContain("/backups/shop_manual_1");

    vi.mocked(dbService.verifyDirectoryBackup).mockResolvedValue({
      valid: false,
      total_files: 3,
      verified_files: 1,
      corrupted_files: ["data/a.zst"],
      missing_files: ["schema/b.sql"],
      decompression_errors: [],
      errors: ["detail of a.zst"],
    });
    await click(button(/^(Verificar integridad|Verify integrity)$/i));
    await click($("[data-backup-action]"));
    expect(dbService.verifyDirectoryBackup).toHaveBeenCalledWith("/backups/shop_manual_1");
    for (const text of ["data/a.zst", "schema/b.sql", "detail of a.zst"]) {
      expect($("[data-result]").textContent).toContain(text);
    }
  });

  it("never carries the folder format over to an engine without it", async () => {
    await open("mysql");
    await click(button(/^(Carpeta comprimida|Compressed folder)$/));
    vi.mocked(dbService.saveSqlDialog).mockResolvedValue("/x.sql");
    await open("postgres");
    lacks(NAMES.destination);
    await click($("[data-backup-action]"));
    expect(dbService.exportSqlDump).toHaveBeenCalled();
    expect(dbService.executeDirectoryBackup).not.toHaveBeenCalled();
  });

  it("restores to an existing database only after confirming", async () => {
    vi.mocked(dbService.openSqlDialog).mockResolvedValue("/dump.sql");
    await open("mysql", "restore");
    expect($<HTMLButtonElement>("[data-backup-action]").disabled).toBe(true);
    has(/Ignorar las llaves|Ignore foreign/, /primer error|first error/);
    await click(button(/(Archivo|File)$/));
    await click($("[data-backup-action]"));
    expect(dbService.executeSqlRestore).not.toHaveBeenCalled();
    await act(async () => useUIStore.getState().activeDialog?.onConfirm?.());
    expect(dbService.executeSqlRestore).toHaveBeenCalledWith({
      file_path: "/dump.sql",
      target_database: "shop",
      create_database_if_not_exists: false,
      stop_on_error: false,
      disable_foreign_keys: true,
    });
  });

  it("asks before restoring to a \"new\" database that is already there", async () => {
    vi.mocked(dbService.openSqlDialog).mockResolvedValue("/dump.sql");
    await open("mysql", "restore");
    await click(button(/(Archivo|File)$/));
    await click(button(/^(Nueva|Base nueva|New).*$/));
    const input = $<HTMLInputElement>("input[type=text]");
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "CRM");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await click($("[data-backup-action]"));
    expect(dbService.executeSqlRestore).not.toHaveBeenCalled();
    expect(useUIStore.getState().activeDialog).toBeTruthy();
  });

  it("restores a folder alone or with its incrementals", async () => {
    await open("mysql", "restore");
    await click(button(/^(Carpeta comprimida|Compressed folder)$/));
    has(/Carpeta del respaldo|Backup folder/, NAMES.base);
    await click(button(/^(Con incrementales|With incrementals)$/));
    has(NAMES.base, /incrementales|Incremental/);
    await click(button(/^(Base nueva|New database)$/));
    has(/Nombre de la base nueva|New database name/);
  });

  it("does not create databases when restoring in Oracle", async () => {
    await open("oracle", "restore");
    expect(() => button(/^(Base nueva|New database)$/)).toThrow();
  });

  it("asks for the base folder of a differential profile and has one Save button", async () => {
    vi.mocked(dbService.pickBackupDirectoryDialog).mockResolvedValue("/base");
    await open("mysql");
    await click($("[data-section=profiles]"));
    expect([...container.querySelectorAll("button")].filter((b) => /perfil|profile/i.test(b.textContent ?? ""))).toHaveLength(1);
    await click(button(/primer perfil|first profile/i));
    has(/Nombre del perfil|Profile name/i, NAMES.destination, /automáticamente|automatically/, /Frecuencia|Frequency/);
    has(NAMES.format, NAMES.compression, NAMES.copyType, /Copias más recientes|Most recent copies/, /Antigüedad|Maximum age/);
    lacks(NAMES.base);
    const mode = container.querySelector<HTMLSelectElement>('select:has(option[value="differential"])')!;
    await act(async () => {
      mode.value = "differential";
      mode.dispatchEvent(new Event("change", { bubbles: true }));
    });
    has(NAMES.base);
    expect([...container.querySelectorAll("button")].filter((b) => /Guardar|Save/.test(b.textContent ?? ""))).toHaveLength(1);
  });

  it("does not lose changes, nor reopen a saved profile, when the folder dialog answers late", async () => {
    await open("mysql");
    await click($("[data-section=profiles]"));
    await click(button(/primer perfil|first profile/i));
    const type = async (value: string) => {
      const input = $<HTMLInputElement>("[data-profile-editor] input");
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
    };
    const pick = async () => {
      let answer!: (dir: string) => void;
      vi.mocked(dbService.pickBackupDirectoryDialog).mockReturnValue(new Promise((resolve) => (answer = resolve)));
      await click(button(/^(Elegir|Choose|Browse)/));
      return (dir: string) => act(async () => answer(dir));
    };

    const first = await pick();
    await type("Nightly");
    await first("/first");
    expect($<HTMLInputElement>("[data-profile-editor] input").value).toBe("Nightly");
    expect($("[data-profile-editor]").textContent).toContain("/first");

    const second = await pick();
    await click(button(/^(Guardar perfil|Save profile)$/));
    expect(dbService.saveBackupProfile).toHaveBeenCalled();
    await second("/second");
    expect($("[data-profile-editor]")).toBeNull();
  });
});
