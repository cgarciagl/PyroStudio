import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { KeyRound, Lock, Plus, RefreshCw, Search, Trash2, UserPlus, Users, X } from "lucide-react";
import type { DatabaseSchema, DatabaseUserMetadata, PrivilegeScope, UserPermissions } from "../types/database";
import { dbService } from "../services/tauriDb";
import { useUIStore } from "../stores/uiStore";
import { errorText } from "../utils/errors";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { Modal, Spinner, EmptyState } from "./ui/Modal";
import { StagedChangesActionBar } from "./StagedChangesActionBar";
import { SelectControl, SettingGroup, SettingRow, Switch } from "./settings/controls";
import {
  cardClass,
  dangerGhostBtn,
  fieldLabel,
  ghostBtn,
  iconBtn,
  inputClass,
  mutedText,
  primaryBtn,
  secondaryBtn,
  sectionLabel,
  selectClass,
} from "./ui/styles";
import {
  ALL_PRIVILEGES,
  draftFrom,
  dropUserSql,
  effectivePrivileges,
  extraPrivileges,
  findGrant,
  isDraftDirty,
  joinPlan,
  listScopes,
  newUserDraft,
  parseRoleInput,
  privilegeCategories,
  readOnlyPrivileges,
  removeScope,
  roleKey,
  hasNoHost,
  initialScope,
  scopeKey,
  scopeLabel,
  scopeSummary,
  setGrantOption,
  setScopePrivileges,
  toChangeRequest,
  togglePrivilege,
  validateNewAccount,
  type UserDraft,
} from "./userManager/permissions";

interface UserManagerTabProps {
  /** Database preselected when adding a privilege scope. */
  database?: string;
}

const accountId = (u: { user: string; host: string }) => (u.host ? `${u.user}@${u.host}` : u.user);

const LIMIT_KEYS = [
  "max_queries_per_hour",
  "max_updates_per_hour",
  "max_connections_per_hour",
  "max_user_connections",
] as const;

