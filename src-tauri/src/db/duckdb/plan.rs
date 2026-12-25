//! Query plans, estimated (`EXPLAIN`) and real (`EXPLAIN ANALYZE`).

use serde_json::Value;
use std::time::Instant;

use crate::db::backend::DatabaseBackend;
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::{
    AnalyzeExecutionResult, ExplainNode, ExplainRow, NodeTelemetry, SlowQueryAnalysis,
};
use crate::db::safe_mode::{split_statements, tokenize_sql_for_engine, Token};

/// Operators that only rename or repack columns, or belong to `EXPLAIN` itself.
const PASSING: [&str; 4] = ["PROJECTION", "RESULT_COLLECTOR", "EXPLAIN_ANALYZE", "QUERY"];
/// Joins that compare every row of one side with every row of the other.
const COMPARING_ALL: [&str; 3] = ["CROSS_PRODUCT", "NESTED_LOOP_JOIN", "BLOCKWISE_NL_JOIN"];
const ANALYZABLE: [&str; 9] = [
    "SELECT", "FROM", "WITH", "TABLE", "VALUES", "INSERT", "UPDATE", "DELETE", "MERGE",
];

struct Operator {
    name: String,
    table: Option<String>,
    scan: Option<String>,
    condition: Option<String>,
    details: Vec<String>,
    estimated: f64,
    actual: Option<f64>,
    seconds: Option<f64>,
    children: Vec<Operator>,
}

impl Operator {
    fn is_index_scan(&self) -> bool {
        self.scan
            .as_deref()
            .is_some_and(|scan| scan.contains("Index"))
    }

    fn walk<'a>(&'a self, found: &mut Vec<&'a Operator>) {
        found.push(self);
        self.children.iter().for_each(|child| child.walk(found));
    }
}

