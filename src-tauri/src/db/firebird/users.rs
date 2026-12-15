//! Firebird users, roles and privileges in PyroStudio's account manager model.
//!
//! Users live in the security database (`SEC$USERS`), privileges in the
//! database itself (`RDB$USER_PRIVILEGES`). There is no `@host`, so `host` is
//! always empty:
//! - global scope: DDL privileges (`CREATE TABLE`, `ALTER ANY VIEW`,
//!   `DROP ANY PROCEDURE`…) and `ADMIN ROLE` (may manage users);
//! - table scope: `SELECT`, `INSERT`, `UPDATE`, `DELETE`, `REFERENCES` on a
//!   table or view (the database part of the scope is the open database);
//! - roles: `GRANT role TO USER`.
//!
//! Column grants, `EXECUTE` and `USAGE` are shown as unmanaged grants.

use std::collections::{BTreeMap, BTreeSet};

use super::introspector::{fetch_rows, integer, literal, optional_text, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::DatabaseUserMetadata;
use crate::db::user::{
    AccountAttributes, PasswordExpiry, PlannedStatement, PrivilegeScope, RoleRef, ScopeGrant,
    TlsRequirement, UserChangeRequest, UserPermissions,
};

/// `ALTER USER … GRANT ADMIN ROLE`: the user may manage other users.
pub const ADMIN_ROLE: &str = "ADMIN ROLE";

/// Object classes of the DDL privileges, with their `RDB$RELATION_NAME`.
const DDL_OBJECTS: [(&str, &str); 9] = [
    ("TABLE", "SQL$TABLES"),
    ("VIEW", "SQL$VIEWS"),
    ("PROCEDURE", "SQL$PROCEDURES"),
    ("FUNCTION", "SQL$FUNCTIONS"),
    ("PACKAGE", "SQL$PACKAGES"),
    ("SEQUENCE", "SQL$GENERATORS"),
    ("DOMAIN", "SQL$DOMAINS"),
    ("EXCEPTION", "SQL$EXCEPTIONS"),
    ("ROLE", "SQL$ROLES"),
];

/// `C`, `L` and `O` in `RDB$USER_PRIVILEGES`.
const DDL_VERBS: [(&str, &str); 3] = [("C", "CREATE"), ("L", "ALTER ANY"), ("O", "DROP ANY")];

pub const TABLE_PRIVILEGES: [&str; 5] = ["SELECT", "INSERT", "UPDATE", "DELETE", "REFERENCES"];

const ALL_PRIVILEGES: &str = "ALL PRIVILEGES";

/// Every global privilege the matrix edits: `ADMIN ROLE` and the DDL ones.
pub fn global_privileges() -> Vec<String> {
    let mut list = vec![ADMIN_ROLE.to_string()];
    for (object, _) in DDL_OBJECTS {
        for (_, verb) in DDL_VERBS {
            list.push(format!("{verb} {object}"));
        }
    }
    list
}

fn quote(name: &str) -> Result<String, PyroError> {
    FIREBIRD_DIALECT.quote_identifier(name)
}

fn validate_username(name: &str) -> Result<(), PyroError> {
    if name.trim().is_empty() || name.chars().count() > 63 || name.contains('\0') {
        return Err(PyroError::InvalidIdentifier(format!(
            "Nombre de usuario no válido: '{name}'."
        )));
    }
    Ok(())
}

fn password_literal(password: &str) -> Result<String, PyroError> {
    if password.contains('\0') {
        return Err(PyroError::InvalidOperation(
            "La contraseña no puede contener el carácter nulo.".into(),
        ));
    }
    Ok(FIREBIRD_DIALECT.string_literal(password))
}

fn privilege_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "S" => "SELECT",
        "I" => "INSERT",
        "U" => "UPDATE",
        "D" => "DELETE",
        "R" => "REFERENCES",
        "X" => "EXECUTE",
        "G" => "USAGE",
        _ => return None,
    })
}

/// Keyword before the object name in a `GRANT … ON` for `RDB$OBJECT_TYPE`.
fn object_keyword(object_type: i64) -> &'static str {
    match object_type {
        5 => "PROCEDURE ",
        7 => "EXCEPTION ",
        14 => "GENERATOR ",
        15 => "FUNCTION ",
        18 => "PACKAGE ",
        _ => "",
    }
}

