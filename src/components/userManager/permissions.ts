import type {
  AccountAttributes,
  PrivilegeScope,
  RoleRef,
  ScopeGrant,
  UserChangeRequest,
  UserPermissions,
} from "../../types/database";
import i18n from "../../i18n";
import type { DbEngine } from "../../types/database";

/**
 * Pure model of the user manager: privilege catalogue per scope and the edits
 * the matrix makes on the draft grants. The backend (`user.rs`) owns the SQL;
 * this file only shapes the desired state that is sent to it.
 */

export const ALL_PRIVILEGES = "ALL PRIVILEGES";

export type ScopeKind = PrivilegeScope["kind"];

export interface PrivilegeCategory {
  id: "admin" | "ddl" | "dml";
  label: string;
  privileges: { name: string; scopes: ScopeKind[] }[];
}

const G: ScopeKind[] = ["global"];
const GD: ScopeKind[] = ["global", "database"];
const ALL: ScopeKind[] = ["global", "database", "table"];

export const PRIVILEGE_CATEGORIES: readonly PrivilegeCategory[] = [
  {
    id: "dml",
    label: "Datos (DML)",
    privileges: [
      { name: "SELECT", scopes: ALL },
      { name: "INSERT", scopes: ALL },
      { name: "UPDATE", scopes: ALL },
      { name: "DELETE", scopes: ALL },
      { name: "EXECUTE", scopes: GD },
      { name: "LOCK TABLES", scopes: GD },
    ],
  },
  {
    id: "ddl",
    label: "Estructura (DDL)",
    privileges: [
      { name: "CREATE", scopes: ALL },
      { name: "ALTER", scopes: ALL },
      { name: "DROP", scopes: ALL },
      { name: "INDEX", scopes: ALL },
      { name: "REFERENCES", scopes: ALL },
      { name: "CREATE VIEW", scopes: ALL },
      { name: "SHOW VIEW", scopes: ALL },
      { name: "TRIGGER", scopes: ALL },
      { name: "CREATE TEMPORARY TABLES", scopes: GD },
      { name: "CREATE ROUTINE", scopes: GD },
      { name: "ALTER ROUTINE", scopes: GD },
      { name: "EVENT", scopes: GD },
    ],
  },
  {
    id: "admin",
    label: "Administrativos",
    privileges: [
      { name: "RELOAD", scopes: G },
      { name: "SHUTDOWN", scopes: G },
      { name: "PROCESS", scopes: G },
      { name: "FILE", scopes: G },
      { name: "SHOW DATABASES", scopes: G },
      { name: "SUPER", scopes: G },
      { name: "REPLICATION SLAVE", scopes: G },
      { name: "REPLICATION CLIENT", scopes: G },
      { name: "CREATE USER", scopes: G },
      { name: "CREATE TABLESPACE", scopes: G },
    ],
  },
];

export const READ_ONLY_PRIVILEGES = ["SELECT", "SHOW VIEW"];

/**
 * PostgreSQL roles: the global scope holds role attributes, the database
 * scope is a schema and the table scope a table or view (see `postgres/users.rs`).
 */
export const POSTGRES_PRIVILEGE_CATEGORIES: readonly PrivilegeCategory[] = [
  {
    id: "dml",
    label: "Datos (DML)",
    privileges: [
      { name: "SELECT", scopes: ["table"] },
      { name: "INSERT", scopes: ["table"] },
      { name: "UPDATE", scopes: ["table"] },
      { name: "DELETE", scopes: ["table"] },
      { name: "TRUNCATE", scopes: ["table"] },
    ],
  },
  {
    id: "ddl",
    label: "Estructura (DDL)",
    privileges: [
      { name: "USAGE", scopes: ["database"] },
      { name: "CREATE", scopes: ["database"] },
      { name: "REFERENCES", scopes: ["table"] },
      { name: "TRIGGER", scopes: ["table"] },
    ],
  },
  {
    id: "admin",
    label: "Administrativos",
    privileges: [
      { name: "SUPERUSER", scopes: G },
      { name: "CREATEDB", scopes: G },
      { name: "CREATEROLE", scopes: G },
      { name: "REPLICATION", scopes: G },
      { name: "BYPASSRLS", scopes: G },
    ],
  },
];

/**
 * Oracle users: global scope holds system privileges, table scope holds object
 * privileges on `"OWNER"."TABLE"` (see `oracle/users.rs`).
 */
