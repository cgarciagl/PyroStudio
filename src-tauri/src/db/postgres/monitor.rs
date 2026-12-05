//! PostgreSQL dashboard, live metrics and health report, filled from
//! `pg_class`, `pg_stat_database`, `pg_stat_activity` and `pg_locks`.
//!
//! The shared models name some fields after InnoDB; here the buffer pool is
//! `shared_buffers`, queries are transactions and row counters come from
//! `pg_stat_database`.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::introspector::{fetch_rows, literal, text};
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::models::{
    DatabaseDashboardInfo, HealthIssue, HealthReport, HealthReportSummary, HealthSeverity,
    LiveEngineMetrics, ServerPerformanceSummary, TableSizeSummary,
};
use crate::db::row_filter::target_database;

fn schema_literal(database: &str) -> String {
    match target_database(database) {
        Some(schema) => literal(schema),
        None => "current_schema()".into(),
    }
}

fn num(row: &[Value], index: usize) -> f64 {
    match row.get(index) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// One row of server-wide figures shared by the dashboard, the live
/// metrics and the health report.
struct ServerFigures {
    version: String,
    uptime: u64,
    connections: u64,
    running: u64,
    max_connections: u64,
    shared_buffers: u64,
    hit_ratio: f64,
    transactions: u64,
    rows_read: u64,
    rows_inserted: u64,
    rows_updated: u64,
    rows_deleted: u64,
    lock_waits: u64,
    idle_in_transaction: u64,
}

async fn server_figures(backend: &dyn DatabaseBackend) -> Result<ServerFigures, PyroError> {
    let rows = fetch_rows(
        backend,
        "SELECT current_setting('server_version'), \
            extract(epoch FROM now() - pg_postmaster_start_time())::bigint, \
            (SELECT count(*) FROM pg_stat_activity WHERE backend_type = 'client backend'), \
            (SELECT count(*) FROM pg_stat_activity WHERE backend_type = 'client backend' AND state = 'active'), \
            current_setting('max_connections')::bigint, \
            pg_size_bytes(current_setting('shared_buffers')), \
            d.blks_hit, d.blks_read, d.xact_commit + d.xact_rollback, \
            d.tup_returned + d.tup_fetched, d.tup_inserted, d.tup_updated, d.tup_deleted, \
            (SELECT count(*) FROM pg_locks WHERE NOT granted), \
            (SELECT count(*) FROM pg_stat_activity WHERE state = 'idle in transaction' \
                AND now() - state_change > interval '5 minutes') \
         FROM pg_stat_database d WHERE d.datname = current_database()",
    )
    .await?;
    let row = rows.first().cloned().unwrap_or_default();
    let hits = num(&row, 6);
    let reads = num(&row, 7);
    let hit_ratio = if hits + reads > 0.0 {
        ((hits / (hits + reads)) * 10_000.0).round() / 100.0
    } else {
        100.0
    };
    Ok(ServerFigures {
        version: format!("PostgreSQL {}", text(&row, 0)),
        uptime: num(&row, 1) as u64,
        connections: num(&row, 2) as u64,
        running: num(&row, 3) as u64,
        max_connections: num(&row, 4) as u64,
        shared_buffers: num(&row, 5) as u64,
        hit_ratio,
        transactions: num(&row, 8) as u64,
        rows_read: num(&row, 9) as u64,
        rows_inserted: num(&row, 10) as u64,
        rows_updated: num(&row, 11) as u64,
        rows_deleted: num(&row, 12) as u64,
        lock_waits: num(&row, 13) as u64,
        idle_in_transaction: num(&row, 14) as u64,
    })
}

pub async fn dashboard(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<DatabaseDashboardInfo, PyroError> {
    let schema = schema_literal(database);
    let tables = fetch_rows(
        backend,
        &format!(
            "SELECT c.relname::text, c.relkind::text, greatest(c.reltuples, 0)::bigint, \
                pg_table_size(c.oid), pg_indexes_size(c.oid) \
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = {schema} AND c.relkind IN ('r', 'p', 'v', 'm') \
                AND NOT c.relispartition \
             ORDER BY pg_total_relation_size(c.oid) DESC"
        ),
    )
    .await?;
    let mut info = DatabaseDashboardInfo {
        database_name: database.to_string(),
        tables_count: 0,
        views_count: 0,
        routines_count: 0,
        triggers_count: 0,
        total_data_bytes: 0,
        total_index_bytes: 0,
        estimated_total_rows: 0,
        top_tables_by_size: Vec::new(),
        server_summary: None,
    };
    for row in &tables {
        let kind = text(row, 1);
        if kind == "v" {
            info.views_count += 1;
            continue;
        }
        if kind == "m" {
            info.views_count += 1;
        } else {
            info.tables_count += 1;
        }
        let rows_count = num(row, 2) as i64;
        let data_bytes = num(row, 3) as i64;
        let index_bytes = num(row, 4) as i64;
        info.estimated_total_rows += rows_count;
        info.total_data_bytes += data_bytes;
        info.total_index_bytes += index_bytes;
        if info.top_tables_by_size.len() < 10 {
            info.top_tables_by_size.push(TableSizeSummary {
                name: text(row, 0),
                rows_count,
                data_bytes,
                index_bytes,
                total_bytes: data_bytes + index_bytes,
            });
        }
    }
    let counts = fetch_rows(
        backend,
        &format!(
            "SELECT (SELECT count(*) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
                     WHERE n.nspname = {schema} AND p.prokind IN ('f', 'p')), \
                    (SELECT count(*) FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid \
                     JOIN pg_namespace n ON n.oid = c.relnamespace \
                     WHERE n.nspname = {schema} AND NOT t.tgisinternal)"
        ),
    )
    .await?;
    if let Some(row) = counts.first() {
        info.routines_count = num(row, 0) as usize;
        info.triggers_count = num(row, 1) as usize;
    }

    if let Ok(server) = server_figures(backend).await {
        let qps = if server.uptime > 0 {
            ((server.transactions as f64 / server.uptime as f64) * 100.0).round() / 100.0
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
            innodb_buffer_pool_bytes: server.shared_buffers,
            innodb_buffer_pool_hit_rate: server.hit_ratio,
            queries_total: server.transactions,
            slow_queries: 0,
            open_tables: 0,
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
        queries_total: server.transactions,
        threads_connected: server.connections,
        threads_running: server.running,
        max_connections: server.max_connections,
        buffer_pool_hit_ratio: server.hit_ratio,
        innodb_rows_read: server.rows_read,
        innodb_rows_inserted: server.rows_inserted,
        innodb_rows_updated: server.rows_updated,
        innodb_rows_deleted: server.rows_deleted,
        row_lock_current_waits: server.lock_waits,
        table_locks_waited: 0,
        slow_queries: 0,
        bytes_received: 0,
        bytes_sent: 0,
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
    let schema = schema_literal(database);
    let mut issues = Vec::new();

    let usage = server.connections as f64 / server.max_connections.max(1) as f64 * 100.0;
    if usage >= 75.0 {
        issues.push(issue(
            "pg-connections-usage",
            "Connections",
            if usage >= 90.0 {
                HealthSeverity::Critical
            } else {
                HealthSeverity::Warning
            },
            "Uso alto de conexiones",
            format!(
                "Hay {} conexiones abiertas de un máximo de {} ({usage:.1}%).",
                server.connections, server.max_connections
            ),
            Some(("connections_usage_pct", format!("{usage:.1}%"), "< 75%")),
            Some("Use un pool de conexiones (PgBouncer) o aumente max_connections con cuidado: cada conexión reserva memoria."),
        ));
    }

    if server.hit_ratio < 90.0 {
        issues.push(issue(
            "pg-cache-hit-ratio",
            "MemoryBuffer",
            if server.hit_ratio < 80.0 {
                HealthSeverity::Critical
            } else {
                HealthSeverity::Warning
            },
            "Proporción baja de aciertos en caché",
            format!(
                "Solo el {:.2}% de los bloques leídos de esta base de datos estaban en shared_buffers.",
                server.hit_ratio
            ),
            Some(("cache_hit_ratio", format!("{:.2}%", server.hit_ratio), ">= 90%")),
            Some("Aumente shared_buffers (suele rondar el 25% de la RAM) o revise consultas que recorren tablas grandes completas."),
        ));
    }

    if server.idle_in_transaction > 0 {
        issues.push(issue(
            "pg-idle-in-transaction",
            "LocksContention",
            HealthSeverity::Warning,
            "Sesiones inactivas con una transacción abierta",
            format!(
                "{} sesión(es) llevan más de 5 minutos en 'idle in transaction'; retienen bloqueos e impiden que VACUUM limpie filas.",
                server.idle_in_transaction
            ),
            Some(("idle_in_transaction", server.idle_in_transaction.to_string(), "0")),
            Some("Confirme o revierta esas transacciones; idle_in_transaction_session_timeout las cierra automáticamente."),
        ));
    }

    if server.lock_waits > 0 {
        issues.push(issue(
            "pg-lock-waits",
            "LocksContention",
            HealthSeverity::Warning,
            "Sesiones esperando bloqueos",
            format!(
                "{} solicitud(es) de bloqueo esperan a otra transacción.",
                server.lock_waits
            ),
            Some(("lock_waits", server.lock_waits.to_string(), "0")),
            Some(
                "Revise la lista de procesos para ver qué sesión bloquea y si conviene cancelarla.",
            ),
        ));
    }

    let dead = fetch_rows(
        backend,
        &format!(
            "SELECT relname::text, n_dead_tup, n_live_tup FROM pg_stat_user_tables \
             WHERE schemaname = {schema} AND n_dead_tup > 1000 \
                AND n_dead_tup > n_live_tup * 0.2 ORDER BY n_dead_tup DESC LIMIT 10"
        ),
    )
    .await
    .unwrap_or_default();
    for row in &dead {
        let table = text(row, 0);
        issues.push(issue(
            &format!("pg-dead-tuples-{table}"),
            "TablesStorage",
            HealthSeverity::Warning,
            "Muchas filas muertas sin limpiar",
            format!(
                "La tabla '{table}' tiene {} filas muertas frente a {} vivas.",
                num(row, 1) as u64,
                num(row, 2) as u64
            ),
            Some((
                "n_dead_tup",
                (num(row, 1) as u64).to_string(),
                "< 20% de las filas vivas",
            )),
            Some("Ejecute VACUUM (ANALYZE) en la tabla y revise que autovacuum esté activo."),
        ));
    }

    let keyless = fetch_rows(
        backend,
        &format!(
            "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = {schema} AND c.relkind IN ('r', 'p') AND NOT c.relispartition \
                AND NOT EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = c.oid AND k.contype = 'p') \
             ORDER BY 1 LIMIT 20"
        ),
    )
    .await
    .unwrap_or_default();
    if !keyless.is_empty() {
        let names: Vec<String> = keyless.iter().map(|row| text(row, 0)).collect();
        issues.push(issue(
            "pg-tables-without-pk",
            "TablesStorage",
            HealthSeverity::Warning,
            "Tablas sin clave primaria",
            format!("Sin clave primaria: {}.", names.join(", ")),
            Some(("tables_without_pk", names.len().to_string(), "0")),
            Some("Agregue una clave primaria (por ejemplo, una columna identity) para editar filas con seguridad y replicar."),
        ));
    }

    let unused = fetch_rows(
        backend,
        &format!(
            "SELECT s.indexrelname::text, s.relname::text, pg_relation_size(s.indexrelid) \
             FROM pg_stat_user_indexes s JOIN pg_index i ON i.indexrelid = s.indexrelid \
             WHERE s.schemaname = {schema} AND s.idx_scan = 0 AND NOT i.indisunique \
             ORDER BY 3 DESC LIMIT 10"
        ),
    )
    .await
    .unwrap_or_default();
    for row in &unused {
        let index = text(row, 0);
        issues.push(issue(
            &format!("pg-unused-index-{index}"),
            "TablesStorage",
            HealthSeverity::Information,
            "Índice sin usar",
            format!(
                "El índice '{index}' de la tabla '{}' no se ha usado desde que se reiniciaron las estadísticas.",
                text(row, 1)
            ),
            Some(("idx_scan", "0".into(), "> 0")),
            Some("Si sigue sin usarse tras un ciclo completo de carga, bórrelo: cada índice encarece las escrituras."),
        ));
    }

    let days = server.uptime / 86400;
    let hours = (server.uptime % 86400) / 3600;
    issues.push(issue(
        "server-uptime-info",
        "General",
        HealthSeverity::Information,
        "Disponibilidad del Servidor (Uptime)",
        format!("El servidor ha estado operativo durante {days} día(s), {hours} hora(s)."),
        Some(("uptime_seconds", format!("{}s", server.uptime), "")),
        None,
    ));

    let count = |severity: HealthSeverity| issues.iter().filter(|i| i.severity == severity).count();
    let critical_count = count(HealthSeverity::Critical);
    let warning_count = count(HealthSeverity::Warning);
    let info_count = count(HealthSeverity::Information);
    // Same weights as the MariaDB report: 25 per critical, 8 per warning.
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

/// Sessions with an open transaction and who blocks whom, from
/// `pg_stat_activity`, `pg_locks` and `pg_blocking_pids()`.
pub async fn locks_report(
    backend: &dyn DatabaseBackend,
) -> Result<crate::db::locks::LocksAndTransactionsReport, PyroError> {
    use crate::db::locks::{build_lock_graph, LockWaitEdge, ProcessRow, TrxRow};
    use std::collections::HashMap;

    let header = fetch_rows(
        backend,
        "SELECT current_setting('server_version'), pg_backend_pid()",
    )
    .await?;
    let version = header.first().map(|r| text(r, 0)).unwrap_or_default();
    let own_pid = header.first().map(|r| num(r, 1) as u64);

    let sessions = fetch_rows(
        backend,
        "SELECT a.pid, coalesce(a.usename::text, ''), coalesce(host(a.client_addr), 'local'), \
            a.datname::text, coalesce(a.state, ''), \
            coalesce(extract(epoch FROM now() - a.query_start)::bigint, 0), \
            concat_ws(': ', a.wait_event_type, a.wait_event), coalesce(a.query, ''), \
            a.xact_start IS NOT NULL, \
            coalesce(extract(epoch FROM now() - a.xact_start)::bigint, 0), \
            coalesce(a.backend_xid::text, ''), \
            (SELECT count(*) FROM pg_locks l WHERE l.pid = a.pid AND l.granted) \
         FROM pg_stat_activity a \
         WHERE a.backend_type = 'client backend' AND a.pid <> pg_backend_pid()",
    )
    .await?;
    let mut processes = HashMap::new();
    let mut transactions = Vec::new();
    for row in &sessions {
        let pid = num(row, 0) as u64;
        processes.insert(
            pid,
            ProcessRow {
                thread_id: pid,
                user: text(row, 1),
                host: text(row, 2),
                db: super::introspector::optional_text(row, 3),
                command: text(row, 4),
                time_seconds: num(row, 5).max(0.0) as u64,
                state: Some(text(row, 6)).filter(|s| !s.is_empty()),
                info: text(row, 7),
            },
        );
        if matches!(text(row, 8).as_str(), "t" | "true") {
            let xid = text(row, 10);
            transactions.push(TrxRow {
                trx_id: if xid.is_empty() {
                    format!("pid {pid}")
                } else {
                    xid
                },
                trx_state: text(row, 4),
                thread_id: pid,
                trx_query: text(row, 7),
                duration_seconds: num(row, 9).max(0.0) as u64,
                rows_locked: num(row, 11) as u64,
                rows_modified: 0,
                lock_structs: num(row, 11) as u64,
                isolation_level: None,
            });
        }
    }

    // One edge per (waiting, blocking) pair, with the lock being waited for.
    let edges = fetch_rows(
        backend,
        // Row locks wait on the other transaction id; the table is then the
        // one the waiting statement already holds a relation lock on.
        "SELECT w.pid, b.pid, l.mode, l.locktype, \
            coalesce(l.relation, (SELECT g.relation FROM pg_locks g \
                JOIN pg_class c ON c.oid = g.relation \
                JOIN pg_namespace n ON n.oid = c.relnamespace \
                WHERE g.pid = w.pid AND g.granted AND g.locktype = 'relation' \
                    AND c.relkind IN ('r', 'p') \
                    AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
                LIMIT 1))::regclass::text, \
            coalesce(extract(epoch FROM now() - a.state_change)::bigint, 0) \
         FROM pg_stat_activity w \
         CROSS JOIN LATERAL unnest(pg_blocking_pids(w.pid)) AS b(pid) \
         JOIN pg_stat_activity a ON a.pid = w.pid \
         LEFT JOIN LATERAL (SELECT mode, locktype, relation FROM pg_locks \
             WHERE pid = w.pid AND NOT granted LIMIT 1) l ON true \
         WHERE cardinality(pg_blocking_pids(w.pid)) > 0",
    )
    .await?;
    let wait_edges: Vec<LockWaitEdge> = edges
        .iter()
        .map(|row| LockWaitEdge {
            waiting_thread_id: num(row, 0) as u64,
            blocking_thread_id: num(row, 1) as u64,
            waiting_trx_id: None,
            blocking_trx_id: None,
            lock_mode: super::introspector::optional_text(row, 2),
            lock_type: super::introspector::optional_text(row, 3),
            locked_table: super::introspector::optional_text(row, 4),
            locked_index: None,
            wait_duration_seconds: num(row, 5).max(0.0) as u64,
        })
        .collect();

    let (lock_tree, transactions, total_blocked_threads, root_blockers_count) =
        build_lock_graph(&transactions, &processes, &wait_edges);
    Ok(crate::db::locks::LocksAndTransactionsReport {
        engine_label: format!("PostgreSQL {version}"),
        detection_source: "pg_stat_activity + pg_locks".into(),
        current_connection_id: own_pid,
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
