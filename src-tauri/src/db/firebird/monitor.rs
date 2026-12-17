//! Firebird monitoring through the `MON$` tables. A normal user sees only
//! its own attachments; SYSDBA, the database owner, `RDB$ADMIN` or
//! `MONITOR_ANY_ATTACHMENT` see them all. Firebird has no SQL view of its
//! lock table, so there are no wait chains: the inspector lists sessions
//! and transactions, oldest first.

use std::collections::HashMap;

use super::introspector::{fetch_rows, integer, optional_text, text};
use crate::db::backend::DatabaseBackend;
use crate::db::error::PyroError;
use crate::db::locks::{KillThreadMode, LocksAndTransactionsReport, ProcessRow, TrxRow};

/// `DELETE FROM MON$STATEMENTS` cancels the running statements of an
/// attachment; `DELETE FROM MON$ATTACHMENTS` disconnects it.
pub fn kill_sql(attachment_id: u64, mode: KillThreadMode) -> String {
    match mode {
        KillThreadMode::Query => format!(
            "DELETE FROM MON$STATEMENTS WHERE MON$ATTACHMENT_ID = {attachment_id} AND MON$STATE = 1"
        ),
        KillThreadMode::Connection => {
            format!("DELETE FROM MON$ATTACHMENTS WHERE MON$ATTACHMENT_ID = {attachment_id}")
        }
    }
}

fn isolation_name(mode: i64) -> &'static str {
    match mode {
        0 => "CONSISTENCY",
        1 => "SNAPSHOT",
        2 => "READ COMMITTED RECORD_VERSION",
        3 => "READ COMMITTED NO RECORD_VERSION",
        4 => "READ COMMITTED READ CONSISTENCY",
        _ => "UNKNOWN",
    }
}

/// Whether this session sees every attachment (admin) or only its own.
pub async fn sees_all_attachments(backend: &dyn DatabaseBackend) -> bool {
    fetch_rows(
        backend,
        "SELECT COUNT(*) FROM MON$ATTACHMENTS \
         WHERE MON$ATTACHMENT_ID <> CURRENT_CONNECTION AND MON$USER <> CURRENT_USER",
    )
    .await
    .ok()
    .and_then(|rows| rows.first().map(|row| integer(row, 0) > 0))
    .unwrap_or(false)
        || fetch_rows(
            backend,
            "SELECT 1 FROM RDB$DATABASE WHERE CURRENT_USER = 'SYSDBA' \
                OR RDB$ROLE_IN_USE('RDB$ADMIN') \
                OR CURRENT_USER = (SELECT TRIM(RDB$OWNER_NAME) FROM RDB$RELATIONS \
                                   WHERE RDB$RELATION_NAME = 'RDB$DATABASE')",
        )
        .await
        .map(|rows| !rows.is_empty())
        .unwrap_or(false)
}

