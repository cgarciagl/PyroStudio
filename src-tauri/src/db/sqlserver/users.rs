//! SQL Server database users, roles, and permissions (`sys.database_principals`,
//! `sys.database_role_members`, `sys.database_permissions`, Phase 6).

use std::collections::{BTreeMap, BTreeSet};

use super::introspector::{fetch_rows, flag, integer, literal, optional_text, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, SQLSERVER_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::DatabaseUserMetadata;
use crate::db::user::{
    AccountAttributes, PasswordExpiry, PlannedStatement, PrivilegeScope, RoleRef, ScopeGrant,
    TlsRequirement, UserChangeRequest, UserPermissions,
};

fn quote(name: &str) -> Result<String, PyroError> {
    SQLSERVER_DIALECT.quote_identifier(name)
}

fn validate_username(name: &str) -> Result<(), PyroError> {
    if name.trim().is_empty() || name.chars().count() > 128 || name.contains('\0') {
        return Err(PyroError::InvalidIdentifier(format!(
            "Nombre de usuario no válido: '{name}'."
        )));
    }
    Ok(())
}

/// Checks whether the current SQL Server session can manage database users.
pub async fn can_manage_users(backend: &dyn DatabaseBackend) -> bool {
    fetch_rows(
        backend,
        "SELECT CASE WHEN ISNULL(IS_SRVROLEMEMBER('sysadmin'), 0) = 1 \
                      OR ISNULL(IS_MEMBER('db_owner'), 0) = 1 \
                      OR ISNULL(IS_MEMBER('db_securityadmin'), 0) = 1 \
                      OR HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'ALTER ANY USER') = 1 \
                 THEN 1 ELSE 0 END",
    )
    .await
    .ok()
    .and_then(|rows| rows.first().map(|r| integer(r, 0) == 1))
    .unwrap_or(false)
}

/// Lists SQL Server database users (`sys.database_principals`).
pub async fn list_users(
    backend: &dyn DatabaseBackend,
) -> Result<Vec<DatabaseUserMetadata>, PyroError> {
    let rows = fetch_rows(
        backend,
        "SELECT dp.name, dp.type_desc, ISNULL(sp.is_disabled, 0) \
         FROM sys.database_principals dp \
         LEFT JOIN sys.server_principals sp ON sp.sid = dp.sid \
         WHERE dp.type IN ('S', 'U', 'G', 'E', 'X') \
           AND dp.name NOT IN ('guest', 'INFORMATION_SCHEMA', 'sys') \
         ORDER BY dp.name",
    )
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| DatabaseUserMetadata {
            user: text(&row, 0),
            host: String::new(),
            plugin: optional_text(&row, 1),
            account_locked: flag(&row, 2),
            password_expired: false,
        })
        .collect())
}

