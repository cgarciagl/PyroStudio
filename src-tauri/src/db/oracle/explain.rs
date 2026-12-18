//! `EXPLAIN PLAN FOR` + `DBMS_XPLAN.DISPLAY` and live execution telemetry
//! (`/*+ GATHER_PLAN_STATISTICS */` + `DBMS_XPLAN.DISPLAY_CURSOR`, always
//! rolled back) for the editor's plan tab.
//!
//! Both flows run on one pinned connection, which rolls back (forgetting the
//! plan and reverting any DML) before being released.

use std::collections::HashMap;
use std::time::Instant;

use serde_json::{json, Value};

use crate::db::backend::{DatabaseBackend, PinnedSession};
use crate::db::dialect::{Dialect, ORACLE_DIALECT};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::{
    AnalyzeExecutionResult, ExplainCostInfo, ExplainNode, ExplainRow, HealthSeverity,
    NodeTelemetry, PlanDiscrepancy, SlowQueryAnalysis,
};

/// Full scans of at least this many estimated rows are reported.
const FULL_SCAN_WARNING_ROWS: i64 = 1000;

/// A real sort of at least this many rows is flagged as a filesort, as on
/// PostgreSQL and SQL Server. `SORT AGGREGATE` only folds rows (COUNT, SUM
/// without GROUP BY) and never sorts.
fn is_large_sort(operation: &str, options: &str, cardinality: i64) -> bool {
    operation == "SORT" && options != "AGGREGATE" && cardinality >= FULL_SCAN_WARNING_ROWS
}

/// Statements `analyze_execution` accepts: queries and plain DML.
const ANALYZABLE_STATEMENTS: &[&str] = &["SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "MERGE"];

pub async fn analyze_query(
    backend: &dyn DatabaseBackend,
    database: Option<&str>,
    sql: &str,
    trimmed: &str,
) -> Result<SlowQueryAnalysis, PyroError> {
    let mut session = backend.open_pinned_session().await?;
    let result = explain_on(session.as_mut(), database, sql, trimmed).await;
    session.release().await;
    result
}

/// Runs the statement with `/*+ GATHER_PLAN_STATISTICS */` inside an
/// uncommitted transaction that is always rolled back, then reads actual rows,
/// starts and elapsed time from `V$SQL_PLAN_STATISTICS_ALL` and
/// `DBMS_XPLAN.DISPLAY_CURSOR`.
pub async fn analyze_execution(
    backend: &dyn DatabaseBackend,
    database: Option<&str>,
    sql: &str,
    trimmed: &str,
) -> Result<AnalyzeExecutionResult, PyroError> {
    let lead = validate_single_analyzable(trimmed)?;
    let mut session = backend.open_pinned_session().await?;
    let result = analyze_execution_on(session.as_mut(), database, sql, trimmed, &lead).await;
    let _ = session.query("ROLLBACK", database).await;
    session.release().await;
    result
}

fn validate_single_analyzable(trimmed: &str) -> Result<String, PyroError> {
    let tokens = crate::db::safe_mode::tokenize_sql_for_engine(trimmed, DbEngine::Oracle);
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
    match lead {
        Some(word) if ANALYZABLE_STATEMENTS.contains(&word.as_str()) => Ok(word),
        _ => Err(PyroError::InvalidOperation(
            "EXPLAIN ANALYZE solo admite SELECT, WITH, INSERT, UPDATE, DELETE o MERGE.".into(),
        )),
    }
}

/// Injects `/*+ GATHER_PLAN_STATISTICS */` right after the leading keyword
/// (`SELECT`, `INSERT`, `UPDATE`, `DELETE`, `MERGE`), skipping any leading
/// whitespace or SQL comments (`--` and `/* ... */`). Returns `None` for `WITH`
/// (which uses `ALTER SESSION SET statistics_level = ALL` instead).
fn inject_gather_plan_statistics(trimmed: &str, lead: &str) -> Option<String> {
    if lead == "WITH" {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                return None;
            }
            continue;
        }
        break;
    }
    let rest = trimmed.get(i..)?;
    if rest.len() < lead.len() || !rest[..lead.len()].eq_ignore_ascii_case(lead) {
        return None;
    }
    let after = i + lead.len();
    Some(format!(
        "{} /*+ GATHER_PLAN_STATISTICS */{}",
        &trimmed[..after],
        &trimmed[after..]
    ))
}