/// Sessions (`MON$ATTACHMENTS` + their active statement) and transactions
/// (`MON$TRANSACTIONS` + `MON$RECORD_STATS`), without the own connection.
pub async fn locks_report(
    backend: &dyn DatabaseBackend,
) -> Result<LocksAndTransactionsReport, PyroError> {
    let header = fetch_rows(
        backend,
        "SELECT rdb$get_context('SYSTEM', 'ENGINE_VERSION'), CURRENT_CONNECTION, \
                d.MON$OLDEST_TRANSACTION, d.MON$OLDEST_ACTIVE, d.MON$NEXT_TRANSACTION \
         FROM MON$DATABASE d",
    )
    .await?;
    let header = header.first().cloned().unwrap_or_default();
    let version = text(&header, 0);
    let own = integer(&header, 1) as u64;

    let session_rows = fetch_rows(
        backend,
        "SELECT a.MON$ATTACHMENT_ID, TRIM(a.MON$USER), \
                COALESCE(TRIM(a.MON$REMOTE_ADDRESS), 'local'), TRIM(a.MON$REMOTE_PROCESS), \
                a.MON$STATE, DATEDIFF(SECOND FROM a.MON$TIMESTAMP TO CURRENT_TIMESTAMP), \
                (SELECT FIRST 1 CAST(s.MON$SQL_TEXT AS VARCHAR(8191)) FROM MON$STATEMENTS s \
                  WHERE s.MON$ATTACHMENT_ID = a.MON$ATTACHMENT_ID AND s.MON$STATE = 1), \
                (SELECT FIRST 1 DATEDIFF(SECOND FROM s.MON$TIMESTAMP TO CURRENT_TIMESTAMP) \
                   FROM MON$STATEMENTS s \
                  WHERE s.MON$ATTACHMENT_ID = a.MON$ATTACHMENT_ID AND s.MON$STATE = 1) \
         FROM MON$ATTACHMENTS a \
         WHERE COALESCE(a.MON$SYSTEM_FLAG, 0) = 0 AND a.MON$ATTACHMENT_ID <> CURRENT_CONNECTION",
    )
    .await?;
    let mut processes = HashMap::new();
    for row in &session_rows {
        let id = integer(row, 0) as u64;
        let active = integer(row, 4) == 1;
        let host = match optional_text(row, 3) {
            Some(process) => format!("{} ({process})", text(row, 2)),
            None => text(row, 2),
        };
        processes.insert(
            id,
            ProcessRow {
                thread_id: id,
                user: text(row, 1),
                host,
                db: None,
                command: if active { "ACTIVE" } else { "IDLE" }.into(),
                time_seconds: row
                    .get(7)
                    .and_then(crate::db::query::value_to_i64)
                    .unwrap_or_else(|| integer(row, 5))
                    .max(0) as u64,
                state: None,
                info: optional_text(row, 6).unwrap_or_default(),
            },
        );
    }

    let trx_rows = fetch_rows(
        backend,
        "SELECT t.MON$TRANSACTION_ID, t.MON$STATE, t.MON$ATTACHMENT_ID, \
                DATEDIFF(SECOND FROM t.MON$TIMESTAMP TO CURRENT_TIMESTAMP), \
                COALESCE(r.MON$RECORD_INSERTS, 0) + COALESCE(r.MON$RECORD_UPDATES, 0) \
                  + COALESCE(r.MON$RECORD_DELETES, 0), \
                COALESCE(r.MON$RECORD_LOCKS, 0), t.MON$ISOLATION_MODE, t.MON$READ_ONLY, \
                COALESCE(r.MON$RECORD_WAITS, 0), COALESCE(r.MON$RECORD_CONFLICTS, 0) \
         FROM MON$TRANSACTIONS t \
         LEFT JOIN MON$RECORD_STATS r ON r.MON$STAT_ID = t.MON$STAT_ID \
         WHERE t.MON$ATTACHMENT_ID <> CURRENT_CONNECTION \
         ORDER BY t.MON$TRANSACTION_ID",
    )
    .await
    .unwrap_or_default();
    let transactions: Vec<TrxRow> = trx_rows
        .iter()
        .map(|row| {
            let mut state = if integer(row, 1) == 1 {
                "ACTIVE".to_string()
            } else {
                "IDLE".to_string()
            };
            if integer(row, 7) == 1 {
                state.push_str(" (READ ONLY)");
            }
            let waits = integer(row, 8);
            let conflicts = integer(row, 9);
            if waits > 0 || conflicts > 0 {
                state.push_str(&format!(" · esperas {waits}, conflictos {conflicts}"));
            }
            let attachment = integer(row, 2) as u64;
            TrxRow {
                trx_id: text(row, 0),
                trx_state: state,
                thread_id: attachment,
                trx_query: processes
                    .get(&attachment)
                    .map(|p| p.info.clone())
                    .unwrap_or_default(),
                duration_seconds: integer(row, 3).max(0) as u64,
                rows_locked: integer(row, 5).max(0) as u64,
                rows_modified: integer(row, 4).max(0) as u64,
                lock_structs: 0,
                isolation_level: Some(isolation_name(integer(row, 6)).to_string()),
            }
        })
        .collect();

    let (lock_tree, transactions, total_blocked_threads, root_blockers_count) =
        crate::db::locks::build_lock_graph(&transactions, &processes, &[]);

    let mut warnings = vec![
        "Firebird no expone su tabla de bloqueos por SQL: se muestran sesiones y transacciones, sin cadenas de espera (las esperas y conflictos de cada transacción vienen de MON$RECORD_STATS)."
            .to_string(),
    ];
    let oldest = integer(&header, 2);
    let oldest_active = integer(&header, 3);
    let next = integer(&header, 4);
    if next - oldest > 10_000 {
        warnings.push(format!(
            "La brecha entre la transacción más antigua de interés (OIT {oldest}) y la siguiente ({next}) es de {} transacciones: una transacción larga detiene la recolección de versiones viejas.",
            next - oldest
        ));
    }
    if next - oldest_active > 10_000 {
        warnings.push(format!(
            "La transacción activa más antigua (OAT {oldest_active}) va {} transacciones atrás.",
            next - oldest_active
        ));
    }
    if !sees_all_attachments(backend).await {
        warnings.push(
            "Solo ves tus propias conexiones: hace falta SYSDBA, ser dueño de la base, el rol RDB$ADMIN o el privilegio MONITOR_ANY_ATTACHMENT."
                .into(),
        );
    }

    Ok(LocksAndTransactionsReport {
        engine_label: format!("Firebird {version}"),
        detection_source: "MON$ATTACHMENTS + MON$STATEMENTS + MON$TRANSACTIONS".into(),
        current_connection_id: Some(own),
        total_active_transactions: transactions.len(),
        total_blocked_threads,
        root_blockers_count,
        lock_tree,
        transactions,
        wait_edges: Vec::new(),
        sqlite_info: None,
        warnings,
    })
}

