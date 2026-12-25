use serde::{Deserialize, Serialize};

use super::dialect::{
    Dialect, DUCKDB_DIALECT, FIREBIRD_DIALECT, MYSQL_DIALECT, ORACLE_DIALECT, POSTGRES_DIALECT,
    SQLITE_DIALECT, SQLSERVER_DIALECT,
};
use super::duckdb::introspector::DUCKDB_INTROSPECTOR;
use super::firebird::introspector::FIREBIRD_INTROSPECTOR;
use super::introspect::SchemaIntrospector;
use super::mysql::introspector::MYSQL_INTROSPECTOR;
use super::oracle::introspector::ORACLE_INTROSPECTOR;
use super::postgres::introspector::POSTGRES_INTROSPECTOR;
use super::sqlite::introspector::SQLITE_INTROSPECTOR;
use super::sqlserver::introspector::SQLSERVER_INTROSPECTOR;

/// Database engine of a connection, independent of the transport (direct
/// connection, SSH or HTTP tunnel). Profiles saved before SQLite support have
/// no engine and deserialize as MariaDB/MySQL.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbEngine {
    /// MariaDB and MySQL.
    #[default]
    #[serde(rename = "mysql")]
    MySql,
    Sqlite,
    Postgres,
    /// Oracle Database 12.2 or later.
    Oracle,
    /// Firebird 4.0 or later, SQL dialect 3 (see docs/FIREBIRD_PLAN.md).
    Firebird,
    /// Microsoft SQL Server 2017–2025 / Azure SQL / LocalDB (see docs/SQLSERVER_PLAN.md).
    SqlServer,
    /// DuckDB files, opened by the DuckDB built into the app.
    DuckDb,
}

impl DbEngine {
    pub fn dialect(self) -> &'static dyn Dialect {
        match self {
            Self::MySql => &MYSQL_DIALECT,
            Self::Sqlite => &SQLITE_DIALECT,
            Self::Postgres => &POSTGRES_DIALECT,
            Self::Oracle => &ORACLE_DIALECT,
            Self::Firebird => &FIREBIRD_DIALECT,
            Self::SqlServer => &SQLSERVER_DIALECT,
            Self::DuckDb => &DUCKDB_DIALECT,
        }
    }

    pub fn introspector(self) -> &'static dyn SchemaIntrospector {
        match self {
            Self::MySql => &MYSQL_INTROSPECTOR,
            Self::Sqlite => &SQLITE_INTROSPECTOR,
            Self::Postgres => &POSTGRES_INTROSPECTOR,
            Self::Oracle => &ORACLE_INTROSPECTOR,
            Self::Firebird => &FIREBIRD_INTROSPECTOR,
            Self::SqlServer => &SQLSERVER_INTROSPECTOR,
            Self::DuckDb => &DUCKDB_INTROSPECTOR,
        }
    }

    /// Query returning the server version as one text cell.
    pub fn version_query(self) -> &'static str {
        match self {
            Self::MySql => "SELECT VERSION();",
            Self::Sqlite => "SELECT 'SQLite ' || sqlite_version();",
            Self::Postgres => "SELECT version();",
            Self::Oracle => "SELECT banner FROM v$version WHERE ROWNUM = 1",
            Self::Firebird => "SELECT rdb$get_context('SYSTEM','ENGINE_VERSION') FROM RDB$DATABASE",
            Self::SqlServer => "SELECT @@VERSION",
            Self::DuckDb => "SELECT 'DuckDB ' || ltrim(version(), 'v')",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::MySql => "MariaDB/MySQL",
            Self::Sqlite => "SQLite",
            Self::Postgres => "PostgreSQL",
            Self::Oracle => "Oracle",
            Self::Firebird => "Firebird",
            Self::SqlServer => "SQL Server",
            Self::DuckDb => "DuckDB",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_with_frontend_names() {
        assert_eq!(
            serde_json::to_string(&DbEngine::MySql).unwrap(),
            "\"mysql\""
        );
        assert_eq!(
            serde_json::to_string(&DbEngine::Sqlite).unwrap(),
            "\"sqlite\""
        );
        assert_eq!(
            serde_json::from_str::<DbEngine>("\"sqlite\"").unwrap(),
            DbEngine::Sqlite
        );
        assert_eq!(
            serde_json::to_string(&DbEngine::Postgres).unwrap(),
            "\"postgres\""
        );
        assert_eq!(
            serde_json::to_string(&DbEngine::Oracle).unwrap(),
            "\"oracle\""
        );
        assert_eq!(
            serde_json::to_string(&DbEngine::Firebird).unwrap(),
            "\"firebird\""
        );
        assert_eq!(
            serde_json::from_str::<DbEngine>("\"firebird\"").unwrap(),
            DbEngine::Firebird
        );
        assert_eq!(
            serde_json::to_string(&DbEngine::SqlServer).unwrap(),
            "\"sqlserver\""
        );
        assert_eq!(
            serde_json::from_str::<DbEngine>("\"sqlserver\"").unwrap(),
            DbEngine::SqlServer
        );
        assert_eq!(
            serde_json::to_string(&DbEngine::DuckDb).unwrap(),
            "\"duckdb\""
        );
    }
}
