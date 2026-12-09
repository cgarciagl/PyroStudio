//! Runtime privilege probing for Oracle connections.
//!
//! Many server tools read `V$` dynamic performance views (which require
//! `SELECT_CATALOG_ROLE`, `SELECT ANY DICTIONARY`, or explicit grants) or run
//! `CREATE USER` / `DROP USER` / `ALTER SYSTEM`. Instead of exposing broken
//! screens to unprivileged users, PyroStudio probes these privileges on connect
//! and builds the dynamic `EngineFeature` list from what the user can actually
//! access.

use crate::db::backend::DatabaseBackend;
use crate::db::features::EngineFeature;

use super::introspector::text;

/// Privileges detected for the connected Oracle session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OraclePrivileges {
    pub v_session: bool,
    pub v_lock: bool,
    pub v_sql: bool,
    pub v_sql_plan: bool,
    pub v_sysstat: bool,
    pub alter_system: bool,
    pub create_user: bool,
    pub drop_user: bool,
}

async fn can_query(backend: &dyn DatabaseBackend, sql: &str) -> bool {
    backend.execute_query(sql, None).await.is_ok()
}

/// Probes the current session's system privileges and `V$` view access.
/// Never fails: missing permissions simply yield `false`.
pub async fn detect_privileges(backend: &dyn DatabaseBackend) -> OraclePrivileges {
    let mut privs = OraclePrivileges::default();

    if let Ok(res) = backend
        .execute_query(
            "SELECT privilege FROM session_privs \
             WHERE privilege IN ('CREATE USER', 'DROP USER', 'ALTER SYSTEM')",
            None,
        )
        .await
    {
        for row in &res.rows {
            match text(row, 0).as_str() {
                "CREATE USER" => privs.create_user = true,
                "DROP USER" => privs.drop_user = true,
                "ALTER SYSTEM" => privs.alter_system = true,
                _ => {}
            }
        }
    }

    privs.v_session = can_query(backend, "SELECT 1 FROM v$session WHERE ROWNUM = 1").await;
    privs.v_lock = can_query(backend, "SELECT 1 FROM v$lock WHERE ROWNUM = 1").await;
    privs.v_sql = can_query(backend, "SELECT 1 FROM v$sql WHERE ROWNUM = 1").await;
    privs.v_sql_plan = can_query(backend, "SELECT 1 FROM v$sql_plan WHERE ROWNUM = 1").await;
    privs.v_sysstat = can_query(backend, "SELECT 1 FROM v$sysstat WHERE ROWNUM = 1").await;

    privs
}

/// Computes the list of `EngineFeature`s available for an Oracle session with
/// the given privileges.
pub fn features_for(privs: &OraclePrivileges) -> Vec<EngineFeature> {
    use EngineFeature::*;
    let mut features = EngineFeature::supported_by(crate::db::engine::DbEngine::Oracle);

    if privs.v_sql_plan {
        features.push(AnalyzeExecution);
    }
    if privs.v_session {
        features.push(ProcessList);
    }
    if privs.v_lock && privs.v_session {
        features.push(LocksInspector);
    }
    if privs.v_sql {
        features.push(SlowQueryAnalyzer);
    }
    if privs.v_sysstat && privs.v_session {
        features.push(Dashboard);
        features.push(HealthMonitor);
    }
    if privs.create_user {
        features.push(Users);
    }
    if privs.create_user && privs.drop_user {
        features.push(DatabaseManagement);
    }

    features
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn unprivileged_user_gets_only_base_features() {
        let features = features_for(&OraclePrivileges::default());
        assert!(features.contains(&EngineFeature::Comments));
        assert!(features.contains(&EngineFeature::SqlDump));
        assert!(features.contains(&EngineFeature::Routines));
        assert!(features.contains(&EngineFeature::Sequences));
        assert!(features.contains(&EngineFeature::TableMaintenance));
        assert!(features.contains(&EngineFeature::Partitions));
        assert!(!features.contains(&EngineFeature::ProcessList));
        assert!(!features.contains(&EngineFeature::LocksInspector));
        assert!(!features.contains(&EngineFeature::SlowQueryAnalyzer));
        assert!(!features.contains(&EngineFeature::Dashboard));
        assert!(!features.contains(&EngineFeature::HealthMonitor));
        assert!(!features.contains(&EngineFeature::AnalyzeExecution));
        assert!(!features.contains(&EngineFeature::Users));
        assert!(!features.contains(&EngineFeature::DatabaseManagement));
    }

    #[test]
    fn dba_user_gets_all_phase6_features_without_duplicates() {
        let privs = OraclePrivileges {
            v_session: true,
            v_lock: true,
            v_sql: true,
            v_sql_plan: true,
            v_sysstat: true,
            alter_system: true,
            create_user: true,
            drop_user: true,
        };
        let features = features_for(&privs);
        let unique: HashSet<_> = features.iter().collect();
        assert_eq!(unique.len(), features.len());
        for expected in [
            EngineFeature::AnalyzeExecution,
            EngineFeature::ProcessList,
            EngineFeature::LocksInspector,
            EngineFeature::SlowQueryAnalyzer,
            EngineFeature::Dashboard,
            EngineFeature::HealthMonitor,
            EngineFeature::Routines,
            EngineFeature::Sequences,
            EngineFeature::Users,
            EngineFeature::TableMaintenance,
            EngineFeature::DatabaseManagement,
            EngineFeature::Partitions,
        ] {
            assert!(features.contains(&expected), "missing {expected:?}");
        }
    }
}