export const ORACLE_PRIVILEGE_CATEGORIES: readonly PrivilegeCategory[] = [
  {
    id: "dml",
    label: "Datos (DML)",
    privileges: [
      { name: "SELECT", scopes: ["table"] },
      { name: "INSERT", scopes: ["table"] },
      { name: "UPDATE", scopes: ["table"] },
      { name: "DELETE", scopes: ["table"] },
      { name: "FLASHBACK", scopes: ["table"] },
      { name: "SELECT ANY TABLE", scopes: G },
    ],
  },
  {
    id: "ddl",
    label: "Estructura (DDL)",
    privileges: [
      { name: "ALTER", scopes: ["table"] },
      { name: "INDEX", scopes: ["table"] },
      { name: "REFERENCES", scopes: ["table"] },
      { name: "CREATE TABLE", scopes: G },
      { name: "CREATE VIEW", scopes: G },
      { name: "CREATE SEQUENCE", scopes: G },
      { name: "CREATE PROCEDURE", scopes: G },
      { name: "CREATE TRIGGER", scopes: G },
      { name: "CREATE SYNONYM", scopes: G },
    ],
  },
  {
    id: "admin",
    label: "Administrativos",
    privileges: [
      { name: "CREATE SESSION", scopes: G },
      { name: "UNLIMITED TABLESPACE", scopes: G },
      { name: "SELECT ANY DICTIONARY", scopes: G },
      { name: "CREATE USER", scopes: G },
      { name: "ALTER USER", scopes: G },
      { name: "DROP USER", scopes: G },
      { name: "ALTER SYSTEM", scopes: G },
    ],
  },
];

/**
 * Firebird users: global scope holds DDL privileges and ADMIN ROLE (may manage
 * users), table scope holds table and view privileges (see `firebird/users.rs`).
 */
const FIREBIRD_DDL_OBJECTS = ["TABLE", "VIEW", "PROCEDURE", "FUNCTION", "PACKAGE", "SEQUENCE", "DOMAIN", "EXCEPTION", "ROLE"];

export const FIREBIRD_PRIVILEGE_CATEGORIES: readonly PrivilegeCategory[] = [
  {
    id: "dml",
    label: "Datos (DML)",
    privileges: [
      { name: "SELECT", scopes: ["table"] },
      { name: "INSERT", scopes: ["table"] },
      { name: "UPDATE", scopes: ["table"] },
      { name: "DELETE", scopes: ["table"] },
    ],
  },
  {
    id: "ddl",
    label: "Estructura (DDL)",
    privileges: [
      { name: "REFERENCES", scopes: ["table"] },
      ...FIREBIRD_DDL_OBJECTS.flatMap((object) =>
        ["CREATE", "ALTER ANY", "DROP ANY"].map((verb) => ({ name: `${verb} ${object}`, scopes: G })),
      ),
    ],
  },
  {
    id: "admin",
    label: "Administrativos",
    privileges: [{ name: "ADMIN ROLE", scopes: G }],
  },
];

/**
 * SQL Server: `global` is the current database (a user belongs to one),
 * `database` is a schema and `table` a table or view. Same catalogue as
 * `sqlserver/users.rs`.
 */
export const SQLSERVER_PRIVILEGE_CATEGORIES: readonly PrivilegeCategory[] = [
  {
    id: "dml",
    label: "Datos (DML)",
    privileges: [
      { name: "SELECT", scopes: ALL },
      { name: "INSERT", scopes: ALL },
      { name: "UPDATE", scopes: ALL },
      { name: "DELETE", scopes: ALL },
      { name: "EXECUTE", scopes: GD },
    ],
  },
  {
    id: "ddl",
    label: "Estructura (DDL)",
    privileges: [
      { name: "REFERENCES", scopes: ALL },
      { name: "VIEW DEFINITION", scopes: ALL },
      { name: "ALTER", scopes: ALL },
      { name: "CREATE TABLE", scopes: G },
      { name: "CREATE VIEW", scopes: G },
      { name: "CREATE PROCEDURE", scopes: G },
      { name: "CREATE FUNCTION", scopes: G },
      { name: "CREATE SCHEMA", scopes: G },
      { name: "ALTER ANY SCHEMA", scopes: G },
    ],
  },
  {
    id: "admin",
    label: "Administrativos",
    privileges: [
      { name: "SHOWPLAN", scopes: G },
      { name: "BACKUP DATABASE", scopes: G },
      { name: "CONTROL", scopes: ALL },
    ],
  },
];
export function privilegeCategories(engine: DbEngine | null = "mysql"): readonly PrivilegeCategory[] {
  if (engine === "postgres") return POSTGRES_PRIVILEGE_CATEGORIES;
  if (engine === "oracle") return ORACLE_PRIVILEGE_CATEGORIES;
  if (engine === "firebird") return FIREBIRD_PRIVILEGE_CATEGORIES;
  if (engine === "sqlserver") return SQLSERVER_PRIVILEGE_CATEGORIES;
  return PRIVILEGE_CATEGORIES;
}

