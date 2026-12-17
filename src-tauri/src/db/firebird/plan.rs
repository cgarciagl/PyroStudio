//! Turns Firebird's native plans into the structured `SlowQueryAnalysis` the
//! plan viewer shows as a table, a tree and JSON.
//!
//! Firebird has no tabular EXPLAIN: `statement_plan` returns the legacy
//! `PLAN (...)` line and, since 3.0, the "explained" plan, an indented tree:
//!
//! ```text
//! Select Expression
//!     -> Filter
//!         -> Table "EMPLOYEE" as "E" Access By ID
//!             -> Bitmap
//!                 -> Index "RDB$PRIMARY7" Unique Scan
//! ```
//!
//! The optimizer gives no row estimates, so those fields stay empty.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::db::models::{ExplainNode, ExplainRow, SlowQueryAnalysis};

/// One operation of the explained plan and the operations that feed it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanNode {
    pub operation: String,
    pub children: Vec<PlanNode>,
}

/// A table read by the plan, with how it is reached.
#[derive(Debug, Clone, PartialEq)]
struct TableAccess {
    expression: usize,
    expression_label: String,
    table: String,
    alias: Option<String>,
    /// `ALL` (full scan), `EQ_REF` (unique), `RANGE`, `INDEX` (navigation),
    /// `REF` (other index lookups) or `PROCEDURE` (a selectable procedure,
    /// planned on its own), the codes the viewer colours by cost.
    access_type: &'static str,
    access_text: String,
    indexes: Vec<String>,
    /// Operations above the table, outermost first (`Filter` left out).
    context: Vec<String>,
}

static TABLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^Table "((?:[^"]|"")+)"(?: as "((?:[^"]|"")+)")? (.+)$"#).expect("table regex")
});
static PROCEDURE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^Procedure "((?:[^"]|"")+)"(?: as "((?:[^"]|"")+)")? (.+)$"#)
        .expect("procedure regex")
});
static INDEX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^Index "((?:[^"]|"")+)" (.+)$"#).expect("index regex"));

fn unquote(name: &str) -> String {
    name.replace("\"\"", "\"")
}

/// Parses the explained plan into one tree per top-level expression
/// (`Select Expression`, `Sub-query`, `Cursor`…). Returns an empty list for
/// the legacy `PLAN (...)` form, which has no tree.
pub fn parse_explained(text: &str) -> Vec<PlanNode> {
    // (indent, path of child indexes from the root list) of open nodes.
    let mut roots: Vec<PlanNode> = Vec::new();
    let mut stack: Vec<(usize, Vec<usize>)> = Vec::new();
    for raw in text.lines() {
        if raw.trim().is_empty() {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        let content = raw.trim();
        let (is_child, operation) = match content.strip_prefix("->") {
            Some(rest) => (true, rest.trim().to_string()),
            None => (false, content.to_string()),
        };
        let node = PlanNode {
            operation,
            children: Vec::new(),
        };
        if !is_child {
            // A legacy `PLAN (...)` line has no tree under it.
            if !content.starts_with("PLAN") {
                roots.push(node);
                stack.clear();
                stack.push((indent, vec![roots.len() - 1]));
            }
            continue;
        }
        while stack.last().is_some_and(|(open, _)| *open >= indent) {
            stack.pop();
        }
        let Some((_, path)) = stack.last() else {
            continue;
        };
        let parent = node_at(&mut roots, path);
        parent.children.push(node);
        let mut child_path = path.clone();
        child_path.push(parent.children.len() - 1);
        stack.push((indent, child_path));
    }
    roots
}

fn node_at<'a>(roots: &'a mut [PlanNode], path: &[usize]) -> &'a mut PlanNode {
    let mut node = &mut roots[path[0]];
    for &index in &path[1..] {
        node = &mut node.children[index];
    }
    node
}

/// Indexes used to reach one table: those below it, without crossing into
/// another table's subtree.
fn collect_indexes(node: &PlanNode, out: &mut Vec<(String, String)>) {
    for child in &node.children {
        if TABLE_RE.is_match(&child.operation) || PROCEDURE_RE.is_match(&child.operation) {
            continue;
        }
        if let Some(cap) = INDEX_RE.captures(&child.operation) {
            out.push((unquote(&cap[1]), cap[2].to_string()));
        }
        collect_indexes(child, out);
    }
}

