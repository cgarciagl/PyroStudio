//! Firebird 4.0+ (SQL dialect 3) backend, dialect helpers, statement splitter,
//! and catalog introspector over rsfbclient (pure_rust).

pub mod backend;
pub mod connect;
pub mod gbak;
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
