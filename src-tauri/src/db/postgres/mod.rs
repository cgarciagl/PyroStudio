//! PostgreSQL support (in progress, see docs/POSTGRESQL_PLAN.md).
//!
//! Nothing here is wired to `DbEngine` yet: phase 0 only proves how rows are
//! read. Queries run through the simple query protocol (`sqlx::raw_sql`), where
//! PostgreSQL sends every value in its text form, so the grid can show any type
//! (arrays, `jsonb`, `interval`, extension types…) without a decoder per OID.

pub mod row;

#[cfg(test)]
mod tests;