/** Read-only preset for a scope. */
export function readOnlyPrivileges(kind: ScopeKind, engine: DbEngine | null = "mysql"): string[] {
  if (engine === "postgres") {
    if (kind === "database") return ["USAGE"];
    if (kind === "table") return ["SELECT"];
    return [];
  }
  if (engine === "oracle") {
    if (kind === "global") return ["CREATE SESSION"];
    if (kind === "table") return ["SELECT"];
    return [];
  }
  if (engine === "firebird") return kind === "table" ? ["SELECT"] : [];
  if (engine === "sqlserver") return ["SELECT", "VIEW DEFINITION"];
  return READ_ONLY_PRIVILEGES;
}

/** Catalogue privileges valid on a scope kind, in display order. */
export function privilegesForScope(kind: ScopeKind, engine: DbEngine | null = "mysql"): string[] {
  return privilegeCategories(engine).flatMap((c) =>
    c.privileges.filter((p) => p.scopes.includes(kind)).map((p) => p.name),
  );
}

export function scopeKey(scope: PrivilegeScope): string {
  switch (scope.kind) {
    case "global":
      return "*.*";
    case "database":
      return `${scope.database}.*`;
    case "table":
      return `${scope.database}.${scope.table}`;
  }
}

export function scopeLabel(scope: PrivilegeScope, engine: DbEngine | null = "mysql"): string {
  switch (scope.kind) {
    case "global":
      // A SQL Server user belongs to one database: its "global" scope is that database.
      return i18n.t(engine === "sqlserver" ? "compare:users.scopeCurrentDatabase" : "compare:users.scopeGlobal");
    case "database":
      return `${scope.database}.*`;
    case "table":
      return `${scope.database}.${scope.table}`;
  }
}

const sameScope = (a: PrivilegeScope, b: PrivilegeScope) => scopeKey(a) === scopeKey(b) && a.kind === b.kind;

export function findGrant(grants: readonly ScopeGrant[], scope: PrivilegeScope): ScopeGrant | undefined {
  return grants.find((g) => sameScope(g.scope, scope));
}

/** Privileges shown as checked: `ALL PRIVILEGES` expands to the catalogue plus extras. */
export function effectivePrivileges(
  grant: ScopeGrant | undefined,
  kind: ScopeKind,
  engine: DbEngine | null = "mysql",
): Set<string> {
  if (!grant) return new Set();
  if (grant.privileges.includes(ALL_PRIVILEGES)) {
    return new Set([...privilegesForScope(kind, engine), ...grant.privileges.filter((p) => p !== ALL_PRIVILEGES)]);
  }
  return new Set(grant.privileges);
}

/** Privileges held on a scope that the catalogue does not list (dynamic, engine-specific…). */
export function extraPrivileges(
  grant: ScopeGrant | undefined,
  kind: ScopeKind,
  engine: DbEngine | null = "mysql",
): string[] {
  if (!grant) return [];
  const known = new Set(privilegesForScope(kind, engine));
  return grant.privileges.filter((p) => p !== ALL_PRIVILEGES && !known.has(p));
}

function replaceGrant(grants: readonly ScopeGrant[], next: ScopeGrant): ScopeGrant[] {
  const exists = grants.some((g) => sameScope(g.scope, next.scope));
  return exists ? grants.map((g) => (sameScope(g.scope, next.scope) ? next : g)) : [...grants, next];
}

/** Sets the exact privilege list of a scope (keeps the scope even when empty). */
export function setScopePrivileges(
  grants: readonly ScopeGrant[],
  scope: PrivilegeScope,
  privileges: string[],
): ScopeGrant[] {
  const current = findGrant(grants, scope);
  return replaceGrant(grants, {
    scope,
    privileges: [...new Set(privileges)],
    with_grant_option: current?.with_grant_option ?? false,
  });
}

/** Checks or unchecks one privilege; unchecking inside `ALL PRIVILEGES` expands it to a list. */
export function togglePrivilege(
  grants: readonly ScopeGrant[],
  scope: PrivilegeScope,
  privilege: string,
  engine: DbEngine | null = "mysql",
): ScopeGrant[] {
  const checked = effectivePrivileges(findGrant(grants, scope), scope.kind, engine);
  if (checked.has(privilege)) checked.delete(privilege);
  else checked.add(privilege);
  const catalogue = privilegesForScope(scope.kind, engine);
  const list = [...catalogue.filter((p) => checked.has(p)), ...[...checked].filter((p) => !catalogue.includes(p))];
  return setScopePrivileges(grants, scope, list);
}