fn access_type(access_text: &str, indexes: &[(String, String)]) -> &'static str {
    if access_text.starts_with("Full Scan") {
        return "ALL";
    }
    let scans = || indexes.iter().map(|(_, scan)| scan.as_str());
    if scans().any(|s| s.starts_with("Unique Scan")) {
        "EQ_REF"
    } else if scans().any(|s| s.starts_with("Range Scan")) {
        "RANGE"
    } else if scans().any(|s| s.starts_with("Full Scan")) {
        "INDEX"
    } else {
        "REF"
    }
}

fn collect_tables(
    node: &PlanNode,
    expression: usize,
    expression_label: &str,
    context: &mut Vec<String>,
    out: &mut Vec<TableAccess>,
) {
    if let Some(cap) = TABLE_RE.captures(&node.operation) {
        let mut indexes = Vec::new();
        collect_indexes(node, &mut indexes);
        let access_text = cap[3].to_string();
        out.push(TableAccess {
            expression,
            expression_label: expression_label.to_string(),
            table: unquote(&cap[1]),
            alias: cap.get(2).map(|m| unquote(m.as_str())),
            access_type: access_type(&access_text, &indexes),
            access_text,
            indexes: indexes.into_iter().map(|(name, _)| name).collect(),
            context: context.clone(),
        });
    } else if let Some(cap) = PROCEDURE_RE.captures(&node.operation) {
        // The procedure body has its own plan; the caller only sees the scan.
        out.push(TableAccess {
            expression,
            expression_label: expression_label.to_string(),
            table: unquote(&cap[1]),
            alias: cap.get(2).map(|m| unquote(m.as_str())),
            access_type: "PROCEDURE",
            access_text: format!("Procedure {}", &cap[3]),
            indexes: Vec::new(),
            context: context.clone(),
        });
    }
    let pushed = node.operation != "Filter";
    if pushed {
        context.push(node.operation.clone());
    }
    for child in &node.children {
        collect_tables(child, expression, expression_label, context, out);
    }
    if pushed {
        context.pop();
    }
}

fn node_json(node: &PlanNode) -> Value {
    if node.children.is_empty() {
        json!({ "operation": node.operation })
    } else {
        json!({
            "operation": node.operation,
            "children": node.children.iter().map(node_json).collect::<Vec<_>>(),
        })
    }
}

fn first_join(node: &PlanNode) -> Option<String> {
    if node.operation.contains("Join") {
        return Some(node.operation.clone());
    }
    node.children.iter().find_map(first_join)
}

fn display_table(access: &TableAccess) -> String {
    match &access.alias {
        Some(alias) => format!("{} ({alias})", access.table),
        None => access.table.clone(),
    }
}

