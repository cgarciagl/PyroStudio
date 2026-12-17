//! Microsoft SQL Server (2017–2025, Azure SQL, LocalDB) backend, T-SQL batch
//! splitter, value conversion, and `sys.*` catalog introspector over Microsoft's
//! pure-Rust `mssql-tds` driver (docs/SQLSERVER_PLAN.md).

pub mod backend;
pub mod connect;
pub mod dump;
pub mod introspector;
pub mod monitor;
pub mod plan;
pub mod routines;
pub mod row;
pub mod sequences;
pub mod sql;
#[cfg(test)]
mod tests;
pub mod users;

pub use backend::SqlServerBackend;
