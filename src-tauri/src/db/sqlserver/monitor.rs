//! SQL Server monitoring over DMVs (`sys.dm_exec_sessions`, `sys.dm_exec_requests`,
//! `sys.dm_exec_query_stats`, `sys.dm_exec_sql_text`, `sys.dm_os_sys_info`,
//! `sys.dm_db_partition_stats`, Phase 6).

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use super::introspector::{fetch_rows, integer, optional_text, schema_expr, text};
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::locks::{KillThreadMode, LocksAndTransactionsReport, ProcessRow, TrxRow};
use crate::db::models::{
    DatabaseDashboardInfo, HealthIssue, HealthReport, HealthReportSummary, HealthSeverity,
    LiveEngineMetrics, PerformanceDigestEntry, RunningProcessEntry, ServerPerformanceSummary,
    ServerSlowQueriesReport, TableSizeSummary,
};

/// SQL Server terminates a session with `KILL <spid>`.
pub fn kill_sql(spid: u64, _mode: KillThreadMode) -> String {
    format!("KILL {spid};")
}

/// Active sessions, running requests, and blocking chains from `sys.dm_exec_sessions`
/// and `sys.dm_exec_requests`.
pub async fn locks_report(
    backend: &dyn DatabaseBackend,
) -> Result<LocksAndTransactionsReport, PyroError> {
    let header = fetch_rows(
        backend,
        "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)), @@SPID",
    )
    .await?;
    let version = header.first().map(|r| text(r, 0)).unwrap_or_default();
    let own_spid = header.first().map(|r| integer(r, 1).max(0) as u64);

    let rows = fetch_rows(
        backend,
        "SELECT s.session_id, \
                ISNULL(s.login_name, ''), \
                ISNULL(s.host_name, ''), \
                ISNULL(DB_NAME(s.database_id), ''), \
                ISNULL(r.command, s.status), \
                ISNULL(r.total_elapsed_time / 1000, DATEDIFF(SECOND, s.last_request_start_time, GETDATE())), \
                ISNULL(r.wait_type, s.status), \
                ISNULL(SUBSTRING(t.text, 1, 4000), ''), \
                ISNULL(r.blocking_session_id, 0) \
         FROM sys.dm_exec_sessions s \
         LEFT JOIN sys.dm_exec_requests r ON r.session_id = s.session_id \
         OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t \
         WHERE s.is_user_process = 1 AND s.session_id <> @@SPID \
         ORDER BY ISNULL(r.blocking_session_id, 0) DESC, s.session_id",
    )
    .await
    .unwrap_or_default();

    let mut processes = HashMap::new();
    let mut trx_rows = Vec::new();

    for row in &rows {
        let spid = integer(row, 0).max(0) as u64;
        let user = text(row, 1);
        let host = text(row, 2);
        let db = optional_text(row, 3).filter(|s| !s.is_empty());
        let command = text(row, 4);
        let time_seconds = integer(row, 5).max(0) as u64;
        let state = optional_text(row, 6).filter(|s| !s.is_empty());
        let info = text(row, 7);
        let blocker = integer(row, 8).max(0) as u64;

        processes.insert(
            spid,
            ProcessRow {
                thread_id: spid,
                user,
                host,
                db,
                command: command.clone(),
                time_seconds,
                state: state.clone(),
                info: info.clone(),
            },
        );

        if !info.is_empty() || blocker > 0 {
            trx_rows.push(TrxRow {
                trx_id: spid.to_string(),
                trx_state: if blocker > 0 {
                    format!("BLOCKED BY SPID {blocker}")
                } else {
                    state.unwrap_or(command)
                },
                thread_id: spid,
                trx_query: info,
                duration_seconds: time_seconds,
                rows_locked: 0,
                rows_modified: 0,
                lock_structs: 0,
                isolation_level: None,
            });
        }
    }

    let (lock_tree, transactions, total_blocked_threads, root_blockers_count) =
        crate::db::locks::build_lock_graph(&trx_rows, &processes, &[]);

    Ok(LocksAndTransactionsReport {
        engine_label: format!("Microsoft SQL Server {version}"),
        detection_source: "sys.dm_exec_sessions + sys.dm_exec_requests".into(),
        current_connection_id: own_spid,
        total_active_transactions: transactions.len(),
        total_blocked_threads,
        root_blockers_count,
        lock_tree,
        transactions,
        wait_edges: Vec::new(),
        sqlite_info: None,
        warnings: Vec::new(),
    })
}

