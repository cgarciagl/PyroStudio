//! Oracle engine through the pure-Rust `oracledb` crate (no Instant Client).
//! PyroStudio's "database" level maps to Oracle schemas (users); the service
//! is chosen in the connection profile (see docs/ORACLE_PLAN.md).
//!
//! The driver is synchronous: every call runs on Tokio's blocking pool.

pub mod backend;
pub mod connect;
pub mod dump;
pub mod explain;
pub mod introspector;
pub mod row;
pub mod sql;

pub use backend::OracleBackend;

#[cfg(test)]
mod tests;
