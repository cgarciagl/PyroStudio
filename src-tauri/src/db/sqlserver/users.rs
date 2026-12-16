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
                    ISNULL(s.name, ''), ISNULL(o.name, '') \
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
    let mut scope_map: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    let mut unmanaged = Vec::new();

    for row in &perm_rows {
        let class_desc = text(row, 0);
        let state = text(row, 1);
        let perm = text(row, 2);
        let schema = text(row, 3);
        let obj = text(row, 4);

        if class_desc == "DATABASE" && state == "GRANT" {
            raw_grants.push(format!("GRANT {perm} TO [{user}]"));
            scope_map
                .entry((String::new(), String::new()))
                .or_default()
                .insert(perm);
        } else if class_desc == "OBJECT_OR_COLUMN" && state == "GRANT" && !obj.is_empty() {
            raw_grants.push(format!("GRANT {perm} ON [{schema}].[{obj}] TO [{user}]"));
            scope_map.entry((schema, obj)).or_default().insert(perm);
        } else {
            let line = if !obj.is_empty() {
                format!("{state} {perm} ON [{schema}].[{obj}] TO [{user}]")
            } else {
                format!("{state} {perm} TO [{user}]")
            };
            raw_grants.push(line.clone());
            unmanaged.push(line);
        }
    }

    let grants: Vec<ScopeGrant> = scope_map
        .into_iter()
        .map(|((db, tbl), privs)| ScopeGrant {
            scope: if tbl.is_empty() {
                PrivilegeScope::Global
            } else {
                PrivilegeScope::Table {
                    database: db,
                    table: tbl,
                }
            },
            privileges: privs.into_iter().collect(),
            with_grant_option: false,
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

/// Builds T-SQL statements to create or update a SQL Server database user.
pub fn build_plan(
    current: Option<&UserPermissions>,
    request: &UserChangeRequest,
) -> Result<Vec<PlannedStatement>, PyroError> {
    validate_username(&request.user)?;
    let q_user = quote(&request.user)?;
    let mut plan = Vec::new();

    if current.is_none() {
        let sql = match request
            .new_password
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            Some(pass) => format!(
                "CREATE USER {q_user} WITH PASSWORD = {}",
                SQLSERVER_DIALECT.string_literal(pass)
            ),
            None => format!("CREATE USER {q_user} WITHOUT LOGIN"),
        };
        let display_sql = match request.new_password.as_deref().filter(|p| !p.is_empty()) {
            Some(_) => format!("CREATE USER {q_user} WITH PASSWORD = N'••••••••'"),
            None => sql.clone(),
        };
        plan.push(PlannedStatement { sql, display_sql });
    } else if let Some(pass) = request
        .new_password
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        plan.push(PlannedStatement {
            sql: format!(
                "ALTER USER {q_user} WITH PASSWORD = {}",
                SQLSERVER_DIALECT.string_literal(pass)
            ),
            display_sql: format!("ALTER USER {q_user} WITH PASSWORD = N'••••••••'"),
        });
    }

    // Role membership diff
    let old_roles: BTreeSet<String> = current
        .map(|c| c.roles.iter().map(|r| r.name.clone()).collect())
        .unwrap_or_default();
    let new_roles: BTreeSet<String> = request.roles.iter().map(|r| r.name.clone()).collect();

    for removed in old_roles.difference(&new_roles) {
        let q_role = quote(removed)?;
        let stmt = format!("ALTER ROLE {q_role} DROP MEMBER {q_user}");
        plan.push(PlannedStatement {
            sql: stmt.clone(),
            display_sql: stmt,
        });
    }
    for added in new_roles.difference(&old_roles) {
        let q_role = quote(added)?;
        let stmt = format!("ALTER ROLE {q_role} ADD MEMBER {q_user}");
        plan.push(PlannedStatement {
            sql: stmt.clone(),
            display_sql: stmt,
        });
    }

    Ok(plan)
}

/// Builds T-SQL to drop a SQL Server database user.
pub fn build_drop(user: &str) -> Result<Vec<String>, PyroError> {
    validate_username(user)?;
    let q_user = quote(user)?;
    Ok(vec![format!("DROP USER IF EXISTS {q_user}")])
}
