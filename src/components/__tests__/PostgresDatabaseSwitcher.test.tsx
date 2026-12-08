// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PostgresDatabaseSwitcher } from "../PostgresDatabaseSwitcher";
import { dbService } from "../../services/tauriDb";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("../../services/tauriDb", () => ({
  dbService: { listPostgresDatabases: vi.fn() },
}));

describe("PostgresDatabaseSwitcher", () => {
  let container: HTMLDivElement;
  let root: Root;
  const onSwitch = vi.fn();

  const render = (currentDatabase: string) =>
    act(async () => {
      root.render(
        <PostgresDatabaseSwitcher
          currentDatabase={currentDatabase}
          connectionKey="perfil|localhost|5432|pyro"
          isSwitching={false}
          onSwitchDatabase={onSwitch}
        />,
      );
    });
  const toggle = () => container.querySelector<HTMLButtonElement>("[data-pg-database-switcher] > button")!;
  const option = (name: string) =>
    [...container.querySelectorAll<HTMLButtonElement>('[role="option"]')].find(
      (el) => el.textContent === name,
    )!;
  const openList = async () => {
    await act(async () => toggle().click());
    await act(async () => Promise.resolve());
  };

  beforeEach(() => {
    vi.mocked(dbService.listPostgresDatabases).mockImplementation(async () => ({
      current_database: "ventas",
      databases: ["inventario", "ventas"],
    }));
    onSwitch.mockReset();
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
  });

  it("shows the new database after a switch and lets the user switch back", async () => {
    await render("ventas");
    await openList();
    await act(async () => option("inventario").click());
    expect(onSwitch).toHaveBeenCalledWith("inventario");

    // The parent now reports the new database; the server agrees.
    vi.mocked(dbService.listPostgresDatabases).mockImplementation(async () => ({
      current_database: "inventario",
      databases: ["inventario", "ventas"],
    }));
    await render("inventario");
    expect(toggle().textContent).toContain("inventario");

    await openList();
    expect(option("inventario").getAttribute("aria-selected")).toBe("true");
    await act(async () => option("ventas").click());
    expect(onSwitch).toHaveBeenLastCalledWith("ventas");
  });

  it("ignores selecting the database that is already active", async () => {
    await render("ventas");
    await openList();
    await act(async () => option("ventas").click());
    expect(onSwitch).not.toHaveBeenCalled();
  });
});
