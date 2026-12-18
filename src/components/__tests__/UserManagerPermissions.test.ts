import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import type { PrivilegeScope, ScopeGrant, UserPermissions } from "../../types/database";
import {
  ALL_PRIVILEGES,
  DEFAULT_ATTRIBUTES,
  draftFrom,
  dropUserSql,
  effectivePrivileges,
  isDraftDirty,
  joinPlan,
  listScopes,
  newUserDraft,
  parseRoleInput,
  privilegesForScope,
  readOnlyPrivileges,
  scopeLabel,
  setScopePrivileges,
  toChangeRequest,
  togglePrivilege,
  validateNewAccount,
} from "../userManager/permissions";

const shop: PrivilegeScope = { kind: "database", database: "shop" };
const perms = (grants: ScopeGrant[] = []): UserPermissions => ({
  user: "ana",
  host: "%",
  attributes: { ...DEFAULT_ATTRIBUTES },
  grants,
  roles: [],
  unmanaged_grants: [],
  raw_grants: [],
});

describe("matriz de privilegios", () => {
  it("solo ofrece privilegios administrativos en el ámbito global", () => {
    expect(privilegesForScope("global")).toContain("PROCESS");
    expect(privilegesForScope("database")).not.toContain("PROCESS");
    expect(privilegesForScope("table")).not.toContain("EXECUTE");
    expect(privilegesForScope("table")).toContain("SELECT");
  });

  it("marca y desmarca un privilegio conservando el orden del catálogo", () => {
    let grants = togglePrivilege([], shop, "UPDATE");
    grants = togglePrivilege(grants, shop, "SELECT");
    expect(grants[0].privileges).toEqual(["SELECT", "UPDATE"]);
    grants = togglePrivilege(grants, shop, "UPDATE");
    expect(grants[0].privileges).toEqual(["SELECT"]);
  });

  it("al desmarcar dentro de ALL PRIVILEGES lo expande a la lista explícita", () => {
    const grants = setScopePrivileges([], shop, [ALL_PRIVILEGES]);
    expect(effectivePrivileges(grants[0], "database").has("DROP")).toBe(true);
    const next = togglePrivilege(grants, shop, "DROP");
    expect(next[0].privileges).not.toContain(ALL_PRIVILEGES);
    expect(next[0].privileges).not.toContain("DROP");
    expect(next[0].privileges).toContain("SELECT");
  });

  it("lista el ámbito global primero y luego los ámbitos con privilegios", () => {
    const scopes = listScopes([
      { scope: { kind: "table", database: "shop", table: "orders" }, privileges: ["SELECT"], with_grant_option: false },
      { scope: shop, privileges: ["SELECT"], with_grant_option: false },
    ]);
    expect(scopes.map((s) => s.kind)).toEqual(["global", "database", "table"]);
  });
});

describe("borrador de cuenta", () => {
  it("no se considera modificado si solo se añade un ámbito vacío", () => {
    const original = perms();
    const draft = draftFrom(original);
    draft.grants = setScopePrivileges(draft.grants, shop, []);
    expect(isDraftDirty(original, draft)).toBe(false);
    expect(toChangeRequest(draft).grants).toEqual([]);
  });

  it("detecta cambios en privilegios, atributos, roles y contraseña", () => {
    const original = perms([{ scope: shop, privileges: ["SELECT"], with_grant_option: false }]);
    const changed = (edit: (d: ReturnType<typeof draftFrom>) => void) => {
      const d = draftFrom(original);
      edit(d);
      return isDraftDirty(original, d);
    };
    expect(changed((d) => (d.grants = togglePrivilege(d.grants, shop, "INSERT")))).toBe(true);
    expect(changed((d) => (d.attributes.account_locked = true))).toBe(true);
    expect(changed((d) => (d.roles = [{ name: "reader", host: null }]))).toBe(true);
    expect(changed((d) => (d.newPassword = "x"))).toBe(true);
    expect(changed(() => {})).toBe(false);
  });

  it("valida el formulario de cuenta nueva", () => {
    const draft = newUserDraft();
    expect(validateNewAccount(draft, [])).toMatch(/usuario/);
    draft.user = "ana";
    expect(validateNewAccount(draft, [{ user: "ana", host: "%" }])).toMatch(/ya existe/);
    expect(validateNewAccount(draft, [])).toMatch(/contraseña/);
    draft.create!.password = "secreta";
    expect(validateNewAccount(draft, [])).toBeNull();
    expect(toChangeRequest(draft).create).toEqual({ password: "secreta", plugin: null });
  });

  it("interpreta roles con y sin host", () => {
    expect(parseRoleInput("reader")).toEqual({ name: "reader", host: null });
    expect(parseRoleInput("app@%")).toEqual({ name: "app", host: "%" });
    expect(parseRoleInput("  ")).toBeNull();
  });
});