/// Top slow queries from `sys.dm_exec_query_stats` and active requests from `sys.dm_exec_requests`.
pub async fn slow_queries(
    backend: &dyn DatabaseBackend,
) -> Result<ServerSlowQueriesReport, PyroError> {
    let active_rows = fetch_rows(
        backend,
        "SELECT r.session_id, ISNULL(s.login_name, ''), ISNULL(s.host_name, ''), \
                DB_NAME(r.database_id), r.command, r.total_elapsed_time / 1000, \
                r.status, ISNULL(SUBSTRING(t.text, 1, 2000), '') \
         FROM sys.dm_exec_requests r \
         JOIN sys.dm_exec_sessions s ON s.session_id = r.session_id \
         OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t \
         WHERE r.session_id <> @@SPID AND s.is_user_process = 1 \
         ORDER BY r.total_elapsed_time DESC",
    )
    .await
    .unwrap_or_default();

    let running_processes: Vec<RunningProcessEntry> = active_rows
        .iter()
        .map(|row| RunningProcessEntry {
            id: integer(row, 0).max(0) as u64,
            user: text(row, 1),
            host: text(row, 2),
            db: optional_text(row, 3),
            command: text(row, 4),
            time_seconds: integer(row, 5).max(0) as u64,
            state: optional_text(row, 6),
            info: text(row, 7),
        })
        .collect();

    let digest_rows = fetch_rows(
        backend,
        "SELECT TOP (30) \
                ISNULL(DB_NAME(st.dbid), ''), \
                ISNULL(SUBSTRING(st.text, 1, 2000), ''), \
                qs.execution_count, \
                CAST(qs.total_elapsed_time / 1000000.0 AS float), \
                CAST((qs.total_elapsed_time / NULLIF(qs.execution_count, 0)) / 1000000.0 AS float), \
                CAST(qs.max_elapsed_time / 1000000.0 AS float), \
                qs.total_logical_reads, \
                qs.total_rows \
         FROM sys.dm_exec_query_stats qs \
         CROSS APPLY sys.dm_exec_sql_text(qs.sql_handle) st \
         ORDER BY qs.total_elapsed_time DESC",
    )
    .await
    .unwrap_or_default();

    let digest_entries: Vec<PerformanceDigestEntry> = digest_rows
        .iter()
        .map(|row| PerformanceDigestEntry {
            schema_name: optional_text(row, 0).filter(|s| !s.is_empty()),
            digest_text: text(row, 1),
            exec_count: integer(row, 2).max(0) as u64,
            sum_timer_wait_sec: row.get(3).and_then(|v| v.as_f64()).unwrap_or(0.0),
            avg_timer_wait_sec: row.get(4).and_then(|v| v.as_f64()).unwrap_or(0.0),
            max_timer_wait_sec: row.get(5).and_then(|v| v.as_f64()).unwrap_or(0.0),
            sum_rows_examined: integer(row, 6).max(0) as u64,
            sum_rows_sent: integer(row, 7).max(0) as u64,
            sum_no_index_used: 0,
            first_seen: None,
            last_seen: None,
        })
        .collect();

    let long_query_time = 1.0;
    let total_server_slow_queries_count = digest_entries
        .iter()
        .filter(|e| e.avg_timer_wait_sec >= long_query_time)
        .count() as u64;

    Ok(ServerSlowQueriesReport {
        is_slow_log_enabled: !digest_entries.is_empty(),
        log_output: "sys.dm_exec_query_stats".into(),
        long_query_time,
        slow_log_file: None,
        log_queries_not_using_indexes: false,
        total_server_slow_queries_count,
        slow_log_entries: Vec::new(),
        performance_digest_entries: digest_entries,
        running_queries: running_processes,
    })
}

