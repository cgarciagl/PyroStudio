//! Firebird 4.0+ (SQL dialect 3) backend, dialect helpers, statement splitter,
//! and catalog introspector over rsfbclient (pure_rust).

pub mod backend;
pub mod connect;
pub mod dump;\npub mod data;
pub mod gbak;
pub mod introspector;
pub mod row;
pub mod sql;
#[cfg(test)]
mod tests;