describe("SQL de confirmación", () => {
  it("escapa DROP USER igual que el backend", () => {
    expect(dropUserSql("o'brien", "%")).toBe("DROP USER 'o\\'brien'@'%';");
  });

  it("une el plan con punto y coma por sentencia", () => {
    expect(joinPlan(["REVOKE A", "GRANT B"])).toBe("REVOKE A;\nGRANT B;");
  });

  it("la pestaña nunca usa diálogos nativos y confirma antes de aplicar", () => {
    const source = fs.readFileSync(path.resolve(__dirname, "..", "UserManagerTab.tsx"), "utf8");
    expect(source).not.toMatch(/\b(alert|confirm|prompt)\(/);
    expect(source).toContain("saveUserPermissions(toChangeRequest(draft), joinPlan(preview))");
    expect(source).toContain("showConfirm");
  });
});

describe("PostgreSQL roles", () => {
  it("offers role attributes, schema and table privileges per scope", () => {
    expect(privilegesForScope("global", "postgres")).toEqual([
      "SUPERUSER",
      "CREATEDB",
      "CREATEROLE",
      "REPLICATION",
      "BYPASSRLS",
    ]);
    expect(privilegesForScope("database", "postgres")).toEqual(["USAGE", "CREATE"]);
    expect(privilegesForScope("table", "postgres")).toContain("TRUNCATE");
    expect(readOnlyPrivileges("database", "postgres")).toEqual(["USAGE"]);
    expect(readOnlyPrivileges("table", "postgres")).toEqual(["SELECT"]);
  });

  it("toggles against the PostgreSQL catalogue", () => {
    const schema: PrivilegeScope = { kind: "database", database: "public" };
    const grants = togglePrivilege([], schema, "USAGE", "postgres");
    expect(effectivePrivileges(grants[0], "database", "postgres")).toEqual(new Set(["USAGE"]));
  });

  it("creates roles without a host and drops them by name", () => {
    const draft = newUserDraft("postgres");
    expect(draft.host).toBe("");
    expect(validateNewAccount({ ...draft, user: "app" }, [], "postgres")).not.toBeNull();
    const group = { ...draft, user: "readers", attributes: { ...draft.attributes, account_locked: true } };
    expect(validateNewAccount(group, [], "postgres")).toBeNull();
    expect(dropUserSql('we"ird', "", "postgres")).toBe(
      'REASSIGN OWNED BY "we""ird" TO CURRENT_USER;\nDROP OWNED BY "we""ird";\nDROP ROLE "we""ird";',
    );
  });
});

describe("Firebird users", () => {
  it("offers DDL privileges globally and table privileges per table", () => {
    const global = privilegesForScope("global", "firebird");
    expect(global).toContain("ADMIN ROLE");
    expect(global).toContain("CREATE TABLE");
    expect(global).toContain("DROP ANY SEQUENCE");
    expect(global).toHaveLength(28);
    expect(privilegesForScope("table", "firebird")).toEqual(["SELECT", "INSERT", "UPDATE", "DELETE", "REFERENCES"]);
    expect(privilegesForScope("database", "firebird")).toEqual([]);
    expect(readOnlyPrivileges("table", "firebird")).toEqual(["SELECT"]);
  });

  it("has no host and revokes every grant before dropping", () => {
    const draft = newUserDraft("firebird");
    expect(draft.host).toBe("");
    expect(validateNewAccount({ ...draft, user: "APP", create: { password: "x", plugin: "" } }, [], "firebird")).toBeNull();
    expect(dropUserSql("ana", "", "firebird")).toBe('REVOKE ALL ON ALL FROM USER "ana";\nDROP USER "ana";');
  });
});

describe("SQL Server accounts", () => {
  it("lists the privileges the backend applies on each scope", () => {
    expect(privilegesForScope("table", "sqlserver")).toEqual([
      "SELECT",
      "INSERT",
      "UPDATE",
      "DELETE",
      "REFERENCES",
      "VIEW DEFINITION",
      "ALTER",
      "CONTROL",
    ]);
    expect(privilegesForScope("database", "sqlserver")).toContain("EXECUTE");
    expect(privilegesForScope("global", "sqlserver")).toContain("CREATE TABLE");
    expect(privilegesForScope("global", "sqlserver")).toHaveLength(17);
    expect(privilegesForScope("global", "sqlserver")).not.toContain("LOCK TABLES");
  });

  it("has no host, an optional password and drops only the database user", () => {
    const draft = newUserDraft("sqlserver");
    expect(draft.host).toBe("");
    expect(validateNewAccount({ ...draft, user: "app" }, [], "sqlserver")).toBeNull();
    expect(dropUserSql("we]ird", "", "sqlserver")).toBe("DROP USER IF EXISTS [we]]ird];");
    expect(scopeLabel({ kind: "global" }, "sqlserver")).not.toBe(scopeLabel({ kind: "global" }, "mysql"));
  });
});