export const UserManagerTab: React.FC<UserManagerTabProps> = ({ database }) => {
  const { t } = useTranslation("compare");
  const engine = useCapabilitiesStore((state) => state.engine);
  const [users, setUsers] = useState<DatabaseUserMetadata[]>([]);
  const [loadingList, setLoadingList] = useState(false);
  const [listError, setListError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");

  const [selected, setSelected] = useState<string | null>(null);
  const [original, setOriginal] = useState<UserPermissions | null>(null);
  const [draft, setDraft] = useState<UserDraft | null>(null);
  const [loadingUser, setLoadingUser] = useState(false);
  const [userError, setUserError] = useState<string | null>(null);

  const [scope, setScope] = useState<PrivilegeScope>({ kind: "global" });
  const [databases, setDatabases] = useState<DatabaseSchema[]>([]);
  const [preview, setPreview] = useState<string[] | null>(null);
  const [busy, setBusy] = useState(false);

  const dirty = draft ? isDraftDirty(original, draft) : false;

  const loadUsers = useCallback(async () => {
    setLoadingList(true);
    setListError(null);
    try {
      setUsers(await dbService.listDatabaseUsers());
    } catch (err) {
      setListError(errorText(err));
    } finally {
      setLoadingList(false);
    }
  }, []);

  // Only the account chosen last counts: a slow answer about another must not replace it.
  const lastRequest = useRef(0);
  const loadUser = useCallback(async (user: string, host: string, keepScope = false) => {
    const request = ++lastRequest.current;
    setLoadingUser(true);
    setUserError(null);
    try {
      const perms = await dbService.getUserPermissions(user, host);
      if (request !== lastRequest.current) return;
      setOriginal(perms);
      setDraft(draftFrom(perms));
      // Stay on the scope being edited; otherwise open where the account can do something.
      setScope((current) =>
        keepScope && findGrant(perms.grants, current) ? current : initialScope(perms.grants),
      );
    } catch (err) {
      if (request !== lastRequest.current) return;
      setOriginal(null);
      setDraft(null);
      setUserError(errorText(err));
    } finally {
      if (request === lastRequest.current) setLoadingUser(false);
    }
  }, []);

  useEffect(() => {
    void loadUsers();
    dbService.listDatabases().then(setDatabases).catch(() => setDatabases([]));
  }, [loadUsers]);

  /** Runs `proceed` right away, or after confirming that pending edits are discarded. */
  const guardDirty = (proceed: () => void) => {
    if (!dirty) return proceed();
    useUIStore.getState().showConfirm({
      title: t("users.dirtyTitle"),
      message: t("users.dirtyMessage"),
      variant: "warning",
      icon: "alert",
      confirmText: t("users.discard"),
      onConfirm: proceed,
    });
  };

  const selectUser = (u: DatabaseUserMetadata) => {
    if (selected === accountId(u)) return;
    guardDirty(() => {
      setSelected(accountId(u));
      void loadUser(u.user, u.host);
    });
  };

  const startNewUser = () =>
    guardDirty(() => {
      lastRequest.current++;
      setLoadingUser(false);
      setSelected(null);
      setOriginal(null);
      setUserError(null);
      setDraft(newUserDraft(engine));
      setScope({ kind: "global" });
    });

  const discard = () => {
    if (!draft) return;
    if (draft.create) {
      setDraft(null);
      return;
    }
    if (original) {
      setDraft(draftFrom(original));
      if (!findGrant(original.grants, scope)) setScope(initialScope(original.grants));
    }
  };

  const update = (patch: Partial<UserDraft>) => setDraft((d) => (d ? { ...d, ...patch } : d));
  const updateAttrs = (patch: Partial<UserDraft["attributes"]>) =>
    setDraft((d) => (d ? { ...d, attributes: { ...d.attributes, ...patch } } : d));

  const openPreview = async () => {
    if (!draft) return;
    if (draft.create) {
      const problem = validateNewAccount(draft, users, engine);
      if (problem) {
        useUIStore.getState().showAlert({ title: t("users.incompleteTitle"), message: problem, variant: "warning" });
        return;
      }
    }
    setBusy(true);
    try {
      const plan = await dbService.planUserChanges(toChangeRequest(draft));
      if (plan.length === 0) {
        useUIStore.getState().showAlert({
          title: t("users.noChangesTitle"),
          message: t("users.noChangesMessage"),
          variant: "info",
        });
        if (original) setDraft(draftFrom(original));
        return;
      }
      setPreview(plan);
    } catch (err) {
      useUIStore.getState().showAlert({ title: t("users.planErrorTitle"), message: errorText(err), variant: "danger" });
    } finally {
      setBusy(false);
    }
  };

  const applyPreview = async () => {
    if (!draft || !preview) return;
    setBusy(true);
    try {
      await dbService.saveUserPermissions(toChangeRequest(draft), joinPlan(preview));
      setPreview(null);
      const user = draft.user.trim();
      const host = draft.host.trim();
      setSelected(accountId({ user, host }));
      await Promise.all([loadUsers(), loadUser(user, host, true)]);
    } catch (err) {
      setPreview(null);
      useUIStore.getState().showAlert({ title: t("users.applyErrorTitle"), message: errorText(err), variant: "danger" });
      await loadUsers();
      if (!draft.create) await loadUser(draft.user, draft.host, true);
    } finally {
      setBusy(false);
    }
  };

  const deleteAccount = () => {
    if (!original) return;
    const { user, host } = original;
    const sql = dropUserSql(user, host, engine);
    useUIStore.getState().showConfirm({
      title: t("users.deleteTitle"),
      message: t("users.deleteMessage", { account: accountId(original) }),
      details: sql,
      variant: "danger",
      icon: "trash",
      confirmText: t("users.deleteTitle"),
      onConfirm: async () => {
        try {
          await dbService.deleteUser(user, host, sql);
          setSelected(null);
          setOriginal(null);
          setDraft(null);
          await loadUsers();
        } catch (err) {
          useUIStore.getState().showAlert({ title: t("users.deleteErrorTitle"), message: errorText(err), variant: "danger" });
        }
      },
    });
  };

  const filteredUsers = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return q ? users.filter((u) => accountId(u).toLowerCase().includes(q)) : users;
  }, [users, filter]);

  return (
    <div className="flex h-full min-h-0 bg-surface text-fg text-xs" data-view="user-manager">
      {/* Account list */}
      <aside className="w-64 shrink-0 border-r border-line flex flex-col min-h-0" data-region="accounts">
        <div className="flex items-center justify-between gap-2 px-3 py-2.5 border-b border-line">
          <span className="text-sm font-semibold flex items-center gap-2">
            <Users className="w-4 h-4 text-fg-muted" /> {t("users.accounts")}
          </span>
          <div className="flex items-center gap-0.5">
            <button type="button" className={iconBtn} onClick={() => void loadUsers()} title={t("users.reloadAccounts")} aria-label={t("users.reloadAccounts")}>
              <RefreshCw className={`w-3.5 h-3.5 ${loadingList ? "animate-spin" : ""}`} />
            </button>
            <button type="button" className={iconBtn} onClick={startNewUser} title={t("users.newAccount")} aria-label={t("users.newAccount")}>
              <UserPlus className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
        <div className="px-3 py-2">
          <div className="relative">
            <Search className="w-3.5 h-3.5 absolute left-2 top-1/2 -translate-y-1/2 text-fg-subtle" />
            <input
              className={`${inputClass} pl-7`}
              placeholder={t(hasNoHost(engine) ? "users.filterPlaceholderNoHost" : "users.filterPlaceholder")}
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
            />
          </div>
        </div>
        <div className="flex-1 overflow-y-auto pb-2" role="listbox" aria-label={t("users.accountsAria")}>
          {listError && <p className="px-3 text-danger">{listError}</p>}
          {!listError && !loadingList && filteredUsers.length === 0 && (
            <p className={`px-3 ${mutedText}`}>{t("users.noVisibleAccounts")}</p>
          )}
          {filteredUsers.map((u) => {
            const id = accountId(u);
            const active = id === selected;
            return (
              <button
                key={id}
                type="button"
                role="option"
                aria-selected={active}
                onClick={() => selectUser(u)}
                className={`w-full text-left px-3 py-1.5 flex items-center gap-2 transition-colors ${
                  active ? "bg-accent-soft text-accent-text" : "hover:bg-hover"
                }`}
              >
                <span className="truncate flex-1">
                  {u.user}
                  {u.host && <span className="text-fg-subtle">@{u.host}</span>}
                </span>
                {u.account_locked && <Lock className="w-3 h-3 text-warning shrink-0" aria-label={t("users.lockedAria")} />}
                {u.password_expired && <KeyRound className="w-3 h-3 text-danger shrink-0" aria-label={t("users.expiredAria")} />}
              </button>
            );
          })}
        </div>
      </aside>

      {/* Account detail */}
      <section className="flex-1 min-w-0 min-h-0 relative flex flex-col" data-region="account-detail">
        {loadingUser ? (
          <div className="flex-1 flex items-center justify-center">
            <Spinner />
          </div>
        ) : userError ? (
          <EmptyState title={t("users.readErrorTitle")} description={userError} />
        ) : !draft ? (
          <EmptyState
            icon={<Users className="w-6 h-6 text-fg-subtle" />}
            title={t("users.emptyTitle")}
            description={t("users.emptyDesc")}
            action={
              <button type="button" className={primaryBtn} onClick={startNewUser}>
                <UserPlus className="w-3.5 h-3.5" /> {t("users.newAccount")}
              </button>
            }
          />
        ) : (
          <AccountEditor
            draft={draft}
            original={original}
            databases={databases}
            defaultDatabase={database}
            scope={scope}
            onScope={setScope}
            update={update}
            updateAttrs={updateAttrs}
            onDelete={deleteAccount}
          />
        )}

        <StagedChangesActionBar
          changeCount={draft && dirty ? 1 : 0}
          onPreviewSql={() => void openPreview()}
          onApplyChanges={() => void openPreview()}
          onDiscardChanges={discard}
          isApplying={busy}
        />
      </section>

      <Modal
        isOpen={preview !== null}
        onClose={() => !busy && setPreview(null)}
        title={t("users.previewTitle")}
        subtitle={draft ? (draft.host ? `'${draft.user}'@'${draft.host}'` : `"${draft.user}"`) : undefined}
        size="lg"
        footer={
          <>
            <button type="button" className={secondaryBtn} onClick={() => setPreview(null)} disabled={busy}>
              {t("users.cancel")}
            </button>
            <button type="button" className={primaryBtn} onClick={() => void applyPreview()} disabled={busy}>
              {busy && <Spinner className="w-3.5 h-3.5" />} {t("users.applyBtn", { count: preview?.length ?? 0 })}
            </button>
          </>
        }
      >
        <p className={`${mutedText} mb-2`}>
          {t("users.previewNote")}
        </p>
        <pre className="font-mono text-[11px] bg-raised border border-line rounded-md p-3 overflow-auto max-h-[50vh] whitespace-pre-wrap">
          {preview ? joinPlan(preview) : ""}
        </pre>
      </Modal>
    </div>
  );
};

