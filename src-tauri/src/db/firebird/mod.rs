//! Firebird 4.0+ (SQL dialect 3) backend, dialect helpers, statement splitter,
//! and catalog introspector over `rsfbclient` (`pure_rust`).

pub mod backend;
pub mod connect;\npub mod dump;
pub mod introspector;
pub mod row;
pub mod sql;
#[cfg(test)]
mod tests;
