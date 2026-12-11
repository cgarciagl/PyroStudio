//! Oracle users (schemas), roles, system privileges and object privileges in
//! PyroStudio's account manager model.
//!
//! Oracle has users (`username`, no `@host`), so `host` is always empty:
//! - global scope: system privileges (`CREATE SESSION`, `CREATE TABLE`, `UNLIMITED TABLESPACE`…);
//! - table scope: object privileges on `"OWNER"."TABLE"` (`SELECT`, `INSERT`, `UPDATE`, `DELETE`…);
//! - roles: granted Oracle roles (`CONNECT`, `RESOURCE`, `SELECT_CATALOG_ROLE`, custom roles…).

use std::collections::{BTreeMap, BTreeSet};

use super::introspector::{fetch_rows, literal, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, ORACLE_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::DatabaseUserMetadata;
use crate::db::user::{
    AccountAttributes, PasswordExpiry, PlannedStatement, PrivilegeScope, RoleRef, ScopeGrant,
    TlsRequirement, UserChangeRequest, UserPermissions,
};

pub const SYSTEM_PRIVILEGES: [&str; 14] = [
    "CREATE SESSION",
    "CREATE TABLE",
    "CREATE VIEW",
    "CREATE SEQUENCE",
    "CREATE PROCEDURE",
    "CREATE TRIGGER",
    "CREATE SYNONYM",
    "UNLIMITED TABLESPACE",
    "SELECT ANY TABLE",
    "SELECT ANY DICTIONARY",
    "CREATE USER",
    "ALTER USER",
    "DROP USER",
    "ALTER SYSTEM",
];

pub const OBJECT_PRIVILEGES: [&str; 8] = [
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "ALTER",
    "INDEX",
    "REFERENCES",
    "FLASHBACK",
];

const ALL_PRIVILEGES: &str = "ALL PRIVILEGES";

fn quote(name: &str) -> String {
    ORACLE_DIALECT.quote_name(name)
}

fn validate_username(name: &str) -> Result<(), PyroError> {
    if name.trim().is_empty() || name.len() > 128 || name.contains('\0') {
        return Err(PyroError::InvalidIdentifier(format!(
            "Nombre de usuario no válido: '{name}'."
        )));
    }
    Ok(())
}

fn quote_password(password: &str) -> Result<String, PyroError> {
    if password.contains('"') || password.contains('\0') || password.contains('\n') {
        return Err(PyroError::InvalidOperation(
            "La contraseña de Oracle no puede contener comillas dobles ni saltos de línea.".into(),
        ));
    }
    Ok(format!("\"{password}\""))
}

/// Lists non-Oracle-maintained users from `DBA_USERS` (falls back to `ALL_USERS`).
pub async fn list_users(
    backend: &dyn DatabaseBackend,
) -> Result<Vec<DatabaseUserMetadata>, PyroError> {
    let dba_rows = fetch_rows(
        backend,
        "SELECT username, account_status FROM dba_users \
         WHERE oracle_maintained = 'N' \
         ORDER BY username ASC",
    )
    .await;

    let rows = match dba_rows {
        Ok(rows) => rows,
        Err(_) => {
            let all = fetch_rows(
                backend,
                "SELECT username, 'OPEN' FROM all_users \
                 WHERE oracle_maintained = 'N' \
                 ORDER BY username ASC",
            )
            .await?;
            all
        }
    };

    Ok(rows
        .iter()
        .map(|row| {
            let status = text(row, 1).to_ascii_uppercase();
            DatabaseUserMetadata {
                user: text(row, 0),
                host: String::new(),
                plugin: None,
                account_locked: status.contains("LOCKED"),
                password_expired: status.contains("EXPIRED"),
            }
        })
        .collect())
}

pub async fn permissions(
    backend: &dyn DatabaseBackend,
    user: &str,
) -> Result<UserPermissions, PyroError> {
    let user_lit = literal(user);
    let user_rows = fetch_rows(
        backend,
        &format!("SELECT account_status FROM dba_users WHERE username = {user_lit}"),
    )
    .await?;
    let status = user_rows
        .first()
        .map(|r| text(r, 0).to_ascii_uppercase())
        .ok_or_else(|| PyroError::InvalidOperation(format!("No existe el usuario '{user}'.")))?;

    let attributes = AccountAttributes {
        plugin: None,
        account_locked: status.contains("LOCKED"),
        password_expired: status.contains("EXPIRED"),
        password_expiry: PasswordExpiry::Default,
        tls: TlsRequirement::None,
        max_queries_per_hour: 0,
        max_updates_per_hour: 0,
        max_connections_per_hour: 0,
        max_user_connections: 0,
    };

    let mut grants = Vec::new();
    let mut raw_grants = Vec::new();
    let mut unmanaged_grants = Vec::new();

    // 1. System privileges
    let sys_rows = fetch_rows(
        backend,
        &format!(
            "SELECT privilege, admin_option FROM dba_sys_privs \
             WHERE grantee = {user_lit} ORDER BY privilege"
        ),
    )
    .await
    .unwrap_or_default();

    let mut managed_sys = Vec::new();
    let mut sys_admin_opt = false;
    for row in &sys_rows {
        let priv_name = text(row, 0).to_ascii_uppercase();
        let admin = text(row, 1).eq_ignore_ascii_case("YES");
        let stmt = format!(
            "GRANT {priv_name} TO {}{}",
            quote(user),
            if admin { " WITH ADMIN OPTION" } else { "" }
        );
        raw_grants.push(stmt.clone());
        if SYSTEM_PRIVILEGES.contains(&priv_name.as_str()) {
            managed_sys.push(priv_name);
            sys_admin_opt |= admin;
        } else {
            unmanaged_grants.push(stmt);
        }
    }
    if !managed_sys.is_empty() {
        grants.push(ScopeGrant {
            scope: PrivilegeScope::Global,
            privileges: managed_sys,
            with_grant_option: sys_admin_opt,
        });
    }

    // 2. Object privileges
    let tab_rows = fetch_rows(
        backend,
        &format!(
            "SELECT owner, table_name, privilege, grantable FROM dba_tab_privs \
             WHERE grantee = {user_lit} \
             ORDER BY owner, table_name, privilege"
        ),
    )
    .await
    .unwrap_or_default();

    let mut by_table: BTreeMap<(String, String), (Vec<String>, bool)> = BTreeMap::new();
    for row in &tab_rows {
        let owner = text(row, 0);
        let table = text(row, 1);
        let priv_name = text(row, 2).to_ascii_uppercase();
        let grantable = text(row, 3).eq_ignore_ascii_case("YES");
        let target = format!("{}.{}", quote(&owner), quote(&table));
        let stmt = format!(
            "GRANT {priv_name} ON {target} TO {}{}",
            quote(user),
            if grantable { " WITH GRANT OPTION" } else { "" }
        );
        raw_grants.push(stmt.clone());
        if OBJECT_PRIVILEGES.contains(&priv_name.as_str()) {
            let entry = by_table.entry((owner, table)).or_default();
            if !entry.0.contains(&priv_name) {
                entry.0.push(priv_name);
            }
            entry.1 |= grantable;
        } else {
            unmanaged_grants.push(stmt);
        }
    }
    for ((owner, table), (privileges, grantable)) in by_table {
        grants.push(ScopeGrant {
            scope: PrivilegeScope::Table {
                database: owner,
                table,
            },
            privileges,
            with_grant_option: grantable,
        });
    }

    // 3. Granted roles
    let roles = fetch_rows(
        backend,
        &format!(
            "SELECT granted_role FROM dba_role_privs \
             WHERE grantee = {user_lit} ORDER BY granted_role"
        ),
    )
    .await
    .unwrap_or_default()
    .iter()
    .map(|row| {
        let role_name = text(row, 0);
        raw_grants.push(format!("GRANT {} TO {}", quote(&role_name), quote(user)));
        RoleRef {
            name: role_name,
            host: None,
        }
    })
    .collect();

    Ok(UserPermissions {
        user: user.to_string(),
        host: String::new(),
        attributes,
        grants,
        roles,
        unmanaged_grants,
        raw_grants,
    })
}

fn scope_privileges(grants: &[ScopeGrant], scope: &PrivilegeScope) -> (BTreeSet<String>, bool) {
    let catalogue: &[&str] = match scope {
        PrivilegeScope::Global => &SYSTEM_PRIVILEGES,
        PrivilegeScope::Database { .. } => &[],
        PrivilegeScope::Table { .. } => &OBJECT_PRIVILEGES,
    };
    let mut set = BTreeSet::new();
    let mut grant_option = false;
    for grant in grants.iter().filter(|g| &g.scope == scope) {
        grant_option |= grant.with_grant_option;
        for privilege in &grant.privileges {
            let upper = privilege.trim().to_ascii_uppercase();
            if upper == ALL_PRIVILEGES {
                set.extend(catalogue.iter().map(|p| p.to_string()));
            } else {
                set.insert(upper);
            }
        }
    }
    (set, grant_option)
}

fn check_privileges(
    scope: &PrivilegeScope,
    privileges: &BTreeSet<String>,
) -> Result<(), PyroError> {
    let allowed: &[&str] = match scope {
        PrivilegeScope::Global => &SYSTEM_PRIVILEGES,
        PrivilegeScope::Database { .. } => {
            return if privileges.is_empty() {
                Ok(())
            } else {
                Err(PyroError::InvalidOperation(
                    "Oracle aplica privilegios a nivel global (sistema) o sobre objetos concretos, no a nivel de esquema."
                        .into(),
                ))
            };
        }
        PrivilegeScope::Table { .. } => &OBJECT_PRIVILEGES,
    };
    match privileges.iter().find(|p| !allowed.contains(&p.as_str())) {
        Some(bad) => Err(PyroError::InvalidOperation(format!(
            "Oracle no admite el privilegio '{bad}' en este ámbito."
        ))),
        None => Ok(()),
    }
}

/// Builds the Oracle DDL statements (`CREATE USER`, `ALTER USER`, `GRANT`,
/// `REVOKE`) to transition from `current` to `request`.
pub fn build_plan(
    current: Option<&UserPermissions>,
    request: &UserChangeRequest,
) -> Result<Vec<PlannedStatement>, PyroError> {
    validate_username(&request.user)?;
    let user_q = ORACLE_DIALECT.quote_identifier(&request.user)?;
    let mut plan = Vec::new();
    let plain = |sql: String| PlannedStatement {
        display_sql: sql.clone(),
        sql,
    };

    let empty = UserPermissions {
        user: request.user.clone(),
        host: String::new(),
        attributes: AccountAttributes::default(),
        grants: Vec::new(),
        roles: Vec::new(),
        unmanaged_grants: Vec::new(),
        raw_grants: Vec::new(),
    };
    let current_state = current.unwrap_or(&empty);

    if let Some(create) = &request.create {
        let pwd = create
            .password
            .as_deref()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| {
                PyroError::InvalidOperation(
                    "Oracle requiere una contraseña para crear un usuario.".into(),
                )
            })?;
        let quoted_pwd = quote_password(pwd)?;
        let lock_clause = if request.attributes.account_locked {
            " ACCOUNT LOCK"
        } else {
            ""
        };
        let exp_clause = if request.attributes.password_expired {
            " PASSWORD EXPIRE"
        } else {
            ""
        };
        plan.push(PlannedStatement {
            sql: format!(
                "CREATE USER {user_q} IDENTIFIED BY {quoted_pwd}{lock_clause}{exp_clause}"
            ),
            display_sql: format!(
                "CREATE USER {user_q} IDENTIFIED BY \"***\"{lock_clause}{exp_clause}"
            ),
        });
    } else if current.is_none() {
        return Err(PyroError::InvalidOperation(format!(
            "No existe el usuario '{}'.",
            request.user
        )));
    }

    if let Some(password) = request.new_password.as_deref().filter(|p| !p.is_empty()) {
        let quoted_pwd = quote_password(password)?;
        plan.push(PlannedStatement {
            sql: format!("ALTER USER {user_q} IDENTIFIED BY {quoted_pwd}"),
            display_sql: format!("ALTER USER {user_q} IDENTIFIED BY \"***\""),
        });
    }

    if request.create.is_none() {
        let mut clauses = Vec::new();
        if request.attributes.account_locked != current_state.attributes.account_locked {
            clauses.push(if request.attributes.account_locked {
                "ACCOUNT LOCK"
            } else {
                "ACCOUNT UNLOCK"
            });
        }
        if request.attributes.password_expired && !current_state.attributes.password_expired {
            clauses.push("PASSWORD EXPIRE");
        }
        if !clauses.is_empty() {
            plan.push(plain(format!("ALTER USER {user_q} {}", clauses.join(" "))));
        }
    }

    // 1. System privileges (Global scope)
    let (want_sys, want_admin) = scope_privileges(&request.grants, &PrivilegeScope::Global);
    check_privileges(&PrivilegeScope::Global, &want_sys)?;
    let (have_sys, have_admin) = scope_privileges(&current_state.grants, &PrivilegeScope::Global);

    // Oracle cannot drop only the ADMIN/GRANT OPTION: revoke the privilege and
    // grant it again without the option.
    let revoke_sys: Vec<&str> = if have_admin && !want_admin {
        have_sys.iter().map(String::as_str).collect()
    } else {
        have_sys.difference(&want_sys).map(String::as_str).collect()
    };
    if !revoke_sys.is_empty() {
        plan.push(plain(format!(
            "REVOKE {} FROM {user_q}",
            revoke_sys.join(", ")
        )));
    }
    let add_sys: Vec<&str> = if want_admin != have_admin {
        want_sys.iter().map(String::as_str).collect()
    } else {
        want_sys.difference(&have_sys).map(String::as_str).collect()
    };
    if !add_sys.is_empty() {
        plan.push(plain(format!(
            "GRANT {} TO {user_q}{}",
            add_sys.join(", "),
            if want_admin { " WITH ADMIN OPTION" } else { "" }
        )));
    }

    // 2. Object privileges (Table scope)
    let scopes: BTreeSet<PrivilegeScope> = request
        .grants
        .iter()
        .chain(current_state.grants.iter())
        .map(|g| g.scope.clone())
        .filter(|s| *s != PrivilegeScope::Global)
        .collect();
    for scope in scopes {
        let (want, want_opt) = scope_privileges(&request.grants, &scope);
        check_privileges(&scope, &want)?;
        let (have, have_opt) = scope_privileges(&current_state.grants, &scope);
        let PrivilegeScope::Table { database, table } = &scope else {
            continue;
        };
        let target = ORACLE_DIALECT.qualify_table(Some(database), table)?;
        let revoke: Vec<&str> = if have_opt && !want_opt {
            have.iter().map(String::as_str).collect()
        } else {
            have.difference(&want).map(String::as_str).collect()
        };
        if !revoke.is_empty() {
            plan.push(plain(format!(
                "REVOKE {} ON {target} FROM {user_q}",
                revoke.join(", ")
            )));
        }
        let add: Vec<&str> = if want_opt != have_opt {
            want.iter().map(String::as_str).collect()
        } else {
            want.difference(&have).map(String::as_str).collect()
        };
        if !add.is_empty() {
            plan.push(plain(format!(
                "GRANT {} ON {target} TO {user_q}{}",
                add.join(", "),
                if want_opt { " WITH GRANT OPTION" } else { "" }
            )));
        }
    }

    // 3. Roles
    let have_roles: BTreeSet<&str> = current_state
        .roles
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    let want_roles: BTreeSet<&str> = request.roles.iter().map(|r| r.name.as_str()).collect();
    for name in have_roles.difference(&want_roles) {
        plan.push(plain(format!(
            "REVOKE {} FROM {user_q}",
            ORACLE_DIALECT.quote_identifier(name)?
        )));
    }
    for name in want_roles.difference(&have_roles) {
        validate_username(name)?;
        plan.push(plain(format!(
            "GRANT {} TO {user_q}",
            ORACLE_DIALECT.quote_identifier(name)?
        )));
    }

    Ok(plan)
}