// ─── Editor ──────────────────────────────────────────────────────────────────

interface AccountEditorProps {
  draft: UserDraft;
  original: UserPermissions | null;
  databases: DatabaseSchema[];
  defaultDatabase?: string;
  scope: PrivilegeScope;
  onScope: (s: PrivilegeScope) => void;
  update: (patch: Partial<UserDraft>) => void;
  updateAttrs: (patch: Partial<UserDraft["attributes"]>) => void;
  onDelete: () => void;
}

const AccountEditor: React.FC<AccountEditorProps> = ({
  draft,
  original,
  databases,
  defaultDatabase,
  scope,
  onScope,
  update,
  updateAttrs,
  onDelete,
}) => {
  const { t } = useTranslation("compare");
  const engine = useCapabilitiesStore((state) => state.capabilities?.engine ?? state.engine);
  const isPostgres = engine === "postgres";
  const isOracle = engine === "oracle";
  const isFirebird = engine === "firebird";
  const noHost = hasNoHost(engine);
  // PostgreSQL roles only have a connection limit; Oracle uses profiles; Firebird has none.
  const limitKeys = isOracle || isFirebird ? ([] as const) : isPostgres ? (["max_user_connections"] as const) : LIMIT_KEYS;
  const attrs = draft.attributes;
  const [roleInput, setRoleInput] = useState("");
  const expiry = attrs.password_expiry;
  const lockTitle = t(isPostgres ? "users.pgNoLogin" : isFirebird ? "users.fbInactive" : "users.accountLocked");
  const lockHint = t(isPostgres ? "users.pgNoLoginHint" : isFirebird ? "users.fbInactiveHint" : "users.accountLockedHint");

  const addRole = () => {
    const role = parseRoleInput(roleInput);
    if (!role || draft.roles.some((r) => roleKey(r) === roleKey(role))) return;
    update({ roles: [...draft.roles, role] });
    setRoleInput("");
  };

  return (
    <div className="flex-1 overflow-y-auto px-5 py-4 pb-24 space-y-5">
      <header className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 className="text-sm font-semibold truncate">
            {draft.create ? t("users.newAccount") : accountId(draft)}
          </h2>
          {!draft.create && (
            <p className={mutedText}>
              {isPostgres
                ? t("users.pgRoleSummary")
                : isOracle
                  ? "Oracle"
                  : isFirebird
                    ? t("users.firebirdSummary", { plugin: attrs.plugin || "Srp" })
                    : t("users.authSummary", { plugin: attrs.plugin || t("users.defaultPlugin") })}
              {attrs.account_locked ? t("users.lockedSuffix") : ""}
              {attrs.password_expired ? t("users.expiredSuffix") : ""}
            </p>
          )}
        </div>
        {!draft.create && original && (
          <button type="button" className={`${ghostBtn} hover:text-danger`} onClick={onDelete}>
            <Trash2 className="w-3.5 h-3.5" /> {t("users.deleteAccount")}
          </button>
        )}
      </header>

      {draft.create && (
        <div data-section="identity">
          <SettingGroup title={t("users.newAccountSection")}>
            <SettingRow title={t("users.userLabel")}>
              <input
                className={`${inputClass} w-60`}
                aria-label={t("users.userLabel")}
                value={draft.user}
                onChange={(e) => update({ user: e.target.value })}
                autoFocus
              />
            </SettingRow>
            {!noHost && (
              <SettingRow title={t("users.hostLabel")} description={t("users.hostHint")}>
                <input
                  className={`${inputClass} w-60`}
                  aria-label={t("users.hostLabel")}
                  value={draft.host}
                  placeholder="%, localhost, 10.0.0.%"
                  onChange={(e) => update({ host: e.target.value })}
                />
              </SettingRow>
            )}
            <SettingRow title={t("users.passwordLabel")}>
              <input
                type="password"
                autoComplete="new-password"
                className={`${inputClass} w-60`}
                aria-label={t("users.passwordLabel")}
                value={draft.create.password}
                onChange={(e) => update({ create: { ...draft.create!, password: e.target.value } })}
              />
            </SettingRow>
            {!noHost && (
              <SettingRow title={t("users.pluginLabel")}>
                <SelectControl
                  label={t("users.pluginLabel")}
                  value={draft.create.plugin}
                  options={[
                    { value: "", label: t("users.pluginServerDefault") },
                    { value: "caching_sha2_password", label: "caching_sha2_password (MySQL 8)" },
                    { value: "mysql_native_password", label: "mysql_native_password" },
                    { value: "ed25519", label: "ed25519 (MariaDB)" },
                  ]}
                  onChange={(plugin) => update({ create: { ...draft.create!, plugin } })}
                />
              </SettingRow>
            )}
          </SettingGroup>
        </div>
      )}

      <PrivilegeMatrix
        draft={draft}
        databases={databases}
        defaultDatabase={defaultDatabase}
        scope={scope}
        onScope={onScope}
        onGrants={(grants) => update({ grants })}
      />

      <div data-section="roles">
        <SettingGroup title={t("users.rolesSection")}>
          <SettingRow
            title={draft.roles.length === 0 ? t("users.noRoles") : (
              <ul className="flex flex-wrap gap-1.5">
                {draft.roles.map((r) => (
                  <li key={roleKey(r)} className="inline-flex items-center gap-1 pl-2 pr-0.5 rounded-md border border-line-strong">
                    {roleKey(r)}
                    <button
                      type="button"
                      className={dangerGhostBtn}
                      aria-label={t("users.removeRoleAria", { role: roleKey(r) })}
                      onClick={() => update({ roles: draft.roles.filter((x) => roleKey(x) !== roleKey(r)) })}
                    >
                      <X className="w-3 h-3" />
                    </button>
                  </li>
                ))}
              </ul>
            )}
            description={t("users.rolesHint")}
          >
            <div className="flex items-center gap-2">
              <input
                className={`${inputClass} w-44`}
                placeholder={t("users.rolePlaceholder")}
                aria-label={t("users.rolePlaceholder")}
                value={roleInput}
                onChange={(e) => setRoleInput(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && addRole()}
              />
              <button type="button" className={secondaryBtn} onClick={addRole} disabled={!roleInput.trim()}>
                {t("users.assignRole")}
              </button>
            </div>
          </SettingRow>
        </SettingGroup>
      </div>

      <div data-section="authentication">
        <SettingGroup title={t("users.accessSection")}>
          {!draft.create && (
            <SettingRow title={t("users.newPasswordLabel")} description={t("users.newPasswordHint")}>
              <input
                type="password"
                autoComplete="new-password"
                className={`${inputClass} w-60`}
                aria-label={t("users.newPasswordLabel")}
                value={draft.newPassword}
                onChange={(e) => update({ newPassword: e.target.value })}
              />
            </SettingRow>
          )}
          <SettingRow title={lockTitle} description={lockHint}>
            <Switch
              label={lockTitle}
              checked={attrs.account_locked}
              onChange={(account_locked) => updateAttrs({ account_locked })}
            />
          </SettingRow>
          {!draft.create && !isPostgres && !isFirebird && (
            <SettingRow title={t("users.expireNow")} description={t("users.expireNowTitle")}>
              <Switch
                label={t("users.expireNow")}
                checked={attrs.password_expired}
                disabled={original?.attributes.password_expired}
                onChange={(password_expired) => updateAttrs({ password_expired })}
              />
            </SettingRow>
          )}
          {!noHost && (
            <SettingRow title={t("users.expiryLabel")}>
              <div className="flex items-center gap-2">
                <SelectControl
                  label={t("users.expiryLabel")}
                  value={expiry.kind}
                  options={[
                    { value: "default", label: t("users.expiryDefault") },
                    { value: "never", label: t("users.expiryNever") },
                    { value: "interval", label: t("users.expiryInterval") },
                  ]}
                  onChange={(kind) =>
                    updateAttrs({ password_expiry: kind === "interval" ? { kind, days: 90 } : { kind } })
                  }
                />
                {expiry.kind === "interval" && (
                  <input
                    type="number"
                    min={1}
                    max={65535}
                    className={`${inputClass} w-20`}
                    aria-label={t("users.daysLabel")}
                    title={t("users.daysLabel")}
                    value={expiry.days}
                    onChange={(e) =>
                      updateAttrs({ password_expiry: { kind: "interval", days: Math.max(1, Number(e.target.value) || 1) } })
                    }
                  />
                )}
              </div>
            </SettingRow>
          )}
          {!noHost && (
            <SettingRow title={t("users.tlsLabel")}>
              <select
                className={selectClass}
                aria-label={t("users.tlsLabel")}
                value={attrs.tls}
                disabled={attrs.tls === "specified"}
                onChange={(e) => updateAttrs({ tls: e.target.value as typeof attrs.tls })}
              >
                <option value="none">{t("users.tlsNone")}</option>
                <option value="ssl">REQUIRE SSL</option>
                <option value="x509">REQUIRE X509</option>
                {attrs.tls === "specified" && <option value="specified">{t("users.tlsSpecified")}</option>}
              </select>
            </SettingRow>
          )}
        </SettingGroup>
      </div>

      {limitKeys.length > 0 && (
        <div data-section="limits">
          <SettingGroup title={t("users.resourceLimits")} description={t("users.resourceLimitsHint")}>
            <div className="p-4 grid grid-cols-[repeat(auto-fit,minmax(150px,1fr))] gap-3">
              {limitKeys.map((key) => (
                <label key={key}>
                  <span className={fieldLabel}>{t(`users.limits.${key}` as any)}</span>
                  <input
                    type="number"
                    min={0}
                    className={inputClass}
                    value={attrs[key]}
                    onChange={(e) => updateAttrs({ [key]: Math.max(0, Math.floor(Number(e.target.value) || 0)) })}
                  />
                </label>
              ))}
            </div>
          </SettingGroup>
        </div>
      )}

      {original && original.unmanaged_grants.length > 0 && (
        <div className={`${cardClass} p-4 space-y-2`} data-section="unmanaged-grants">
          <h3 className={sectionLabel}>{t("users.otherPrivilegesTitle")}</h3>
          <p className={mutedText}>{t("users.otherPrivilegesDesc")}</p>
          <pre className="font-mono text-[11px] whitespace-pre-wrap text-fg-muted">
            {original.unmanaged_grants.join("\n")}
          </pre>
        </div>
      )}
    </div>
  );
};

// ─── Privilege matrix ────────────────────────────────────────────────────────

interface PrivilegeMatrixProps {
  draft: UserDraft;
  databases: DatabaseSchema[];
  defaultDatabase?: string;
  scope: PrivilegeScope;
  onScope: (s: PrivilegeScope) => void;
  onGrants: (grants: UserDraft["grants"]) => void;
}

const PrivilegeMatrix: React.FC<PrivilegeMatrixProps> = ({
  draft,
  databases,
  defaultDatabase,
  scope,
  onScope,
  onGrants,
}) => {
  const { t } = useTranslation("compare");
  const engine = useCapabilitiesStore((state) => state.engine);
  const [newDb, setNewDb] = useState(defaultDatabase ?? "");
  const [newTable, setNewTable] = useState("");
  const [adding, setAdding] = useState(false);
  const [tables, setTables] = useState<string[]>([]);

  useEffect(() => {
    if (!newDb) return setTables([]);
    let cancelled = false;
    dbService
      .listTables(newDb)
      .then((ts) => !cancelled && setTables(ts.map((tbl) => tbl.name)))
      .catch(() => !cancelled && setTables([]));
    return () => {
      cancelled = true;
    };
  }, [newDb]);

  const scopes = listScopes(draft.grants);
  const grant = findGrant(draft.grants, scope);
  const checked = effectivePrivileges(grant, scope.kind, engine);
  const extras = extraPrivileges(grant, scope.kind, engine);
  const hasAll = grant?.privileges.includes(ALL_PRIVILEGES) ?? false;

  const addScope = () => {
    if (!newDb) return;
    const next: PrivilegeScope = newTable
      ? { kind: "table", database: newDb, table: newTable }
      : { kind: "database", database: newDb };
    if (!findGrant(draft.grants, next)) onGrants(setScopePrivileges(draft.grants, next, []));
    onScope(next);
    setNewTable("");
    setAdding(false);
  };

  const summaryOf = (s: PrivilegeScope) => {
    const held = findGrant(draft.grants, s);
    const { level, count, total, names } = scopeSummary(held, s.kind, engine);
    const text =
      level === "some"
        ? count <= 4 ? names.join(", ") : t("users.summarySome", { count, total })
        : t(level === "all" ? "users.summaryAll" : level === "readOnly" ? "users.summaryReadOnly" : "users.summaryNone");
    return held?.with_grant_option ? `${text} · ${t("users.summaryGrantOption")}` : text;
  };

  return (
    <section data-section="privileges">
      <h3 className="text-xs font-medium text-fg-muted mb-1.5">{t("users.privilegesSection")}</h3>
      <div className="rounded-lg border border-line bg-raised">
        {/* Where: every scope with what it allows */}
        <div className="p-2 border-b border-line">
          <ul className="max-h-48 overflow-y-auto" aria-label={t("users.scopesAria")}>
            {scopes.map((s) => {
              const current = scopeKey(s) === scopeKey(scope);
              return (
                <li key={scopeKey(s)}>
                  <button
                    type="button"
                    aria-pressed={current}
                    data-scope={scopeKey(s)}
                    onClick={() => onScope(s)}
                    className={`w-full flex items-center justify-between gap-4 px-2.5 py-1.5 rounded-md text-left border-l-2 transition-colors ${
                      current ? "border-accent bg-hover text-fg font-medium" : "border-transparent text-fg hover:bg-hover"
                    }`}
                  >
                    <span className={`truncate ${s.kind === "global" ? "" : "font-mono"}`}>{scopeLabel(s, engine)}</span>
                    <span className="shrink-0 text-[11px] font-normal text-fg-muted">{summaryOf(s)}</span>
                  </button>
                </li>
              );
            })}
          </ul>
          {adding ? (
            <div className="flex flex-wrap items-end gap-2 px-2.5 pt-2 pb-1" data-add-scope>
              <label className="flex-1 min-w-[140px]">
                <span className={fieldLabel}>{t("users.databaseLabel")}</span>
                <select className={selectClass} value={newDb} onChange={(e) => setNewDb(e.target.value)}>
                  <option value="">—</option>
                  {databases.map((d) => (
                    <option key={d.name} value={d.name}>
                      {d.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex-1 min-w-[140px]">
                <span className={fieldLabel}>{t("users.tableOptionalLabel")}</span>
                <select className={selectClass} value={newTable} onChange={(e) => setNewTable(e.target.value)} disabled={!newDb}>
                  <option value="">{t("users.allDatabase")}</option>
                  {tables.map((tbl) => (
                    <option key={tbl} value={tbl}>
                      {tbl}
                    </option>
                  ))}
                </select>
              </label>
              <button type="button" className={ghostBtn} onClick={() => setAdding(false)}>
                {t("users.cancel")}
              </button>
              <button type="button" className={secondaryBtn} onClick={addScope} disabled={!newDb}>
                {t("users.addScopeConfirm")}
              </button>
            </div>
          ) : (
            <button type="button" className={`${ghostBtn} mt-1`} onClick={() => setAdding(true)}>
              <Plus className="w-3.5 h-3.5" /> {t("users.addScope")}
            </button>
          )}
        </div>

        {/* What: privileges on the selected scope */}
        <div className="p-4 space-y-3">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
            <div className="inline-flex rounded-md border border-line-strong bg-canvas p-0.5">
              {([
                ["all", "users.selectAll", [ALL_PRIVILEGES]],
                ["readOnly", "users.readOnly", readOnlyPrivileges(scope.kind, engine)],
                ["none", "users.none", []],
              ] as const).map(([level, label, privileges]) => {
                const active = scopeSummary(grant, scope.kind, engine).level === level;
                return (
                  <button
                    key={level}
                    type="button"
                    aria-pressed={active}
                    onClick={() => onGrants(setScopePrivileges(draft.grants, scope, [...privileges]))}
                    className={`px-2.5 py-1 rounded text-xs border transition-colors ${
                      active ? "bg-elevated border-line-strong text-fg font-medium" : "border-transparent text-fg-muted hover:text-fg"
                    }`}
                  >
                    {t(label)}
                  </button>
                );
              })}
            </div>
            <label className="flex items-center gap-2" title="WITH GRANT OPTION">
              <input
                type="checkbox"
                checked={grant?.with_grant_option ?? false}
                onChange={(e) => onGrants(setGrantOption(draft.grants, scope, e.target.checked))}
              />
              {t("users.grantOption")}
            </label>
            {scope.kind !== "global" && (
              <button
                type="button"
                className={`${ghostBtn} hover:text-danger ml-auto`}
                onClick={() => {
                  const rest = removeScope(draft.grants, scope);
                  onGrants(rest);
                  onScope(initialScope(rest));
                }}
              >
                <Trash2 className="w-3.5 h-3.5" /> {t("users.removeScope")}
              </button>
            )}
          </div>

      {hasAll && <p className={mutedText}>{t("users.hasAllPrivileges")}</p>}

      <div className="grid grid-cols-[repeat(auto-fill,minmax(190px,1fr))] gap-x-4 gap-y-3" role="group" aria-label={t("users.privilegesGroupAria", { scope: scopeLabel(scope, engine) })}>
        {privilegeCategories(engine).map((cat) => {
          const items = cat.privileges.filter((p) => p.scopes.includes(scope.kind));
          if (items.length === 0) return null;
          return (
            <fieldset key={cat.id} data-category={cat.id}>
              <legend className={`${sectionLabel} mb-1.5`}>{t(`users.privilegeCategory.${cat.id}`)}</legend>
              <div className="space-y-1">
                {items.map((p) => (
                  <label key={p.name} className="flex items-center gap-2 font-mono text-[11px]">
                    <input
                      type="checkbox"
                      checked={checked.has(p.name)}
                      onChange={() => onGrants(togglePrivilege(draft.grants, scope, p.name, engine))}
                    />
                    {p.name}
                  </label>
                ))}
              </div>
            </fieldset>
          );
        })}
        {extras.length > 0 && (
          <fieldset data-category="other">
            <legend className={`${sectionLabel} mb-1.5`}>{t("users.otherCategory")}</legend>
            <div className="space-y-1">
              {extras.map((name) => (
                <label key={name} className="flex items-center gap-2 font-mono text-[11px]">
                  <input
                    type="checkbox"
                    checked
                    onChange={() => onGrants(togglePrivilege(draft.grants, scope, name, engine))}
                  />
                  {name}
                </label>
              ))}
            </div>
          </fieldset>
        )}
      </div>
        </div>
      </div>
    </section>
  );
};