export function setGrantOption(grants: readonly ScopeGrant[], scope: PrivilegeScope, enabled: boolean): ScopeGrant[] {
  const current = findGrant(grants, scope) ?? { scope, privileges: [], with_grant_option: false };
  return replaceGrant(grants, { ...current, with_grant_option: enabled });
}

export function removeScope(grants: readonly ScopeGrant[], scope: PrivilegeScope): ScopeGrant[] {
  return grants.filter((g) => !sameScope(g.scope, scope));
}

/** Scopes shown in the selector: global first, then the ones with grants, sorted. */
export function listScopes(grants: readonly ScopeGrant[]): PrivilegeScope[] {
  const others = grants
    .map((g) => g.scope)
    .filter((s) => s.kind !== "global")
    .sort((a, b) => scopeKey(a).localeCompare(scopeKey(b)));
  return [{ kind: "global" }, ...others];
}

/** First scope where the account can do something, so its privileges are what opens. */
export function initialScope(grants: readonly ScopeGrant[]): PrivilegeScope {
  return (
    listScopes(grants).find((s) => {
      const grant = findGrant(grants, s);
      return grant !== undefined && (grant.privileges.length > 0 || grant.with_grant_option);
    }) ?? { kind: "global" }
  );
}

/** What a scope allows, in a few words. */
export function scopeSummary(
  grant: ScopeGrant | undefined,
  kind: ScopeKind,
  engine: DbEngine | null = "mysql",
): { level: "all" | "readOnly" | "none" | "some"; count: number; total: number; names: string[] } {
  const held = effectivePrivileges(grant, kind, engine);
  const catalogue = privilegesForScope(kind, engine);
  const readOnly = readOnlyPrivileges(kind, engine);
  const total = new Set([...catalogue, ...held]).size;
  const level =
    held.size === 0
      ? "none"
      : grant?.privileges.includes(ALL_PRIVILEGES) || catalogue.every((p) => held.has(p))
        ? "all"
        : held.has("SELECT") && [...held].every((p) => readOnly.includes(p))
          ? "readOnly"
          : "some";
  return { level, count: held.size, total, names: [...held] };
}

export const roleKey = (r: RoleRef) => (r.host ? `${r.name}@${r.host}` : r.name);

/** Parses `name` or `name@host` typed by the user. */
export function parseRoleInput(text: string): RoleRef | null {
  const trimmed = text.trim();
  if (!trimmed) return null;
  const at = trimmed.lastIndexOf("@");
  if (at <= 0) return { name: trimmed, host: null };
  return { name: trimmed.slice(0, at), host: trimmed.slice(at + 1) || "%" };
}

/** Editable copy of an account; `create` marks a new one. */
export interface UserDraft {
  user: string;
  host: string;
  attributes: AccountAttributes;
  grants: ScopeGrant[];
  roles: RoleRef[];
  newPassword: string;
  create?: { password: string; plugin: string };
}

export const DEFAULT_ATTRIBUTES: AccountAttributes = {
  plugin: null,
  account_locked: false,
  password_expired: false,
  password_expiry: { kind: "default" },
  tls: "none",
  max_queries_per_hour: 0,
  max_updates_per_hour: 0,
  max_connections_per_hour: 0,
  max_user_connections: 0,
};

export function draftFrom(p: UserPermissions): UserDraft {
  return {
    user: p.user,
    host: p.host,
    attributes: { ...p.attributes },
    grants: p.grants.map((g) => ({ ...g, privileges: [...g.privileges] })),
    roles: p.roles.map((r) => ({ ...r })),
    newPassword: "",
  };
}

/** Engines whose accounts have no `@host` part. */
export function hasNoHost(engine: DbEngine | null): boolean {
  return engine === "postgres" || engine === "oracle" || engine === "firebird" || engine === "sqlserver";
}

export function newUserDraft(engine: DbEngine | null = "mysql"): UserDraft {
  return {
    user: "",
    // PostgreSQL roles, Oracle, Firebird and SQL Server users have no host part.
    host: hasNoHost(engine) ? "" : "%",
    attributes: { ...DEFAULT_ATTRIBUTES },
    grants: [],
    roles: [],
    newPassword: "",
    create: { password: "", plugin: "" },
  };
}

