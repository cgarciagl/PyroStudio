use serde::{Deserialize, Serialize};

use super::engine::DbEngine;

/// Parts of the interface that only exist for some engines. The frontend hides
/// what the connected engine does not list instead of checking engine names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EngineFeature {
    /// Server metrics panel (QPS, buffer pool, connections).
    Dashboard,
    HealthMonitor,
    SlowQueryAnalyzer,
    ProcessList,
    IndexAdvisor,
    SchemaDiff,
    /// OPTIMIZE / ANALYZE / CHECK / REPAIR.
    TableMaintenance,
    /// Logical `.sql` dump and restore.
    SqlDump,
    /// Copy of the database file (`VACUUM INTO`).
    FileBackup,
    /// Backup profiles that the background scheduler runs.
    ScheduledBackups,
    Routines,
    Events,
    Sequences,
    Partitions,
    SystemVersioning,
    Users,
    /// CREATE / DROP DATABASE.
    DatabaseManagement,
    /// Storage engine, collation and size columns of the tables overview.
    TableStorageDetails,
    DatabaseAgent,
    DatabaseReports,
    /// EXPLAIN that also runs the statement (ANALYZE FORMAT=JSON).
    AnalyzeExecution,
    /// Per-table storage engine (InnoDB, Aria…).
    StorageEngines,
    /// Character sets and collations on tables and columns.
    Collations,
    /// COMMENT on tables and columns.
    Comments,
    /// FIRST / AFTER when adding a column.
    ColumnPosition,
    /// Live lock, transaction and concurrency inspector.
    LocksInspector,
}

impl EngineFeature {
    /// Features available on `engine`.
    pub fn supported_by(engine: DbEngine) -> Vec<Self> {
        use EngineFeature::*;
        match engine {
            DbEngine::MySql => vec![
                Dashboard,
                HealthMonitor,
                SlowQueryAnalyzer,
                ProcessList,
                IndexAdvisor,
                SchemaDiff,
                TableMaintenance,
                SqlDump,
                ScheduledBackups,
                Routines,
                Events,
                Sequences,
                Partitions,
                SystemVersioning,
                Users,
                DatabaseManagement,
                TableStorageDetails,
                DatabaseAgent,
                DatabaseReports,
                AnalyzeExecution,
                StorageEngines,
                Collations,
                Comments,
                ColumnPosition,
                LocksInspector,
            ],
            DbEngine::Sqlite => vec![FileBackup, LocksInspector],
            DbEngine::DuckDb => vec![
                FileBackup,
                SqlDump,
                Comments,
                Sequences,
                DatabaseManagement,
                AnalyzeExecution,
            ],
            // Grows phase by phase (docs/POSTGRESQL_PLAN.md): each screen is
            // listed once it speaks PostgreSQL.
            DbEngine::Postgres => vec![
                Comments,
                SqlDump,
                ScheduledBackups,
                SlowQueryAnalyzer,
                ProcessList,
                TableMaintenance,
                Routines,
                Sequences,
                Dashboard,
                HealthMonitor,
                LocksInspector,
                Users,
                IndexAdvisor,
                SchemaDiff,
                DatabaseAgent,
                DatabaseReports,
                AnalyzeExecution,
                DatabaseManagement,
            ],
            // Base features available without DBA/V$ privileges; privileged tools
            // are added dynamically in `capabilities::detect_oracle_capabilities`
            // (docs/ORACLE_PLAN.md, phase 6).
            DbEngine::Oracle => vec![
                Comments,
                SqlDump,
                Routines,
                Sequences,
                TableMaintenance,
                Partitions,
                IndexAdvisor,
                SchemaDiff,
                DatabaseReports,
            ],
            // Grows phase by phase (docs/FIREBIRD_PLAN.md).
            DbEngine::Firebird => vec![
                Comments,
                Routines,
                Sequences,
                Dashboard,
                HealthMonitor,
                SlowQueryAnalyzer,
                ProcessList,
                LocksInspector,
                TableMaintenance,
            ],
            // Grows phase by phase (docs/SQLSERVER_PLAN.md).
            DbEngine::SqlServer => vec![
                SqlDump,
                SchemaDiff,
                AnalyzeExecution,
                IndexAdvisor,
                Comments,
                Routines,
                Sequences,
                Dashboard,
                HealthMonitor,
                SlowQueryAnalyzer,
                ProcessList,
                LocksInspector,
                TableMaintenance,
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_hides_server_only_features() {
        let sqlite = EngineFeature::supported_by(DbEngine::Sqlite);
        assert!(sqlite.contains(&EngineFeature::FileBackup));
        assert!(!sqlite.contains(&EngineFeature::Routines));
        assert!(!EngineFeature::supported_by(DbEngine::MySql).contains(&EngineFeature::FileBackup));
        assert_eq!(
            serde_json::to_string(&EngineFeature::SlowQueryAnalyzer).unwrap(),
            "\"slowQueryAnalyzer\""
        );
    }

    #[test]
    fn firebird_hides_sql_dump_until_native_writer_is_ready() {
        let firebird = EngineFeature::supported_by(DbEngine::Firebird);
        assert!(!firebird.contains(&EngineFeature::SqlDump));
    }

    #[test]
    fn each_engine_lists_a_feature_once() {
        for engine in [
            DbEngine::MySql,
            DbEngine::Sqlite,
            DbEngine::Postgres,
            DbEngine::Oracle,
            DbEngine::Firebird,
            DbEngine::SqlServer,
            DbEngine::DuckDb,
        ] {
            let features = EngineFeature::supported_by(engine);
            let unique: std::collections::HashSet<_> = features.iter().collect();
            assert_eq!(unique.len(), features.len(), "{engine:?}");
        }
        let postgres = EngineFeature::supported_by(DbEngine::Postgres);
        assert!(postgres.contains(&EngineFeature::Users));
        assert!(!postgres.contains(&EngineFeature::Events));
    }
}
