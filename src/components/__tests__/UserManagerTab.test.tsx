// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { UserManagerTab } from "../UserManagerTab";
import { DEFAULT_ATTRIBUTES } from "../userManager/permissions";
import { dbService } from "../../services/tauriDb";
import { useCapabilitiesStore } from "../../stores/capabilitiesStore";
import type { DbEngine, UserPermissions } from "../../types/database";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("../../services/tauriDb", () => ({
  dbService: {
    listDatabaseUsers: vi.fn(),
    listDatabases: vi.fn(async () => [{ name: "shop" }, { name: "crm" }]),
    listTables: vi.fn(async () => [{ name: "orders" }]),
    getUserPermissions: vi.fn(),
    planUserChanges: vi.fn(async () => ["GRANT X"]),
    saveUserPermissions: vi.fn(),
    deleteUser: vi.fn(),
  },
}));

const permissions: UserPermissions = {
  user: "app",
  host: "%",
  attributes: { ...DEFAULT_ATTRIBUTES },
  grants: [
    { scope: { kind: "global" }, privileges: [], with_grant_option: false },
    { scope: { kind: "database", database: "shop" }, privileges: ["SELECT", "INSERT"], with_grant_option: true },
  ],
  roles: [{ name: "auditor", host: "%" }],
  unmanaged_grants: ["GRANT PROXY ON x TO y"],
  raw_grants: [],
};

describe("UserManagerTab", () => {
  let container: HTMLDivElement;
  let root: Root;
  const $ = <T extends HTMLElement>(selector: string) => container.querySelector<T>(selector)!;
  const click = (element: HTMLElement) => act(async () => element.click());
  const labels = () =>
    [...container.querySelectorAll("[data-region=account-detail] :is(input, select, [role=switch])")].map(
      (el) => el.getAttribute("aria-label") ?? el.closest("label")?.textContent ?? "",
    );
  const open = async (engine: DbEngine, host = "%") => {
    useCapabilitiesStore.setState({ engine, capabilities: null });
    vi.mocked(dbService.listDatabaseUsers).mockResolvedValue([
      { user: "app", host, account_locked: true, password_expired: true },
    ] as never);
    vi.mocked(dbService.getUserPermissions).mockResolvedValue({ ...permissions, host });
    await act(async () => root.render(<UserManagerTab database="crm" />));
    await click($("[role=option]"));
  };

  beforeEach(() => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    container.remove();
    vi.clearAllMocks();
  });

  it("opens on the scope where the account has privileges and sums up each one", async () => {
    await open("mysql");
    expect($("[data-scope='shop.*']").getAttribute("aria-pressed")).toBe("true");
    expect($("[data-scope='shop.*']").textContent).toContain("SELECT, INSERT");
    expect($("[data-scope='*.*']").getAttribute("aria-pressed")).toBe("false");
    const checked = [...container.querySelectorAll<HTMLInputElement>("[data-category] input:checked")];
    expect(checked.map((input) => input.closest("label")!.textContent)).toEqual(["SELECT", "INSERT"]);
  });

  it("keeps the account chosen last when an earlier one answers late", async () => {
    useCapabilitiesStore.setState({ engine: "mysql", capabilities: null });
    vi.mocked(dbService.listDatabaseUsers).mockResolvedValue([
      { user: "slow", host: "%" },
      { user: "app", host: "%" },
    ] as never);
    let answer: (value: UserPermissions) => void = () => {};
    vi.mocked(dbService.getUserPermissions).mockImplementation((user) =>
      user === "slow" ? new Promise((resolve) => (answer = resolve)) : Promise.resolve(permissions),
    );
    await act(async () => root.render(<UserManagerTab database="crm" />));
    const [slow, app] = container.querySelectorAll<HTMLElement>("[role=option]");
    await click(slow);
    await click(app);
    await act(async () => answer({ ...permissions, user: "slow", grants: [] }));
    expect($("[data-scope='shop.*']").textContent).toContain("SELECT, INSERT");
  });

  it("puts what the account can do before how it logs in", async () => {
    await open("mysql");
    expect([...container.querySelectorAll("[data-section]")].map((el) => el.getAttribute("data-section"))).toEqual([
      "privileges",
      "roles",
      "authentication",
      "limits",
      "unmanaged-grants",
    ]);
  });

  it("keeps every setting of an existing account", async () => {
    await open("mysql");
    const text = labels().join("|");
    for (const wanted of [
      /otorgarlos|grant them/i,
      /rol o rol@host|role or role@host/i,
      /Cambiar contraseña|Change password/,
      /Bloquear la cuenta|Lock the account/,
      /Pedir una contraseña nueva|Require a new password/,
      /Caducidad|expir/i,
      /Conexión cifrada|Encrypted/i,
      /Consultas por hora|Queries per hour/i,
      /Actualizaciones por hora|Updates per hour/i,
      /Conexiones por hora|Connections per hour/i,
      /Conexiones simultáneas|Simultaneous|Concurrent/i,
    ]) {
      expect(text).toMatch(wanted);
    }
    expect(container.textContent).toContain("auditor@%");
    expect(container.textContent).toContain("GRANT PROXY ON x TO y");
  });

  it("only offers what each engine has", async () => {
    await open("firebird", "");
    expect($("[data-section=limits]")).toBeNull();
    expect(labels().join("|")).not.toMatch(/Caducidad|expir|cifrada|encrypted/i);
    await act(async () => root.unmount());
    root = createRoot(container);
    await open("postgres", "");
    expect(container.querySelectorAll("[data-section=limits] input")).toHaveLength(1);
  });

  it("adds a scope with the current database and removes it again", async () => {
    await open("mysql");
    const add = () =>
      [...container.querySelectorAll<HTMLButtonElement>("[data-section=privileges] button")].find((b) =>
        /^\s*(Agregar otro ámbito|Add another scope)/.test(b.textContent ?? ""),
      )!;
    await click(add());
    await click($("[data-add-scope] button:last-child"));
    expect($("[data-scope='crm.*']").getAttribute("aria-pressed")).toBe("true");
    const remove = [...container.querySelectorAll<HTMLButtonElement>("button")].find((b) =>
      /Quitar ámbito|Remove scope/.test(b.textContent ?? ""),
    )!;
    await click(remove);
    expect($("[data-scope='crm.*']")).toBeNull();
    expect($("[data-scope='shop.*']").getAttribute("aria-pressed")).toBe("true");
  });

  it("asks for the identity first in a new account", async () => {
    await open("mysql");
    await click([...container.querySelectorAll<HTMLButtonElement>("[data-region=accounts] button")][1]);
    expect(container.querySelector("[data-section]")!.getAttribute("data-section")).toBe("identity");
    expect(container.querySelectorAll("[data-section=identity] :is(input, select)")).toHaveLength(4);
  });
});
