//! Firebird catalog introspector over `RDB$` system tables.
//!
//! Phase 1 provides the single database node (D2) and basic table listing;
//! Phase 2 fills out full column types, constraints, indexes, triggers,
//! routines, domains, and handcrafted table DDL.

use futures_util::FutureExt;
use std::collections::HashMap;

use super::connect::display_database_name;
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};
use crate::db::error::PyroError;
use crate::db::introspect::{IntrospectFuture, SchemaIntrospector, TableStorage};
use crate::db::models::{
    ColumnMetadata, DatabaseSchema, ForeignKeyMetadata, IndexMetadata, PrimaryKey,
    TableExtendedStats, TableMetadata, TriggerDetail, TriggerMetadata,
};
use crate::db::query::value_to_i64;

pub struct FirebirdIntrospector;

pub static FIREBIRD_INTROSPECTOR: FirebirdIntrospector = FirebirdIntrospector;

fn cell_str(row: &[serde_json::Value], idx: usize) -> String {
    row.get(idx)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn cell_opt_str(row: &[serde_json::Value], idx: usize) -> Option<String> {
    row.get(idx)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl SchemaIntrospector for FirebirdIntrospector {
    fn list_databases<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
    ) -> IntrospectFuture<'a, Vec<DatabaseSchema>> {
        async move {
            let res = backend
                .execute_query(
                    "SELECT TRIM(MON$DATABASE_NAME), \
                     (SELECT COUNT(*) FROM RDB$RELATIONS \
                      WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0) \
                     FROM MON$DATABASE",
                    None,
                )
                .await?;
            let row = res.rows.first();
            let raw_name = row.map(|r| cell_str(r, 0)).unwrap_or_default();
            let count = row
                .and_then(|r| r.get(1))
                .and_then(value_to_i64)
                .unwrap_or(0)
                .max(0) as usize;
            Ok(vec![DatabaseSchema {
                name: display_database_name(&raw_name),
                tables_count: count,
            }])
        }
        .boxed()
    }

    fn list_tables<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
    ) -> IntrospectFuture<'a, Vec<TableMetadata>> {
        async move {
            let res = backend
                .execute_query(
                    "SELECT TRIM(RDB$RELATION_NAME), \
                     CASE WHEN RDB$VIEW_BLR IS NOT NULL THEN 'VIEW' ELSE 'BASE TABLE' END, \
                     RDB$DESCRIPTION \
                     FROM RDB$RELATIONS \
                     WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
                     ORDER BY RDB$RELATION_NAME",
                    None,
                )
                .await?;
            Ok(res
                .rows
                .iter()
                .map(|r| TableMetadata {
                    name: cell_str(r, 0),
                    table_type: cell_str(r, 1),
                    engine: None,
                    rows_count: None,
                    data_length: None,
                    collation: None,
                    comment: cell_opt_str(r, 2),
                })
                .collect())
        }
        .boxed()
    }

    fn table_columns<'a>(
        &self,
        backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, Vec<ColumnMetadata>> {
        async move {
            let table_lit = FIREBIRD_DIALECT.string_literal(table);
            let sql = format!(
                "SELECT TRIM(rf.RDB$FIELD_NAME), f.RDB$FIELD_TYPE, \
                 COALESCE(rf.RDB$NULL_FLAG, f.RDB$NULL_FLAG, 0), \
                 rf.RDB$DEFAULT_SOURCE, rf.RDB$DESCRIPTION \
                 FROM RDB$RELATION_FIELDS rf \
                 JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = rf.RDB$FIELD_SOURCE \
                 WHERE TRIM(rf.RDB$RELATION_NAME) = {table_lit} \
                 ORDER BY rf.RDB$FIELD_POSITION"
            );
            let res = backend.execute_query(&sql, None).await?;
            Ok(res
                .rows
                .iter()
                .enumerate()
                .map(|(idx, r)| {
                    let dt = format!("TYPE_{}", r.get(1).and_then(value_to_i64).unwrap_or(0));
                    ColumnMetadata {
                        name: cell_str(r, 0),
                        ordinal_position: (idx + 1) as i32,
                        column_default: cell_opt_str(r, 3),
                        is_nullable: r.get(2).and_then(value_to_i64).unwrap_or(0) == 0,
                        data_type: dt.clone(),
                        column_type: dt,
                        column_key: String::new(),
                        extra: String::new(),
                        comment: cell_str(r, 4),
                        collation: None,
                        character_set: None,
                    }
                })
                .collect())
        }
        .boxed()
    }

    fn primary_key<'a>(
        &self,
        _backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        _table: &'a str,
    ) -> IntrospectFuture<'a, PrimaryKey> {
        async move { Ok(PrimaryKey { columns: vec![] }) }.boxed()
    }

    fn completion_schema<'a>(
        &self,
        _backend: &'a dyn DatabaseBackend,
        _database: &'a str,
    ) -> IntrospectFuture<'a, HashMap<String, Vec<String>>> {
        async move { Ok(HashMap::new()) }.boxed()
    }

    fn list_indexes<'a>(
        &self,
        _backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        _table: &'a str,
    ) -> IntrospectFuture<'a, Vec<IndexMetadata>> {
        async move { Ok(vec![]) }.boxed()
    }

    fn list_triggers<'a>(
        &self,
        _backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        _table: Option<&'a str>,
    ) -> IntrospectFuture<'a, Vec<TriggerMetadata>> {
        async move { Ok(vec![]) }.boxed()
    }

    fn trigger_definition<'a>(
        &self,
        _backend: &'a dyn DatabaseBackend,
        _database: &'a str,
        _name: &'a str,
        _table: Option<&'a str>,
    ) -> IntrospectFuture<'a, TriggerDetail> {
        async move {
            Err(PyroError::InvalidOperation(
                "Introspección de triggers de Firebird pendiente (Fase 2).".into(),
            ))
        }
        .boxed()
    }

    fn foreign_keys<'a>(
        &self,
        _backend: &'a dyn DatabaseBackend,
        _database: &'a str,
    ) -> IntrospectFuture<'a, HashMap<String, Vec<ForeignKeyMetadata>>> {
        async move { Ok(HashMap::new()) }.boxed()
    }

    fn table_storage<'a>(
        &self,
        _backend: &'a dyn DatabaseBackend,
        database: &'a str,
        table: &'a str,
    ) -> IntrospectFuture<'a, TableStorage> {
        let database = database.to_string();
        let table = table.to_string();
        async move {
            Ok(TableStorage {
                statistics: TableExtendedStats {
                    table_name: table,
                    database_name: database,
                    engine: "Firebird".into(),
                    row_format: None,
                    table_rows: 0,
                    avg_row_length: 0,
                    data_length: 0,
                    index_length: 0,
                    data_free: 0,
                    auto_increment: None,
                    create_time: None,
                    update_time: None,
                    check_time: None,
                    collation: None,
                    comment: None,
                },
                ddl: String::new(),
            })
        }
        .boxed()
    }
}