/// Builds the analysis from the plans `statement_plan` returned.
pub fn analysis(sql: &str, brief: Option<String>, detailed: Option<String>) -> SlowQueryAnalysis {
    let brief = brief.unwrap_or_else(|| "El servidor no devolvió un plan breve.".into());
    let detailed = detailed.unwrap_or_else(|| brief.clone());
    let tree_plan = format!("PLAN (BRIEF)\n{brief}\n\nPLAN (DETAILED)\n{detailed}");
    let expressions = parse_explained(&detailed);

    let mut tables = Vec::new();
    for (index, expression) in expressions.iter().enumerate() {
        let mut context = Vec::new();
        for child in &expression.children {
            collect_tables(
                child,
                index + 1,
                &expression.operation,
                &mut context,
                &mut tables,
            );
        }
    }

    let execution_plan: Vec<ExplainRow> = tables
        .iter()
        .map(|t| ExplainRow {
            id: json!(t.expression),
            select_type: t.expression_label.clone(),
            table: display_table(t),
            partitions: None,
            r#type: t.access_type.to_string(),
            possible_keys: None,
            key: (!t.indexes.is_empty()).then(|| t.indexes.join(", ")),
            key_len: None,
            r#ref: None,
            rows: 0,
            filtered: None,
            extra: Some(
                std::iter::once(t.access_text.clone())
                    .chain(t.context.iter().rev().cloned())
                    .collect::<Vec<_>>()
                    .join(" · "),
            ),
        })
        .collect();

    let visual_nodes: Vec<ExplainNode> = if tables.is_empty() {
        vec![native_plan_node(&brief)]
    } else {
        tables
            .iter()
            .enumerate()
            .map(|(i, t)| ExplainNode {
                id: i + 1,
                select_type: t.expression_label.clone(),
                table_name: display_table(t),
                access_type: t.access_type.to_string(),
                possible_keys: Vec::new(),
                key: (!t.indexes.is_empty()).then(|| t.indexes.join(", ")),
                key_len: None,
                ref_columns: Vec::new(),
                estimated_rows: 0.0,
                filtered_percent: None,
                actual_rows: None,
                actual_time_ms: None,
                cost_info: None,
                flags: vec![t.access_text.clone()],
                attached_condition: None,
                children: Vec::new(),
            })
            .collect()
    };

    let mut indexes_involved: Vec<String> = Vec::new();
    for name in tables.iter().flat_map(|t| t.indexes.iter()) {
        if !indexes_involved.contains(name) {
            indexes_involved.push(name.clone());
        }
    }

    let mut bottlenecks = Vec::new();
    let mut potential_optimizations = vec![
        "El plan de Firebird es estimado. Revisa el uso de índices y la estrategia de acceso; esta operación no ejecuta la consulta.".to_string(),
    ];
    // System tables (RDB$DATABASE, MON$…) cannot take user indexes, so a full
    // scan there is not something to fix.
    let is_system = |name: &str| ["RDB$", "MON$", "SEC$"].iter().any(|p| name.starts_with(p));
    for t in tables
        .iter()
        .filter(|t| t.access_type == "ALL" && !is_system(&t.table))
    {
        bottlenecks.push(format!(
            "Full Scan en tabla '{}' (lectura completa sin índice)",
            t.table
        ));
        let suggestion = format!(
            "Crear un índice en '{}' sobre las columnas usadas en WHERE o JOIN para evitar escaneo completo de tabla (tipo 'ALL').",
            t.table
        );
        if !potential_optimizations.contains(&suggestion) {
            potential_optimizations.push(suggestion);
        }
    }

    let json_plan = (!expressions.is_empty()).then(|| {
        json!({
            "engine": "firebird",
            "legacy_plan": brief,
            "expressions": expressions.iter().map(node_json).collect::<Vec<_>>(),
        })
    });

    SlowQueryAnalysis {
        sql: sql.to_string(),
        execution_plan,
        json_plan,
        visual_nodes,
        bottlenecks,
        indexes_involved,
        estimated_total_rows: 0.0,
        actual_rows: None,
        actual_time_ms: None,
        join_strategy: expressions.iter().find_map(first_join),
        potential_optimizations,
        is_analyze_supported: false,
        tree_plan: Some(tree_plan),
    }
}

