//! Schema snapshot for the entity-relationship diagram: tables, their columns
//! and every foreign key of one database, fetched in a single round of calls.

use futures_util::stream::{self, StreamExt};
use serde::Serialize;

use super::backend::DatabaseBackend;
use super::error::PyroError;
use super::introspect::introspector;
use super::models::ForeignKeyMetadata;

/// Column lookups run concurrently, but bounded so big schemas don't
/// exhaust the connection pool.
const COLUMN_FETCH_CONCURRENCY: usize = 6;

#[derive(Debug, Clone, Serialize)]
pub struct ErColumn {
    pub name: String,
    pub column_type: String,
    pub is_nullable: bool,
    pub is_primary_key: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErTable {
    /// Table name; `schema.table` for a table of another schema.
    pub name: String,
    pub is_view: bool,
    pub columns: Vec<ErColumn>,
    /// Set on tables of another schema that a foreign key points at. They are
    /// drawn so the relation is visible, but belong to that schema.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_schema: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErRelation {
    pub table: String,
    pub foreign_key: ForeignKeyMetadata,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErSchema {
    pub database: String,
    pub tables: Vec<ErTable>,
    pub relations: Vec<ErRelation>,
}

/// Foreign keys of other tables (or the same one) that point at `table`.
pub async fn fetch_referencing_relations(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<Vec<ErRelation>, PyroError> {
    let relations: Vec<ErRelation> = introspector(backend)
        .foreign_keys(backend, database)
        .await?
        .into_iter()
        .flat_map(|(child, fks)| {
            fks.into_iter()
                .filter(|fk| fk.referenced_table == table && fk.referenced_schema.is_none())
                .map(move |fk| ErRelation {
                    table: child.clone(),
                    foreign_key: fk,
                })
        })
        .collect();
    let mut relations = with_partitions_folded(backend, database, relations).await;
    relations.sort_by(|a, b| {
        (&a.table, &a.foreign_key.column_name).cmp(&(&b.table, &b.foreign_key.column_name))
    });
    Ok(relations)
}

/// Partitions are hidden from the diagram, so their foreign keys are drawn on
/// the partitioned table. Partitions that each declare the same key (as in
/// pagila's `payment`) collapse into one relation.
async fn with_partitions_folded(
    backend: &dyn DatabaseBackend,
    database: &str,
    relations: Vec<ErRelation>,
) -> Vec<ErRelation> {
    let parents = introspector(backend)
        .partition_parents(backend, database)
        .await
        .unwrap_or_default();
    if parents.is_empty() {
        return relations;
    }
    let mut seen = std::collections::HashSet::new();
    relations
        .into_iter()
        .filter_map(|mut relation| {
            if let Some(parent) = parents.get(&relation.table) {
                relation.table = parent.clone();
            }
            if relation.foreign_key.referenced_schema.is_none() {
                if let Some(parent) = parents.get(&relation.foreign_key.referenced_table) {
                    relation.foreign_key.referenced_table = parent.clone();
                }
            }
            let fk = &relation.foreign_key;
            let key = (
                relation.table.clone(),
                fk.column_name.clone(),
                fk.referenced_schema.clone(),
                fk.referenced_table.clone(),
                fk.referenced_column.clone(),
            );
            seen.insert(key).then_some(relation)
        })
        .collect()
}

fn er_columns(columns: Vec<super::models::ColumnMetadata>) -> Vec<ErColumn> {
    columns
        .into_iter()
        .map(|c| ErColumn {
            is_primary_key: c.column_key.eq_ignore_ascii_case("PRI"),
            name: c.name,
            column_type: c.column_type,
            is_nullable: c.is_nullable,
        })
        .collect()
}

pub async fn fetch_er_schema(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<ErSchema, PyroError> {
    let schema = introspector(backend);
    let table_list = schema.list_tables(backend, database).await?;

    let mut tables: Vec<ErTable> = stream::iter(table_list)
        .map(|meta| async move {
            let columns = schema.table_columns(backend, database, &meta.name).await?;
            let is_view = meta.table_type.to_ascii_uppercase().contains("VIEW");
            Ok::<_, PyroError>(ErTable {
                name: meta.name,
                is_view,
                columns: er_columns(columns),
                external_schema: None,
            })
        })
        .buffer_unordered(COLUMN_FETCH_CONCURRENCY)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<_, _>>()?;
    tables.sort_by(|a, b| a.name.cmp(&b.name));

    let mut relations = with_partitions_folded(
        backend,
        database,
        schema
            .foreign_keys(backend, database)
            .await?
            .into_iter()
            .flat_map(|(table, fks)| {
                fks.into_iter().map(move |fk| ErRelation {
                    table: table.clone(),
                    foreign_key: fk,
                })
            })
            .collect(),
    )
    .await;
    // Tables of other schemas that foreign keys point at become extra nodes
    // named `schema.table`, so names never clash with this schema's tables.
    let mut external: Vec<(String, String)> = Vec::new();
    for relation in &mut relations {
        if let Some(other) = relation.foreign_key.referenced_schema.clone() {
            let pair = (other, relation.foreign_key.referenced_table.clone());
            relation.foreign_key.referenced_table = format!("{}.{}", pair.0, pair.1);
            if !external.contains(&pair) {
                external.push(pair);
            }
        }
    }
    for (other, table) in external {
        let columns = schema
            .table_columns(backend, &other, &table)
            .await
            .unwrap_or_default();
        tables.push(ErTable {
            name: format!("{other}.{table}"),
            is_view: false,
            columns: er_columns(columns),
            external_schema: Some(other),
        });
    }
    tables.sort_by(|a, b| a.name.cmp(&b.name));

    relations.sort_by(|a, b| {
        (&a.table, &a.foreign_key.name, &a.foreign_key.column_name).cmp(&(
            &b.table,
            &b.foreign_key.name,
            &b.foreign_key.column_name,
        ))
    });

    Ok(ErSchema {
        database: database.to_string(),
        tables,
        relations,
    })
}

#[cfg(test)]
mod tests {
    use super::fetch_er_schema;
    use crate::db::sqlite::tests::TempDatabase;

    #[tokio::test]
    async fn reads_tables_keys_and_relations() {
        let db = TempDatabase::with_schema(
            "CREATE TABLE customer (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
             CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customer(id));
             CREATE VIEW big_orders AS SELECT * FROM orders;",
        )
        .await;

        let schema = fetch_er_schema(&db.backend, "main").await.unwrap();

        let names: Vec<_> = schema.tables.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["big_orders", "customer", "orders"]);
        assert!(schema.tables[0].is_view);
        let customer = &schema.tables[1];
        assert!(customer.columns[0].is_primary_key);
        assert!(!customer.columns[1].is_nullable);

        assert_eq!(schema.relations.len(), 1);
        let relation = &schema.relations[0];
        assert_eq!(relation.table, "orders");
        assert_eq!(relation.foreign_key.column_name, "customer_id");
        assert_eq!(relation.foreign_key.referenced_table, "customer");

        let referencing = super::fetch_referencing_relations(&db.backend, "main", "customer")
            .await
            .unwrap();
        assert_eq!(referencing.len(), 1);
        assert_eq!(referencing[0].table, "orders");
        assert!(
            super::fetch_referencing_relations(&db.backend, "main", "orders")
                .await
                .unwrap()
                .is_empty()
        );
    }
}
