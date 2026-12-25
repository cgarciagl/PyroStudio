//! DuckDB engine: local `.duckdb` files through the DuckDB built into the app.

mod append;
pub mod backend;
mod cancel;
pub mod connect;
mod copy;
pub mod design;
pub mod dump;
pub mod introspector;
pub mod plan;
pub mod read;
pub mod references;
pub mod sequences;
pub mod transfer;
pub mod value;

pub use backend::DuckDbBackend;
use value::error_text;

#[cfg(test)]
pub mod tests;
