//! What a transfer into DuckDB does differently: foreign keys are always checked and
//! only `CREATE TABLE` can define them, so the tables go in the order of their keys.

use std::collections::{HashMap, HashSet};

use super::backend::schema_or_main;
use super::design::sync_sequences;
use super::introspector::fetch_rows;
use super::references::{
    empty_table, move_rows, referenced_first, same, self_references, SelfReference,
};
use super::value::quote_ident;
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::introspect::introspector;
use crate::db::models::ForeignKeyMetadata;
use crate::db::transfer::{TableTransferItem, TableTransferMode, TransferRequest};

/// Table where the rows that reference each other wait.
const STAGING_PREFIX: &str = "pyro_load_";

type ForeignKeys = HashMap<String, Vec<ForeignKeyMetadata>>;

/// Order and foreign keys of the tables to transfer.
pub struct LoadPlan {
    pub tables: Vec<TableTransferItem>,
    /// Foreign keys that each new table can have.
    pub foreign_keys: ForeignKeys,
    /// About the ones left out, by table.
    pub warnings: HashMap<String, Vec<String>>,
    /// Foreign keys and tables of the target before the transfer.
    existing_keys: ForeignKeys,
    existing: Vec<String>,
}

impl LoadPlan {
    pub async fn new(
        target: &dyn DatabaseBackend,
        request: &TransferRequest,
        source_keys: &ForeignKeys,
    ) -> Result<Self, PyroError> {
        let catalog = introspector(target);
        let schema = schema_or_main(&request.target_database);
        let existing_keys = catalog.foreign_keys(target, schema).await?;
        let existing: Vec<String> = catalog
            .list_tables(target, schema)
            .await?
            .into_iter()
            .map(|table| table.name)
            .collect();

        let names: Vec<String> = request
            .tables
            .iter()
            .map(|item| item.name.clone())
            .collect();
        let mut keys = ForeignKeys::new();
        for item in &request.tables {
            let origin = if item.mode == TableTransferMode::DataOnly {
                &existing_keys
            } else {
                source_keys
            };
            let own = origin.iter().find(|(name, _)| same(name, &item.name));
            keys.insert(
                item.name.clone(),
                own.map(|(_, keys)| keys.clone()).unwrap_or_default(),
            );
        }
        let ordered = referenced_first(&names, &keys);

        let mut plan = Self {
            tables: Vec::with_capacity(ordered.len()),
            foreign_keys: ForeignKeys::new(),
            warnings: HashMap::new(),
            existing_keys,
            existing,
        };
        for name in &ordered {
            let Some(item) = request.tables.iter().find(|item| item.name == *name) else {
                continue;
            };
            let mut left_out: HashSet<(String, String)> = HashSet::new();
            let kept: Vec<ForeignKeyMetadata> = keys
                .remove(name)
                .unwrap_or_default()
                .into_iter()
                .filter(|key| {
                    let fits = plan.can_reference(name, &key.referenced_table, &names);
                    if !fits {
                        left_out.insert((key.name.clone(), key.referenced_table.clone()));
                    }
                    fits
                })
                .collect();
            if item.mode != TableTransferMode::DataOnly {
                for (_, referenced) in left_out {
                    plan.warnings
                        .entry(name.clone())
                        .or_default()
                        .push(crate::tr!(
                            "db.duckdb.transferKey",
                            name = name,
                            referenced = referenced
                        ));
                }
            }
            plan.foreign_keys.insert(name.clone(), kept);
            plan.tables.push(item.clone());
        }
        Ok(plan)
    }

    /// Whether the referenced table exists by the time `table` is created.
    fn can_reference(&self, table: &str, referenced: &str, requested: &[String]) -> bool {
        let is_requested = requested.iter().any(|name| same(name, referenced));
        same(table, referenced)
            || self.tables.iter().any(|item| same(&item.name, referenced))
            || (!is_requested && self.existing.iter().any(|name| same(name, referenced)))
    }

    /// Drops or empties what the transfer replaces, the tables with references first.
    /// Whatever fails is reported when the turn of its table comes.
    pub async fn clear_target(&self, target: &dyn DatabaseBackend, request: &TransferRequest) {
        let schema = schema_or_main(&request.target_database);
        let ordered = referenced_first(&self.existing, &self.existing_keys);
        for name in ordered.iter().rev() {
            let Some(item) = self.tables.iter().find(|item| same(&item.name, name)) else {
                continue;
            };
            if item.mode != TableTransferMode::DataOnly && request.options.drop_existing {
                let sql = format!(
                    "DROP TABLE {}.{} CASCADE;",
                    quote_ident(schema),
                    quote_ident(name)
                );
                let _ = target.execute_query(&sql, None).await;
            } else if item.mode != TableTransferMode::StructureOnly
                && request.options.truncate_before_insert
            {
                let _ = empty_table(target, schema, name).await;
            }
        }
    }
}

/// Table without constraints that receives the rows of one that references itself.
pub struct Staging {
    pub table_ref: String,
    schema: String,
    destination: String,
    columns: String,
    references: Vec<SelfReference>,
}

impl Staging {
    /// `None` when the rows can go straight to the table.
    pub async fn open(
        target: &dyn DatabaseBackend,
        schema: &str,
        table: &str,
        columns: &str,
    ) -> Result<Option<Self>, PyroError> {
        let schema = schema_or_main(schema);
        let keys = introspector(target).foreign_keys(target, schema).await?;
        let references = keys
            .iter()
            .find(|(name, _)| same(name, table))
            .map(|(name, keys)| self_references(name, keys))
            .unwrap_or_default();
        if references.is_empty() {
            return Ok(None);
        }
        let qualified = |name: &str| format!("{}.{}", quote_ident(schema), quote_ident(name));
        let staging = Self {
            table_ref: qualified(&format!("{STAGING_PREFIX}{table}")),
            schema: schema.to_string(),
            destination: qualified(table),
            columns: columns.to_string(),
            references,
        };
        let sql = format!(
            "CREATE OR REPLACE TABLE {} AS SELECT {columns} FROM {} LIMIT 0;",
            staging.table_ref, staging.destination
        );
        target.execute_query(&sql, None).await?;
        Ok(Some(staging))
    }

    /// Moves the rows to their table, or discards them after a failure.
    pub async fn close(self, target: &dyn DatabaseBackend, loaded: bool) -> Result<(), PyroError> {
        let moved = if loaded {
            move_rows(
                target,
                &self.schema,
                &self.table_ref,
                &self.destination,
                &self.columns,
                &self.references,
            )
            .await
        } else {
            Ok(())
        };
        if !loaded || moved.is_err() {
            let sql = format!("DROP TABLE IF EXISTS {};", self.table_ref);
            let _ = target.execute_query(&sql, None).await;
        }
        moved
    }
}

/// Moves the sequences of a table past the numbers that came with its rows.
pub async fn continue_numbering(
    target: &dyn DatabaseBackend,
    schema: &str,
    table: &str,
) -> Result<(), PyroError> {
    for sql in sync_sequences(target, schema, table).await? {
        fetch_rows(target, &sql).await?;
    }
    Ok(())
}