/// Lists the users of the security database. A user without `ADMIN ROLE`
/// sees only itself.
pub async fn list_users(
    backend: &dyn DatabaseBackend,
) -> Result<Vec<DatabaseUserMetadata>, PyroError> {
    let rows = fetch_rows(
        backend,
        "SELECT TRIM(SEC$USER_NAME), IIF(COALESCE(SEC$ACTIVE, TRUE), 1, 0), TRIM(SEC$PLUGIN) \
         FROM SEC$USERS ORDER BY SEC$USER_NAME",
    )
    .await?;
    Ok(rows
        .iter()
        .map(|row| DatabaseUserMetadata {
            user: text(row, 0),
            host: String::new(),
            plugin: optional_text(row, 2).filter(|p| !p.is_empty()),
            account_locked: integer(row, 1) == 0,
            password_expired: false,
        })
        .collect())
}

/// Whether the current user may manage users (SYSDBA or `ADMIN ROLE`).
pub async fn can_manage_users(backend: &dyn DatabaseBackend) -> bool {
    fetch_rows(
        backend,
        "SELECT IIF(CURRENT_USER = 'SYSDBA' OR EXISTS (SELECT 1 FROM SEC$USERS \
         WHERE SEC$USER_NAME = CURRENT_USER AND SEC$ADMIN), 1, 0) FROM RDB$DATABASE",
    )
    .await
    .ok()
    .and_then(|rows| rows.first().map(|row| integer(row, 0) == 1))
    .unwrap_or(false)
}