/// `"x"` or `["x", "y"]`, which DuckDB uses for the same field.
fn texts(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(text)) if !text.is_empty() => vec![text.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Operators under `node`, without the ones that say nothing about the query.
fn operators(node: &Value) -> Vec<Operator> {
    let children: Vec<Operator> = node["children"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(operators)
        .collect();
    let name = node["name"].as_str().unwrap_or_default().trim().to_string();
    if name.is_empty() || PASSING.contains(&name.as_str()) {
        return children;
    }
    let extra = &node["extra_info"];
    // `file.schema.table`: the file is always the open one.
    let table = extra["Table"]
        .as_str()
        .map(|path| path.split_once('.').map_or(path, |(_, table)| table))
        .map(|path| path.strip_prefix("main.").unwrap_or(path).to_string());
    let condition: Vec<String> = ["Filters", "Conditions", "Expression"]
        .iter()
        .flat_map(|field| texts(extra.get(*field)))
        .collect();
    let details = ["Join Type", "Order By", "Top", "Aggregates", "Function"]
        .iter()
        .filter_map(|field| {
            let values = texts(extra.get(*field));
            (!values.is_empty()).then(|| format!("{field}: {}", values.join(", ")))
        })
        .collect();
    vec![Operator {
        table,
        scan: extra["Type"].as_str().map(str::to_string),
        condition: (!condition.is_empty()).then(|| condition.join(" AND ")),
        details,
        estimated: extra["Estimated Cardinality"]
            .as_str()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0.0),
        actual: node["intermediate_rows"].as_f64(),
        seconds: node["timing"].as_f64(),
        name,
        children,
    }]
}

fn roots(plan: &Value) -> Vec<Operator> {
    let list = plan.get("operator").unwrap_or(plan);
    list.as_array()
        .into_iter()
        .flatten()
        .flat_map(operators)
        .collect()
}

fn explain_node(operator: &Operator, next_id: &mut usize) -> ExplainNode {
    let id = *next_id;
    *next_id += 1;
    ExplainNode {
        id,
        select_type: operator.name.clone(),
        table_name: operator
            .table
            .clone()
            .unwrap_or_else(|| operator.name.clone()),
        access_type: operator
            .scan
            .clone()
            .unwrap_or_else(|| operator.name.clone()),
        possible_keys: Vec::new(),
        key: None,
        key_len: None,
        ref_columns: Vec::new(),
        estimated_rows: operator.estimated,
        filtered_percent: None,
        actual_rows: operator.actual,
        actual_time_ms: operator.seconds.map(|seconds| seconds * 1000.0),
        cost_info: None,
        flags: operator.details.clone(),
        attached_condition: operator.condition.clone(),
        children: operator
            .children
            .iter()
            .map(|child| explain_node(child, next_id))
            .collect(),
    }
}

/// Estimated plan. A full scan is not reported as a problem: DuckDB reads only the
/// columns it needs and skips the blocks that a filter rules out, so that is how it
/// answers nearly every query, and an index seldom changes it.
pub async fn analyze_query(
    backend: &dyn DatabaseBackend,
    database: Option<&str>,
    sql: &str,
    trimmed: &str,
) -> Result<SlowQueryAnalysis, PyroError> {
    let plan_text = |format: &str| format!("EXPLAIN {format}{trimmed}");
    let result = backend
        .execute_query(&plan_text("(FORMAT json) "), database)
        .await?;
    let json: Value = last_text(&result.rows)
        .and_then(|text| serde_json::from_str(&text).ok())
        .ok_or_else(no_plan)?;
    let tree = backend
        .execute_query(&plan_text(""), database)
        .await
        .ok()
        .and_then(|result| last_text(&result.rows));

    let roots = roots(&json);
    let mut all = Vec::new();
    roots.iter().for_each(|root| root.walk(&mut all));
    let mut next_id = 1;
    let visual_nodes = roots
        .iter()
        .map(|root| explain_node(root, &mut next_id))
        .collect();

    let execution_plan = all
        .iter()
        .filter_map(|operator| {
            Some(ExplainRow {
                id: Value::from(1),
                select_type: operator.name.clone(),
                table: operator.table.clone()?,
                partitions: None,
                r#type: operator.scan.clone().unwrap_or_default(),
                possible_keys: None,
                key: None,
                key_len: None,
                r#ref: None,
                rows: operator.estimated as i64,
                filtered: None,
                extra: operator.condition.clone(),
            })
        })
        .collect();
    let mut bottlenecks: Vec<String> = Vec::new();
    let mut potential_optimizations = Vec::new();
    for join in all
        .iter()
        .filter(|operator| COMPARING_ALL.contains(&operator.name.as_str()))
    {
        bottlenecks.push(crate::tr!(
            "db.duckdb.planEveryPair",
            name = join.name,
            rows = join.estimated as i64
        ));
    }
    if !bottlenecks.is_empty() {
        potential_optimizations.push(crate::tr!("db.duckdb.planJoinByEquality"));
    }
    let joins: Vec<&str> = all
        .iter()
        .map(|operator| operator.name.as_str())
        .filter(|name| name.contains("JOIN") || *name == "CROSS_PRODUCT")
        .collect();
    Ok(SlowQueryAnalysis {
        sql: sql.to_string(),
        execution_plan,
        json_plan: Some(json),
        visual_nodes,
        bottlenecks,
        indexes_involved: all
            .iter()
            .filter(|operator| operator.is_index_scan())
            .filter_map(|operator| operator.table.clone())
            .collect(),
        estimated_total_rows: roots.iter().map(|root| root.estimated).sum(),
        actual_rows: None,
        actual_time_ms: None,
        join_strategy: joins.first().map(|name| name.to_string()),
        potential_optimizations,
        is_analyze_supported: true,
        tree_plan: tree,
    })
}

/// `EXPLAIN ANALYZE` runs the statement, in a transaction that is always rolled back.
pub async fn analyze_execution(
    backend: &dyn DatabaseBackend,
    database: Option<&str>,
    sql: &str,
    trimmed: &str,
) -> Result<AnalyzeExecutionResult, PyroError> {
    let tokens = tokenize_sql_for_engine(trimmed, DbEngine::DuckDb);
    let statements = split_statements(&tokens);
    let [statement] = statements.as_slice() else {
        return Err(PyroError::InvalidOperation(crate::tr!("db.explain.__17")));
    };
    let lead = statement.iter().find_map(|token| match token {
        Token::Word(word) => Some(word.to_ascii_uppercase()),
        _ => None,
    });
    if !lead
        .as_deref()
        .is_some_and(|word| ANALYZABLE.contains(&word))
    {
        return Err(PyroError::InvalidOperation(crate::tr!(
            "db.duckdb.planStatements"
        )));
    }
    let script = [
        "BEGIN".to_string(),
        format!("EXPLAIN (ANALYZE, FORMAT json) {trimmed}"),
        "ROLLBACK".to_string(),
    ];
    let start = Instant::now();
    let result = backend
        .execute_script(&script, database, None, true)
        .await?;
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    if !result.success {
        return Err(result
            .error
            .map(PyroError::Database)
            .unwrap_or_else(no_plan));
    }
    let json: Value = result
        .statements
        .get(1)
        .and_then(|statement| last_text(&statement.rows))
        .and_then(|text| serde_json::from_str(&text).ok())
        .ok_or_else(no_plan)?;

    let roots = roots(&json);
    let mut all = Vec::new();
    roots.iter().for_each(|root| root.walk(&mut all));
    let node_telemetry = all
        .iter()
        .map(|operator| NodeTelemetry {
            table_name: operator
                .table
                .clone()
                .unwrap_or_else(|| operator.name.clone()),
            access_type: operator
                .scan
                .clone()
                .unwrap_or_else(|| operator.name.clone()),
            estimated_rows: operator.estimated,
            actual_rows: operator.actual,
            estimated_filtered: None,
            actual_filtered: None,
            loops: None,
            read_time_ms: operator.seconds.map(|seconds| seconds * 1000.0),
            discrepancy_ratio: operator
                .actual
                .filter(|_| operator.estimated > 0.0)
                .map(|actual| actual / operator.estimated),
        })
        .collect();
    Ok(AnalyzeExecutionResult {
        sql: sql.to_string(),
        total_execution_time_ms: json["query"]["total_time"]
            .as_f64()
            .map_or(elapsed, |seconds| seconds * 1000.0),
        estimated_total_rows: roots.iter().map(|root| root.estimated).sum(),
        actual_total_rows: roots.iter().filter_map(|root| root.actual).sum(),
        json_plan: json,
        // Its estimates are rough on purpose and there is nothing to tune in them.
        discrepancies: Vec::new(),
        node_telemetry,
        rows_affected: 0,
        warnings: vec![crate::tr!("db.duckdb.planRolledBack")],
    })
}

fn last_text(rows: &[Vec<Value>]) -> Option<String> {
    Some(rows.first()?.last()?.as_str()?.to_string())
}

fn no_plan() -> PyroError {
    PyroError::Database(crate::tr!("db.duckdb.planMissing"))
}
