//! PostgreSQL engine through SQLx. PyroStudio's "database" level maps to
//! PostgreSQL schemas; the database itself is chosen in the connection
//! profile (see docs/POSTGRESQL_PLAN.md).
//!
//! Queries run through the simple query protocol (`sqlx::raw_sql`), where
//! PostgreSQL sends every value in its text form, so the grid can show any type
//! (arrays, `jsonb`, `interval`, extension types…) without a decoder per OID.

pub mod backend;
pub mod connect;
pub mod dump;
pub mod introspector;
pub mod monitor;
pub mod routines;
pub mod row;
pub mod sequences;
pub mod server;
pub mod users;

pub use backend::PostgresBackend;

#[cfg(test)]
pub(crate) mod tests;