/// Requests running for user sessions, other than this one: background
/// system tasks also have requests and would inflate the count.
const USER_REQUESTS: &str = "SELECT COUNT(*) FROM sys.dm_exec_requests r \
     JOIN sys.dm_exec_sessions s ON s.session_id = r.session_id \
     WHERE s.is_user_process = 1 AND r.session_id <> @@SPID";

/// Buffer cache hit ratio in %, from the Buffer Manager counter and its base.
const BUFFER_HIT_RATIO: &str = "SELECT CAST(100.0 * MAX(CASE WHEN counter_name = 'Buffer cache hit ratio' THEN cntr_value END) \
     / NULLIF(MAX(CASE WHEN counter_name = 'Buffer cache hit ratio base' THEN cntr_value END), 0) AS float) \
     FROM sys.dm_os_performance_counters \
     WHERE object_name LIKE '%Buffer Manager%' \
       AND counter_name IN ('Buffer cache hit ratio', 'Buffer cache hit ratio base')";

/// Bytes of data pages held in the buffer pool.
const BUFFER_POOL_BYTES: &str = "SELECT CAST(MAX(cntr_value) AS bigint) * 8192 \
     FROM sys.dm_os_performance_counters \
     WHERE object_name LIKE '%Buffer Manager%' AND counter_name = 'Database pages'";

/// A percentage column, `None` when the server did not report it.
fn ratio(row: &[serde_json::Value], index: usize) -> Option<f64> {
    let value = row.get(index)?;
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
        .map(|v| (v.clamp(0.0, 100.0) * 100.0).round() / 100.0)
}