pub async fn permissions(
    backend: &dyn DatabaseBackend,
    user: &str,
) -> Result<UserPermissions, PyroError> {
    let user_lit = literal(user);
    let user_q = quote(user)?;
    let account = fetch_rows(
        backend,
        &format!(
            "SELECT IIF(COALESCE(SEC$ACTIVE, TRUE), 1, 0), IIF(COALESCE(SEC$ADMIN, FALSE), 1, 0), \
             TRIM(SEC$PLUGIN) FROM SEC$USERS WHERE SEC$USER_NAME = {user_lit}"
        ),
    )
    .await?;
    let account = account
        .first()
        .ok_or_else(|| PyroError::InvalidOperation(format!("No existe el usuario '{user}'.")))?;
    let is_admin = integer(account, 1) == 1;
    let attributes = AccountAttributes {
        plugin: optional_text(account, 2).filter(|p| !p.is_empty()),
        account_locked: integer(account, 0) == 0,
        password_expired: false,
        password_expiry: PasswordExpiry::Default,
        tls: TlsRequirement::None,
        max_queries_per_hour: 0,
        max_updates_per_hour: 0,
        max_connections_per_hour: 0,
        max_user_connections: 0,
    };

    let database = fetch_rows(backend, "SELECT TRIM(MON$DATABASE_NAME) FROM MON$DATABASE")
        .await?
        .first()
        .map(|row| super::connect::display_database_name(&text(row, 0)))
        .unwrap_or_default();

    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT TRIM(RDB$PRIVILEGE), COALESCE(RDB$GRANT_OPTION, 0), TRIM(RDB$RELATION_NAME), \
             TRIM(RDB$FIELD_NAME), RDB$OBJECT_TYPE \
             FROM RDB$USER_PRIVILEGES WHERE RDB$USER = {user_lit} AND RDB$USER_TYPE = 8 \
             ORDER BY RDB$OBJECT_TYPE, RDB$RELATION_NAME, RDB$PRIVILEGE"
        ),
    )
    .await?;

    let mut grants = Vec::new();
    let mut raw_grants = Vec::new();
    let mut unmanaged_grants = Vec::new();
    let mut roles = Vec::new();
    let mut global = Vec::new();
    let mut global_option = false;
    if is_admin {
        global.push(ADMIN_ROLE.to_string());
        raw_grants.push(format!("ALTER USER {user_q} GRANT ADMIN ROLE"));
    }
    let mut by_table: BTreeMap<String, (Vec<String>, bool)> = BTreeMap::new();

    for row in &rows {
        let code = text(row, 0);
        let option = integer(row, 1);
        let relation = text(row, 2);
        let field = optional_text(row, 3).filter(|f| !f.is_empty());
        let object_type = integer(row, 4);
        let with_option = if option > 0 { " WITH GRANT OPTION" } else { "" };

        if code == "M" {
            let admin = if option == 2 {
                " WITH ADMIN OPTION"
            } else {
                ""
            };
            raw_grants.push(format!(
                "GRANT {} TO USER {user_q}{admin}",
                quote(&relation)?
            ));
            roles.push(RoleRef {
                name: relation,
                host: None,
            });
            continue;
        }

        let ddl = DDL_OBJECTS
            .iter()
            .find(|(_, rel)| *rel == relation)
            .zip(DDL_VERBS.iter().find(|(c, _)| *c == code));
        if let Some(((object, _), (_, verb))) = ddl {
            let privilege = format!("{verb} {object}");
            raw_grants.push(format!("GRANT {privilege} TO USER {user_q}{with_option}"));
            if !global.contains(&privilege) {
                global.push(privilege);
            }
            global_option |= option > 0;
            continue;
        }

        let Some(name) = privilege_name(&code) else {
            continue;
        };
        let column = field
            .as_deref()
            .map(|f| quote(f).map(|q| format!(" ({q})")))
            .transpose()?
            .unwrap_or_default();
        let statement = format!(
            "GRANT {name}{column} ON {}{} TO USER {user_q}{with_option}",
            object_keyword(object_type),
            quote(&relation)?
        );
        raw_grants.push(statement.clone());
        if object_type == 0 && field.is_none() && TABLE_PRIVILEGES.contains(&name) {
            let entry = by_table.entry(relation).or_default();
            if !entry.0.iter().any(|p| p == name) {
                entry.0.push(name.to_string());
            }
            entry.1 |= option > 0;
        } else {
            unmanaged_grants.push(statement);
        }
    }

    if !global.is_empty() {
        grants.push(ScopeGrant {
            scope: PrivilegeScope::Global,
            privileges: global,
            with_grant_option: global_option,
        });
    }
    for (table, (privileges, with_grant_option)) in by_table {
        grants.push(ScopeGrant {
            scope: PrivilegeScope::Table {
                database: database.clone(),
                table,
            },
            privileges,
            with_grant_option,
        });
    }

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
    let catalogue: Vec<String> = match scope {
        PrivilegeScope::Global => global_privileges(),
        PrivilegeScope::Database { .. } => Vec::new(),
        PrivilegeScope::Table { .. } => TABLE_PRIVILEGES.iter().map(|p| p.to_string()).collect(),
    };
    let mut set = BTreeSet::new();
    let mut grant_option = false;
    for grant in grants.iter().filter(|g| &g.scope == scope) {
        grant_option |= grant.with_grant_option;
        for privilege in &grant.privileges {
            let upper = privilege.trim().to_ascii_uppercase();
            if upper == ALL_PRIVILEGES {
                set.extend(catalogue.iter().cloned());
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
    let allowed: Vec<String> = match scope {
        PrivilegeScope::Global => global_privileges(),
        PrivilegeScope::Database { .. } => {
            return if privileges.is_empty() {
                Ok(())
            } else {
                Err(PyroError::InvalidOperation(
                    "Firebird aplica privilegios a nivel global (DDL) o sobre tablas y vistas, no a toda la base."
                        .into(),
                ))
            };
        }
        PrivilegeScope::Table { .. } => TABLE_PRIVILEGES.iter().map(|p| p.to_string()).collect(),
    };
    match privileges.iter().find(|p| !allowed.contains(p)) {
        Some(bad) => Err(PyroError::InvalidOperation(format!(
            "Firebird no admite el privilegio '{bad}' en este ámbito."
        ))),
        None => Ok(()),
    }
}

/// Builds the statements (`CREATE USER`, `ALTER USER`, `GRANT`, `REVOKE`)
/// that take the account from `current` to `request`.
pub fn build_plan(
    current: Option<&UserPermissions>,
    request: &UserChangeRequest,
) -> Result<Vec<PlannedStatement>, PyroError> {
    validate_username(&request.user)?;
    let user_q = quote(&request.user)?;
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

    let (want_global, want_global_opt) = scope_privileges(&request.grants, &PrivilegeScope::Global);
    check_privileges(&PrivilegeScope::Global, &want_global)?;
    let (have_global, have_global_opt) =
        scope_privileges(&current_state.grants, &PrivilegeScope::Global);
    let want_admin = want_global.contains(ADMIN_ROLE);
    let have_admin = have_global.contains(ADMIN_ROLE);

    if request.attributes.password_expired && !current_state.attributes.password_expired {
        return Err(PyroError::InvalidOperation(
            "Firebird no tiene caducidad de contraseñas.".into(),
        ));
    }

    if let Some(create) = &request.create {
        let password = create
            .password
            .as_deref()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| {
                PyroError::InvalidOperation(
                    "Firebird requiere una contraseña para crear un usuario.".into(),
                )
            })?;
        let mut tail = String::new();
        if request.attributes.account_locked {
            tail.push_str(" INACTIVE");
        }
        if want_admin {
            tail.push_str(" GRANT ADMIN ROLE");
        }
        plan.push(PlannedStatement {
            sql: format!(
                "CREATE USER {user_q} PASSWORD {}{tail}",
                password_literal(password)?
            ),
            display_sql: format!("CREATE USER {user_q} PASSWORD '***'{tail}"),
        });
    } else if current.is_none() {
        return Err(PyroError::InvalidOperation(format!(
            "No existe el usuario '{}'.",
            request.user
        )));
    } else {
        let mut clauses = Vec::new();
        if request.attributes.account_locked != current_state.attributes.account_locked {
            clauses.push(if request.attributes.account_locked {
                "INACTIVE"
            } else {
                "ACTIVE"
            });
        }
        if want_admin != have_admin {
            clauses.push(if want_admin {
                "GRANT ADMIN ROLE"
            } else {
                "REVOKE ADMIN ROLE"
            });
        }
        if !clauses.is_empty() {
            plan.push(plain(format!("ALTER USER {user_q} {}", clauses.join(" "))));
        }
    }

    if let Some(password) = request.new_password.as_deref().filter(|p| !p.is_empty()) {
        plan.push(PlannedStatement {
            sql: format!(
                "ALTER USER {user_q} PASSWORD {}",
                password_literal(password)?
            ),
            display_sql: format!("ALTER USER {user_q} PASSWORD '***'"),
        });
    }

    // DDL privileges: one statement each (the object class goes last).
    let ddl = |set: &BTreeSet<String>| -> BTreeSet<String> {
        set.iter().filter(|p| *p != ADMIN_ROLE).cloned().collect()
    };
    let (want_ddl, have_ddl) = (ddl(&want_global), ddl(&have_global));
    let option_changed = !have_ddl.is_empty() && want_global_opt != have_global_opt;
    let revoke: Vec<&String> = if option_changed {
        have_ddl.iter().collect()
    } else {
        have_ddl.difference(&want_ddl).collect()
    };
    for privilege in revoke {
        plan.push(plain(format!("REVOKE {privilege} FROM USER {user_q}")));
    }
    let add: Vec<&String> = if option_changed {
        want_ddl.iter().collect()
    } else {
        want_ddl.difference(&have_ddl).collect()
    };
    for privilege in add {
        plan.push(plain(format!(
            "GRANT {privilege} TO USER {user_q}{}",
            if want_global_opt {
                " WITH GRANT OPTION"
            } else {
                ""
            }
        )));
    }

    // Table privileges. Firebird can drop only the grant option, but revoking
    // and granting again keeps the plan as simple as the other engines.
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
        let PrivilegeScope::Table { table, .. } = &scope else {
            continue;
        };
        let target = quote(table)?;
        let revoke: Vec<&str> = if have_opt && !want_opt {
            have.iter().map(String::as_str).collect()
        } else {
            have.difference(&want).map(String::as_str).collect()
        };
        if !revoke.is_empty() {
            plan.push(plain(format!(
                "REVOKE {} ON {target} FROM USER {user_q}",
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
                "GRANT {} ON {target} TO USER {user_q}{}",
                add.join(", "),
                if want_opt { " WITH GRANT OPTION" } else { "" }
            )));
        }
    }

    // Roles.
    let have_roles: BTreeSet<&str> = current_state
        .roles
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    let want_roles: BTreeSet<&str> = request.roles.iter().map(|r| r.name.as_str()).collect();
    for name in have_roles.difference(&want_roles) {
        plan.push(plain(format!("REVOKE {} FROM USER {user_q}", quote(name)?)));
    }
    for name in want_roles.difference(&have_roles) {
        plan.push(plain(format!("GRANT {} TO USER {user_q}", quote(name)?)));
    }

    Ok(plan)
}