/** Grants without empty scopes, so an added-then-cleared scope is not a change. */
const meaningful = (grants: readonly ScopeGrant[]) =>
  grants
    .filter((g) => g.privileges.length > 0 || g.with_grant_option)
    .map((g) => ({ k: scopeKey(g.scope), p: [...g.privileges].sort(), o: g.with_grant_option }))
    .sort((a, b) => a.k.localeCompare(b.k));

export function isDraftDirty(original: UserPermissions | null, draft: UserDraft): boolean {
  if (draft.create || !original) return true;
  if (draft.newPassword) return true;
  if (JSON.stringify(original.attributes) !== JSON.stringify(draft.attributes)) return true;
  if (JSON.stringify(meaningful(original.grants)) !== JSON.stringify(meaningful(draft.grants))) return true;
  const roles = (rs: RoleRef[]) => rs.map(roleKey).sort().join("\n");
  return roles(original.roles) !== roles(draft.roles);
}

export function toChangeRequest(draft: UserDraft): UserChangeRequest {
  return {
    user: draft.user.trim(),
    host: draft.host.trim(),
    create: draft.create
      ? { password: draft.create.password || null, plugin: draft.create.plugin || null }
      : null,
    new_password: draft.newPassword || null,
    attributes: draft.attributes,
    grants: draft.grants.filter((g) => g.privileges.length > 0 || g.with_grant_option),
    roles: draft.roles,
  };
}

/** Validation of the new-account form; returns the first problem, if any. */
export function validateNewAccount(
  draft: UserDraft,
  existing: readonly { user: string; host: string }[],
  engine: DbEngine | null = "mysql",
): string | null {
  const user = draft.user.trim();
  const host = draft.host.trim();
  const noHost = hasNoHost(engine);
  if (!user) return i18n.t("messages:hooks.userMissingName");
  const maxLen =
    engine === "postgres" || engine === "firebird" ? 63 : engine === "oracle" || engine === "sqlserver" ? 128 : 80;
  if (user.length > maxLen) return i18n.t("messages:hooks.userNameTooLong");
  if (!host && !noHost) return i18n.t("messages:hooks.userMissingHost");
  if (existing.some((u) => u.user === user && u.host === host)) {
    return i18n.t("messages:hooks.userAlreadyExists", { user, host });
  }
  // A PostgreSQL group role (NOLOGIN) needs no password; a SQL Server user
  // without one is mapped to the login of its name, or has no login.
  const needsPassword = engine === "sqlserver" ? false : engine !== "postgres" || !draft.attributes.account_locked;
  if (draft.create && !draft.create.password && needsPassword) return i18n.t("messages:hooks.userMissingPassword");
  return null;
}

/** Same escaping as `escape_sql_string` in `sql_utils.rs`. */
export function escapeSqlString(input: string): string {
  const map: Record<string, string> = {
    "\0": "\\0",
    "'": "\\'",
    '"': '\\"',
    "\n": "\\n",
    "\r": "\\r",
    "\t": "\\t",
    "\\": "\\\\",
    "\x1a": "\\Z",
  };
  return input.replace(/[\0'"\n\r\t\\\x1a]/g, (c) => map[c]);
}

/** Exact statement the backend confirms for `delete_user`. */
export function dropUserSql(user: string, host: string, engine: DbEngine | null = "mysql"): string {
  if (engine === "postgres") {
    const role = `"${user.trim().replace(/"/g, '""')}"`;
    return [
      `REASSIGN OWNED BY ${role} TO CURRENT_USER;`,
      `DROP OWNED BY ${role};`,
      `DROP ROLE ${role};`,
    ].join("\n");
  }
  if (engine === "oracle") {
    const account = `"${user.trim().replace(/"/g, '""')}"`;
    return `DROP USER ${account} CASCADE;`;
  }
  if (engine === "firebird") {
    // DROP USER leaves the grants in the database: they are revoked first.
    const account = `"${user.trim().replace(/"/g, '""')}"`;
    return `REVOKE ALL ON ALL FROM USER ${account};\nDROP USER ${account};`;
  }
  if (engine === "sqlserver") {
    // The server login is kept: other databases may use it.
    return `DROP USER IF EXISTS [${user.replace(/]/g, "]]")}];`;
  }
  return `DROP USER '${escapeSqlString(user)}'@'${escapeSqlString(host)}';`;
}

/** Joined preview the confirmation token is bound to (see `preview_script`). */
export function joinPlan(statements: readonly string[]): string {
  return statements.map((s) => `${s};`).join("\n");
}