/// Overview dashboard for a SQL Server schema/database.
pub async fn dashboard(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<DatabaseDashboardInfo, PyroError> {
    let counts = fetch_rows(
        backend,
        &format!(
            "SELECT \
                SUM(CASE WHEN o.type = 'U' THEN 1 ELSE 0 END), \
                SUM(CASE WHEN o.type = 'V' THEN 1 ELSE 0 END), \
                SUM(CASE WHEN o.type IN ('P', 'FN', 'IF', 'TF') THEN 1 ELSE 0 END), \
                SUM(CASE WHEN o.type = 'TR' THEN 1 ELSE 0 END) \
             FROM sys.objects o \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             WHERE s.name = {} AND o.is_ms_shipped = 0",
            schema_expr(database)
        ),
    )
    .await
    .unwrap_or_default();
    let c = counts.first();
    let tables_count = c.map(|r| integer(r, 0).max(0) as usize).unwrap_or(0);
    let views_count = c.map(|r| integer(r, 1).max(0) as usize).unwrap_or(0);
    let routines_count = c.map(|r| integer(r, 2).max(0) as usize).unwrap_or(0);
    let triggers_count = c.map(|r| integer(r, 3).max(0) as usize).unwrap_or(0);

    let size_rows = fetch_rows(
        backend,
        &format!(
            "SELECT ISNULL(SUM(CASE WHEN p.index_id IN (0, 1) THEN p.used_page_count ELSE 0 END), 0) * 8192, \
                    ISNULL(SUM(CASE WHEN p.index_id > 1 THEN p.used_page_count ELSE 0 END), 0) * 8192, \
                    ISNULL(SUM(CASE WHEN p.index_id IN (0, 1) THEN p.row_count ELSE 0 END), 0) \
             FROM sys.dm_db_partition_stats p \
             JOIN sys.objects o ON o.object_id = p.object_id \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             WHERE s.name = {} AND o.type = 'U' AND o.is_ms_shipped = 0",
            schema_expr(database)
        ),
    )
    .await
    .unwrap_or_default();
    let top_tables_by_size = fetch_rows(
        backend,
        &format!(
            "SELECT TOP (10) o.name, \
                    SUM(CASE WHEN p.index_id IN (0, 1) THEN p.row_count ELSE 0 END), \
                    SUM(CASE WHEN p.index_id IN (0, 1) THEN p.used_page_count ELSE 0 END) * 8192, \
                    SUM(CASE WHEN p.index_id > 1 THEN p.used_page_count ELSE 0 END) * 8192 \
             FROM sys.dm_db_partition_stats p \
             JOIN sys.objects o ON o.object_id = p.object_id \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             WHERE s.name = {} AND o.type = 'U' AND o.is_ms_shipped = 0 \
             GROUP BY o.name \
             ORDER BY SUM(p.used_page_count) DESC, o.name",
            schema_expr(database)
        ),
    )
    .await
    .unwrap_or_default()
    .iter()
    .map(|r| {
        let data_bytes = integer(r, 2).max(0);
        let index_bytes = integer(r, 3).max(0);
        TableSizeSummary {
            name: text(r, 0),
            rows_count: integer(r, 1).max(0),
            data_bytes,
            index_bytes,
            total_bytes: data_bytes + index_bytes,
        }
    })
    .collect();
    let total_data_bytes = size_rows.first().map(|r| integer(r, 0).max(0)).unwrap_or(0);
    let total_index_bytes = size_rows.first().map(|r| integer(r, 1).max(0)).unwrap_or(0);
    let estimated_total_rows = size_rows.first().map(|r| integer(r, 2).max(0)).unwrap_or(0);

    let srv_rows = fetch_rows(
        backend,
        &format!(
            "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)), \
                DATEDIFF(SECOND, sqlserver_start_time, GETDATE()), \
                (SELECT COUNT(*) FROM sys.dm_exec_sessions WHERE is_user_process = 1), \
                ({USER_REQUESTS}), ({BUFFER_HIT_RATIO}), ({BUFFER_POOL_BYTES}) \
         FROM sys.dm_os_sys_info"
        ),
    )
    .await
    .unwrap_or_default();
    let version = srv_rows
        .first()
        .map(|r| format!("Microsoft SQL Server {}", text(r, 0)))
        .unwrap_or_else(|| "Microsoft SQL Server".into());
    let uptime_seconds = srv_rows
        .first()
        .map(|r| integer(r, 1).max(0) as u64)
        .unwrap_or(0);
    let threads_connected = srv_rows
        .first()
        .map(|r| integer(r, 2).max(0) as u64)
        .unwrap_or(1);
    let threads_running = srv_rows
        .first()
        .map(|r| integer(r, 3).max(0) as u64)
        .unwrap_or(1);

    let buffer_hit_rate = srv_rows.first().and_then(|r| ratio(r, 4)).unwrap_or(100.0);
    let buffer_pool_bytes = srv_rows
        .first()
        .map(|r| integer(r, 5).max(0) as u64)
        .unwrap_or(0);

    Ok(DatabaseDashboardInfo {
        database_name: database.to_string(),
        tables_count,
        views_count,
        routines_count,
        triggers_count,
        total_data_bytes,
        total_index_bytes,
        estimated_total_rows,
        top_tables_by_size,
        server_summary: Some(ServerPerformanceSummary {
            version,
            uptime_seconds,
            current_connections: threads_connected,
            max_connections: 0,
            threads_running,
            threads_connected,
            innodb_buffer_pool_bytes: buffer_pool_bytes,
            innodb_buffer_pool_hit_rate: buffer_hit_rate,
            queries_total: 0,
            slow_queries: 0,
            open_tables: tables_count as u64,
            qps: 0.0,
        }),
    })
}

/// Real-time engine metrics snapshot from SQL Server DMVs.
pub async fn live_metrics(backend: &dyn DatabaseBackend) -> Result<LiveEngineMetrics, PyroError> {
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let rows = fetch_rows(
        backend,
        &format!("SELECT DATEDIFF(SECOND, sqlserver_start_time, GETDATE()), \
                (SELECT COUNT(*) FROM sys.dm_exec_sessions WHERE is_user_process = 1), \
                ({USER_REQUESTS}), \
                (SELECT TOP 1 cntr_value FROM sys.dm_os_performance_counters WHERE counter_name LIKE 'Batch Requests/sec%'), \
                ({BUFFER_HIT_RATIO}) \
         FROM sys.dm_os_sys_info"),
    )
    .await
    .unwrap_or_default();

    let row = rows.first();
    let uptime_seconds = row.map(|r| integer(r, 0).max(0) as u64).unwrap_or(0);
    let threads_connected = row.map(|r| integer(r, 1).max(0) as u64).unwrap_or(1);
    let threads_running = row.map(|r| integer(r, 2).max(0) as u64).unwrap_or(0);
    let queries_total = row.map(|r| integer(r, 3).max(0) as u64).unwrap_or(0);

    Ok(LiveEngineMetrics {
        timestamp_ms,
        uptime_seconds,
        queries_total,
        threads_connected,
        threads_running,
        max_connections: 0,
        buffer_pool_hit_ratio: row.and_then(|r| ratio(r, 4)).unwrap_or(100.0),
        innodb_rows_read: 0,
        innodb_rows_inserted: 0,
        innodb_rows_updated: 0,
        innodb_rows_deleted: 0,
        row_lock_current_waits: 0,
        table_locks_waited: 0,
        slow_queries: 0,
        bytes_received: 0,
        bytes_sent: 0,
    })
}

/// Health report checking tables without primary keys (heaps).
pub async fn health_report(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HealthReport, PyroError> {
    let mut issues = Vec::new();

    let header = fetch_rows(
        backend,
        "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)), \
                DATEDIFF(SECOND, sqlserver_start_time, GETDATE()) \
         FROM sys.dm_os_sys_info",
    )
    .await
    .unwrap_or_default();
    let version = header
        .first()
        .map(|r| format!("Microsoft SQL Server {}", text(r, 0)))
        .unwrap_or_else(|| "Microsoft SQL Server".into());
    let uptime_seconds = header
        .first()
        .map(|r| integer(r, 1).max(0) as u64)
        .unwrap_or(0);

    let no_pk_rows = fetch_rows(
        backend,
        &format!(
            "SELECT t.name \
             FROM sys.tables t \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             WHERE s.name = {} AND t.is_ms_shipped = 0 \
               AND NOT EXISTS (SELECT 1 FROM sys.indexes i WHERE i.object_id = t.object_id AND i.is_primary_key = 1) \
             ORDER BY t.name",
            schema_expr(database)
        ),
    )
    .await
    .unwrap_or_default();

    if !no_pk_rows.is_empty() {
        let names: Vec<String> = no_pk_rows.iter().map(|r| text(r, 0)).collect();
        issues.push(HealthIssue {
            id: "mssql-missing-pk".into(),
            category: "TablesStorage".into(),
            severity: HealthSeverity::Warning,
            title: crate::tr!("db.sqlserver.monitor._b1").into(),
            description: crate::tr!(
                "db.sqlserver.monitor._b2",
                names_len = names.len(),
                database = database,
                v1 = names.join(", ")
            ),
            metric_name: Some("tables_without_pk".into()),
            metric_value: Some(names.len().to_string()),
            threshold: Some("0".into()),
            suggestion: Some(crate::tr!("db.sqlserver.monitor.__1").into()),
        });
    }

    let count = |sev: HealthSeverity| issues.iter().filter(|i| i.severity == sev).count();
    let critical_count = count(HealthSeverity::Critical);
    let warning_count = count(HealthSeverity::Warning);
    let info_count = count(HealthSeverity::Information);
    let overall_score =
        (100i32 - critical_count as i32 * 25 - warning_count as i32 * 8).clamp(0, 100) as u32;

    Ok(HealthReport {
        database_name: database.to_string(),
        server_version: version,
        uptime_seconds,
        overall_score,
        issues,
        summary: HealthReportSummary {
            critical_count,
            warning_count,
            info_count,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::ratio;
    use serde_json::json;

    #[test]
    fn ratios_are_shown_with_two_decimals() {
        assert_eq!(ratio(&[json!(99.60097154753643)], 0), Some(99.6));
        assert_eq!(ratio(&[json!("98.7654")], 0), Some(98.77));
        assert_eq!(ratio(&[json!(120)], 0), Some(100.0));
        assert_eq!(ratio(&[json!(null)], 0), None);
    }
}