/// `DROP USER` leaves the user's grants in the database, so they go first.
pub fn build_drop(user: &str) -> Result<Vec<String>, PyroError> {
    validate_username(user)?;
    let user_q = quote(user)?;
    Ok(vec![
        format!("REVOKE ALL ON ALL FROM USER {user_q}"),
        format!("DROP USER {user_q}"),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::user::NewAccount;

    fn request(grants: Vec<ScopeGrant>, roles: Vec<&str>) -> UserChangeRequest {
        UserChangeRequest {
            user: "APP_USER".into(),
            host: String::new(),
            create: None,
            new_password: None,
            attributes: AccountAttributes::default(),
            grants,
            roles: roles
                .into_iter()
                .map(|name| RoleRef {
                    name: name.into(),
                    host: None,
                })
                .collect(),
        }
    }

    fn table(name: &str, privileges: &[&str], option: bool) -> ScopeGrant {
        ScopeGrant {
            scope: PrivilegeScope::Table {
                database: "pyro".into(),
                table: name.into(),
            },
            privileges: privileges.iter().map(|p| p.to_string()).collect(),
            with_grant_option: option,
        }
    }

    fn global(privileges: &[&str]) -> ScopeGrant {
        ScopeGrant {
            scope: PrivilegeScope::Global,
            privileges: privileges.iter().map(|p| p.to_string()).collect(),
            with_grant_option: false,
        }
    }

    fn sql(plan: &[PlannedStatement]) -> Vec<String> {
        plan.iter().map(|s| s.display_sql.clone()).collect()
    }

    #[test]
    fn creates_a_user_with_ddl_table_grants_and_roles() {
        let mut req = request(
            vec![
                global(&["CREATE TABLE", "ADMIN ROLE"]),
                table("CLIENTES", &["SELECT", "INSERT"], false),
            ],
            vec!["VENTAS"],
        );
        req.create = Some(NewAccount {
            password: Some("Se'creto".into()),
            plugin: None,
        });
        let plan = build_plan(None, &req).unwrap();
        assert_eq!(
            plan[0].sql,
            "CREATE USER \"APP_USER\" PASSWORD 'Se''creto' GRANT ADMIN ROLE"
        );
        assert_eq!(
            sql(&plan),
            vec![
                "CREATE USER \"APP_USER\" PASSWORD '***' GRANT ADMIN ROLE",
                "GRANT CREATE TABLE TO USER \"APP_USER\"",
                "GRANT INSERT, SELECT ON \"CLIENTES\" TO USER \"APP_USER\"",
                "GRANT \"VENTAS\" TO USER \"APP_USER\"",
            ]
        );
    }

    #[test]
    fn diffs_an_existing_user() {
        let current = UserPermissions {
            user: "APP_USER".into(),
            host: String::new(),
            attributes: AccountAttributes::default(),
            grants: vec![
                global(&["CREATE TABLE", "DROP ANY VIEW"]),
                table("CLIENTES", &["SELECT", "INSERT"], false),
            ],
            roles: vec![RoleRef {
                name: "VENTAS".into(),
                host: None,
            }],
            unmanaged_grants: Vec::new(),
            raw_grants: Vec::new(),
        };
        let mut req = request(
            vec![
                global(&["CREATE TABLE", "ADMIN ROLE"]),
                table("CLIENTES", &["SELECT"], false),
            ],
            vec![],
        );
        req.attributes.account_locked = true;
        req.new_password = Some("nueva".into());
        assert_eq!(
            sql(&build_plan(Some(&current), &req).unwrap()),
            vec![
                "ALTER USER \"APP_USER\" INACTIVE GRANT ADMIN ROLE",
                "ALTER USER \"APP_USER\" PASSWORD '***'",
                "REVOKE DROP ANY VIEW FROM USER \"APP_USER\"",
                "REVOKE INSERT ON \"CLIENTES\" FROM USER \"APP_USER\"",
                "REVOKE \"VENTAS\" FROM USER \"APP_USER\"",
            ]
        );
    }

    #[test]
    fn refuses_unknown_privileges_and_password_expiry() {
        let req = request(vec![global(&["ALTER SYSTEM"])], vec![]);
        let current = UserPermissions {
            user: "APP_USER".into(),
            host: String::new(),
            attributes: AccountAttributes::default(),
            grants: Vec::new(),
            roles: Vec::new(),
            unmanaged_grants: Vec::new(),
            raw_grants: Vec::new(),
        };
        assert!(build_plan(Some(&current), &req).is_err());
        let mut req = request(vec![], vec![]);
        req.attributes.password_expired = true;
        assert!(build_plan(Some(&current), &req).is_err());
    }

    #[test]
    fn drop_revokes_everything_first() {
        assert_eq!(
            build_drop("ana").unwrap(),
            vec!["REVOKE ALL ON ALL FROM USER \"ana\"", "DROP USER \"ana\""]
        );
    }
}
