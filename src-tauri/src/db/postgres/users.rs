//! PostgreSQL roles in the account manager's model.
//!
//! PostgreSQL has roles, not `user@host` accounts, so the host is always
//! empty. The three scopes keep their meaning in Pyro's tree:
//! - global: the role attributes (`SUPERUSER`, `CREATEDB`…);
//! - database: a schema (`USAGE`, `CREATE`);
//! - table: a table or view (`SELECT`, `INSERT`…).

use std::collections::{BTreeMap, BTreeSet};

use super::introspector::{fetch_rows, literal, optional_text, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, POSTGRES_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::DatabaseUserMetadata;
use crate::db::user::{
    AccountAttributes, PasswordExpiry, PlannedStatement, PrivilegeScope, RoleRef, ScopeGrant,
    TlsRequirement, UserChangeRequest, UserPermissions,
};

/// Role attributes offered at the global scope, with their `pg_roles` column.
pub const ROLE_ATTRIBUTES: [(&str, &str); 5] = [
    ("SUPERUSER", "rolsuper"),
    ("CREATEDB", "rolcreatedb"),
    ("CREATEROLE", "rolcreaterole"),
    ("REPLICATION", "rolreplication"),
    ("BYPASSRLS", "rolbypassrls"),
];
const SCHEMA_PRIVILEGES: [&str; 2] = ["USAGE", "CREATE"];
const TABLE_PRIVILEGES: [&str; 7] = [
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "TRUNCATE",
    "REFERENCES",
    "TRIGGER",
];
const ALL_PRIVILEGES: &str = "ALL PRIVILEGES";

fn quote(name: &str) -> String {
    POSTGRES_DIALECT.quote_name(name)
}

fn is_true(value: &str) -> bool {
    matches!(value, "t" | "true")
}

/// Login roles and group roles, without the built-in `pg_*` ones.
pub async fn list_users(
    backend: &dyn DatabaseBackend,
) -> Result<Vec<DatabaseUserMetadata>, PyroError> {
    let rows = fetch_rows(
        backend,
        "SELECT rolname::text, (NOT rolcanlogin)::text, \
            coalesce(rolvaliduntil < now(), false)::text \
         FROM pg_roles WHERE rolname !~ '^pg_' ORDER BY rolname",
    )
    .await?;
    Ok(rows
        .iter()
        .map(|row| DatabaseUserMetadata {
            user: text(row, 0),
            host: String::new(),
            plugin: None,
            account_locked: is_true(&text(row, 1)),
            password_expired: is_true(&text(row, 2)),
        })
        .collect())
}

pub async fn permissions(
    backend: &dyn DatabaseBackend,
    user: &str,
) -> Result<UserPermissions, PyroError> {
    let role = literal(user);
    let rows = fetch_rows(
        backend,
        &format!(
            "SELECT rolsuper::text, rolcreatedb::text, rolcreaterole::text, rolreplication::text, \
                rolbypassrls::text, (NOT rolcanlogin)::text, rolconnlimit, \
                coalesce(rolvaliduntil < now(), false)::text, oid::text \
             FROM pg_roles WHERE rolname = {role}"
        ),
    )
    .await?;
    let row = rows.first().ok_or_else(|| {
        PyroError::InvalidOperation(crate::tr!("db.users.roleNotFound", user = user))
    })?;
    let oid = text(row, 8);
    let connection_limit: i64 = text(row, 6).parse().unwrap_or(-1);
    let attributes = AccountAttributes {
        plugin: None,
        account_locked: is_true(&text(row, 5)),
        password_expired: is_true(&text(row, 7)),
        password_expiry: PasswordExpiry::Default,
        tls: TlsRequirement::None,
        max_queries_per_hour: 0,
        max_updates_per_hour: 0,
        max_connections_per_hour: 0,
        max_user_connections: connection_limit.max(0) as u64,
    };

    let mut grants = Vec::new();
    let global: Vec<String> = ROLE_ATTRIBUTES
        .iter()
        .enumerate()
        .filter(|(i, _)| is_true(&text(row, *i)))
        .map(|(_, (name, _))| name.to_string())
        .collect();
    if !global.is_empty() {
        grants.push(ScopeGrant {
            scope: PrivilegeScope::Global,
            privileges: global,
            with_grant_option: false,
        });
    }

    // Explicit ACL entries for this role on user schemas and their tables.
    let acl_rows = fetch_rows(
        backend,
        &format!(
            "SELECT n.nspname::text, NULL::text, a.privilege_type, a.is_grantable::text \
             FROM pg_namespace n, aclexplode(n.nspacl) a \
             WHERE a.grantee = {oid} AND n.nspname !~ '^pg_' AND n.nspname <> 'information_schema' \
             UNION ALL \
             SELECT n.nspname::text, c.relname::text, a.privilege_type, a.is_grantable::text \
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace, aclexplode(c.relacl) a \
             WHERE a.grantee = {oid} AND c.relkind IN ('r', 'p', 'v', 'm', 'f') \
                AND n.nspname !~ '^pg_' AND n.nspname <> 'information_schema' \
             ORDER BY 1, 2 NULLS FIRST, 3"
        ),
    )
    .await?;
    let mut by_scope: BTreeMap<(String, Option<String>), (Vec<String>, bool)> = BTreeMap::new();
    for acl in &acl_rows {
        let entry = by_scope
            .entry((text(acl, 0), optional_text(acl, 1)))
            .or_default();
        let privilege = text(acl, 2);
        if !entry.0.contains(&privilege) {
            entry.0.push(privilege);
        }
        entry.1 |= is_true(&text(acl, 3));
    }
    let mut raw_grants = Vec::new();
    for ((schema, table), (privileges, grantable)) in by_scope {
        let target = match &table {
            Some(t) => format!("TABLE {}.{}", quote(&schema), quote(t)),
            None => format!("SCHEMA {}", quote(&schema)),
        };
        raw_grants.push(format!(
            "GRANT {} ON {target} TO {}{}",
            privileges.join(", "),
            quote(user),
            if grantable { " WITH GRANT OPTION" } else { "" }
        ));
        grants.push(ScopeGrant {
            scope: match table {
                Some(table) => PrivilegeScope::Table {
                    database: schema,
                    table,
                },
                None => PrivilegeScope::Database { database: schema },
            },
            privileges,
            with_grant_option: grantable,
        });
    }

    let roles = fetch_rows(
        backend,
        &format!(
            "SELECT r.rolname::text FROM pg_auth_members m JOIN pg_roles r ON r.oid = m.roleid \
             WHERE m.member = {oid} ORDER BY 1"
        ),
    )
    .await?
    .iter()
    .map(|row| RoleRef {
        name: text(row, 0),
        host: None,
    })
    .collect();

    Ok(UserPermissions {
        user: user.to_string(),
        host: String::new(),
        attributes,
        grants,
        roles,
        unmanaged_grants: Vec::new(),
        raw_grants,
    })
}

fn validate_role(name: &str) -> Result<(), PyroError> {
    if name.trim().is_empty() || name.len() > 63 || name.contains('\0') {
        return Err(PyroError::InvalidIdentifier(crate::tr!(
            "db.postgres.users.__1",
            name = name
        )));
    }
    Ok(())
}

/// Privileges of a scope from a grant list, with `ALL PRIVILEGES` expanded.
fn scope_privileges(grants: &[ScopeGrant], scope: &PrivilegeScope) -> (BTreeSet<String>, bool) {
    let catalogue: &[&str] = match scope {
        PrivilegeScope::Global => &[],
        PrivilegeScope::Database { .. } => &SCHEMA_PRIVILEGES,
        PrivilegeScope::Table { .. } => &TABLE_PRIVILEGES,
    };
    let mut set = BTreeSet::new();
    let mut grant_option = false;
    for grant in grants.iter().filter(|g| &g.scope == scope) {
        grant_option |= grant.with_grant_option;
        for privilege in &grant.privileges {
            let upper = privilege.trim().to_uppercase();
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
    let allowed: Vec<&str> = match scope {
        PrivilegeScope::Global => ROLE_ATTRIBUTES.iter().map(|(name, _)| *name).collect(),
        PrivilegeScope::Database { .. } => SCHEMA_PRIVILEGES.to_vec(),
        PrivilegeScope::Table { .. } => TABLE_PRIVILEGES.to_vec(),
    };
    match privileges.iter().find(|p| !allowed.contains(&p.as_str())) {
        Some(bad) => Err(PyroError::InvalidOperation(crate::tr!(
            "db.postgres.users.__2",
            bad = bad
        ))),
        None => Ok(()),
    }
}

fn target_sql(scope: &PrivilegeScope) -> Result<String, PyroError> {
    Ok(match scope {
        PrivilegeScope::Global => unreachable!("role attributes are not granted"),
        PrivilegeScope::Database { database } => {
            format!("SCHEMA {}", POSTGRES_DIALECT.quote_identifier(database)?)
        }
        PrivilegeScope::Table { database, table } => format!(
            "TABLE {}",
            POSTGRES_DIALECT.qualify_table(Some(database), table)?
        ),
    })
}

/// Statements that take the role from `current` (absent when it is being
/// created) to `request`. Passwords only appear in `sql`, masked in `display_sql`.
pub fn build_plan(
    current: Option<&UserPermissions>,
    request: &UserChangeRequest,
) -> Result<Vec<PlannedStatement>, PyroError> {
    validate_role(&request.user)?;
    let role = POSTGRES_DIALECT.quote_identifier(&request.user)?;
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
        let login = if request.attributes.account_locked {
            "NOLOGIN"
        } else {
            "LOGIN"
        };
        match create.password.as_deref().filter(|p| !p.is_empty()) {
            Some(password) => plan.push(PlannedStatement {
                sql: format!(
                    "CREATE ROLE {role} {login} PASSWORD {}",
                    POSTGRES_DIALECT.string_literal(password)
                ),
                display_sql: format!("CREATE ROLE {role} {login} PASSWORD '***'"),
            }),
            None => plan.push(plain(format!("CREATE ROLE {role} {login}"))),
        }
    } else if current.is_none() {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "db.users.roleNotFound",
            user = request.user
        )));
    }

    if let Some(password) = request.new_password.as_deref().filter(|p| !p.is_empty()) {
        plan.push(PlannedStatement {
            sql: format!(
                "ALTER ROLE {role} PASSWORD {}",
                POSTGRES_DIALECT.string_literal(password)
            ),
            display_sql: format!("ALTER ROLE {role} PASSWORD '***'"),
        });
    }

    // Attributes that ALTER ROLE changes in one statement.
    let mut options = Vec::new();
    if request.create.is_none()
        && request.attributes.account_locked != current_state.attributes.account_locked
    {
        options.push(if request.attributes.account_locked {
            "NOLOGIN".to_string()
        } else {
            "LOGIN".to_string()
        });
    }
    if request.attributes.max_user_connections != current_state.attributes.max_user_connections {
        let limit = match request.attributes.max_user_connections {
            0 => -1,
            n => n as i64,
        };
        options.push(format!("CONNECTION LIMIT {limit}"));
    }
    let (want_global, _) = scope_privileges(&request.grants, &PrivilegeScope::Global);
    check_privileges(&PrivilegeScope::Global, &want_global)?;
    let (have_global, _) = scope_privileges(&current_state.grants, &PrivilegeScope::Global);
    for (name, _) in ROLE_ATTRIBUTES {
        match (have_global.contains(name), want_global.contains(name)) {
            (false, true) => options.push(name.to_string()),
            (true, false) => options.push(format!("NO{name}")),
            _ => {}
        }
    }
    if !options.is_empty() {
        plan.push(plain(format!("ALTER ROLE {role} {}", options.join(" "))));
    }

    // Schema and table privileges.
    let scopes: BTreeSet<PrivilegeScope> = request
        .grants
        .iter()
        .chain(current_state.grants.iter())
        .map(|g| g.scope.clone())
        .filter(|s| *s != PrivilegeScope::Global)
        .collect();
    for scope in scopes {
        let (want, want_option) = scope_privileges(&request.grants, &scope);
        check_privileges(&scope, &want)?;
        let (have, have_option) = scope_privileges(&current_state.grants, &scope);
        let target = target_sql(&scope)?;
        let revoke: Vec<&String> = have.difference(&want).collect();
        if !revoke.is_empty() {
            plan.push(plain(format!(
                "REVOKE {} ON {target} FROM {role}",
                revoke
                    .iter()
                    .map(|p| p.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        let add: Vec<&String> = if want_option != have_option && want_option {
            want.iter().collect()
        } else {
            want.difference(&have).collect()
        };
        if !add.is_empty() {
            plan.push(plain(format!(
                "GRANT {} ON {target} TO {role}{}",
                add.iter()
                    .map(|p| p.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                if want_option {
                    " WITH GRANT OPTION"
                } else {
                    ""
                }
            )));
        }
        if have_option && !want_option && !want.is_empty() {
            plan.push(plain(format!(
                "REVOKE GRANT OPTION FOR {} ON {target} FROM {role}",
                want.iter()
                    .map(|p| p.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }

    // Role memberships.
    let have_roles: BTreeSet<&str> = current_state
        .roles
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    let want_roles: BTreeSet<&str> = request.roles.iter().map(|r| r.name.as_str()).collect();
    for name in have_roles.difference(&want_roles) {
        plan.push(plain(format!(
            "REVOKE {} FROM {role}",
            POSTGRES_DIALECT.quote_identifier(name)?
        )));
    }
    for name in want_roles.difference(&have_roles) {
        validate_role(name)?;
        plan.push(plain(format!(
            "GRANT {} TO {role}",
            POSTGRES_DIALECT.quote_identifier(name)?
        )));
    }
    Ok(plan)
}

/// `DROP ROLE` fails while the role still holds privileges or owns objects, so the
/// role's objects in the current database pass to the connected user and its
/// privileges are revoked first. Privileges in other databases still block the drop.
pub fn build_drop(user: &str) -> Result<Vec<String>, PyroError> {
    validate_role(user)?;
    let role = POSTGRES_DIALECT.quote_identifier(user)?;
    Ok(vec![
        format!("REASSIGN OWNED BY {role} TO CURRENT_USER"),
        format!("DROP OWNED BY {role}"),
        format!("DROP ROLE {role}"),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::user::NewAccount;

    fn request(grants: Vec<ScopeGrant>, roles: &[&str]) -> UserChangeRequest {
        UserChangeRequest {
            user: "ana".into(),
            host: String::new(),
            create: None,
            new_password: None,
            attributes: AccountAttributes::default(),
            grants,
            roles: roles
                .iter()
                .map(|r| RoleRef {
                    name: r.to_string(),
                    host: None,
                })
                .collect(),
        }
    }

    fn grant(scope: PrivilegeScope, privileges: &[&str]) -> ScopeGrant {
        ScopeGrant {
            scope,
            privileges: privileges.iter().map(|p| p.to_string()).collect(),
            with_grant_option: false,
        }
    }

    #[test]
    fn creating_a_role_masks_its_password() {
        let mut req = request(
            vec![grant(
                PrivilegeScope::Table {
                    database: "ventas".into(),
                    table: "pedidos".into(),
                },
                &["SELECT", "INSERT"],
            )],
            &["lectores"],
        );
        req.create = Some(NewAccount {
            password: Some("s3'cret".into()),
            plugin: None,
        });
        let plan = build_plan(None, &req).unwrap();
        assert_eq!(plan[0].sql, "CREATE ROLE \"ana\" LOGIN PASSWORD 's3''cret'");
        assert_eq!(
            plan[0].display_sql,
            "CREATE ROLE \"ana\" LOGIN PASSWORD '***'"
        );
        assert_eq!(
            plan[1].sql,
            "GRANT INSERT, SELECT ON TABLE \"ventas\".\"pedidos\" TO \"ana\""
        );
        assert_eq!(plan[2].sql, "GRANT \"lectores\" TO \"ana\"");
    }

    #[test]
    fn changes_become_alter_grant_and_revoke() {
        let schema = PrivilegeScope::Database {
            database: "app".into(),
        };
        let current = UserPermissions {
            user: "ana".into(),
            host: String::new(),
            attributes: AccountAttributes::default(),
            grants: vec![
                grant(PrivilegeScope::Global, &["CREATEDB"]),
                grant(schema.clone(), &["USAGE", "CREATE"]),
            ],
            roles: vec![RoleRef {
                name: "viejo".into(),
                host: None,
            }],
            unmanaged_grants: vec![],
            raw_grants: vec![],
        };
        let mut req = request(
            vec![
                grant(PrivilegeScope::Global, &["CREATEROLE"]),
                grant(schema, &["USAGE"]),
            ],
            &[],
        );
        req.attributes.max_user_connections = 5;
        let plan: Vec<String> = build_plan(Some(&current), &req)
            .unwrap()
            .into_iter()
            .map(|s| s.sql)
            .collect();
        assert_eq!(
            plan,
            vec![
                "ALTER ROLE \"ana\" CONNECTION LIMIT 5 NOCREATEDB CREATEROLE",
                "REVOKE CREATE ON SCHEMA \"app\" FROM \"ana\"",
                "REVOKE \"viejo\" FROM \"ana\"",
            ]
        );
        assert!(build_plan(
            Some(&current),
            &request(vec![grant(PrivilegeScope::Global, &["FILE"])], &[])
        )
        .is_err());
    }
}