/// Loads roles and database/object permissions for a SQL Server database user.
pub async fn permissions(
    backend: &dyn DatabaseBackend,
    user: &str,
) -> Result<UserPermissions, PyroError> {
    validate_username(user)?;

    let role_rows = fetch_rows(
        backend,
        &format!(
            "SELECT r.name \
             FROM sys.database_role_members rm \
             JOIN sys.database_principals r ON r.principal_id = rm.role_principal_id \
             JOIN sys.database_principals m ON m.principal_id = rm.member_principal_id \
             WHERE m.name = {} \
             ORDER BY r.name",
            literal(user)
        ),
    )
    .await
    .unwrap_or_default();

    let roles: Vec<RoleRef> = role_rows
        .into_iter()
        .map(|r| RoleRef {
            name: text(&r, 0),
            host: None,
        })
        .collect();

    let perm_rows = fetch_rows(
        backend,
        &format!(
            "SELECT p.class_desc, p.state_desc, p.permission_name, \
                    ISNULL(s.name, ''), ISNULL(o.name, ''), p.minor_id \
             FROM sys.database_permissions p \
             JOIN sys.database_principals dp ON dp.principal_id = p.grantee_principal_id \
             LEFT JOIN sys.objects o ON p.class = 1 AND o.object_id = p.major_id \
             LEFT JOIN sys.schemas s ON (p.class = 1 AND s.schema_id = o.schema_id) \
                                     OR (p.class = 3 AND s.schema_id = p.major_id) \
             WHERE dp.name = {} \
             ORDER BY p.class_desc, s.name, o.name, p.permission_name",
            literal(user)
        ),
    )
    .await
    .unwrap_or_default();

    let mut raw_grants = Vec::new();
    let mut scope_map: BTreeMap<PrivilegeScope, (BTreeSet<String>, bool)> = BTreeMap::new();
    let mut unmanaged = Vec::new();
    let user_q = quote(user)?;

    for row in &perm_rows {
        let class_desc = text(row, 0);
        let state = text(row, 1);
        let perm = text(row, 2);
        let schema = text(row, 3);
        let obj = text(row, 4);
        let column_level = integer(row, 5) != 0;
        let granted = state == "GRANT" || state == "GRANT_WITH_GRANT_OPTION";
        let with_option = state == "GRANT_WITH_GRANT_OPTION";
        let (scope, target) = match class_desc.as_str() {
            "DATABASE" => (Some(PrivilegeScope::Global), String::new()),
            "SCHEMA" if !schema.is_empty() => (
                Some(PrivilegeScope::Database {
                    database: schema.clone(),
                }),
                format!(" ON SCHEMA::{}", quote(&schema)?),
            ),
            "OBJECT_OR_COLUMN" if !obj.is_empty() && !column_level => (
                Some(PrivilegeScope::Table {
                    database: schema.clone(),
                    table: obj.clone(),
                }),
                format!(" ON OBJECT::{}.{}", quote(&schema)?, quote(&obj)?),
            ),
            _ if !obj.is_empty() => (None, format!(" ON {}.{}", quote(&schema)?, quote(&obj)?)),
            _ => (None, String::new()),
        };
        let verb = if granted { "GRANT" } else { state.as_str() };
        let suffix = if with_option {
            " WITH GRANT OPTION"
        } else {
            ""
        };
        let line = format!("{verb} {perm}{target} TO {user_q}{suffix}");
        raw_grants.push(line.clone());
        match scope {
            // CONNECT is part of every database user: it is not a choice.
            Some(PrivilegeScope::Global) if perm == "CONNECT" => {}
            Some(scope) if granted => {
                let entry = scope_map.entry(scope).or_default();
                entry.0.insert(perm);
                entry.1 |= with_option;
            }
            _ => unmanaged.push(line),
        }
    }

    let grants: Vec<ScopeGrant> = scope_map
        .into_iter()
        .map(|(scope, (privs, with_grant_option))| ScopeGrant {
            scope,
            privileges: privs.into_iter().collect(),
            with_grant_option,
        })
        .collect();

    Ok(UserPermissions {
        user: user.to_string(),
        host: String::new(),
        attributes: AccountAttributes {
            plugin: Some("SQL_USER".into()),
            account_locked: false,
            password_expired: false,
            password_expiry: PasswordExpiry::Default,
            tls: TlsRequirement::None,
            max_queries_per_hour: 0,
            max_updates_per_hour: 0,
            max_connections_per_hour: 0,
            max_user_connections: 0,
        },
        grants,
        roles,
        unmanaged_grants: unmanaged,
        raw_grants,
    })
}

/// Privileges of the current database (the `Global` scope: a SQL Server
/// user belongs to one database).
const DATABASE_PRIVILEGES: &[&str] = &[
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "EXECUTE",
    "REFERENCES",
    "VIEW DEFINITION",
    "SHOWPLAN",
    "CREATE TABLE",
    "CREATE VIEW",
    "CREATE PROCEDURE",
    "CREATE FUNCTION",
    "CREATE SCHEMA",
    "ALTER",
    "ALTER ANY SCHEMA",
    "BACKUP DATABASE",
    "CONTROL",
];

/// Privileges on a schema (the `Database` scope: the app's "database" is a
/// SQL Server schema).
const SCHEMA_PRIVILEGES: &[&str] = &[
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "EXECUTE",
    "REFERENCES",
    "VIEW DEFINITION",
    "ALTER",
    "CONTROL",
];

const TABLE_PRIVILEGES: &[&str] = &[
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "REFERENCES",
    "VIEW DEFINITION",
    "ALTER",
    "CONTROL",
];