/// The single node shown when the plan has no explained tree to parse.
fn native_plan_node(brief: &str) -> ExplainNode {
    ExplainNode {
        id: 1,
        select_type: "FIREBIRD".into(),
        table_name: "Plan nativo de Firebird".into(),
        access_type: "PLAN".into(),
        possible_keys: Vec::new(),
        key: None,
        key_len: None,
        ref_columns: Vec::new(),
        estimated_rows: 0.0,
        filtered_percent: None,
        actual_rows: None,
        actual_time_ms: None,
        cost_info: None,
        flags: vec!["Plan estimado; la consulta no se ejecutó".into()],
        attached_condition: Some(brief.to_string()),
        children: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Output of Firebird 5.0 `SET EXPLAIN ON` for a join with a grouped
    /// derived table, ORDER BY and FETCH FIRST.
    const DERIVED_JOIN: &str = r#"Select Expression
    -> First N Records
        -> Refetch
            -> Sort (record length: 60, key length: 12)
                -> Filter
                    -> Nested Loop Join (outer)
                        -> Filter
                            -> Table "EMPLOYEE" as "E" Access By ID
                                -> Bitmap
                                    -> Index "RDB$FOREIGN8" Range Scan (full match)
                        -> Filter
                            -> Aggregate
                                -> Sort (record length: 60, key length: 8)
                                    -> Nested Loop Join (inner)
                                        -> Table "SALES" as "T S" Full Scan
                                        -> Filter
                                            -> Table "CUSTOMER" as "T C" Access By ID
                                                -> Bitmap
                                                    -> Index "RDB$PRIMARY22" Unique Scan"#;

    #[test]
    fn parses_nested_tree() {
        let roots = parse_explained(DERIVED_JOIN);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].operation, "Select Expression");
        let first = &roots[0].children[0];
        assert_eq!(first.operation, "First N Records");
        let join = &first.children[0].children[0].children[0].children[0];
        assert_eq!(join.operation, "Nested Loop Join (outer)");
        assert_eq!(join.children.len(), 2);
    }

    #[test]
    fn builds_rows_per_table_with_access_and_indexes() {
        let a = analysis("q", Some("PLAN (...)".into()), Some(DERIVED_JOIN.into()));
        let rows: Vec<_> = a
            .execution_plan
            .iter()
            .map(|r| (r.table.as_str(), r.r#type.as_str(), r.key.as_deref()))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("EMPLOYEE (E)", "RANGE", Some("RDB$FOREIGN8")),
                ("SALES (T S)", "ALL", None),
                ("CUSTOMER (T C)", "EQ_REF", Some("RDB$PRIMARY22")),
            ]
        );
        assert_eq!(
            a.bottlenecks,
            vec!["Full Scan en tabla 'SALES' (lectura completa sin índice)"]
        );
        assert_eq!(a.indexes_involved, vec!["RDB$FOREIGN8", "RDB$PRIMARY22"]);
        assert_eq!(a.join_strategy.as_deref(), Some("Nested Loop Join (outer)"));
        assert_eq!(a.visual_nodes.len(), 3);
        let extra = a.execution_plan[1].extra.as_deref().unwrap();
        assert!(
            extra.starts_with("Full Scan · Nested Loop Join (inner)"),
            "{extra}"
        );
        assert!(!extra.contains("Filter"), "{extra}");
        let json = a.json_plan.expect("json plan");
        assert_eq!(json["engine"], "firebird");
        assert_eq!(json["expressions"][0]["operation"], "Select Expression");
    }

    #[test]
    fn several_expressions_and_quoted_names() {
        let text = "Sub-query\n    -> Table \"A\"\"B\" Full Scan\nSelect Expression\n    -> Table \"EMPLOYEE\" Access By ID\n        -> Index \"IDX_NAME\" Full Scan";
        let a = analysis("q", None, Some(text.into()));
        let rows: Vec<_> = a
            .execution_plan
            .iter()
            .map(|r| {
                (
                    r.id.as_i64(),
                    r.select_type.as_str(),
                    r.table.as_str(),
                    r.r#type.as_str(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                (Some(1), "Sub-query", "A\"B", "ALL"),
                (Some(2), "Select Expression", "EMPLOYEE", "INDEX"),
            ]
        );
    }

    #[test]
    fn procedure_scans_become_rows_and_hide_their_index_walk() {
        let text = r#"Select Expression
    -> Nested Loop Join (inner)
        -> Procedure "SP_CUSTOMER_ORDERS" as "P" Scan
        -> Filter
            -> Table "ORDERS" as "O" Access By ID
                -> Bitmap
                    -> Index "RDB$PRIMARY5" Unique Scan"#;
        let a = analysis("q", None, Some(text.into()));
        let rows: Vec<_> = a
            .execution_plan
            .iter()
            .map(|r| (r.table.as_str(), r.r#type.as_str(), r.key.as_deref()))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("SP_CUSTOMER_ORDERS (P)", "PROCEDURE", None),
                ("ORDERS (O)", "EQ_REF", Some("RDB$PRIMARY5")),
            ]
        );
        assert!(a.bottlenecks.is_empty(), "{:?}", a.bottlenecks);

        let alone = analysis(
            "q",
            None,
            Some("Select Expression\n    -> Procedure \"SP_X\" Scan".into()),
        );
        assert_eq!(alone.execution_plan.len(), 1);
        assert_eq!(alone.visual_nodes[0].access_type, "PROCEDURE");
    }

    #[test]
    fn system_table_full_scans_are_not_bottlenecks() {
        let text = r#"Select Expression
    -> Recursion
        -> Table "RDB$DATABASE" as "N RDB$DATABASE" Full Scan
        -> Filter (preliminary)
Select Expression
    -> Table "MON$ATTACHMENTS" Full Scan"#;
        let a = analysis("q", None, Some(text.into()));
        assert_eq!(a.execution_plan.len(), 2);
        assert!(a.bottlenecks.is_empty(), "{:?}", a.bottlenecks);
        assert_eq!(a.potential_optimizations.len(), 1);
    }

    #[test]
    fn legacy_plan_only_keeps_native_node() {
        let a = analysis("q", Some("PLAN (RDB$DATABASE NATURAL)".into()), None);
        assert!(a.execution_plan.is_empty());
        assert!(a.json_plan.is_none());
        assert_eq!(a.visual_nodes.len(), 1);
        assert_eq!(a.visual_nodes[0].access_type, "PLAN");
    }
}
