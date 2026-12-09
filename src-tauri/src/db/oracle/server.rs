//! Oracle server tools: table maintenance (`DBMS_STATS`, `ALTER INDEX REBUILD`,
//! `SHRINK SPACE`), session cancellation/termination (`ALTER SYSTEM`),
//! slow query diagnostics (`V$SQL` + `V$SESSION`), and native table partitions.

use std::time::Instant;

use serde_json::Value;

use super::introspector::{fetch_rows, literal, optional_text, owner_sql, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, ORACLE_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{
    PartitionMetadata, PerformanceDigestEntry, RunningProcessEntry, ServerSlowQueriesReport,
    TableOperationResult, TablePartitioningInfo,
};
use crate::db::query::value_to_i64;
use crate::db::row_filter::target_database;

fn number(row: &[Value], index: usize) -> f64 {
    match row.get(index) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// Oracle table maintenance:
/// - `ANALYZE`: `DBMS_STATS.GATHER_TABLE_STATS`
/// - `REINDEX` / `REBUILD_INDEXES`: `ALTER INDEX ... REBUILD` for every index on the table
/// - `OPTIMIZE` / `SHRINK`: `ENABLE ROW MOVEMENT` + `ALTER TABLE ... SHRINK SPACE CASCADE`
/// - `CHECK` / `VALIDATE`: `ANALYZE TABLE ... VALIDATE STRUCTURE`
pub async fn table_operation(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
    operation: &str,
) -> Result<TableOperationResult, PyroError> {
    let db = target_database(database);
    let table_ref = ORACLE_DIALECT.qualify_table(db, table)?;
    let owner_expr = owner_sql(database);
    let op = operation.to_uppercase();
    let start = Instant::now();

    let msg_text = match op.as_str() {
        "ANALYZE" | "GATHER_STATS" => {
            let tab_lit = literal(table);
            let plsql = format!(
                "BEGIN DBMS_STATS.GATHER_TABLE_STATS(\
                    ownname => {owner_expr}, \
                    tabname => {tab_lit}, \
                    cascade => TRUE\
                 ); END;"
            );
            backend.execute_query(&plsql, db).await?;
            "Estadísticas actualizadas (DBMS_STATS.GATHER_TABLE_STATS).".to_string()
        }
        "REINDEX" | "REBUILD_INDEXES" => {
            let tab_lit = literal(table);
            let idx_rows = fetch_rows(
                backend,
                &format!(
                    "SELECT owner, index_name, partitioned FROM all_indexes \
                     WHERE table_owner = {owner_expr} AND table_name = {tab_lit} \
                       AND index_type NOT IN ('LOB', 'IOT - TOP') \
                     ORDER BY index_name"
                ),
            )
            .await?;
            if idx_rows.is_empty() {
                "La tabla no tiene índices reconstruibles.".to_string()
            } else {
                let mut rebuilt = 0usize;
                for row in &idx_rows {
                    let idx_owner = text(row, 0);
                    let idx_name = text(row, 1);
                    let is_partitioned = text(row, 2).eq_ignore_ascii_case("YES");
                    if idx_name.is_empty() {
                        continue;
                    }
                    let idx_ref = ORACLE_DIALECT.qualify_table(Some(&idx_owner), &idx_name)?;
                    if is_partitioned {
                        let part_rows = fetch_rows(
                            backend,
                            &format!(
                                "SELECT partition_name FROM all_ind_partitions \
                                 WHERE index_owner = {} AND index_name = {} \
                                 ORDER BY partition_position",
                                literal(&idx_owner),
                                literal(&idx_name)
                            ),
                        )
                        .await?;
                        for p in &part_rows {
                            let part_name = text(p, 0);
                            if part_name.is_empty() {
                                continue;
                            }
                            let part_ref = ORACLE_DIALECT.quote_identifier(&part_name)?;
                            backend
                                .execute_query(
                                    &format!("ALTER INDEX {idx_ref} REBUILD PARTITION {part_ref}"),
                                    db,
                                )
                                .await?;
                        }
                    } else {
                        backend
                            .execute_query(&format!("ALTER INDEX {idx_ref} REBUILD"), db)
                            .await?;
                    }
                    rebuilt += 1;
                }
                format!("Se reconstruyeron {rebuilt} índice(s).")
            }
        }
        "OPTIMIZE" | "SHRINK" => {
            backend
                .execute_query(&format!("ALTER TABLE {table_ref} ENABLE ROW MOVEMENT"), db)
                .await?;
            backend
                .execute_query(&format!("ALTER TABLE {table_ref} SHRINK SPACE CASCADE"), db)
                .await?;
            "Espacio compactado (SHRINK SPACE CASCADE).".to_string()
        }
        "CHECK" | "VALIDATE" => {
            match backend
                .execute_query(&format!("ANALYZE TABLE {table_ref} VALIDATE STRUCTURE"), db)
                .await
            {
                Ok(_) => "Estructura validada (OK).".to_string(),
                // Oracle requires an INVALID_ROWS table to run VALIDATE STRUCTURE on partitioned tables.
                Err(err) if err.to_string().contains("ORA-14508") => {
                    let tab_lit = literal(table);
                    backend
                        .execute_query(
                            &format!(
                                "BEGIN DBMS_STATS.GATHER_TABLE_STATS(\
                                    ownname => {owner_expr}, \
                                    tabname => {tab_lit}, \
                                    cascade => TRUE\
                                 ); END;"
                            ),
                            db,
                        )
                        .await?;
                    "Tabla particionada: estadísticas verificadas (VALIDATE STRUCTURE requiere la tabla INVALID_ROWS)."
                        .to_string()
                }
                Err(err) => return Err(err),
            }
        }
        _ => {
            return Err(PyroError::InvalidOperation(format!(
                "La operación '{op}' no existe en Oracle."
            )))
        }
    };

    Ok(TableOperationResult {
        database: database.to_string(),
        table: table.to_string(),
        operation: op,
        msg_type: "status".into(),
        msg_text,
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

/// Cancels the active SQL (`QUERY` → `ALTER SYSTEM CANCEL SQL 'sid,serial#'`)
/// or kills the session (`CONNECTION` → `ALTER SYSTEM KILL SESSION 'sid,serial#' IMMEDIATE`).
pub async fn kill_process(
    backend: &dyn DatabaseBackend,
    sid: u64,
    kill_type: &str,
) -> Result<String, PyroError> {
    let rows = fetch_rows(
        backend,
        &format!("SELECT serial# FROM v$session WHERE sid = {sid} AND type = 'USER'"),
    )
    .await
    .map_err(|err| {
        PyroError::Database(format!(
            "No se pudo consultar V$SESSION para localizar la sesión {sid}: {err}"
        ))
    })?;
    let serial = rows
        .first()
        .map(|row| number(row, 0) as u64)
        .ok_or_else(|| {
            PyroError::InvalidOperation(format!(
                "La sesión {sid} ya no existe o no es una sesión de usuario."
            ))
        })?;

    let sql = match kill_type.to_uppercase().as_str() {
        "QUERY" => format!("ALTER SYSTEM CANCEL SQL '{sid},{serial}'"),
        "CONNECTION" | "PROCESS" => format!("ALTER SYSTEM KILL SESSION '{sid},{serial}' IMMEDIATE"),
        _ => {
            return Err(PyroError::InvalidOperation(format!(
                "Tipo de terminación '{kill_type}' no válido (debe ser 'QUERY' o 'CONNECTION')."
            )))
        }
    };

    backend.execute_query(&sql, None).await?;
    Ok(format!(
        "Acción administrativa '{sql}' ejecutada con éxito sobre la sesión {sid}."
    ))
}

/// Top statements by elapsed time from `V$SQL` and active sessions from
/// `V$SESSION`.
pub async fn slow_queries(
    backend: &dyn DatabaseBackend,
) -> Result<ServerSlowQueriesReport, PyroError> {
    let sql_rows = fetch_rows(
        backend,
        "SELECT parsing_schema_name, sql_text, executions, elapsed_time, \
                rows_processed, first_load_time, \
                TO_CHAR(last_active_time, 'YYYY-MM-DD HH24:MI:SS') \
         FROM v$sql \
         WHERE executions > 0 \
           AND parsing_schema_name NOT IN ('SYS', 'SYSTEM') \
         ORDER BY elapsed_time DESC \
         FETCH FIRST 100 ROWS ONLY",
    )
    .await
    .unwrap_or_default();

    let mut performance_digest_entries = Vec::new();
    for row in &sql_rows {
        let digest_text = text(row, 1);
        if digest_text.trim().is_empty() {
            continue;
        }
        let exec_count = (number(row, 2) as u64).max(1);
        let sum_sec = number(row, 3) / 1_000_000.0;
        let avg_sec = sum_sec / exec_count as f64;
        let rows_proc = number(row, 4).max(0.0) as u64;
        performance_digest_entries.push(PerformanceDigestEntry {
            schema_name: optional_text(row, 0),
            digest_text,
            exec_count,
            sum_timer_wait_sec: sum_sec,
            avg_timer_wait_sec: avg_sec,
            max_timer_wait_sec: avg_sec,
            sum_rows_examined: rows_proc,
            sum_rows_sent: rows_proc,
            sum_no_index_used: 0,
            first_seen: optional_text(row, 5),
            last_seen: optional_text(row, 6),
        });
    }

    let long_query_time = 1.0;
    let total_server_slow_queries_count = performance_digest_entries
        .iter()
        .filter(|e| e.avg_timer_wait_sec >= long_query_time)
        .map(|e| e.exec_count)
        .sum();

    let proc_rows = fetch_rows(
        backend,
        "SELECT s.sid, NVL(s.username, ''), NVL(s.machine, 'local'), s.schemaname, \
                NVL(s.status, ''), NVL(s.last_call_et, 0), \
                NVL(s.event, ''), NVL(q.sql_text, '') \
         FROM v$session s \
         LEFT JOIN v$sql q ON q.sql_id = s.sql_id AND q.child_number = s.sql_child_number \
         WHERE s.type = 'USER' \
           AND s.sid <> SYS_CONTEXT('USERENV', 'SID') \
         ORDER BY CASE WHEN s.status = 'ACTIVE' THEN 0 ELSE 1 END, s.last_call_et DESC \
         FETCH FIRST 100 ROWS ONLY",
    )
    .await
    .unwrap_or_default();

    let running_queries = proc_rows
        .iter()
        .map(|row| RunningProcessEntry {
            id: number(row, 0) as u64,
            user: text(row, 1),
            host: text(row, 2),
            db: optional_text(row, 3),
            command: text(row, 4),
            time_seconds: number(row, 5).max(0.0) as u64,
            state: optional_text(row, 6).filter(|s| !s.is_empty()),
            info: text(row, 7),
        })
        .collect();

    Ok(ServerSlowQueriesReport {
        is_slow_log_enabled: !performance_digest_entries.is_empty(),
        log_output: "V$SQL".into(),
        long_query_time,
        slow_log_file: None,
        log_queries_not_using_indexes: false,
        slow_log_entries: Vec::new(),
        performance_digest_entries,
        running_queries,
        total_server_slow_queries_count,
    })
}

/// Native Oracle partitioning metadata from `ALL_PART_TABLES`,
/// `ALL_PART_KEY_COLUMNS` and `ALL_TAB_PARTITIONS`.
pub async fn table_partitions(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
) -> Result<TablePartitioningInfo, PyroError> {
    let owner = owner_sql(database);
    let tbl = literal(table);

    let meta_rows = fetch_rows(
        backend,
        &format!(
            "SELECT partitioning_type FROM all_part_tables \
             WHERE owner = {owner} AND table_name = {tbl}"
        ),
    )
    .await?;

    let Some(meta_row) = meta_rows.first() else {
        return Ok(TablePartitioningInfo {
            table_name: table.to_string(),
            is_partitioned: false,
            partition_method: None,
            partition_expression: None,
            partitions: Vec::new(),
        });
    };

    let partition_method = optional_text(meta_row, 0);

    let key_rows = fetch_rows(
        backend,
        &format!(
            "SELECT column_name FROM all_part_key_columns \
             WHERE owner = {owner} AND name = {tbl} AND object_type = 'TABLE' \
             ORDER BY column_position"
        ),
    )
    .await
    .unwrap_or_default();
    let partition_expression = if key_rows.is_empty() {
        None
    } else {
        Some(
            key_rows
                .iter()
                .map(|r| text(r, 0))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", "),
        )
    };

    // Estimate block size as 8192 bytes (Oracle default DB_BLOCK_SIZE).
    let part_rows = fetch_rows(
        backend,
        &format!(
            "SELECT partition_name, partition_position, high_value, \
                    NVL(num_rows, 0), NVL(avg_row_len, 0), NVL(blocks, 0) * 8192 \
             FROM all_tab_partitions \
             WHERE table_owner = {owner} AND table_name = {tbl} \
             ORDER BY partition_position ASC"
        ),
    )
    .await?;

    let mut partitions = Vec::new();
    for r in &part_rows {
        let p_name = text(r, 0);
        if p_name.is_empty() {
            continue;
        }
        partitions.push(PartitionMetadata {
            partition_name: p_name,
            subpartition_name: None,
            partition_ordinal_position: r.get(1).and_then(value_to_i64).unwrap_or(1).max(1) as u32,
            partition_method: partition_method.clone(),
            partition_expression: partition_expression.clone(),
            partition_description: optional_text(r, 2),
            table_rows: r.get(3).and_then(value_to_i64).unwrap_or(0),
            avg_row_length: r.get(4).and_then(value_to_i64).unwrap_or(0),
            data_length: r.get(5).and_then(value_to_i64).unwrap_or(0),
            index_length: 0,
        });
    }

    Ok(TablePartitioningInfo {
        table_name: table.to_string(),
        is_partitioned: !partitions.is_empty(),
        partition_method,
        partition_expression,
        partitions,
    })
}