const ALL_PRIVILEGES: &str = "ALL PRIVILEGES";

fn catalogue(scope: &PrivilegeScope) -> &'static [&'static str] {
    match scope {
        PrivilegeScope::Global => DATABASE_PRIVILEGES,
        PrivilegeScope::Database { .. } => SCHEMA_PRIVILEGES,
        PrivilegeScope::Table { .. } => TABLE_PRIVILEGES,
    }
}

/// Privileges asked for one scope (`ALL PRIVILEGES` expanded) and whether
/// they carry the grant option. Anything outside the catalogue is refused,
/// so no text reaches the SQL unchecked.
fn scope_privileges(
    grants: &[ScopeGrant],
    scope: &PrivilegeScope,
) -> Result<(BTreeSet<String>, bool), PyroError> {
    let allowed = catalogue(scope);
    let mut set = BTreeSet::new();
    let mut grant_option = false;
    for grant in grants.iter().filter(|g| &g.scope == scope) {
        grant_option |= grant.with_grant_option;
        for privilege in &grant.privileges {
            let upper = privilege.trim().to_ascii_uppercase();
            if upper == ALL_PRIVILEGES {
                set.extend(allowed.iter().map(|p| p.to_string()));
            } else if allowed.contains(&upper.as_str()) {
                set.insert(upper);
            } else {
                return Err(PyroError::InvalidOperation(format!(
                    "SQL Server no admite el privilegio '{privilege}' en este ámbito."
                )));
            }
        }
    }
    let grant_option = grant_option && !set.is_empty();
    Ok((set, grant_option))
}

fn securable(scope: &PrivilegeScope) -> Result<String, PyroError> {
    Ok(match scope {
        PrivilegeScope::Global => String::new(),
        PrivilegeScope::Database { database } => format!(" ON SCHEMA::{}", quote(database)?),
        PrivilegeScope::Table { database, table } => {
            format!(" ON OBJECT::{}.{}", quote(database)?, quote(table)?)
        }
    })
}

/// What the server already has for an account, read before planning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountContext {
    /// The current database is contained: its users can have a password.
    pub contained: bool,
    /// Server login: the one named like a new user, or the one an existing
    /// user is mapped to.
    pub login: Option<String>,
}

pub async fn account_context(
    backend: &dyn DatabaseBackend,
    user: &str,
    creating: bool,
) -> Result<AccountContext, PyroError> {
    let login_sql = if creating {
        format!(
            "SELECT name FROM sys.server_principals \
             WHERE name = {} AND type IN ('S', 'U', 'G')",
            literal(user)
        )
    } else {
        format!(
            "SELECT sp.name FROM sys.database_principals dp \
             JOIN sys.server_principals sp ON sp.sid = dp.sid \
             WHERE dp.name = {}",
            literal(user)
        )
    };
    let contained = fetch_rows(
        backend,
        "SELECT CAST(containment AS int) FROM sys.databases WHERE name = DB_NAME()",
    )
    .await?
    .first()
    .is_some_and(|row| integer(row, 0) != 0);
    let login = fetch_rows(backend, &login_sql)
        .await?
        .first()
        .map(|row| text(row, 0));
    Ok(AccountContext { contained, login })
}

fn plain(sql: String) -> PlannedStatement {
    PlannedStatement {
        display_sql: sql.clone(),
        sql,
    }
}

fn with_password(sql: String, password: &str) -> PlannedStatement {
    PlannedStatement {
        display_sql: format!("{sql} N'••••••••'"),
        sql: format!("{sql} {}", SQLSERVER_DIALECT.string_literal(password)),
    }
}