/// Table maintenance:
/// - `ANALYZE`: `SET STATISTICS INDEX` on every index of the table.
/// - `REINDEX`: rebuilds plain indexes with `ALTER INDEX … INACTIVE` and
///   `ACTIVE`; indexes behind a PK/UNIQUE/FK cannot be deactivated, so they
///   only get new statistics.
pub async fn table_operation(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
    operation: &str,
) -> Result<crate::db::models::TableOperationResult, PyroError> {
    use crate::db::dialect::{Dialect, FIREBIRD_DIALECT};
    let start = std::time::Instant::now();
    let op = operation.to_uppercase();
    let indexes = fetch_rows(
        backend,
        &format!(
            "SELECT TRIM(i.RDB$INDEX_NAME), \
                    CASE WHEN EXISTS (SELECT 1 FROM RDB$RELATION_CONSTRAINTS c \
                                      WHERE c.RDB$INDEX_NAME = i.RDB$INDEX_NAME) THEN 1 ELSE 0 END, \
                    COALESCE(i.RDB$INDEX_INACTIVE, 0) \
             FROM RDB$INDICES i \
             WHERE TRIM(i.RDB$RELATION_NAME) = {} AND COALESCE(i.RDB$SYSTEM_FLAG, 0) = 0 \
             ORDER BY 1",
            super::introspector::literal(table)
        ),
    )
    .await?;
    if !matches!(op.as_str(), "ANALYZE" | "REINDEX") {
        return Err(PyroError::InvalidOperation(format!(
            "Firebird no admite '{operation}' por SQL: el sweep y la validación necesitan gfix o la API de servicios."
        )));
    }
    let mut statistics = 0;
    let mut rebuilt = 0;
    for row in &indexes {
        let name = FIREBIRD_DIALECT.quote_identifier(&text(row, 0))?;
        let constraint = integer(row, 1) == 1;
        let inactive = integer(row, 2) == 1;
        if op == "REINDEX" && !constraint {
            backend
                .execute_query(&format!("ALTER INDEX {name} INACTIVE"), None)
                .await?;
            backend
                .execute_query(&format!("ALTER INDEX {name} ACTIVE"), None)
                .await?;
            rebuilt += 1;
        } else if !inactive {
            backend
                .execute_query(&format!("SET STATISTICS INDEX {name}"), None)
                .await?;
            statistics += 1;
        }
    }
    let msg_text = match op.as_str() {
        "REINDEX" => format!(
            "{rebuilt} índices reconstruidos; {statistics} índices de restricciones con estadísticas nuevas."
        ),
        _ => format!("Estadísticas recalculadas en {statistics} índices (SET STATISTICS INDEX)."),
    };
    Ok(crate::db::models::TableOperationResult {
        database: database.to_string(),
        table: table.to_string(),
        operation: op,
        msg_type: "status".into(),
        msg_text,
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

/// Statements prepared or running now (`MON$STATEMENTS`): Firebird keeps no
/// history without the trace API, so the "digest" is a snapshot with each
/// statement's reads, and running queries are the active ones.
pub async fn slow_queries(
    backend: &dyn DatabaseBackend,
) -> Result<crate::db::models::ServerSlowQueriesReport, PyroError> {
    use crate::db::models::{PerformanceDigestEntry, RunningProcessEntry};
    let rows = fetch_rows(
        backend,
        "SELECT s.MON$ATTACHMENT_ID, TRIM(a.MON$USER), \
                COALESCE(TRIM(a.MON$REMOTE_ADDRESS), 'local'), s.MON$STATE, \
                DATEDIFF(MILLISECOND FROM s.MON$TIMESTAMP TO CURRENT_TIMESTAMP), \
                CAST(s.MON$SQL_TEXT AS VARCHAR(8191)), \
                COALESCE(r.MON$RECORD_SEQ_READS, 0), COALESCE(r.MON$RECORD_IDX_READS, 0), \
                COALESCE(r.MON$RECORD_INSERTS, 0) + COALESCE(r.MON$RECORD_UPDATES, 0) \
                  + COALESCE(r.MON$RECORD_DELETES, 0), \
                CAST(s.MON$TIMESTAMP AS VARCHAR(30)) \
         FROM MON$STATEMENTS s \
         JOIN MON$ATTACHMENTS a ON a.MON$ATTACHMENT_ID = s.MON$ATTACHMENT_ID \
         LEFT JOIN MON$RECORD_STATS r ON r.MON$STAT_ID = s.MON$STAT_ID \
         WHERE s.MON$ATTACHMENT_ID <> CURRENT_CONNECTION AND s.MON$SQL_TEXT IS NOT NULL \
         ORDER BY s.MON$STATE DESC, 7 DESC, 5 DESC",
    )
    .await
    .unwrap_or_default();
    let mut digest = Vec::new();
    let mut running = Vec::new();
    for row in rows.iter().take(100) {
        let sql_text = text(row, 5);
        if sql_text.is_empty() {
            continue;
        }
        let active = integer(row, 3) == 1;
        let seconds = if active {
            integer(row, 4).max(0) as f64 / 1000.0
        } else {
            0.0
        };
        let seq_reads = integer(row, 6).max(0) as u64;
        let reads = seq_reads + integer(row, 7).max(0) as u64;
        digest.push(PerformanceDigestEntry {
            schema_name: None,
            digest_text: sql_text.clone(),
            exec_count: 1,
            sum_timer_wait_sec: seconds,
            avg_timer_wait_sec: seconds,
            max_timer_wait_sec: seconds,
            sum_rows_examined: reads,
            sum_rows_sent: integer(row, 8).max(0) as u64,
            sum_no_index_used: u64::from(seq_reads > 0),
            first_seen: optional_text(row, 9),
            last_seen: None,
        });
        if active {
            running.push(RunningProcessEntry {
                id: integer(row, 0) as u64,
                user: text(row, 1),
                host: text(row, 2),
                db: None,
                command: "ACTIVE".into(),
                time_seconds: seconds as u64,
                state: None,
                info: sql_text,
            });
        }
    }
    let long_query_time = 1.0;
    let total_server_slow_queries_count = digest
        .iter()
        .filter(|e| e.avg_timer_wait_sec >= long_query_time)
        .count() as u64;
    Ok(crate::db::models::ServerSlowQueriesReport {
        is_slow_log_enabled: false,
        log_output: "MON$STATEMENTS (solo sentencias actuales; sin historial)".into(),
        long_query_time,
        slow_log_file: None,
        log_queries_not_using_indexes: false,
        slow_log_entries: Vec::new(),
        performance_digest_entries: digest,
        running_queries: running,
        total_server_slow_queries_count,
    })
}

/// Database-wide figures from `MON$DATABASE`, `MON$IO_STATS`,
/// `MON$RECORD_STATS` and `MON$ATTACHMENTS`. Firebird has no server
/// uptime: "uptime" is the age of the oldest attachment.
struct DatabaseFigures {
    version: String,
    page_size: i64,
    pages: i64,
    page_buffers: i64,
    oldest_transaction: i64,
    oldest_active: i64,
    next_transaction: i64,
    sweep_interval: i64,
    forced_writes: bool,
    uptime: u64,
    connections: u64,
    running: u64,
    page_reads: u64,
    page_fetches: u64,
    rows_read: u64,
    rows_inserted: u64,
    rows_updated: u64,
    rows_deleted: u64,
    memory_used: u64,
    record_waits: u64,
}

impl DatabaseFigures {
    fn hit_ratio(&self) -> f64 {
        if self.page_fetches == 0 {
            100.0
        } else {
            let misses = self.page_reads.min(self.page_fetches) as f64;
            ((1.0 - misses / self.page_fetches as f64) * 10000.0).round() / 100.0
        }
    }
}

async fn database_figures(backend: &dyn DatabaseBackend) -> Result<DatabaseFigures, PyroError> {
    let rows = fetch_rows(
        backend,
        "SELECT rdb$get_context('SYSTEM', 'ENGINE_VERSION'), d.MON$PAGE_SIZE, d.MON$PAGES, \
                d.MON$PAGE_BUFFERS, d.MON$OLDEST_TRANSACTION, d.MON$OLDEST_ACTIVE, \
                d.MON$NEXT_TRANSACTION, d.MON$SWEEP_INTERVAL, d.MON$FORCED_WRITES, \
                (SELECT DATEDIFF(SECOND FROM MIN(a.MON$TIMESTAMP) TO CURRENT_TIMESTAMP) \
                   FROM MON$ATTACHMENTS a), \
                (SELECT COUNT(*) FROM MON$ATTACHMENTS a WHERE COALESCE(a.MON$SYSTEM_FLAG, 0) = 0), \
                (SELECT COUNT(*) FROM MON$ATTACHMENTS a \
                  WHERE COALESCE(a.MON$SYSTEM_FLAG, 0) = 0 AND a.MON$STATE = 1), \
                io.MON$PAGE_READS, io.MON$PAGE_FETCHES, \
                COALESCE(r.MON$RECORD_SEQ_READS, 0) + COALESCE(r.MON$RECORD_IDX_READS, 0), \
                r.MON$RECORD_INSERTS, r.MON$RECORD_UPDATES, r.MON$RECORD_DELETES, \
                m.MON$MEMORY_USED, r.MON$RECORD_WAITS \
         FROM MON$DATABASE d \
         LEFT JOIN MON$IO_STATS io ON io.MON$STAT_ID = d.MON$STAT_ID \
         LEFT JOIN MON$RECORD_STATS r ON r.MON$STAT_ID = d.MON$STAT_ID \
         LEFT JOIN MON$MEMORY_USAGE m ON m.MON$STAT_ID = d.MON$STAT_ID",
    )
    .await?;
    let row = rows.first().cloned().unwrap_or_default();
    let unsigned = |index: usize| integer(&row, index).max(0) as u64;
    Ok(DatabaseFigures {
        version: text(&row, 0),
        page_size: integer(&row, 1),
        pages: integer(&row, 2),
        page_buffers: integer(&row, 3),
        oldest_transaction: integer(&row, 4),
        oldest_active: integer(&row, 5),
        next_transaction: integer(&row, 6),
        sweep_interval: integer(&row, 7),
        forced_writes: integer(&row, 8) == 1,
        uptime: unsigned(9),
        connections: unsigned(10),
        running: unsigned(11),
        page_reads: unsigned(12),
        page_fetches: unsigned(13),
        rows_read: unsigned(14),
        rows_inserted: unsigned(15),
        rows_updated: unsigned(16),
        rows_deleted: unsigned(17),
        memory_used: unsigned(18),
        record_waits: unsigned(19),
    })
}

/// Object counts and database size. Firebird keeps no per-table row count
/// or size in the catalog, so the "largest tables" list stays empty.
pub async fn dashboard(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<crate::db::models::DatabaseDashboardInfo, PyroError> {
    use crate::db::models::{DatabaseDashboardInfo, ServerPerformanceSummary};
    let counts = fetch_rows(
        backend,
        "SELECT \
            (SELECT COUNT(*) FROM RDB$RELATIONS WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
               AND RDB$VIEW_BLR IS NULL), \
            (SELECT COUNT(*) FROM RDB$RELATIONS WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
               AND RDB$VIEW_BLR IS NOT NULL), \
            (SELECT COUNT(*) FROM RDB$PROCEDURES WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
               AND RDB$PACKAGE_NAME IS NULL) \
              + (SELECT COUNT(*) FROM RDB$FUNCTIONS WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 \
               AND RDB$PACKAGE_NAME IS NULL) \
              + (SELECT COUNT(*) FROM RDB$PACKAGES WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0), \
            (SELECT COUNT(*) FROM RDB$TRIGGERS WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0) \
         FROM RDB$DATABASE",
    )
    .await?;
    let count = |index: usize| {
        counts
            .first()
            .map(|row| integer(row, index).max(0) as usize)
            .unwrap_or(0)
    };
    let figures = database_figures(backend).await?;
    // The throughput card counts transactions (shown as TPS), like
    // PostgreSQL. MON$NEXT_TRANSACTION counts since the database was created,
    // not since the server started, so the average comes from the live
    // samples, not from uptime.
    let qps = 0.0;
    Ok(DatabaseDashboardInfo {
        database_name: database.to_string(),
        tables_count: count(0),
        views_count: count(1),
        routines_count: count(2),
        triggers_count: count(3),
        total_data_bytes: figures.pages * figures.page_size,
        total_index_bytes: 0,
        estimated_total_rows: 0,
        top_tables_by_size: Vec::new(),
        server_summary: Some(ServerPerformanceSummary {
            version: figures.version.clone(),
            uptime_seconds: figures.uptime,
            current_connections: figures.connections,
            max_connections: 0,
            threads_running: figures.running,
            threads_connected: figures.connections,
            innodb_buffer_pool_bytes: (figures.page_buffers * figures.page_size).max(0) as u64,
            innodb_buffer_pool_hit_rate: figures.hit_ratio(),
            queries_total: figures.next_transaction.max(0) as u64,
            slow_queries: 0,
            open_tables: count(0) as u64,
            qps,
        }),
    })
}

pub async fn live_metrics(
    backend: &dyn DatabaseBackend,
) -> Result<crate::db::models::LiveEngineMetrics, PyroError> {
    let figures = database_figures(backend).await?;
    Ok(crate::db::models::LiveEngineMetrics {
        timestamp_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        uptime_seconds: figures.uptime,
        queries_total: figures.next_transaction.max(0) as u64,
        threads_connected: figures.connections,
        threads_running: figures.running,
        max_connections: 0,
        buffer_pool_hit_ratio: figures.hit_ratio(),
        innodb_rows_read: figures.rows_read,
        innodb_rows_inserted: figures.rows_inserted,
        innodb_rows_updated: figures.rows_updated,
        innodb_rows_deleted: figures.rows_deleted,
        row_lock_current_waits: figures.record_waits,
        table_locks_waited: 0,
        slow_queries: 0,
        bytes_received: 0,
        bytes_sent: figures.memory_used,
    })
}

fn issue(
    id: &str,
    category: &str,
    severity: crate::db::models::HealthSeverity,
    title: &str,
    description: String,
    metric: Option<(&str, String, &str)>,
    suggestion: Option<&str>,
) -> crate::db::models::HealthIssue {
    crate::db::models::HealthIssue {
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

/// Transaction gaps (OIT/OAT), sweep, forced writes, page cache, tables
/// without a primary key and inactive indexes.
pub async fn health_report(
    backend: &dyn DatabaseBackend,
    database: &str,
) -> Result<crate::db::models::HealthReport, PyroError> {
    use crate::db::models::{HealthReport, HealthReportSummary, HealthSeverity};
    let figures = database_figures(backend).await?;
    let mut issues = Vec::new();

    let active_gap = figures.next_transaction - figures.oldest_active;
    if active_gap > 10_000 {
        issues.push(issue(
            "fb-oat-gap",
            "LocksContention",
            if active_gap > 100_000 {
                HealthSeverity::Critical
            } else {
                HealthSeverity::Warning
            },
            "Transacción activa muy antigua",
            format!(
                "La transacción activa más antigua (OAT {}) va {active_gap} transacciones atrás de la siguiente ({}). Mientras siga abierta, Firebird no puede limpiar versiones viejas de registros.",
                figures.oldest_active, figures.next_transaction
            ),
            Some(("next_minus_oat", active_gap.to_string(), "< 10000")),
            Some("Busque la transacción larga en el Inspector de Bloqueos y termínela o confírmela."),
        ));
    }
    let interesting_gap = figures.oldest_active - figures.oldest_transaction;
    if interesting_gap > 20_000 {
        issues.push(issue(
            "fb-oit-gap",
            "TablesStorage",
            HealthSeverity::Warning,
            "Brecha OIT/OAT grande: hace falta un sweep",
            format!(
                "Entre la transacción de interés más antigua (OIT {}) y la activa más antigua (OAT {}) hay {interesting_gap} transacciones.",
                figures.oldest_transaction, figures.oldest_active
            ),
            Some(("oat_minus_oit", interesting_gap.to_string(), "< 20000")),
            Some("Ejecute un sweep (gfix -sweep) en un momento de poca carga."),
        ));
    }
    if figures.sweep_interval == 0 {
        issues.push(issue(
            "fb-sweep-disabled",
            "General",
            HealthSeverity::Information,
            "Sweep automático desactivado",
            "El intervalo de sweep es 0: la limpieza de versiones viejas depende de un sweep manual o programado.".into(),
            Some(("sweep_interval", "0".into(), "> 0")),
            Some("Programe gfix -sweep o fije un intervalo con gfix -housekeeping."),
        ));
    }
    if !figures.forced_writes {
        issues.push(issue(
            "fb-forced-writes",
            "General",
            HealthSeverity::Warning,
            "Forced writes desactivado",
            "Las escrituras no se fuerzan a disco: un corte de energía puede corromper la base."
                .into(),
            Some(("forced_writes", "OFF".into(), "ON")),
            Some("Actívelo con gfix -write sync."),
        ));
    }
    let hit = figures.hit_ratio();
    if figures.page_fetches > 10_000 && hit < 90.0 {
        issues.push(issue(
            "fb-page-cache-hit",
            "MemoryBuffer",
            if hit < 80.0 {
                HealthSeverity::Critical
            } else {
                HealthSeverity::Warning
            },
            "Proporción baja de aciertos en la caché de páginas",
            format!(
                "Solo el {hit:.2}% de las lecturas de página se resolvieron desde la caché ({} páginas).",
                figures.page_buffers
            ),
            Some(("page_cache_hit_ratio", format!("{hit:.2}%"), ">= 90%")),
            Some("Aumente DefaultDbCachePages en firebird.conf o con gfix -buffers."),
        ));
    }

    let keyless = fetch_rows(
        backend,
        "SELECT FIRST 20 TRIM(r.RDB$RELATION_NAME) FROM RDB$RELATIONS r \
         WHERE COALESCE(r.RDB$SYSTEM_FLAG, 0) = 0 AND r.RDB$VIEW_BLR IS NULL \
           AND r.RDB$RELATION_TYPE IN (0, 4, 5) \
           AND NOT EXISTS (SELECT 1 FROM RDB$RELATION_CONSTRAINTS c \
                           WHERE c.RDB$RELATION_NAME = r.RDB$RELATION_NAME \
                             AND c.RDB$CONSTRAINT_TYPE = 'PRIMARY KEY') \
         ORDER BY 1",
    )
    .await
    .unwrap_or_default();
    if !keyless.is_empty() {
        let names: Vec<String> = keyless.iter().map(|r| text(r, 0)).collect();
        issues.push(issue(
            "fb-tables-without-pk",
            "TablesStorage",
            HealthSeverity::Warning,
            "Tablas sin clave primaria",
            format!("Sin clave primaria: {}.", names.join(", ")),
            Some(("tables_without_pk", names.len().to_string(), "0")),
            Some("Agregue una clave primaria (por ejemplo, una columna GENERATED BY DEFAULT AS IDENTITY)."),
        ));
    }
    let inactive = fetch_rows(
        backend,
        "SELECT FIRST 20 TRIM(RDB$INDEX_NAME) FROM RDB$INDICES \
         WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0 AND RDB$INDEX_INACTIVE = 1 ORDER BY 1",
    )
    .await
    .unwrap_or_default();
    if !inactive.is_empty() {
        let names: Vec<String> = inactive.iter().map(|r| text(r, 0)).collect();
        issues.push(issue(
            "fb-inactive-indexes",
            "TablesStorage",
            HealthSeverity::Warning,
            "Índices inactivos",
            format!("Índices desactivados: {}.", names.join(", ")),
            Some(("inactive_indexes", names.len().to_string(), "0")),
            Some("Actívelos con ALTER INDEX … ACTIVE (o «Rebuild indexes» en Mantenimiento)."),
        ));
    }

    let megabytes = figures.pages * figures.page_size / (1024 * 1024);
    issues.push(issue(
        "fb-database-size",
        "General",
        HealthSeverity::Information,
        "Tamaño de la base",
        format!(
            "{} páginas de {} bytes (≈ {megabytes} MB); conexiones abiertas: {}.",
            figures.pages, figures.page_size, figures.connections
        ),
        Some(("database_pages", figures.pages.to_string(), "")),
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
        server_version: format!("Firebird {}", figures.version),
        uptime_seconds: figures.uptime,
        overall_score,
        issues,
        summary: HealthReportSummary {
            critical_count,
            warning_count,
            info_count,
        },
    })
}
