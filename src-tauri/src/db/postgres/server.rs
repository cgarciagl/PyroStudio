//! PostgreSQL side of the server tools: running statements, statement
//! statistics, EXPLAIN plans and table maintenance.
//!
//! The screens keep the shapes they use for MariaDB; this module fills them
//! from `pg_stat_activity`, `pg_stat_statements` and `EXPLAIN (FORMAT JSON)`.

use std::time::Instant;

use serde_json::{json, Value};

use super::introspector::{fetch_rows, optional_text, text};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, POSTGRES_DIALECT};
use crate::db::error::PyroError;
use crate::db::models::{
    AnalyzeExecutionResult, ExplainRow, HealthSeverity, NodeTelemetry, PerformanceDigestEntry,
    PlanDiscrepancy, RunningProcessEntry, ServerSlowQueriesReport, SlowQueryAnalysis,
    TableOperationResult,
};
use crate::db::row_filter::target_database;

/// `VACUUM` cannot run inside a transaction block; each statement here runs
/// alone on a pooled connection, which keeps it outside one.
pub async fn table_operation(
    backend: &dyn DatabaseBackend,
    database: &str,
    table: &str,
    operation: &str,
) -> Result<TableOperationResult, PyroError> {
    let table_ref = POSTGRES_DIALECT.qualify_table(target_database(database), table)?;
    let operation = operation.to_uppercase();
    let sql = match operation.as_str() {
        "ANALYZE" => format!("ANALYZE {table_ref}"),
        "VACUUM" => format!("VACUUM (ANALYZE) {table_ref}"),
        // The heavy rewrite that frees disk space, as OPTIMIZE TABLE does.
        "OPTIMIZE" | "VACUUM_FULL" => format!("VACUUM (FULL, ANALYZE) {table_ref}"),
        "REINDEX" => format!("REINDEX TABLE {table_ref}"),
        _ => {
            return Err(PyroError::InvalidOperation(format!(
                "La operación '{operation}' no existe en PostgreSQL."
            )))
        }
    };
    let start = Instant::now();
    backend
        .execute_query(&sql, target_database(database))
        .await?;
    Ok(TableOperationResult {
        database: database.to_string(),
        table: table.to_string(),
        operation,
        msg_type: "status".into(),
        msg_text: "OK".into(),
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

/// `QUERY` cancels the running statement; `CONNECTION` ends the session.
pub async fn kill_process(
    backend: &dyn DatabaseBackend,
    pid: u64,
    kill_type: &str,
) -> Result<String, PyroError> {
    let function = match kill_type.to_uppercase().as_str() {
        "QUERY" => "pg_cancel_backend",
        "CONNECTION" | "PROCESS" => "pg_terminate_backend",
        _ => {
            return Err(PyroError::InvalidOperation(format!(
                "Tipo de terminación '{kill_type}' no válido (debe ser 'QUERY' o 'CONNECTION')."
            )))
        }
    };
    let sql = format!("SELECT {function}({pid})");
    let rows = fetch_rows(backend, &sql).await?;
    let signalled = rows
        .first()
        .and_then(|row| row.first())
        .is_some_and(|value| matches!(value, Value::Bool(true)) || text_is_true(value));
    if !signalled {
        return Err(PyroError::InvalidOperation(format!(
            "El proceso {pid} ya no existe o no tienes permiso para detenerlo."
        )));
    }
    Ok(format!(
        "Acción administrativa '{sql}' ejecutada con éxito sobre el proceso {pid}."
    ))
}

fn text_is_true(value: &Value) -> bool {
    matches!(value.as_str(), Some("t") | Some("true"))
}

fn number(row: &[Value], index: usize) -> f64 {
    match row.get(index) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// Statement statistics come from `pg_stat_statements` when the extension is
/// installed; the slow-statement log (`log_min_duration_statement`) goes to
/// the server log, which a client cannot read, so its entries stay empty.
pub async fn slow_queries(
    backend: &dyn DatabaseBackend,
) -> Result<ServerSlowQueriesReport, PyroError> {
    let threshold_ms = fetch_rows(
        backend,
        "SELECT setting FROM pg_settings WHERE name = 'log_min_duration_statement'",
    )
    .await?
    .first()
    .map(|row| number(row, 0))
    .unwrap_or(-1.0);
    let is_slow_log_enabled = threshold_ms >= 0.0;
    let long_query_time = if is_slow_log_enabled {
        threshold_ms / 1000.0
    } else {
        1.0
    };

    let has_statements = !fetch_rows(
        backend,
        "SELECT 1 FROM pg_extension WHERE extname = 'pg_stat_statements'",
    )
    .await?
    .is_empty();

    let mut performance_digest_entries = Vec::new();
    if has_statements {
        // Columns of PostgreSQL 13 and later.
        let rows = fetch_rows(
            backend,
            "SELECT r.rolname::text, s.query, s.calls, s.total_exec_time, s.mean_exec_time, \
                s.max_exec_time, s.rows \
             FROM pg_stat_statements s \
             LEFT JOIN pg_roles r ON r.oid = s.userid \
             WHERE s.dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
             ORDER BY s.total_exec_time DESC LIMIT 100",
        )
        .await
        .unwrap_or_default();
        for row in rows {
            let digest_text = text(&row, 1);
            if digest_text.trim().is_empty() {
                continue;
            }
            performance_digest_entries.push(PerformanceDigestEntry {
                schema_name: optional_text(&row, 0),
                digest_text,
                exec_count: number(&row, 2) as u64,
                sum_timer_wait_sec: number(&row, 3) / 1000.0,
                avg_timer_wait_sec: number(&row, 4) / 1000.0,
                max_timer_wait_sec: number(&row, 5) / 1000.0,
                sum_rows_examined: number(&row, 6) as u64,
                sum_rows_sent: number(&row, 6) as u64,
                sum_no_index_used: 0,
                first_seen: None,
                last_seen: None,
            });
        }
    }

    let total_server_slow_queries_count = if is_slow_log_enabled {
        performance_digest_entries
            .iter()
            .filter(|e| e.avg_timer_wait_sec >= long_query_time)
            .map(|e| e.exec_count)
            .sum()
    } else {
        0
    };

    let rows = fetch_rows(
        backend,
        "SELECT pid, coalesce(usename::text, ''), coalesce(host(client_addr), 'local'), \
            datname::text, coalesce(state, ''), \
            coalesce(extract(epoch FROM now() - query_start)::bigint, 0), \
            concat_ws(': ', wait_event_type, wait_event), query \
         FROM pg_stat_activity \
         WHERE pid <> pg_backend_pid() AND backend_type = 'client backend' \
            AND state IS DISTINCT FROM 'idle' AND coalesce(query, '') <> '' \
         ORDER BY query_start NULLS LAST LIMIT 50",
    )
    .await?;
    let running_queries = rows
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
        is_slow_log_enabled,
        log_output: if has_statements {
            "pg_stat_statements".into()
        } else {
            "LOG".into()
        },
        long_query_time,
        slow_log_file: None,
        log_queries_not_using_indexes: false,
        slow_log_entries: Vec::new(),
        performance_digest_entries,
        running_queries,
        total_server_slow_queries_count,
    })
}

/// One plan node flattened into the tabular row the plan viewer shows.
fn plan_row(node: &Value, index: usize) -> ExplainRow {
    let field = |name: &str| node.get(name).and_then(Value::as_str).map(str::to_string);
    let node_type = field("Node Type").unwrap_or_default();
    let access = match node_type.as_str() {
        "Seq Scan" => "ALL".to_string(),
        "Index Scan" | "Index Only Scan" | "Bitmap Index Scan" => "REF".to_string(),
        "Bitmap Heap Scan" => "RANGE".to_string(),
        other => other.to_uppercase(),
    };
    let plan_rows = node.get("Plan Rows").and_then(Value::as_f64).unwrap_or(0.0) as i64;
    let mut extra = Vec::new();
    if node_type == "Sort" {
        // The viewer warns about "Using filesort" and suggests an index for
        // ORDER BY: only worth it for sorts as big as the Seq Scan warning.
        if plan_rows >= SEQ_SCAN_WARNING_ROWS {
            extra.push("Using filesort".to_string());
        }
        if let Some(keys) = node.get("Sort Key").and_then(Value::as_array) {
            let keys: Vec<&str> = keys.iter().filter_map(Value::as_str).collect();
            extra.push(format!("Sort Key: {}", keys.join(", ")));
        }
    }
    if node_type == "Index Only Scan" {
        extra.push("Using index".to_string());
    }
    for name in ["Filter", "Hash Cond", "Join Filter", "Recheck Cond"] {
        if let Some(condition) = field(name) {
            extra.push(format!("{name}: {condition}"));
        }
    }
    ExplainRow {
        id: json!(index + 1),
        select_type: node_type,
        table: field("Relation Name")
            .or_else(|| field("CTE Name"))
            .or_else(|| field("Function Name"))
            .unwrap_or_default(),
        partitions: None,
        r#type: access,
        possible_keys: None,
        key: field("Index Name"),
        key_len: None,
        r#ref: field("Index Cond"),
        rows: plan_rows,
        filtered: None,
        extra: (!extra.is_empty()).then(|| extra.join("; ")),
    }
}

fn flatten_plan(node: &Value, rows: &mut Vec<ExplainRow>) {
    rows.push(plan_row(node, rows.len()));
    if let Some(children) = node.get("Plans").and_then(Value::as_array) {
        for child in children {
            flatten_plan(child, rows);
        }
    }
}

/// Planner estimate of the rows in `table`, resolved through the schema's search path.
async fn table_rows(backend: &dyn DatabaseBackend, database: Option<&str>, table: &str) -> i64 {
    let sql = format!(
        "SELECT reltuples::bigint FROM pg_class WHERE oid = to_regclass({})",
        POSTGRES_DIALECT.string_literal(&POSTGRES_DIALECT.quote_name(table))
    );
    match backend.execute_query(&sql, database).await {
        Ok(res) => res
            .rows
            .first()
            .map(|row| number(row, 0) as i64)
            .unwrap_or(0),
        Err(_) => 0,
    }
}

/// Rows above which a sequential scan is worth an index.
const SEQ_SCAN_WARNING_ROWS: i64 = 1000;

/// EXPLAIN without ANALYZE: the statement is planned, never run.
pub async fn analyze_query(
    backend: &dyn DatabaseBackend,
    database: Option<&str>,
    sql: &str,
    trimmed: &str,
) -> Result<SlowQueryAnalysis, PyroError> {
    let res = backend
        .execute_query(&format!("EXPLAIN (FORMAT JSON) {trimmed}"), database)
        .await?;
    let json_plan = res
        .rows
        .first()
        .and_then(|row| row.first())
        .and_then(|value| match value {
            Value::String(raw) => serde_json::from_str::<Value>(raw).ok(),
            other => Some(other.clone()),
        })
        .ok_or_else(|| PyroError::Database("PostgreSQL no devolvió un plan.".into()))?;
    let root = json_plan
        .get(0)
        .and_then(|entry| entry.get("Plan"))
        .ok_or_else(|| PyroError::Database("El plan de PostgreSQL no tiene nodos.".into()))?;

    let mut execution_plan = Vec::new();
    flatten_plan(root, &mut execution_plan);
    let visual_nodes = crate::db::explain::build_visual_explain_tree(&execution_plan);

    let mut bottlenecks = Vec::new();
    let mut potential_optimizations = Vec::new();
    let mut indexes_involved = Vec::new();
    for row in &execution_plan {
        if let Some(index) = &row.key {
            if !indexes_involved.contains(index) {
                indexes_involved.push(index.clone());
            }
        }
        // Plan Rows counts the rows a scan returns; the table size says
        // how many it reads.
        let scanned = if row.r#type == "ALL" && !row.table.is_empty() {
            table_rows(backend, database, &row.table)
                .await
                .max(row.rows)
        } else {
            row.rows
        };
        if row.r#type == "ALL" && scanned >= SEQ_SCAN_WARNING_ROWS {
            bottlenecks.push(format!(
                "Seq Scan en tabla '{}' (~{} filas leídas)",
                row.table, scanned
            ));
            let filtered = row.extra.as_deref().is_some_and(|e| e.contains("Filter:"));
            potential_optimizations.push(if filtered {
                format!(
                    "Crear un índice en '{}' sobre las columnas usadas en WHERE o JOIN para evitar el recorrido secuencial.",
                    row.table
                )
            } else {
                crate::db::explain::unfiltered_scan_note(&row.table)
            });
        }
        if row.select_type == "Sort" && row.rows >= SEQ_SCAN_WARNING_ROWS {
            bottlenecks.push(format!("Ordenamiento explícito de ~{} filas", row.rows));
            potential_optimizations.push(
                "Un índice con las columnas de ORDER BY puede entregar las filas ya ordenadas."
                    .into(),
            );
        }
    }
    if potential_optimizations.is_empty() {
        potential_optimizations.push(
            "La consulta está optimizada y utiliza los índices disponibles eficazmente."
                .to_string(),
        );
    }

    let join_strategy = execution_plan
        .iter()
        .map(|row| row.select_type.as_str())
        .find(|node| matches!(*node, "Hash Join" | "Merge Join" | "Nested Loop"))
        .map(str::to_string);

    let tree_plan = backend
        .execute_query(&format!("EXPLAIN {trimmed}"), database)
        .await
        .ok()
        .map(|res| {
            res.rows
                .iter()
                .filter_map(|row| row.first().and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        });

    Ok(SlowQueryAnalysis {
        sql: sql.to_string(),
        estimated_total_rows: root.get("Plan Rows").and_then(Value::as_f64).unwrap_or(0.0),
        execution_plan,
        json_plan: Some(json_plan),
        visual_nodes,
        bottlenecks,
        indexes_involved,
        actual_rows: None,
        actual_time_ms: None,
        join_strategy,
        potential_optimizations,
        // EXPLAIN ANALYZE runs inside a transaction that is rolled back.
        is_analyze_supported: true,
        tree_plan,
    })
}

/// Statements EXPLAIN ANALYZE accepts here: queries and plain DML.
const ANALYZABLE_STATEMENTS: &[&str] = &[
    "SELECT", "WITH", "TABLE", "VALUES", "INSERT", "UPDATE", "DELETE", "MERGE",
];

/// EXPLAIN ANALYZE runs the statement. It runs inside a transaction that is
/// always rolled back, so neither a query nor DML leaves changes behind.
pub async fn analyze_execution(
    backend: &dyn DatabaseBackend,
    database: Option<&str>,
    sql: &str,
    trimmed: &str,
) -> Result<AnalyzeExecutionResult, PyroError> {
    let tokens = crate::db::safe_mode::tokenize_sql_for_engine(
        trimmed,
        crate::db::engine::DbEngine::Postgres,
    );
    let statements = crate::db::safe_mode::split_statements(&tokens);
    let [statement] = statements.as_slice() else {
        return Err(PyroError::InvalidOperation(
            "EXPLAIN ANALYZE solo admite una sentencia a la vez.".into(),
        ));
    };
    let lead = statement.iter().find_map(|token| match token {
        crate::db::safe_mode::Token::Word(word) => Some(word.to_ascii_uppercase()),
        _ => None,
    });
    if !lead
        .as_deref()
        .is_some_and(|word| ANALYZABLE_STATEMENTS.contains(&word))
    {
        return Err(PyroError::InvalidOperation(
            "EXPLAIN ANALYZE solo admite SELECT, WITH, TABLE, VALUES, INSERT, UPDATE, DELETE o MERGE."
                .into(),
        ));
    }

    let script = vec![
        "BEGIN".to_string(),
        format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {trimmed}"),
        "ROLLBACK".to_string(),
    ];
    let start = Instant::now();
    // One session: a failure leaves the transaction aborted, and the
    // connection is closed instead of reused, which rolls it back too.
    let result = backend
        .execute_script(&script, database, None, true)
        .await?;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    if !result.success {
        return Err(PyroError::Database(
            result
                .error
                .unwrap_or_else(|| "EXPLAIN ANALYZE falló.".into()),
        ));
    }
    let json_plan = result
        .statements
        .get(1)
        .and_then(|statement| statement.rows.first())
        .and_then(|row| row.first())
        .and_then(|value| match value {
            Value::String(raw) => serde_json::from_str::<Value>(raw).ok(),
            other => Some(other.clone()),
        })
        .ok_or_else(|| PyroError::Database("PostgreSQL no devolvió un plan.".into()))?;
    let entry = json_plan
        .get(0)
        .ok_or_else(|| PyroError::Database("El plan de PostgreSQL está vacío.".into()))?;
    let root = entry
        .get("Plan")
        .ok_or_else(|| PyroError::Database("El plan de PostgreSQL no tiene nodos.".into()))?;

    let mut node_telemetry = Vec::new();
    let mut discrepancies = Vec::new();
    collect_telemetry(root, false, &mut node_telemetry, &mut discrepancies);

    let loops = root
        .get("Actual Loops")
        .and_then(Value::as_f64)
        .unwrap_or(1.0);
    Ok(AnalyzeExecutionResult {
        sql: sql.to_string(),
        total_execution_time_ms: entry
            .get("Execution Time")
            .and_then(Value::as_f64)
            .unwrap_or(elapsed_ms),
        estimated_total_rows: root.get("Plan Rows").and_then(Value::as_f64).unwrap_or(0.0),
        actual_total_rows: root.get("Actual Rows").and_then(Value::as_f64).unwrap_or(0.0)
            * loops,
        json_plan,
        discrepancies,
        node_telemetry,
        rows_affected: 0,
        warnings: vec!["La sentencia se ejecutó dentro de una transacción que se revirtió: no quedaron cambios.".into()],
    })
}

/// One telemetry entry per plan node, depth first; estimates far from the
/// actual rows become discrepancies. Below a Limit, nodes stop early, so
/// fewer rows than estimated is expected there.
fn collect_telemetry(
    node: &Value,
    under_limit: bool,
    telemetry: &mut Vec<NodeTelemetry>,
    discrepancies: &mut Vec<PlanDiscrepancy>,
) {
    let node_type = node
        .get("Node Type")
        .and_then(Value::as_str)
        .unwrap_or("—")
        .to_string();
    let relation = node
        .get("Relation Name")
        .and_then(Value::as_str)
        .map(|name| match node.get("Schema").and_then(Value::as_str) {
            Some(schema) => format!("{schema}.{name}"),
            None => name.to_string(),
        });
    // PostgreSQL reports rows and time per loop.
    let estimated = node.get("Plan Rows").and_then(Value::as_f64).unwrap_or(0.0);
    let actual = node.get("Actual Rows").and_then(Value::as_f64);
    let loops = node.get("Actual Loops").and_then(Value::as_u64);
    let time = node
        .get("Actual Total Time")
        .and_then(Value::as_f64)
        .map(|ms| ms * loops.unwrap_or(1).max(1) as f64);
    let ratio = actual.map(|actual| {
        if estimated > 0.0 {
            actual / estimated
        } else if actual > 0.0 {
            actual
        } else {
            1.0
        }
    });
    let target = relation.clone().unwrap_or_else(|| node_type.clone());
    if let (Some(actual), Some(ratio)) = (actual, ratio) {
        let severity = if ratio >= 10.0 && actual >= 100.0 {
            Some((
                HealthSeverity::Critical,
                "Filas reales (subestimación severa)",
            ))
        } else if ratio >= 3.0 && actual >= 50.0 {
            Some((
                HealthSeverity::Warning,
                "Filas reales (subestimación moderada)",
            ))
        } else if ratio <= 0.1 && estimated >= 500.0 && !under_limit {
            Some((
                HealthSeverity::Information,
                "Filas reales (sobreestimación)",
            ))
        } else {
            None
        };
        if let Some((severity, metric)) = severity {
            let recommendation = match &relation {
                Some(_) => {
                    format!("Ejecuta ANALYZE sobre '{target}' para actualizar sus estadísticas.")
                }
                None => "Actualiza las estadísticas de las tablas involucradas con ANALYZE.".into(),
            };
            discrepancies.push(PlanDiscrepancy {
                target: target.clone(),
                metric: metric.into(),
                estimated,
                actual,
                ratio,
                severity,
                description: format!(
                    "{node_type}: el planificador estimó {estimated} filas y obtuvo {actual}."
                ),
                recommendation,
            });
        }
    }
    telemetry.push(NodeTelemetry {
        table_name: relation.unwrap_or_default(),
        access_type: node_type,
        estimated_rows: estimated,
        actual_rows: actual,
        estimated_filtered: None,
        actual_filtered: None,
        loops,
        read_time_ms: time,
        discrepancy_ratio: ratio,
    });
    if let Some(children) = node.get("Plans").and_then(Value::as_array) {
        let under_limit =
            under_limit || node.get("Node Type").and_then(Value::as_str) == Some("Limit");
        for child in children {
            collect_telemetry(child, under_limit, telemetry, discrepancies);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_cut_short_by_a_limit_are_no_discrepancy() {
        let plan = json!({
            "Node Type": "Limit", "Plan Rows": 20.0, "Actual Rows": 20.0, "Actual Loops": 1,
            "Plans": [{
                "Node Type": "Sort", "Plan Rows": 2000.0, "Actual Rows": 20.0, "Actual Loops": 1,
                "Plans": [{
                    "Node Type": "Seq Scan", "Relation Name": "big", "Schema": "s",
                    "Plan Rows": 10.0, "Actual Rows": 5000.0, "Actual Loops": 1
                }]
            }]
        });
        let (mut telemetry, mut discrepancies) = (Vec::new(), Vec::new());
        collect_telemetry(&plan, false, &mut telemetry, &mut discrepancies);
        assert_eq!(telemetry.len(), 3);
        assert_eq!(telemetry[2].table_name, "s.big");
        // The Sort below the Limit is fine; the scan's underestimate is not.
        assert_eq!(discrepancies.len(), 1);
        assert_eq!(discrepancies[0].target, "s.big");
    }

    #[test]
    fn plan_nodes_become_rows_in_preorder() {
        let plan = json!({
            "Node Type": "Sort",
            "Plan Rows": 5000,
            "Sort Key": ["name"],
            "Plans": [{
                "Node Type": "Hash Join",
                "Plan Rows": 5000,
                "Hash Cond": "(o.customer_id = c.id)",
                "Plans": [
                    {"Node Type": "Seq Scan", "Relation Name": "orders", "Plan Rows": 5000},
                    {"Node Type": "Index Scan", "Relation Name": "customers",
                     "Index Name": "customers_pkey", "Index Cond": "(id = 1)", "Plan Rows": 1}
                ]
            }]
        });
        let mut rows = Vec::new();
        flatten_plan(&plan, &mut rows);
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[0].extra.as_deref(),
            Some("Using filesort; Sort Key: name")
        );
        assert_eq!(rows[1].select_type, "Hash Join");
        assert_eq!(rows[2].r#type, "ALL");
        assert_eq!(rows[2].table, "orders");
        assert_eq!(rows[3].r#type, "REF");
        assert_eq!(rows[3].key.as_deref(), Some("customers_pkey"));
        assert_eq!(rows[3].r#ref.as_deref(), Some("(id = 1)"));
    }

    #[test]
    fn small_sorts_are_not_flagged_as_filesort() {
        let plan = json!({"Node Type": "Sort", "Plan Rows": 4, "Sort Key": ["n DESC"]});
        assert_eq!(
            plan_row(&plan, 0).extra.as_deref(),
            Some("Sort Key: n DESC")
        );
    }
}