/// Builds T-SQL statements to create or update a SQL Server database user.
///
/// A new user with a password gets a server login of the same name (or,
/// in a contained database, a password of its own); without a password it
/// is mapped to the login of that name when there is one, and is created
/// `WITHOUT LOGIN` otherwise. Privileges apply to the current database,
/// a schema, or one table or view.
pub fn build_plan(
    current: Option<&UserPermissions>,
    request: &UserChangeRequest,
    context: &AccountContext,
) -> Result<Vec<PlannedStatement>, PyroError> {
    validate_username(&request.user)?;
    let q_user = quote(&request.user)?;
    let mut plan = Vec::new();
    let password = |p: Option<&str>| p.map(str::trim).filter(|p| !p.is_empty()).map(String::from);

    if current.is_none() {
        let new_password = password(
            request
                .create
                .as_ref()
                .and_then(|c| c.password.as_deref())
                .or(request.new_password.as_deref()),
        );
        match (new_password, &context.login) {
            (Some(pass), _) if context.contained => plan.push(with_password(
                format!("CREATE USER {q_user} WITH PASSWORD ="),
                &pass,
            )),
            (Some(_), Some(login)) => {
                return Err(PyroError::InvalidOperation(format!(
                    "Ya existe el inicio de sesión '{login}' en el servidor. Deja la contraseña vacía para darle acceso a esta base de datos."
                )))
            }
            (Some(pass), None) => {
                plan.push(with_password(
                    format!("CREATE LOGIN {q_user} WITH PASSWORD ="),
                    &pass,
                ));
                plan.push(plain(format!("CREATE USER {q_user} FOR LOGIN {q_user}")));
            }
            (None, Some(login)) => plan.push(plain(format!(
                "CREATE USER {q_user} FOR LOGIN {}",
                quote(login)?
            ))),
            (None, None) => plan.push(plain(format!("CREATE USER {q_user} WITHOUT LOGIN"))),
        }
    } else if let Some(pass) = password(request.new_password.as_deref()) {
        plan.push(match &context.login {
            Some(login) => with_password(
                format!("ALTER LOGIN {} WITH PASSWORD =", quote(login)?),
                &pass,
            ),
            None => with_password(format!("ALTER USER {q_user} WITH PASSWORD ="), &pass),
        });
    }

    // Privileges: revoked (CASCADE takes back what they were passed on to)
    // and granted again when only the grant option changes.
    let empty = Vec::new();
    let have_grants = current.map(|c| &c.grants).unwrap_or(&empty);
    let scopes: BTreeSet<PrivilegeScope> = request
        .grants
        .iter()
        .chain(have_grants.iter())
        .map(|g| g.scope.clone())
        .collect();
    for scope in scopes {
        let (want, want_opt) = scope_privileges(&request.grants, &scope)?;
        let (have, have_opt) = scope_privileges(have_grants, &scope)?;
        let target = securable(&scope)?;
        let option_changed = want_opt != have_opt;
        let revoke: Vec<&str> = if option_changed && have_opt {
            have.iter().map(String::as_str).collect()
        } else {
            have.difference(&want).map(String::as_str).collect()
        };
        if !revoke.is_empty() {
            plan.push(plain(format!(
                "REVOKE {}{target} FROM {q_user} CASCADE",
                revoke.join(", ")
            )));
        }
        let add: Vec<&str> = if option_changed {
            want.iter().map(String::as_str).collect()
        } else {
            want.difference(&have).map(String::as_str).collect()
        };
        if !add.is_empty() {
            plan.push(plain(format!(
                "GRANT {}{target} TO {q_user}{}",
                add.join(", "),
                if want_opt { " WITH GRANT OPTION" } else { "" }
            )));
        }
    }

    // Role membership diff
    let old_roles: BTreeSet<String> = current
        .map(|c| c.roles.iter().map(|r| r.name.clone()).collect())
        .unwrap_or_default();
    let new_roles: BTreeSet<String> = request.roles.iter().map(|r| r.name.clone()).collect();

    for removed in old_roles.difference(&new_roles) {
        plan.push(plain(format!(
            "ALTER ROLE {} DROP MEMBER {q_user}",
            quote(removed)?
        )));
    }
    for added in new_roles.difference(&old_roles) {
        plan.push(plain(format!(
            "ALTER ROLE {} ADD MEMBER {q_user}",
            quote(added)?
        )));
    }

    Ok(plan)
}

/// Builds T-SQL to drop a SQL Server database user.
pub fn build_drop(user: &str) -> Result<Vec<String>, PyroError> {
    validate_username(user)?;
    let q_user = quote(user)?;
    Ok(vec![format!("DROP USER IF EXISTS {q_user}")])
}
