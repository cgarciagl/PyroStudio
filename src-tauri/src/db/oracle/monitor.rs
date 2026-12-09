//! Oracle dashboard, live engine metrics, health diagnostics and live lock
//! inspector, powered by `V$INSTANCE`, `V$SESSION`, `V$SYSSTAT`, `V$SGA`,
//! `V$LOCK`, `V$TRANSACTION` and `DBA_TABLESPACE_USAGE_METRICS`.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::introspector::{fetch_rows, optional_text, owner_sql, text};
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::models::{
    DatabaseDashboardInfo, HealthIssue, HealthReport, HealthReportSummary, HealthSeverity,
    LiveEngineMetrics, ServerPerformanceSummary, TableSizeSummary,
};

fn num(row: &[Value], index: usize) -> f64 {
    match row.get(index) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

struct ServerFigures {
    version: String,
    uptime: u64,
    connections: u64,
    running: u64,
    max_connections: u64,
    sga_bytes: u64,
    hit_ratio: f64,
    executions: u64,
    rows_read: u64,
    user_commits: u64,
    lock_waits: u64,
    blocked_sessions: u64,
    bytes_received: u64,
    bytes_sent: u64,
}

async fn server_figures(backend: &dyn DatabaseBackend) -> Result<ServerFigures, PyroError> {
    let inst = match fetch_rows(
        backend,
        "SELECT version_full, ROUND((SYSDATE - startup_time) * 86400) FROM v$instance",
    )
    .await
    {
        Ok(rows) => rows,
        Err(_) => {
            fetch_rows(
                backend,
                "SELECT version, ROUND((SYSDATE - startup_time) * 86400) FROM v$instance",
            )
            .await?
        }
    };
    let inst_row = inst.first().cloned().unwrap_or_default();
    let version = format!("Oracle {}", text(&inst_row, 0));
    let uptime = num(&inst_row, 1).max(0.0) as u64;

    let sess_rows = fetch_rows(
        backend,
        "SELECT COUNT(*), \
                SUM(CASE WHEN status = 'ACTIVE' THEN 1 ELSE 0 END), \
                SUM(CASE WHEN blocking_session IS NOT NULL THEN 1 ELSE 0 END) \
         FROM v$session WHERE type = 'USER'",
    )
    .await
    .unwrap_or_default();
    let sess_row = sess_rows.first().cloned().unwrap_or_default();
    let connections = num(&sess_row, 0).max(0.0) as u64;
    let running = num(&sess_row, 1).max(0.0) as u64;
    let blocked_sessions = num(&sess_row, 2).max(0.0) as u64;

    let max_connections = fetch_rows(
        backend,
        "SELECT value FROM v$parameter WHERE name = 'sessions'",
    )
    .await
    .ok()
    .and_then(|rows| rows.first().map(|r| num(r, 0).max(1.0) as u64))
    .unwrap_or(150);

    let sga_bytes = fetch_rows(backend, "SELECT NVL(SUM(value), 0) FROM v$sga")
        .await
        .ok()
        .and_then(|rows| rows.first().map(|r| num(r, 0).max(0.0) as u64))
        .unwrap_or(0);

    let stat_rows = fetch_rows(
        backend,
        "SELECT name, value FROM v$sysstat \
         WHERE name IN (\
            'db block gets', 'consistent gets', 'physical reads', \
            'execute count', 'table fetch by rowid', 'table scan rows gotten', \
            'user commits', 'enqueue waits', \
            'bytes received via SQL*Net from client', \
            'bytes sent via SQL*Net to client'\
         )",
    )
    .await
    .unwrap_or_default();

    let mut stats: HashMap<String, f64> = HashMap::new();
    for row in &stat_rows {
        stats.insert(text(row, 0), num(row, 1));
    }
    let stat = |name: &str| stats.get(name).copied().unwrap_or(0.0);

    let logical_reads = stat("db block gets") + stat("consistent gets");
    let physical_reads = stat("physical reads");
    let hit_ratio = if logical_reads > 0.0 {
        (((1.0 - (physical_reads / logical_reads)).clamp(0.0, 1.0)) * 10_000.0).round() / 100.0
    } else {
        100.0
    };

    Ok(ServerFigures {
        version,
        uptime,
        connections,
        running,
        max_connections,
        sga_bytes,
        hit_ratio,
        executions: stat("execute count").max(0.0) as u64,
        rows_read: (stat("table fetch by rowid") + stat("table scan rows gotten")).max(0.0) as u64,
        user_commits: stat("user commits").max(0.0) as u64,
        lock_waits: stat("enqueue waits").max(0.0) as u64,
        blocked_sessions,
        bytes_received: stat("bytes received via SQL*Net from client").max(0.0) as u64,
        bytes_sent: stat("bytes sent via SQL*Net to client").max(0.0) as u64,
    })
}

pub async fn dashboard(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<DatabaseDashboardInfo, PyroError> {
    let owner = owner_sql(database);

    // Table list + approximate sizes from ALL_TABLES (blocks * 8192).
    let tables = fetch_rows(
        backend,
        &format!(
            "SELECT table_name, NVL(num_rows, 0), NVL(blocks, 0) * 8192 \
             FROM all_tables \
             WHERE owner = {owner} AND nested = 'NO' AND secondary = 'N' \
             ORDER BY NVL(blocks, 0) DESC, table_name ASC"
        ),
    )
    .await?;

    // Try DBA_SEGMENTS for exact table + index byte sizes if accessible.
    let seg_sizes: HashMap<String, (i64, i64)> = match fetch_rows(
        backend,
        &format!(
            "SELECT segment_name, \
                    SUM(CASE WHEN segment_type LIKE 'TABLE%' THEN bytes ELSE 0 END), \
                    SUM(CASE WHEN segment_type LIKE 'INDEX%' THEN bytes ELSE 0 END) \
             FROM dba_segments WHERE owner = {owner} \
             GROUP BY segment_name"
        ),
    )
    .await
    {
        Ok(rows) => rows
            .iter()
            .map(|r| (text(r, 0), (num(r, 1) as i64, num(r, 2) as i64)))
            .collect(),
        Err(_) => HashMap::new(),
    };

    let mut info = DatabaseDashboardInfo {
        database_name: database.to_string(),
        tables_count: tables.len(),
        views_count: 0,
        routines_count: 0,
        triggers_count: 0,
        total_data_bytes: 0,
        total_index_bytes: 0,
        estimated_total_rows: 0,
        top_tables_by_size: Vec::new(),
        server_summary: None,
    };

    let mut sized: Vec<TableSizeSummary> = Vec::with_capacity(tables.len());
    for row in &tables {
        let name = text(row, 0);
        let rows_count = num(row, 1) as i64;
        let (data_bytes, index_bytes) = seg_sizes
            .get(&name)
            .copied()
            .unwrap_or((num(row, 2) as i64, 0));
        info.estimated_total_rows += rows_count;
        info.total_data_bytes += data_bytes;
        info.total_index_bytes += index_bytes;
        sized.push(TableSizeSummary {
            name,
            rows_count,
            data_bytes,
            index_bytes,
            total_bytes: data_bytes + index_bytes,
        });
    }
    sized.sort_by(|a, b| b.total_bytes.cmp(&a.total_bytes));
    sized.truncate(10);
    info.top_tables_by_size = sized;

    let counts = fetch_rows(
        backend,
        &format!(
            "SELECT \
                (SELECT COUNT(*) FROM all_views WHERE owner = {owner}) + \
                (SELECT COUNT(*) FROM all_mviews WHERE owner = {owner}), \
                (SELECT COUNT(*) FROM all_objects WHERE owner = {owner} \
                    AND object_type IN ('PROCEDURE', 'FUNCTION', 'PACKAGE')), \
                (SELECT COUNT(*) FROM all_triggers WHERE owner = {owner}) \
             FROM dual"
        ),
    )
    .await
    .unwrap_or_default();
    if let Some(row) = counts.first() {
        info.views_count = num(row, 0) as usize;
        info.routines_count = num(row, 1) as usize;
        info.triggers_count = num(row, 2) as usize;
    }

    if let Ok(server) = server_figures(backend).await {
        let qps = if server.uptime > 0 {
            ((server.executions as f64 / server.uptime as f64) * 100.0).round() / 100.0
        } else {
            0.0
        };
        info.server_summary = Some(ServerPerformanceSummary {
            version: server.version,
            uptime_seconds: server.uptime,
            current_connections: server.connections,
            max_connections: server.max_connections,
            threads_running: server.running,
            threads_connected: server.connections,
            innodb_buffer_pool_bytes: server.sga_bytes,
            innodb_buffer_pool_hit_rate: server.hit_ratio,
            queries_total: server.executions,
            slow_queries: 0,
            open_tables: info.tables_count as u64,
            qps,
        });
    }

    Ok(info)
}

pub async fn live_metrics(backend: &dyn DatabaseBackend) -> Result<LiveEngineMetrics, PyroError> {
    let server = server_figures(backend).await?;
    Ok(LiveEngineMetrics {
        timestamp_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        uptime_seconds: server.uptime,
        queries_total: server.executions,
        threads_connected: server.connections,
        threads_running: server.running,
        max_connections: server.max_connections,
        buffer_pool_hit_ratio: server.hit_ratio,
        innodb_rows_read: server.rows_read,
        innodb_rows_inserted: server.user_commits,
        innodb_rows_updated: 0,
        innodb_rows_deleted: 0,
        row_lock_current_waits: server.blocked_sessions,
        table_locks_waited: server.lock_waits,
        slow_queries: 0,
        bytes_received: server.bytes_received,
        bytes_sent: server.bytes_sent,
    })
}

fn issue(
    id: &str,
    category: &str,
    severity: HealthSeverity,
    title: &str,
    description: String,
    metric: Option<(&str, String, &str)>,
    suggestion: Option<&str>,
) -> HealthIssue {
    HealthIssue {
        id: id.into(),
        category: category.into(),
        severity,
        title: title.into(),
        description,
        metric_name: metric.as_ref().map(|m| m.0.to_string()),
        metric_value: metric.as_ref().map(|m| m.1.clone()),
        threshold: metric.as_ref().map(|m| m.2.to_string()),
        suggestion: suggestion.map(str::to_string),
    }
}

pub async fn health_report(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<HealthReport, PyroError> {
    let server = server_figures(backend).await?;
    let owner = owner_sql(database);
    let mut issues = Vec::new();

    // 1. Session utilization
    let usage = server.connections as f64 / server.max_connections.max(1) as f64 * 100.0;
    if usage >= 75.0 {
        issues.push(issue(
            "ora-sessions-usage",
            "Connections",
            if usage >= 90.0 {
                HealthSeverity::Critical
            } else {
                HealthSeverity::Warning
            },
            "Uso alto de sesiones",
            format!(
                "Hay {} sesiones de usuario abiertas de un máximo de {} ({usage:.1}%).",
                server.connections, server.max_connections
            ),
            Some(("sessions_usage_pct", format!("{usage:.1}%"), "< 75%")),
            Some("Revise el parámetro SESSIONS / PROCESSES o cierre sesiones inactivas desde el inspector de procesos."),
        ));
    }

    // 2. Buffer cache hit ratio
    if server.hit_ratio < 90.0 {
        issues.push(issue(
            "ora-buffer-cache-hit",
            "MemoryBuffer",
            if server.hit_ratio < 80.0 {
                HealthSeverity::Critical
            } else {
                HealthSeverity::Warning
            },
            "Proporción baja de aciertos en Buffer Cache (SGA)",
            format!(
                "Solo el {:.2}% de las lecturas lógicas se resolvieron desde la SGA.",
                server.hit_ratio
            ),
            Some((
                "buffer_cache_hit_ratio",
                format!("{:.2}%", server.hit_ratio),
                ">= 90%",
            )),
            Some("Considere aumentar SGA_TARGET / DB_CACHE_SIZE o indexar consultas con TABLE ACCESS FULL."),
        ));
    }

    // 3. Tablespace usage (DBA_TABLESPACE_USAGE_METRICS; skipped silently if unavailable)
    let ts_rows = fetch_rows(
        backend,
        "SELECT tablespace_name, ROUND(used_percent, 1) \
         FROM dba_tablespace_usage_metrics \
         WHERE used_percent >= 80 \
         ORDER BY used_percent DESC",
    )
    .await
    .unwrap_or_default();
    for row in &ts_rows {
        let ts_name = text(row, 0);
        let pct = num(row, 1);
        issues.push(issue(
            &format!("ora-tablespace-{ts_name}"),
            "TablesStorage",
            if pct >= 92.0 {
                HealthSeverity::Critical
            } else {
                HealthSeverity::Warning
            },
            "Tablespace casi lleno",
            format!("El tablespace '{ts_name}' está al {pct:.1}% de su capacidad máxima."),
            Some(("tablespace_used_pct", format!("{pct:.1}%"), "< 80%")),
            Some("Agregue un datafile o amplíe MAXSIZE con ALTER TABLESPACE ... ADD DATAFILE."),
        ));
    }

    // 4. Blocking sessions
    if server.blocked_sessions > 0 {
        issues.push(issue(
            "ora-blocked-sessions",
            "LocksContention",
            HealthSeverity::Warning,
            "Sesiones bloqueadas esperando recursos",
            format!(
                "{} sesión(es) esperan actualmente un bloqueo retenido por otra sesión.",
                server.blocked_sessions
            ),
            Some(("blocked_sessions", server.blocked_sessions.to_string(), "0")),
            Some("Abra el Inspector de Bloqueos para identificar la sesión bloqueadora."),
        ));
    }

    // 5. Tables without primary key
    let keyless = fetch_rows(
        backend,
        &format!(
            "SELECT t.table_name FROM all_tables t \
             WHERE t.owner = {owner} AND t.nested = 'NO' AND t.secondary = 'N' \
               AND NOT EXISTS (\
                   SELECT 1 FROM all_constraints c \
                   WHERE c.owner = t.owner AND c.table_name = t.table_name \
                     AND c.constraint_type = 'P'\
               ) \
             ORDER BY t.table_name FETCH FIRST 20 ROWS ONLY"
        ),
    )
    .await
    .unwrap_or_default();
    if !keyless.is_empty() {
        let names: Vec<String> = keyless.iter().map(|r| text(r, 0)).collect();
        issues.push(issue(
            "ora-tables-without-pk",
            "TablesStorage",
            HealthSeverity::Warning,
            "Tablas sin clave primaria",
            format!("Sin clave primaria: {}.", names.join(", ")),
            Some(("tables_without_pk", names.len().to_string(), "0")),
            Some("Agregue una clave primaria (por ejemplo, una columna GENERATED BY DEFAULT AS IDENTITY)."),
        ));
    }

    // 6. Tables with stale or missing optimizer statistics
    let stale = fetch_rows(
        backend,
        &format!(
            "SELECT table_name FROM all_tab_statistics \
             WHERE owner = {owner} AND partition_name IS NULL \
               AND (stale_stats = 'YES' OR last_analyzed IS NULL) \
             ORDER BY table_name FETCH FIRST 15 ROWS ONLY"
        ),
    )
    .await
    .unwrap_or_default();
    if !stale.is_empty() {
        let names: Vec<String> = stale.iter().map(|r| text(r, 0)).collect();
        issues.push(issue(
            "ora-stale-stats",
            "TablesStorage",
            HealthSeverity::Information,
            "Tablas con estadísticas desactualizadas o ausentes",
            format!("Sin estadísticas recientes: {}.", names.join(", ")),
            Some(("stale_tables", names.len().to_string(), "0")),
            Some("Ejecute DBMS_STATS.GATHER_TABLE_STATS desde la pestaña de Mantenimiento."),
        ));
    }

    // 7. Uptime info
    let days = server.uptime / 86400;
    let hours = (server.uptime % 86400) / 3600;
    issues.push(issue(
        "server-uptime-info",
        "General",
        HealthSeverity::Information,
        "Disponibilidad del Servidor (Uptime)",
        format!("La instancia Oracle ha estado operativa durante {days} día(s), {hours} hora(s)."),
        Some(("uptime_seconds", format!("{}s", server.uptime), "")),
        None,
    ));

    let count = |severity: HealthSeverity| issues.iter().filter(|i| i.severity == severity).count();
    let critical_count = count(HealthSeverity::Critical);
    let warning_count = count(HealthSeverity::Warning);
    let info_count = count(HealthSeverity::Information);
    let overall_score =
        (100i32 - critical_count as i32 * 25 - warning_count as i32 * 8).clamp(0, 100) as u32;

    Ok(HealthReport {
        database_name: database.to_string(),
        server_version: server.version,
        uptime_seconds: server.uptime,
        overall_score,
        issues,
        summary: HealthReportSummary {
            critical_count,
            warning_count,
            info_count,
        },
    })
}

fn oracle_lock_mode(mode: i64) -> &'static str {
    match mode {
        1 => "NULL",
        2 => "ROW-S (SS)",
        3 => "ROW-X (SX)",
        4 => "SHARE (S)",
        5 => "S/ROW-X (SSX)",
        6 => "EXCLUSIVE (X)",
        _ => "UNKNOWN",
    }
}

/// Active transactions and blocking wait chains from `V$SESSION`, `V$LOCK` and
/// `V$TRANSACTION`.
pub async fn locks_report(
    backend: &dyn DatabaseBackend,
) -> Result<crate::db::locks::LocksAndTransactionsReport, PyroError> {
    use crate::db::locks::{build_lock_graph, LockWaitEdge, ProcessRow, TrxRow};

    let header = match fetch_rows(
        backend,
        "SELECT version_full, SYS_CONTEXT('USERENV', 'SID') FROM v$instance",
    )
    .await
    {
        Ok(rows) => rows,
        Err(_) => {
            fetch_rows(
                backend,
                "SELECT version, SYS_CONTEXT('USERENV', 'SID') FROM v$instance",
            )
            .await?
        }
    };
    let version = header.first().map(|r| text(r, 0)).unwrap_or_default();
    let own_sid = header.first().map(|r| num(r, 1) as u64);

    let sess_rows = fetch_rows(
        backend,
        "SELECT s.sid, NVL(s.username, ''), NVL(s.machine, 'local'), s.schemaname, \
                NVL(s.status, ''), NVL(s.last_call_et, 0), \
                NVL(s.event, ''), NVL(q.sql_text, '') \
         FROM v$session s \
         LEFT JOIN v$sql q ON q.sql_id = s.sql_id AND q.child_number = s.sql_child_number \
         WHERE s.type = 'USER' AND s.sid <> SYS_CONTEXT('USERENV', 'SID')",
    )
    .await?;

    let mut processes = HashMap::new();
    for row in &sess_rows {
        let sid = num(row, 0) as u64;
        processes.insert(
            sid,
            ProcessRow {
                thread_id: sid,
                user: text(row, 1),
                host: text(row, 2),
                db: optional_text(row, 3),
                command: text(row, 4),
                time_seconds: num(row, 5).max(0.0) as u64,
                state: optional_text(row, 6).filter(|s| !s.is_empty()),
                info: text(row, 7),
            },
        );
    }

    let trx_rows = fetch_rows(
        backend,
        "SELECT t.xidusn || '.' || t.xidslot || '.' || t.xidsqn, \
                NVL(t.status, 'ACTIVE'), s.sid, NVL(q.sql_text, ''), \
                ROUND((SYSDATE - t.start_date) * 86400), \
                NVL(t.used_urec, 0), NVL(t.used_ublk, 0) \
         FROM v$transaction t \
         JOIN v$session s ON s.taddr = t.addr \
         LEFT JOIN v$sql q ON q.sql_id = s.sql_id AND q.child_number = s.sql_child_number \
         WHERE s.sid <> SYS_CONTEXT('USERENV', 'SID')",
    )
    .await
    .unwrap_or_default();

    let transactions: Vec<TrxRow> = trx_rows
        .iter()
        .map(|row| TrxRow {
            trx_id: text(row, 0),
            trx_state: text(row, 1),
            thread_id: num(row, 2) as u64,
            trx_query: text(row, 3),
            duration_seconds: num(row, 4).max(0.0) as u64,
            rows_locked: num(row, 5).max(0.0) as u64,
            rows_modified: num(row, 5).max(0.0) as u64,
            lock_structs: num(row, 6).max(0.0) as u64,
            isolation_level: None,
        })
        .collect();

    let edge_rows = fetch_rows(
        backend,
        "SELECT w.sid, w.blocking_session, l.request, l.type, \
                CASE WHEN o.object_name IS NOT NULL THEN o.owner || '.' || o.object_name END, \
                NVL(w.seconds_in_wait, 0) \
         FROM v$session w \
         LEFT JOIN v$lock l ON l.sid = w.sid AND l.request > 0 \
         LEFT JOIN all_objects o ON o.object_id = w.row_wait_obj# AND w.row_wait_obj# > 0 \
         WHERE w.blocking_session IS NOT NULL",
    )
    .await
    .unwrap_or_default();

    let wait_edges: Vec<LockWaitEdge> = edge_rows
        .iter()
        .map(|row| {
            let req_mode = num(row, 2) as i64;
            LockWaitEdge {
                waiting_thread_id: num(row, 0) as u64,
                blocking_thread_id: num(row, 1) as u64,
                waiting_trx_id: None,
                blocking_trx_id: None,
                lock_mode: (req_mode > 0).then(|| oracle_lock_mode(req_mode).to_string()),
                lock_type: optional_text(row, 3),
                locked_table: optional_text(row, 4),
                locked_index: None,
                wait_duration_seconds: num(row, 5).max(0.0) as u64,
            }
        })
        .collect();

    let (lock_tree, transactions, total_blocked_threads, root_blockers_count) =
        build_lock_graph(&transactions, &processes, &wait_edges);

    Ok(crate::db::locks::LocksAndTransactionsReport {
        engine_label: format!("Oracle {version}"),
        detection_source: "V$SESSION + V$LOCK + V$TRANSACTION".into(),
        current_connection_id: own_sid,
        total_active_transactions: transactions.len(),
        total_blocked_threads,
        root_blockers_count,
        lock_tree,
        transactions,
        wait_edges,
        sqlite_info: None,
        warnings: Vec::new(),
    })
}
