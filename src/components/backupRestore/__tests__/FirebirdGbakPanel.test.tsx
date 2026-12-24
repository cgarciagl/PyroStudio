// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FirebirdGbakPanel } from "../FirebirdGbakPanel";
import { dbService } from "../../../services/tauriDb";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("../../../services/tauriDb", () => ({
  dbService: {
    firebirdGbakStatus: vi.fn(),
    firebirdGbakBackup: vi.fn(),
    firebirdGbakRestore: vi.fn(),
    cancelFirebirdGbak: vi.fn(),
    saveFirebirdBackupDialog: vi.fn(),
    openFirebirdBackupDialog: vi.fn(),
    pickGbakExecutableDialog: vi.fn(),
  },
}));

const found = { found: true, executable: "/opt/firebird/bin/gbak", version: "gbak version LI-V5.0", error: null };

describe("FirebirdGbakPanel", () => {
  let container: HTMLDivElement;
  let root: Root;
  let footer: HTMLDivElement;

  const render = (tab: "backup" | "restore") =>
    act(async () => {
      root.render(<FirebirdGbakPanel tab={tab} database="pyro" onBusyChange={() => {}} footer={footer} onClose={() => {}} />);
    });
  const button = (label: RegExp) =>
    [...document.querySelectorAll<HTMLButtonElement>("button")].find((el) => label.test(el.textContent ?? ""))!;
  const setInput = async (input: HTMLInputElement, value: string) => {
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    await act(async () => {
      setter.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };

  beforeEach(() => {
    localStorage.clear();
    vi.mocked(dbService.firebirdGbakStatus).mockResolvedValue(found);
    container = document.createElement("div");
    footer = document.createElement("div");
    document.body.append(container, footer);
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
    footer.remove();
    vi.clearAllMocks();
  });

  it("disables the backup until gbak is found and a file is chosen", async () => {
    vi.mocked(dbService.firebirdGbakStatus).mockResolvedValue({
      found: false,
      executable: null,
      version: null,
      error: "No se encontró gbak.",
    });
    await render("backup");
    expect(container.textContent).toContain("No se encontró gbak.");
    expect(button(/^Crear respaldo$|^Create backup$/).disabled).toBe(true);
  });

  it("runs a client-mode backup with the chosen file", async () => {
    vi.mocked(dbService.saveFirebirdBackupDialog).mockResolvedValue("/tmp/pyro.fbk");
    vi.mocked(dbService.firebirdGbakBackup).mockResolvedValue({
      success: true,
      cancelled: false,
      exitCode: 0,
      durationMs: 1200,
      fileSize: 2048,
      error: null,
      log: [],
      gbakVersion: "5.0",
    });
    await render("backup");
    await act(async () => button(/Examinar|Browse/).click());
    // The second Browse button is the file picker (the first picks gbak).
    const browse = [...container.querySelectorAll<HTMLButtonElement>("button")].filter((el) =>
      /Examinar|Browse/.test(el.textContent ?? ""),
    );
    await act(async () => browse[1].click());
    await act(async () => button(/^Crear respaldo$|^Create backup$/).click());
    expect(dbService.firebirdGbakBackup).toHaveBeenCalledWith(
      expect.objectContaining({ filePath: "/tmp/pyro.fbk", location: "local", skipGarbageCollection: false }),
    );
    expect(container.textContent).toMatch(/1\.2 s/);
    // Above the form, not below the fold.
    expect(container.textContent!.indexOf("1.2 s")).toBeLessThan(container.textContent!.indexOf("gbak"));
  });

  it("says what is missing, and points to the setting when the target exists", async () => {
    vi.mocked(dbService.firebirdGbakRestore).mockResolvedValue({
      success: false,
      cancelled: false,
      exitCode: 1,
      durationMs: 50,
      fileSize: null,
      error: "gbak: ERROR:database /data/copy.fdb already exists. To replace it, use the -REP switch",
      log: [],
      gbakVersion: "5.0",
    });
    await render("restore");
    const hint = () => footer.querySelector("[data-backup-hint]")!.textContent;
    expect(hint()).toMatch(/Elige el archivo|Choose the file/);
    await act(async () => button(/servidor|server/i).click());
    expect(hint()).toMatch(/en el servidor|on the server/);
    await setInput(container.querySelector<HTMLInputElement>("#gbak-file")!, "/srv/pyro.fbk");
    await setInput(container.querySelector<HTMLInputElement>("#gbak-target")!, "/data/copy.fdb");
    expect(hint()).toBe("");
    await act(async () => button(/^Restaurar$|^Restore$/).click());
    expect(container.textContent).toMatch(/\/data\/copy\.fdb (ya existe|already exists)\. (Activa|Turn on)/);
    expect(container.textContent).not.toContain("-REP");
  });

  it("asks before replacing an existing database", async () => {
    await render("restore");
    await act(async () => button(/servidor|server/i).click());
    await setInput(container.querySelector<HTMLInputElement>("#gbak-file")!, "/srv/pyro.fbk");
    await setInput(container.querySelector<HTMLInputElement>("#gbak-target")!, "/data/copy.fdb");
    const replace = container.querySelector<HTMLElement>('[role="switch"]')!;
    await act(async () => replace.click());
    await act(async () => button(/^Restaurar$|^Restore$/).click());
    expect(dbService.firebirdGbakRestore).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("/data/copy.fdb");
  });
});