fn text(row: &[Value], index: usize) -> Option<String> {
    match row.get(index)? {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

fn number(row: &[Value], index: usize) -> i64 {
    match row.get(index) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn float_val(row: &[Value], index: usize) -> Option<f64> {
    match row.get(index)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse::<f64>().ok(),
        _ => None,
    }
}

struct PlanTableRow {
    id: i64,
    parent_id: Option<i64>,
    operation: String,
    options: String,
    object_name: String,
    cardinality: i64,
    cost: Option<i64>,
    predicates: Option<String>,
}

/// Builds a hierarchical `ExplainNode` tree from Oracle `PLAN_TABLE` rows using
/// their `(id, parent_id)` links.
fn build_oracle_visual_tree(rows: &[PlanTableRow]) -> Vec<ExplainNode> {
    let mut children_by_parent: HashMap<Option<i64>, Vec<usize>> = HashMap::new();
    for (idx, row) in rows.iter().enumerate() {
        children_by_parent
            .entry(row.parent_id)
            .or_default()
            .push(idx);
    }

    fn build_node(
        idx: usize,
        rows: &[PlanTableRow],
        children_by_parent: &HashMap<Option<i64>, Vec<usize>>,
    ) -> ExplainNode {
        let r = &rows[idx];
        let is_index = r.operation.starts_with("INDEX");
        let full_scan = r.operation == "TABLE ACCESS" && r.options == "FULL";
        let access_type = if full_scan {
            "ALL".to_string()
        } else if is_index {
            "ref".to_string()
        } else if !r.options.is_empty() {
            r.options.clone()
        } else {
            r.operation.clone()
        };
        let mut flags = Vec::new();
        if full_scan {
            flags.push("FULL TABLE SCAN".to_string());
        }
        if is_large_sort(&r.operation, &r.options, r.cardinality) {
            flags.push("Using filesort".to_string());
        }
        if is_index && r.options.contains("FAST FULL") {
            flags.push("Using index".to_string());
        }
        let child_nodes = children_by_parent
            .get(&Some(r.id))
            .map(|indices| {
                indices
                    .iter()
                    .map(|&child_idx| build_node(child_idx, rows, children_by_parent))
                    .collect()
            })
            .unwrap_or_default();

        ExplainNode {
            id: r.id.max(0) as usize,
            select_type: format!("{} {}", r.operation, r.options).trim().to_string(),
            table_name: if is_index {
                String::new()
            } else {
                r.object_name.clone()
            },
            access_type,
            possible_keys: Vec::new(),
            key: is_index.then(|| r.object_name.clone()),
            key_len: None,
            ref_columns: Vec::new(),
            estimated_rows: r.cardinality as f64,
            filtered_percent: None,
            actual_rows: None,
            actual_time_ms: None,
            cost_info: r.cost.map(|c| ExplainCostInfo {
                query_cost: Some(c.to_string()),
                eval_cost: None,
                prefix_cost: None,
                data_read_per_join: None,
            }),
            flags,
            attached_condition: r.predicates.clone(),
            children: child_nodes,
        }
    }

    children_by_parent
        .get(&None)
        .map(|roots| {
            roots
                .iter()
                .map(|&root_idx| build_node(root_idx, rows, &children_by_parent))
                .collect()
        })
        .unwrap_or_default()
}

async fn explain_on(
    session: &mut dyn PinnedSession,
    database: Option<&str>,
    sql: &str,
    trimmed: &str,
) -> Result<SlowQueryAnalysis, PyroError> {
    let statement_id = format!(
        "PYRO{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() % 1_000_000_000_000)
            .unwrap_or(0)
    );
    session
        .query(
            &format!("EXPLAIN PLAN SET STATEMENT_ID = '{statement_id}' FOR {trimmed}"),
            database,
        )
        .await?;
    let rows = session
        .query(
            &format!(
                "SELECT id, parent_id, depth, operation, options, object_name, cardinality, cost, \
                 access_predicates, filter_predicates FROM plan_table \
                 WHERE statement_id = '{statement_id}' ORDER BY id"
            ),
            database,
        )
        .await?
        .rows;
    let display = session
        .query(
            &format!(
                "SELECT plan_table_output FROM TABLE(DBMS_XPLAN.DISPLAY('PLAN_TABLE', '{statement_id}', 'TYPICAL'))"
            ),
            database,
        )
        .await
        .ok()
        .map(|res| {
            res.rows
                .iter()
                .filter_map(|row| text(row, 0))
                .collect::<Vec<_>>()
                .join("\n")
        });

    let can_analyze = session
        .query("SELECT 1 FROM v$sql_plan WHERE ROWNUM = 1", None)
        .await
        .is_ok();

    let mut execution_plan = Vec::new();
    let mut plan_rows = Vec::new();
    let mut bottlenecks = Vec::new();
    let mut potential_optimizations = Vec::new();
    let mut indexes_involved = Vec::new();

    for row in &rows {
        let id = number(row, 0);
        let parent_id = match row.get(1) {
            Some(Value::Null) | None => None,
            _ => Some(number(row, 1)),
        };
        let operation = text(row, 3).unwrap_or_default();
        let options = text(row, 4).unwrap_or_default();
        let object = text(row, 5).unwrap_or_default();
        let cardinality = number(row, 6);
        let cost = match row.get(7) {
            Some(Value::Null) | None => None,
            _ => Some(number(row, 7)),
        };
        let is_index = operation.starts_with("INDEX");
        let full_scan = operation == "TABLE ACCESS" && options == "FULL";
        if is_index && !object.is_empty() && !indexes_involved.contains(&object) {
            indexes_involved.push(object.clone());
        }
        let predicates_str = [text(row, 8), text(row, 9)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("; ");
        let predicates = (!predicates_str.is_empty()).then_some(predicates_str);
        if full_scan && cardinality >= FULL_SCAN_WARNING_ROWS {
            bottlenecks.push(format!(
                "TABLE ACCESS FULL en tabla '{object}' (~{cardinality} filas estimadas)"
            ));
            potential_optimizations.push(if predicates.is_some() {
                format!(
                    "Crear un índice en '{object}' sobre las columnas usadas en WHERE o JOIN para evitar el recorrido completo."
                )
            } else {
                crate::db::explain::unfiltered_scan_note(&object)
            });
        }

        plan_rows.push(PlanTableRow {
            id,
            parent_id,
            operation: operation.clone(),
            options: options.clone(),
            object_name: object.clone(),
            cardinality,
            cost,
            predicates: predicates.clone(),
        });

        execution_plan.push(ExplainRow {
            id: json!(id),
            select_type: format!("{operation} {options}").trim().to_string(),
            table: if is_index {
                String::new()
            } else {
                object.clone()
            },
            partitions: None,
            r#type: if full_scan {
                "ALL".to_string()
            } else if is_index {
                "ref".to_string()
            } else {
                options.clone()
            },
            possible_keys: None,
            key: is_index.then(|| object.clone()),
            key_len: None,
            r#ref: None,
            rows: cardinality,
            filtered: None,
            extra: if is_large_sort(&operation, &options, cardinality) {
                Some(match predicates {
                    Some(p) => format!("Using filesort; {p}"),
                    None => "Using filesort".to_string(),
                })
            } else {
                predicates
            },
        });
    }
    if potential_optimizations.is_empty() {
        potential_optimizations.push(
            "La consulta está optimizada y utiliza los índices disponibles eficazmente."
                .to_string(),
        );
    }
    let join_strategy = rows
        .iter()
        .filter_map(|row| text(row, 3))
        .find(|op| matches!(op.as_str(), "HASH JOIN" | "MERGE JOIN" | "NESTED LOOPS"));
    let visual_nodes = build_oracle_visual_tree(&plan_rows);
    Ok(SlowQueryAnalysis {
        sql: sql.to_string(),
        estimated_total_rows: rows.first().map(|row| number(row, 6)).unwrap_or(0) as f64,
        execution_plan,
        json_plan: None,
        visual_nodes,
        bottlenecks,
        indexes_involved,
        actual_rows: None,
        actual_time_ms: None,
        join_strategy,
        potential_optimizations,
        is_analyze_supported: can_analyze,
        tree_plan: display,
    })
}

/// Actual row statistics of one cursor from `V$SQL_PLAN_STATISTICS_ALL`.
async fn plan_statistics(
    session: &mut dyn PinnedSession,
    sql_id: &str,
    child_number: i64,
) -> Result<Vec<Vec<Value>>, PyroError> {
    let sql_id_lit = ORACLE_DIALECT.string_literal(sql_id);
    Ok(session
        .query(
            &format!(
                "SELECT id, parent_id, operation, options, object_name, \
                        cardinality, last_starts, last_output_rows, last_elapsed_time, cost \
                 FROM v$sql_plan_statistics_all \
                 WHERE sql_id = {sql_id_lit} AND child_number = {child_number} \
                 ORDER BY id"
            ),
            None,
        )
        .await
        .map_err(|err| {
            PyroError::Database(format!(
                "No se pudo leer V$SQL_PLAN_STATISTICS_ALL \
                 (requiere SELECT_CATALOG_ROLE o SELECT ON V$SQL_PLAN_STATISTICS_ALL): {err}"
            ))
        })?
        .rows)
}

/// SQL_ID of `sql` (computed by `DBMS_SQL_TRANSLATOR.SQL_ID`) and its most
/// recently used child cursor.
async fn cursor_for_text(session: &mut dyn PinnedSession, sql: &str) -> Option<(String, i64)> {
    let text_lit = ORACLE_DIALECT.string_literal(sql);
    let rows = session
        .query(
            &format!(
                "SELECT s.sql_id, s.child_number FROM v$sql s \
                 WHERE s.sql_id = DBMS_SQL_TRANSLATOR.SQL_ID({text_lit}) \
                 ORDER BY s.last_active_time DESC FETCH FIRST 1 ROWS ONLY"
            ),
            None,
        )
        .await
        .ok()?
        .rows;
    let row = rows.first()?;
    Some((text(row, 0)?, number(row, 1)))
}

async fn analyze_execution_on(
    session: &mut dyn PinnedSession,
    database: Option<&str>,
    sql: &str,
    trimmed: &str,
    lead: &str,
) -> Result<AnalyzeExecutionResult, PyroError> {
    let hinted = inject_gather_plan_statistics(trimmed, lead);
    let used_session_level = hinted.is_none();
    if used_session_level {
        let _ = session
            .query("ALTER SESSION SET statistics_level = ALL", database)
            .await;
    }

    let exec_sql = hinted.as_deref().unwrap_or(trimmed);
    let start = Instant::now();
    let exec_res = session.query(exec_sql, database).await;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    let exec_res = match exec_res {
        Ok(res) => res,
        Err(err) => {
            if used_session_level {
                let _ = session
                    .query("ALTER SESSION SET statistics_level = TYPICAL", database)
                    .await;
            }
            return Err(err);
        }
    };

    // Read the cursor ID of the statement we just ran on this session.
    let cursor_rows = session
        .query(
            "SELECT prev_sql_id, prev_child_number FROM v$session \
             WHERE sid = SYS_CONTEXT('USERENV', 'SID')",
            None,
        )
        .await
        .map_err(|err| {
            PyroError::Database(format!(
                "No se pudo leer V$SESSION para obtener el cursor ejecutado \
                 (requiere SELECT_CATALOG_ROLE o SELECT ON V$SESSION / V$SQL_PLAN): {err}"
            ))
        })?
        .rows;

    if used_session_level {
        let _ = session
            .query("ALTER SESSION SET statistics_level = TYPICAL", database)
            .await;
    }

    let (mut sql_id, mut child_number) = cursor_rows
        .first()
        .and_then(|row| Some((text(row, 0)?, number(row, 1))))
        .ok_or_else(|| {
            PyroError::Database(
                "Oracle no devolvió el cursor (prev_sql_id) de la sentencia.".into(),
            )
        })?;

    let mut stat_rows = plan_statistics(session, &sql_id, child_number).await?;
    if stat_rows.is_empty() {
        // PREV_SQL_ID can point to a recursive statement instead of ours.
        // Fall back to the SQL_ID computed from the text, newest child first.
        if let Some((id, child)) = cursor_for_text(session, exec_sql).await {
            stat_rows = plan_statistics(session, &id, child).await?;
            sql_id = id;
            child_number = child;
        }
    }
    let sql_id_lit = ORACLE_DIALECT.string_literal(&sql_id);

    let display_cursor = session
        .query(
            &format!(
                "SELECT plan_table_output FROM TABLE(\
                 DBMS_XPLAN.DISPLAY_CURSOR({sql_id_lit}, {child_number}, 'ALLSTATS LAST'))"
            ),
            None,
        )
        .await
        .ok()
        .map(|res| {
            res.rows
                .iter()
                .filter_map(|row| text(row, 0))
                .collect::<Vec<_>>()
                .join("\n")
        });

    let mut node_telemetry = Vec::new();
    let mut discrepancies = Vec::new();
    let mut json_nodes = Vec::new();

    for row in &stat_rows {
        let id = number(row, 0);
        let operation = text(row, 2).unwrap_or_default();
        let options = text(row, 3).unwrap_or_default();
        let object = text(row, 4).unwrap_or_default();
        let estimated = float_val(row, 5).unwrap_or(0.0);
        let starts = float_val(row, 6).map(|v| v.max(0.0) as u64);
        let actual = float_val(row, 7);
        let time_ms = float_val(row, 8).map(|us| us / 1000.0);
        let cost = float_val(row, 9);

        let access_type = format!("{operation} {options}").trim().to_string();
        let ratio = actual.map(|a| {
            if estimated > 0.0 {
                a / estimated
            } else if a > 0.0 {
                a
            } else {
                1.0
            }
        });

        let target = if object.is_empty() {
            access_type.clone()
        } else {
            object.clone()
        };

        if let (Some(a), Some(r)) = (actual, ratio) {
            let severity = if r >= 10.0 && a >= 100.0 {
                Some((
                    HealthSeverity::Critical,
                    "Filas reales (subestimación severa)",
                ))
            } else if r >= 3.0 && a >= 50.0 {
                Some((
                    HealthSeverity::Warning,
                    "Filas reales (subestimación moderada)",
                ))
            } else if r <= 0.1 && estimated >= 500.0 {
                Some((
                    HealthSeverity::Information,
                    "Filas reales (sobreestimación)",
                ))
            } else {
                None
            };
            if let Some((severity, metric)) = severity {
                let recommendation = if !object.is_empty() {
                    format!(
                        "Ejecuta DBMS_STATS.GATHER_TABLE_STATS sobre '{object}' para actualizar sus estadísticas."
                    )
                } else {
                    "Actualiza las estadísticas de las tablas involucradas con DBMS_STATS.GATHER_TABLE_STATS.".into()
                };
                discrepancies.push(PlanDiscrepancy {
                    target: target.clone(),
                    metric: metric.into(),
                    estimated,
                    actual: a,
                    ratio: r,
                    severity,
                    description: format!(
                        "{access_type}: el optimizador estimó {estimated} filas y obtuvo {a}."
                    ),
                    recommendation,
                });
            }
        }

        json_nodes.push(json!({
            "id": id,
            "operation": access_type,
            "object": object,
            "estimated_rows": estimated,
            "actual_rows": actual,
            "starts": starts,
            "elapsed_ms": time_ms,
            "cost": cost,
        }));

        node_telemetry.push(NodeTelemetry {
            table_name: object,
            access_type,
            estimated_rows: estimated,
            actual_rows: actual,
            estimated_filtered: None,
            actual_filtered: None,
            loops: starts,
            read_time_ms: time_ms,
            discrepancy_ratio: ratio,
        });
    }

    let estimated_total_rows = node_telemetry
        .first()
        .map(|n| n.estimated_rows)
        .unwrap_or(0.0);
    let actual_total_rows = node_telemetry
        .first()
        .and_then(|n| n.actual_rows)
        .unwrap_or(exec_res.rows.len() as f64);
    let total_time = node_telemetry
        .first()
        .and_then(|n| n.read_time_ms)
        .filter(|&ms| ms > 0.0)
        .unwrap_or(elapsed_ms);

    Ok(AnalyzeExecutionResult {
        sql: sql.to_string(),
        total_execution_time_ms: total_time,
        estimated_total_rows,
        actual_total_rows,
        json_plan: json!({
            "sql_id": sql_id,
            "child_number": child_number,
            "xplan": display_cursor,
            "nodes": json_nodes,
        }),
        discrepancies,
        node_telemetry,
        rows_affected: exec_res.affected_rows,
        warnings: vec![
            "La sentencia se ejecutó dentro de una transacción que se revirtió: no quedaron cambios.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_large_real_sorts_are_filesorts() {
        assert!(is_large_sort("SORT", "ORDER BY", 10_000));
        assert!(is_large_sort("SORT", "UNIQUE", 25_000));
        assert!(!is_large_sort("SORT", "ORDER BY", 40));
        assert!(!is_large_sort("SORT", "AGGREGATE", 1_000_000));
        assert!(!is_large_sort("HASH", "GROUP BY", 10_000));
    }

    #[test]
    fn injects_gather_plan_statistics_hint() {
        assert_eq!(
            inject_gather_plan_statistics("SELECT * FROM dual", "SELECT").as_deref(),
            Some("SELECT /*+ GATHER_PLAN_STATISTICS */ * FROM dual")
        );
        assert_eq!(
            inject_gather_plan_statistics("DELETE FROM t WHERE id = 1", "DELETE").as_deref(),
            Some("DELETE /*+ GATHER_PLAN_STATISTICS */ FROM t WHERE id = 1")
        );
        assert!(inject_gather_plan_statistics(
            "WITH c AS (SELECT 1 FROM dual) SELECT * FROM c",
            "WITH"
        )
        .is_none());
        assert_eq!(
            inject_gather_plan_statistics("-- select users\nSELECT * FROM users", "SELECT")
                .as_deref(),
            Some("-- select users\nSELECT /*+ GATHER_PLAN_STATISTICS */ * FROM users")
        );
        assert_eq!(
            inject_gather_plan_statistics("/* select all */\n  select id from t", "SELECT")
                .as_deref(),
            Some("/* select all */\n  select /*+ GATHER_PLAN_STATISTICS */ id from t")
        );
    }

    #[test]
    fn builds_nested_tree_from_plan_table_parent_ids() {
        let rows = vec![
            PlanTableRow {
                id: 0,
                parent_id: None,
                operation: "SELECT STATEMENT".into(),
                options: String::new(),
                object_name: String::new(),
                cardinality: 10,
                cost: Some(5),
                predicates: None,
            },
            PlanTableRow {
                id: 1,
                parent_id: Some(0),
                operation: "HASH JOIN".into(),
                options: String::new(),
                object_name: String::new(),
                cardinality: 10,
                cost: Some(5),
                predicates: Some("A.ID = B.ID".into()),
            },
            PlanTableRow {
                id: 2,
                parent_id: Some(1),
                operation: "TABLE ACCESS".into(),
                options: "FULL".into(),
                object_name: "A".into(),
                cardinality: 100,
                cost: Some(2),
                predicates: None,
            },
            PlanTableRow {
                id: 3,
                parent_id: Some(1),
                operation: "INDEX".into(),
                options: "RANGE SCAN".into(),
                object_name: "IDX_B".into(),
                cardinality: 5,
                cost: Some(1),
                predicates: None,
            },
        ];
        let tree = build_oracle_visual_tree(&rows);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].children.len(), 1);
        assert_eq!(tree[0].children[0].select_type, "HASH JOIN");
        assert_eq!(tree[0].children[0].children.len(), 2);
        assert_eq!(tree[0].children[0].children[0].access_type, "ALL");
        assert_eq!(tree[0].children[0].children[0].table_name, "A");
        assert_eq!(
            tree[0].children[0].children[1].key.as_deref(),
            Some("IDX_B")
        );
    }
}