pub fn build_drop(user: &str) -> Result<Vec<String>, PyroError> {
    validate_username(user)?;
    let user_q = ORACLE_DIALECT.quote_identifier(user)?;
    Ok(vec![format!("DROP USER {user_q} CASCADE")])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::user::NewAccount;

    #[test]
    fn builds_create_user_with_system_and_object_grants() {
        let req = UserChangeRequest {
            user: "APP_USER".into(),
            host: String::new(),
            create: Some(NewAccount {
                password: Some("Secret123".into()),
                plugin: None,
            }),
            new_password: None,
            attributes: AccountAttributes::default(),
            grants: vec![
                ScopeGrant {
                    scope: PrivilegeScope::Global,
                    privileges: vec!["CREATE SESSION".into()],
                    with_grant_option: false,
                },
                ScopeGrant {
                    scope: PrivilegeScope::Table {
                        database: "HR".into(),
                        table: "EMPLOYEES".into(),
                    },
                    privileges: vec!["SELECT".into()],
                    with_grant_option: false,
                },
            ],
            roles: vec![RoleRef {
                name: "CONNECT".into(),
                host: None,
            }],
        };

        let plan = build_plan(None, &req).unwrap();
        assert_eq!(plan.len(), 4);
        assert_eq!(
            plan[0].sql,
            "CREATE USER \"APP_USER\" IDENTIFIED BY \"Secret123\""
        );
        assert_eq!(
            plan[0].display_sql,
            "CREATE USER \"APP_USER\" IDENTIFIED BY \"***\""
        );
        assert_eq!(plan[1].sql, "GRANT CREATE SESSION TO \"APP_USER\"");
        assert_eq!(
            plan[2].sql,
            "GRANT SELECT ON \"HR\".\"EMPLOYEES\" TO \"APP_USER\""
        );
        assert_eq!(plan[3].sql, "GRANT \"CONNECT\" TO \"APP_USER\"");
    }

    #[test]
    fn drops_admin_and_grant_option_by_revoking_and_granting_again() {
        let table = PrivilegeScope::Table {
            database: "HR".into(),
            table: "EMPLOYEES".into(),
        };
        let current = UserPermissions {
            user: "APP_USER".into(),
            host: String::new(),
            attributes: AccountAttributes::default(),
            grants: vec![
                ScopeGrant {
                    scope: PrivilegeScope::Global,
                    privileges: vec!["CREATE SESSION".into(), "CREATE TABLE".into()],
                    with_grant_option: true,
                },
                ScopeGrant {
                    scope: table.clone(),
                    privileges: vec!["SELECT".into()],
                    with_grant_option: true,
                },
            ],
            roles: Vec::new(),
            raw_grants: Vec::new(),
            unmanaged_grants: Vec::new(),
        };
        let req = UserChangeRequest {
            user: "APP_USER".into(),
            host: String::new(),
            create: None,
            new_password: None,
            attributes: AccountAttributes::default(),
            grants: vec![
                ScopeGrant {
                    scope: PrivilegeScope::Global,
                    privileges: vec!["CREATE SESSION".into()],
                    with_grant_option: false,
                },
                ScopeGrant {
                    scope: table,
                    privileges: vec!["SELECT".into()],
                    with_grant_option: false,
                },
            ],
            roles: Vec::new(),
        };
        let sql: Vec<String> = build_plan(Some(&current), &req)
            .unwrap()
            .into_iter()
            .map(|step| step.sql)
            .collect();
        assert_eq!(
            sql,
            vec![
                "REVOKE CREATE SESSION, CREATE TABLE FROM \"APP_USER\"",
                "GRANT CREATE SESSION TO \"APP_USER\"",
                "REVOKE SELECT ON \"HR\".\"EMPLOYEES\" FROM \"APP_USER\"",
                "GRANT SELECT ON \"HR\".\"EMPLOYEES\" TO \"APP_USER\"",
            ]
        );
    }

    #[test]
    fn builds_drop_user_cascade() {
        assert_eq!(
            build_drop("APP_USER").unwrap(),
            vec!["DROP USER \"APP_USER\" CASCADE"]
        );
    }
}
