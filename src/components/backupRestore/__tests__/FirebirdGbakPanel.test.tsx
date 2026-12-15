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

  const render = (tab: "backup" | "restore") =>
    act(async () => {
      root.render(<FirebirdGbakPanel tab={tab} database="pyro" onBusyChange={() => {}} />);
    });
  const button = (label: RegExp) =>
    [...container.querySelectorAll<HTMLButtonElement>("button")].find((el) => label.test(el.textContent ?? ""))!;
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
    document.body.appendChild(container);
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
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
    expect(button(/Respaldar|Back up/).disabled).toBe(true);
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
    await act(async () => button(/Respaldar|Back up/).click());
    expect(dbService.firebirdGbakBackup).toHaveBeenCalledWith(
      expect.objectContaining({ filePath: "/tmp/pyro.fbk", location: "local", skipGarbageCollection: false }),
    );
    expect(container.textContent).toMatch(/1\.2 s/);
  });

  it("asks before replacing an existing database", async () => {
    await render("restore");
    const radios = container.querySelectorAll<HTMLInputElement>('input[type="radio"]');
    await act(async () => radios[1].click());
    await setInput(container.querySelector<HTMLInputElement>("#gbak-file")!, "/srv/pyro.fbk");
    await setInput(container.querySelector<HTMLInputElement>("#gbak-target")!, "/data/copy.fdb");
    const replace = [...container.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')][0];
    await act(async () => replace.click());
    await act(async () => button(/^Restaurar$|^Restore$/).click());
    expect(dbService.firebirdGbakRestore).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("/data/copy.fdb");
  });
});
