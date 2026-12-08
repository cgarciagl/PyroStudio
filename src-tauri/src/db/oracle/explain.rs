//! `EXPLAIN PLAN FOR` + `DBMS_XPLAN.DISPLAY` for the editor's plan tab.
//!
//! The plan goes to `PLAN_TABLE` of the session, so every step runs on one
//! pinned connection, which rolls back (and forgets the plan) when released.

use serde_json::{json, Value};

use crate::db::backend::{DatabaseBackend, PinnedSession};
use crate::db::error::PyroError;
use crate::db::models::{ExplainRow, SlowQueryAnalysis};

/// Full scans of at least this many estimated rows are reported.
const FULL_SCAN_WARNING_ROWS: i64 = 1000;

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

    let mut execution_plan = Vec::new();
    let mut bottlenecks = Vec::new();
    let mut potential_optimizations = Vec::new();
    let mut indexes_involved = Vec::new();
    for row in &rows {
        let operation = text(row, 3).unwrap_or_default();
        let options = text(row, 4).unwrap_or_default();
        let object = text(row, 5).unwrap_or_default();
        let cardinality = number(row, 6);
        let is_index = operation.starts_with("INDEX");
        let full_scan = operation == "TABLE ACCESS" && options == "FULL";
        if is_index && !object.is_empty() && !indexes_involved.contains(&object) {
            indexes_involved.push(object.clone());
        }
        if full_scan && cardinality >= FULL_SCAN_WARNING_ROWS {
            bottlenecks.push(format!(
                "TABLE ACCESS FULL en tabla '{object}' (~{cardinality} filas estimadas)"
            ));
            potential_optimizations.push(format!(
                "Crear un índice en '{object}' sobre las columnas usadas en WHERE o JOIN para evitar el recorrido completo."
            ));
        }
        let predicates = [text(row, 8), text(row, 9)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("; ");
        execution_plan.push(ExplainRow {
            id: json!(number(row, 0)),
            select_type: format!("{operation} {options}").trim().to_string(),
            table: if is_index {
                String::new()
            } else {
                object.clone()
            },
            partitions: None,
            // MySQL's vocabulary, which the plan views understand.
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
            extra: (!predicates.is_empty()).then_some(predicates),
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
    let visual_nodes = crate::db::explain::build_visual_explain_tree(&execution_plan);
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
        is_analyze_supported: false,
        tree_plan: display,
    })
}
