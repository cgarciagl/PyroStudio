//! Turns SQL Server's estimated plan (`SET SHOWPLAN_XML ON`) into the
//! structured `SlowQueryAnalysis` the plan viewer shows as a table, a tree
//! and JSON.
//!
//! The XML nests `<RelOp>` operators the way they feed each other; an
//! operator that reads a table carries an `<Object Table=… Index=…>`, and the
//! optimizer's own index suggestions come in `<MissingIndexes>`.

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde_json::{json, Value};

use crate::db::models::{
    AnalyzeExecutionResult, ExplainNode, ExplainRow, HealthSeverity, NodeTelemetry,
    PlanDiscrepancy, SlowQueryAnalysis,
};

/// The table or index an operator reads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanObject {
    pub schema: Option<String>,
    pub table: String,
    pub index: Option<String>,
    pub alias: Option<String>,
}

/// One `<RelOp>` and the operators that feed it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RelOp {
    pub node_id: i64,
    pub physical_op: String,
    pub logical_op: String,
    pub estimated_rows: f64,
    /// Rows the operator reads to produce `estimated_rows` (SQL Server 2016+
    /// reports it for scans and seeks); `None` on older servers.
    pub estimated_rows_read: Option<f64>,
    pub estimated_cost: Option<f64>,
    pub object: Option<PlanObject>,
    /// The operator filters rows itself (a `<Predicate>` or `<SeekPredicates>`).
    pub has_predicate: bool,
    /// Executions the optimizer expected: `EstimateRows` is per execution.
    pub estimated_executions: f64,
    /// Actual plan (`SET STATISTICS XML`): rows and executions summed over
    /// the threads, elapsed time of the slowest one.
    pub actual_rows: Option<f64>,
    pub actual_executions: Option<f64>,
    pub actual_elapsed_ms: Option<f64>,
    pub children: Vec<RelOp>,
}

/// One statement of the batch and its plan.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanStatement {
    pub text: String,
    pub estimated_rows: Option<f64>,
    pub subtree_cost: Option<f64>,
    pub root: Option<RelOp>,
}

/// An index the optimizer reports it would have used.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MissingIndex {
    pub impact: Option<f64>,
    pub schema: Option<String>,
    pub table: String,
    pub equality: Vec<String>,
    pub inequality: Vec<String>,
    pub include: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedPlan {
    pub statements: Vec<PlanStatement>,
    pub missing_indexes: Vec<MissingIndex>,
}

/// `[dbo]` → `dbo`, `[a]]b]` → `a]b`.
fn unbracket(name: &str) -> String {
    let inner = name
        .strip_prefix('[')
        .and_then(|n| n.strip_suffix(']'))
        .unwrap_or(name);
    inner.replace("]]", "]")
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    let attribute = e.try_get_attribute(name).ok().flatten()?;
    attribute
        .normalized_value(XmlVersion::Implicit1_0)
        .ok()
        .map(|v| v.into_owned())
}

fn attr_f64(e: &BytesStart, name: &str) -> Option<f64> {
    attr(e, name).and_then(|v| v.parse().ok())
}

/// Reads the operator tree of every statement and the missing indexes.
/// Malformed XML ends the parse with what was read so far.
pub fn parse_showplan(xml: &str) -> ParsedPlan {
    let mut reader = Reader::from_str(xml);
    let mut plan = ParsedPlan::default();
    let mut ops: Vec<RelOp> = Vec::new();
    let mut missing: Option<MissingIndex> = None;
    let mut impact: Option<f64> = None;
    let mut usage = String::new();

    loop {
        let event = match reader.read_event() {
            Ok(Event::Eof) | Err(_) => break,
            Ok(event) => event,
        };
        let (e, is_empty) = match &event {
            Event::Start(e) => (Some(e), false),
            Event::Empty(e) => (Some(e), true),
            _ => (None, false),
        };
        if let Some(e) = e {
            match e.local_name().as_ref() {
                "StmtSimple" => plan.statements.push(PlanStatement {
                    text: attr(e, "StatementText").unwrap_or_default(),
                    estimated_rows: attr_f64(e, "StatementEstRows"),
                    subtree_cost: attr_f64(e, "StatementSubTreeCost"),
                    root: None,
                }),
                "RelOp" if !is_empty => ops.push(RelOp {
                    node_id: attr(e, "NodeId").and_then(|v| v.parse().ok()).unwrap_or(0),
                    physical_op: attr(e, "PhysicalOp").unwrap_or_default(),
                    logical_op: attr(e, "LogicalOp").unwrap_or_default(),
                    estimated_rows: attr_f64(e, "EstimateRows").unwrap_or(0.0),
                    estimated_rows_read: attr_f64(e, "EstimatedRowsRead")
                        .or_else(|| attr_f64(e, "TableCardinality")),
                    estimated_cost: attr_f64(e, "EstimatedTotalSubtreeCost"),
                    object: None,
                    has_predicate: false,
                    estimated_executions: 1.0
                        + attr_f64(e, "EstimateRebinds").unwrap_or(0.0)
                        + attr_f64(e, "EstimateRewinds").unwrap_or(0.0),
                    actual_rows: None,
                    actual_executions: None,
                    actual_elapsed_ms: None,
                    children: Vec::new(),
                }),
                "RunTimeCountersPerThread" => {
                    if let Some(op) = ops.last_mut() {
                        let add = |total: Option<f64>, value: Option<f64>| match value {
                            Some(v) => Some(total.unwrap_or(0.0) + v),
                            None => total,
                        };
                        op.actual_rows = add(op.actual_rows, attr_f64(e, "ActualRows"));
                        op.actual_executions =
                            add(op.actual_executions, attr_f64(e, "ActualExecutions"));
                        if let Some(ms) = attr_f64(e, "ActualElapsedms") {
                            op.actual_elapsed_ms =
                                Some(op.actual_elapsed_ms.unwrap_or(0.0).max(ms));
                        }
                    }
                }
                "Predicate" | "SeekPredicates" | "SeekPredicateNew" => {
                    if let Some(op) = ops.last_mut() {
                        op.has_predicate = true;
                    }
                }
                "Object" if missing.is_none() => {
                    if let (Some(op), Some(table)) = (ops.last_mut(), attr(e, "Table")) {
                        if op.object.is_none() {
                            op.object = Some(PlanObject {
                                schema: attr(e, "Schema").map(|s| unbracket(&s)),
                                table: unbracket(&table),
                                index: attr(e, "Index").map(|s| unbracket(&s)),
                                alias: attr(e, "Alias").map(|s| unbracket(&s)),
                            });
                        }
                    }
                }
                "MissingIndexGroup" => impact = attr_f64(e, "Impact"),
                "MissingIndex" if !is_empty => {
                    missing = Some(MissingIndex {
                        impact,
                        schema: attr(e, "Schema").map(|s| unbracket(&s)),
                        table: attr(e, "Table").map(|s| unbracket(&s)).unwrap_or_default(),
                        ..MissingIndex::default()
                    })
                }
                "ColumnGroup" => usage = attr(e, "Usage").unwrap_or_default(),
                "Column" => {
                    if let (Some(index), Some(name)) = (missing.as_mut(), attr(e, "Name")) {
                        let name = unbracket(&name);
                        match usage.as_str() {
                            "EQUALITY" => index.equality.push(name),
                            "INEQUALITY" => index.inequality.push(name),
                            _ => index.include.push(name),
                        }
                    }
                }
                _ => {}
            }
        }
        if let Event::End(e) = &event {
            match e.local_name().as_ref() {
                "RelOp" => {
                    let Some(op) = ops.pop() else { continue };
                    if let Some(parent) = ops.last_mut() {
                        parent.children.push(op);
                    } else if let Some(statement) = plan.statements.last_mut() {
                        statement.root.get_or_insert(op);
                    }
                }
                "MissingIndex" => plan.missing_indexes.extend(missing.take()),
                _ => {}
            }
        }
    }
    plan
}

/// The cost codes the viewer colours by: `ALL` reads the whole table or
/// clustered index, `INDEX` a whole nonclustered index, `REF` a seek and
/// `EQ_REF` a single-row lookup.
fn access_type(physical_op: &str) -> &'static str {
    match physical_op {
        "Table Scan" | "Clustered Index Scan" | "Columnstore Index Scan" => "ALL",
        "Index Scan" => "INDEX",
        "Key Lookup" | "RID Lookup" => "EQ_REF",
        _ => "REF",
    }
}

fn display_table(object: &PlanObject) -> String {
    match &object.alias {
        Some(alias) if !alias.eq_ignore_ascii_case(&object.table) => {
            format!("{} ({alias})", object.table)
        }
        _ => object.table.clone(),
    }
}

fn quote(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

/// The `CREATE INDEX` SQL Server's suggestion amounts to.
fn missing_index_sql(index: &MissingIndex) -> String {
    let keys: Vec<&String> = index.equality.iter().chain(&index.inequality).collect();
    let name = std::iter::once(format!("IX_{}", index.table))
        .chain(keys.iter().map(|k| k.to_string()))
        .collect::<Vec<_>>()
        .join("_");
    let table = match &index.schema {
        Some(schema) => format!("{}.{}", quote(schema), quote(&index.table)),
        None => quote(&index.table),
    };
    let columns = keys.iter().map(|k| quote(k)).collect::<Vec<_>>().join(", ");
    let mut sql = format!(
        "CREATE NONCLUSTERED INDEX {} ON {table} ({columns})",
        quote(&name)
    );
    if !index.include.is_empty() {
        let include = index.include.iter().map(|c| quote(c)).collect::<Vec<_>>();
        sql.push_str(&format!(" INCLUDE ({})", include.join(", ")));
    }
    sql
}

fn relop_json(op: &RelOp) -> Value {
    let mut node = json!({
        "node_id": op.node_id,
        "physical_op": op.physical_op,
        "logical_op": op.logical_op,
        "estimated_rows": op.estimated_rows,
        "estimated_cost": op.estimated_cost,
    });
    if let Some(actual) = op.actual_rows {
        node["actual_rows"] = json!(actual);
        node["actual_executions"] = json!(op.actual_executions);
        node["actual_elapsed_ms"] = json!(op.actual_elapsed_ms);
    }
    if let Some(object) = &op.object {
        node["object"] = json!({
            "schema": object.schema,
            "table": object.table,
            "index": object.index,
            "alias": object.alias,
        });
    }
    if !op.children.is_empty() {
        node["children"] = Value::Array(op.children.iter().map(relop_json).collect());
    }
    node
}

/// A table-reading operator with the operators above it, nearest first.
struct Access<'a> {
    statement: usize,
    op: &'a RelOp,
    object: &'a PlanObject,
    ancestors: Vec<&'a str>,
}

fn collect_accesses<'a>(
    op: &'a RelOp,
    statement: usize,
    ancestors: &mut Vec<&'a str>,
    out: &mut Vec<Access<'a>>,
    sorts: &mut Vec<f64>,
) {
    if let Some(object) = &op.object {
        out.push(Access {
            statement,
            op,
            object,
            ancestors: ancestors.iter().rev().copied().collect(),
        });
    }
    if op.physical_op == "Sort" {
        sorts.push(op.estimated_rows);
    }
    ancestors.push(&op.physical_op);
    for child in &op.children {
        collect_accesses(child, statement, ancestors, out, sorts);
    }
    ancestors.pop();
}

fn first_join(op: &RelOp) -> Option<String> {
    if op.logical_op.contains("Join") || op.logical_op.contains("Semi") {
        return Some(format!("{} ({})", op.physical_op, op.logical_op));
    }
    op.children.iter().find_map(first_join)
}

/// One telemetry entry per operator of an actual plan, depth first; an
/// estimate far from the actual rows becomes a discrepancy. Below a TOP,
/// operators stop early, so fewer rows than estimated is expected there.
fn collect_telemetry(
    op: &RelOp,
    under_top: bool,
    telemetry: &mut Vec<NodeTelemetry>,
    discrepancies: &mut Vec<PlanDiscrepancy>,
) {
    let estimated = op.estimated_rows * op.estimated_executions.max(1.0);
    let table = op.object.as_ref().map(display_table);
    let ratio = op.actual_rows.map(|actual| {
        if estimated > 0.0 {
            actual / estimated
        } else if actual > 0.0 {
            actual
        } else {
            1.0
        }
    });
    let target = table.clone().unwrap_or_else(|| op.physical_op.clone());
    if let (Some(actual), Some(ratio)) = (op.actual_rows, ratio) {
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
        } else if ratio <= 0.1 && estimated >= 500.0 && !under_top {
            Some((
                HealthSeverity::Information,
                "Filas reales (sobreestimación)",
            ))
        } else {
            None
        };
        if let Some((severity, metric)) = severity {
            discrepancies.push(PlanDiscrepancy {
                target: target.clone(),
                metric: metric.into(),
                estimated,
                actual,
                ratio,
                severity,
                description: format!(
                    "{}: el optimizador estimó {estimated} filas y obtuvo {actual}.",
                    op.physical_op
                ),
                recommendation: match &op.object {
                    Some(object) => format!(
                        "Ejecuta UPDATE STATISTICS sobre '{}' para actualizar sus estadísticas.",
                        object.table
                    ),
                    None => "Actualiza las estadísticas de las tablas involucradas con UPDATE STATISTICS.".into(),
                },
            });
        }
    }
    telemetry.push(NodeTelemetry {
        table_name: table.unwrap_or_default(),
        access_type: op.physical_op.clone(),
        estimated_rows: estimated,
        actual_rows: op.actual_rows,
        estimated_filtered: None,
        actual_filtered: None,
        loops: op.actual_executions.map(|n| n.round() as u64),
        read_time_ms: op.actual_elapsed_ms,
        discrepancy_ratio: ratio,
    });
    let under_top = under_top || op.physical_op == "Top" || op.logical_op.starts_with("Top");
    for child in &op.children {
        collect_telemetry(child, under_top, telemetry, discrepancies);
    }
}

/// Telemetry of an actual plan (`SET STATISTICS XML ON`): estimated and
/// actual rows per operator, executions and elapsed time.
pub fn analyze_result(
    sql: &str,
    xml: &str,
    elapsed_ms: f64,
    rows_affected: u64,
) -> AnalyzeExecutionResult {
    let plan = parse_showplan(xml);
    let mut node_telemetry = Vec::new();
    let mut discrepancies = Vec::new();
    for root in plan.statements.iter().filter_map(|s| s.root.as_ref()) {
        collect_telemetry(root, false, &mut node_telemetry, &mut discrepancies);
    }
    let root = plan.statements.iter().find_map(|s| s.root.as_ref());
    let mut warnings = vec![
        "La sentencia se ejecutó dentro de una transacción que se revirtió: no quedaron cambios."
            .to_string(),
    ];
    if xml.is_empty() {
        warnings.push("SQL Server no devolvió un plan real; verifica el permiso SHOWPLAN.".into());
    }
    AnalyzeExecutionResult {
        sql: sql.to_string(),
        total_execution_time_ms: root
            .and_then(|r| first_measured(r, |op| op.actual_elapsed_ms))
            .unwrap_or(elapsed_ms),
        estimated_total_rows: plan
            .statements
            .iter()
            .find_map(|s| s.estimated_rows)
            .or(root.map(|r| r.estimated_rows))
            .unwrap_or(0.0),
        actual_total_rows: root
            .and_then(|r| first_measured(r, |op| op.actual_rows))
            .unwrap_or(0.0),
        json_plan: json!({
            "engine": "sqlserver",
            "statements": plan.statements.iter().map(statement_json).collect::<Vec<_>>(),
            "plan_xml": xml,
        }),
        discrepancies,
        node_telemetry,
        rows_affected,
        warnings,
    }
}

/// The value of the topmost operator that measured it: a root such as
/// Compute Scalar often has no runtime counters, its single child does.
fn first_measured(op: &RelOp, value: impl Fn(&RelOp) -> Option<f64>) -> Option<f64> {
    let mut current = op;
    loop {
        if let Some(v) = value(current) {
            return Some(v);
        }
        match current.children.as_slice() {
            [only] => current = only,
            _ => return None,
        }
    }
}

fn statement_json(s: &PlanStatement) -> Value {
    json!({
        "statement": s.text,
        "estimated_rows": s.estimated_rows,
        "subtree_cost": s.subtree_cost,
        "plan": s.root.as_ref().map(relop_json),
    })
}

/// Rows above which a sort is worth an index that delivers them in order,
/// as for PostgreSQL.
const SORT_WARNING_ROWS: f64 = 1000.0;

const ESTIMATED_NOTE: &str = "Plan estimado (SHOWPLAN_XML); la consulta no se ejecutó";

/// Builds the analysis from the `<ShowPlanXML>` document.
pub fn analysis(sql: &str, xml: String) -> SlowQueryAnalysis {
    let plan = parse_showplan(&xml);

    let mut accesses = Vec::new();
    let mut sorts = Vec::new();
    for (index, statement) in plan.statements.iter().enumerate() {
        if let Some(root) = &statement.root {
            collect_accesses(root, index + 1, &mut Vec::new(), &mut accesses, &mut sorts);
        }
    }

    let execution_plan: Vec<ExplainRow> = accesses
        .iter()
        .map(|a| ExplainRow {
            id: json!(a.statement),
            select_type: a.op.logical_op.clone(),
            table: display_table(a.object),
            partitions: None,
            r#type: access_type(&a.op.physical_op).to_string(),
            possible_keys: None,
            key: a.object.index.clone(),
            key_len: None,
            r#ref: None,
            rows: a.op.estimated_rows.round() as i64,
            filtered: None,
            extra: Some(
                std::iter::once(a.op.physical_op.as_str())
                    .chain(a.ancestors.iter().copied())
                    .collect::<Vec<_>>()
                    .join(" · "),
            ),
        })
        .collect();

    let visual_nodes: Vec<ExplainNode> = if accesses.is_empty() {
        vec![native_plan_node()]
    } else {
        accesses
            .iter()
            .enumerate()
            .map(|(i, a)| ExplainNode {
                id: i + 1,
                select_type: a.op.logical_op.clone(),
                table_name: display_table(a.object),
                access_type: access_type(&a.op.physical_op).to_string(),
                possible_keys: Vec::new(),
                key: a.object.index.clone(),
                key_len: None,
                ref_columns: Vec::new(),
                estimated_rows: a.op.estimated_rows,
                filtered_percent: None,
                actual_rows: None,
                actual_time_ms: None,
                cost_info: None,
                flags: vec![a.op.physical_op.clone()],
                attached_condition: None,
                children: Vec::new(),
            })
            .collect()
    };

    let mut indexes_involved: Vec<String> = Vec::new();
    for name in accesses.iter().filter_map(|a| a.object.index.as_ref()) {
        if !indexes_involved.contains(name) {
            indexes_involved.push(name.clone());
        }
    }

    let mut bottlenecks = Vec::new();
    let mut potential_optimizations = vec![
        "El plan de SQL Server es estimado (SET SHOWPLAN_XML ON) y no ejecutó la consulta."
            .to_string(),
    ];
    for a in accesses
        .iter()
        .filter(|a| access_type(&a.op.physical_op) == "ALL")
    {
        // EstimateRows counts the rows the scan returns, after its
        // predicate; the scan reads the whole table.
        let read =
            a.op.estimated_rows_read
                .unwrap_or(a.op.estimated_rows)
                .max(a.op.estimated_rows);
        bottlenecks.push(format!(
            "Full Table Scan en tabla '{}' (~{} filas examinadas)",
            a.object.table,
            read.round() as i64
        ));
        let suggestion = if a.op.has_predicate {
            format!(
                "Crear un índice en '{}' sobre las columnas usadas en WHERE o JOIN para evitar escaneo completo de tabla (tipo 'ALL').",
                a.object.table
            )
        } else {
            crate::db::explain::unfiltered_scan_note(&a.object.table)
        };
        if !potential_optimizations.contains(&suggestion) {
            potential_optimizations.push(suggestion);
        }
    }
    for rows in sorts.iter().filter(|rows| **rows >= SORT_WARNING_ROWS) {
        bottlenecks.push(format!(
            "Ordenamiento explícito de ~{} filas",
            rows.round() as i64
        ));
    }
    for index in &plan.missing_indexes {
        potential_optimizations.push(format!(
            "SQL Server sugiere un índice en '{}' (impacto estimado {}%): {}",
            index.table,
            index.impact.map(|i| i.round() as i64).unwrap_or(0),
            missing_index_sql(index)
        ));
    }
    if plan.missing_indexes.is_empty() && xml.contains("<MissingIndexes>") {
        potential_optimizations.push(
            "SQL Server detectó índices faltantes (<MissingIndexes>) en el plan XML; revísalo para crear el índice sugerido.".into(),
        );
    }

    let estimated_total_rows = plan
        .statements
        .iter()
        .filter_map(|s| {
            s.estimated_rows
                .or(s.root.as_ref().map(|r| r.estimated_rows))
        })
        .sum();

    let json_plan = (!plan.statements.is_empty()).then(|| {
        json!({
            "engine": "sqlserver",
            "statements": plan.statements.iter().map(statement_json).collect::<Vec<_>>(),
            "missing_indexes": plan.missing_indexes.iter().map(|m| json!({
                "table": m.table,
                "schema": m.schema,
                "impact": m.impact,
                "equality": m.equality,
                "inequality": m.inequality,
                "include": m.include,
                "sql": missing_index_sql(m),
            })).collect::<Vec<_>>(),
        })
    });

    SlowQueryAnalysis {
        sql: sql.to_string(),
        execution_plan,
        json_plan,
        visual_nodes,
        bottlenecks,
        indexes_involved,
        estimated_total_rows,
        actual_rows: None,
        actual_time_ms: None,
        join_strategy: plan
            .statements
            .iter()
            .find_map(|s| s.root.as_ref().and_then(first_join)),
        potential_optimizations,
        is_analyze_supported: true,
        tree_plan: Some(xml),
    }
}

/// The single node shown when the XML has no operators to read.
fn native_plan_node() -> ExplainNode {
    ExplainNode {
        id: 1,
        select_type: "SQLSERVER".into(),
        table_name: "Plan nativo de SQL Server".into(),
        access_type: "SHOWPLAN_XML".into(),
        possible_keys: Vec::new(),
        key: None,
        key_len: None,
        ref_columns: Vec::new(),
        estimated_rows: 0.0,
        filtered_percent: None,
        actual_rows: None,
        actual_time_ms: None,
        cost_info: None,
        flags: vec![ESTIMATED_NOTE.into()],
        attached_condition: None,
        children: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trimmed SHOWPLAN_XML of a TOP + ORDER BY over a join, with a key
    /// lookup and a missing-index suggestion.
    const SHOWPLAN: &str = r#"<?xml version="1.0" encoding="utf-16"?>
<ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan" Version="1.564" Build="16.0.1000.6">
  <BatchSequence><Batch><Statements>
    <StmtSimple StatementText="SELECT TOP 10 c.name, o.total FROM customers c JOIN orders o ON o.cust_id = c.id WHERE o.status = 'open' &amp; 1=1 ORDER BY o.total DESC" StatementId="1" StatementEstRows="10" StatementSubTreeCost="0.0657">
      <QueryPlan CachedPlanSize="32">
        <MissingIndexes>
          <MissingIndexGroup Impact="84.31">
            <MissingIndex Database="[shop]" Schema="[dbo]" Table="[orders]">
              <ColumnGroup Usage="EQUALITY"><Column Name="[status]" ColumnId="3" /></ColumnGroup>
              <ColumnGroup Usage="INCLUDE"><Column Name="[cust_id]" ColumnId="2" /><Column Name="[total]" ColumnId="4" /></ColumnGroup>
            </MissingIndex>
          </MissingIndexGroup>
        </MissingIndexes>
        <RelOp NodeId="0" PhysicalOp="Sort" LogicalOp="TopN Sort" EstimateRows="10" EstimatedTotalSubtreeCost="0.0657">
          <TopSort Rows="10">
            <RelOp NodeId="1" PhysicalOp="Nested Loops" LogicalOp="Inner Join" EstimateRows="120" EstimatedTotalSubtreeCost="0.05">
              <NestedLoops Optimized="0">
                <RelOp NodeId="2" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan" EstimateRows="120" EstimatedRowsRead="5000" EstimatedTotalSubtreeCost="0.01" TableCardinality="5000">
                  <IndexScan Ordered="0"><Object Database="[shop]" Schema="[dbo]" Table="[orders]" Index="[PK_orders]" Alias="[o]" IndexKind="Clustered" /><Predicate><ScalarOperator ScalarString="[shop].[dbo].[orders].[status] as [o].[status]=N'open'" /></Predicate></IndexScan>
                </RelOp>
                <RelOp NodeId="3" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek" EstimateRows="1" EstimatedTotalSubtreeCost="0.003">
                  <IndexScan Ordered="1"><Object Database="[shop]" Schema="[dbo]" Table="[customers]" Index="[PK_customers]" Alias="[c]" IndexKind="Clustered" /></IndexScan>
                </RelOp>
              </NestedLoops>
            </RelOp>
          </TopSort>
        </RelOp>
      </QueryPlan>
    </StmtSimple>
  </Statements></Batch></BatchSequence>
</ShowPlanXML>"#;

    #[test]
    fn parses_operator_tree_and_missing_index() {
        let plan = parse_showplan(SHOWPLAN);
        assert_eq!(plan.statements.len(), 1);
        let statement = &plan.statements[0];
        assert!(
            statement.text.contains("'open' & 1=1"),
            "{}",
            statement.text
        );
        let root = statement.root.as_ref().expect("root");
        assert_eq!(root.physical_op, "Sort");
        let join = &root.children[0];
        assert_eq!(join.logical_op, "Inner Join");
        assert_eq!(join.children.len(), 2);
        let scan = join.children[0].object.as_ref().expect("object");
        assert_eq!(scan.table, "orders");
        assert_eq!(scan.index.as_deref(), Some("PK_orders"));
        assert_eq!(scan.alias.as_deref(), Some("o"));
        assert_eq!(
            plan.missing_indexes,
            vec![MissingIndex {
                impact: Some(84.31),
                schema: Some("dbo".into()),
                table: "orders".into(),
                equality: vec!["status".into()],
                inequality: Vec::new(),
                include: vec!["cust_id".into(), "total".into()],
            }]
        );
    }

    #[test]
    fn builds_rows_notes_and_json() {
        let a = analysis("q", SHOWPLAN.to_string());
        let rows: Vec<_> = a
            .execution_plan
            .iter()
            .map(|r| {
                (
                    r.table.as_str(),
                    r.r#type.as_str(),
                    r.key.as_deref(),
                    r.rows,
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("orders (o)", "ALL", Some("PK_orders"), 120),
                ("customers (c)", "REF", Some("PK_customers"), 1),
            ]
        );
        assert_eq!(
            a.execution_plan[0].extra.as_deref(),
            Some("Clustered Index Scan · Nested Loops · Sort")
        );
        assert_eq!(
            a.bottlenecks,
            // The scan returns 120 rows but reads all 5000; sorting the
            // ten rows TOP keeps is not worth a warning.
            vec!["Full Table Scan en tabla 'orders' (~5000 filas examinadas)"]
        );
        assert!(a.potential_optimizations.contains(
            &"SQL Server sugiere un índice en 'orders' (impacto estimado 84%): CREATE NONCLUSTERED INDEX [IX_orders_status] ON [dbo].[orders] ([status]) INCLUDE ([cust_id], [total])".to_string()
        ));
        assert_eq!(
            a.join_strategy.as_deref(),
            Some("Nested Loops (Inner Join)")
        );
        assert_eq!(a.estimated_total_rows, 10.0);
        assert_eq!(a.indexes_involved, vec!["PK_orders", "PK_customers"]);
        let json = a.json_plan.expect("json");
        assert_eq!(json["engine"], "sqlserver");
        let plan = &json["statements"][0]["plan"];
        assert_eq!(plan["physical_op"], "Sort");
        assert_eq!(
            plan["children"][0]["children"][1]["object"]["table"],
            "customers"
        );
    }

    #[test]
    fn actual_totals_come_from_the_first_measured_operator() {
        let xml = r#"<ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan"><BatchSequence><Batch><Statements>
<StmtSimple StatementText="q" StatementEstRows="4"><QueryPlan>
<RelOp NodeId="0" PhysicalOp="Compute Scalar" LogicalOp="Compute Scalar" EstimateRows="4">
  <ComputeScalar>
    <RelOp NodeId="1" PhysicalOp="Hash Match" LogicalOp="Aggregate" EstimateRows="4">
      <RunTimeInformation><RunTimeCountersPerThread Thread="0" ActualRows="3" ActualExecutions="1" ActualElapsedms="5" /></RunTimeInformation>
    </RelOp>
  </ComputeScalar>
</RelOp>
</QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let result = analyze_result("q", xml, 9.0, 0);
        assert_eq!(result.actual_total_rows, 3.0);
        assert_eq!(result.total_execution_time_ms, 5.0);
    }

    #[test]
    fn actual_plans_sum_threads_and_scale_estimates_by_executions() {
        let xml = r#"<ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan"><BatchSequence><Batch><Statements>
<StmtSimple StatementText="q" StatementEstRows="40"><QueryPlan>
<RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join" EstimateRows="40">
  <RunTimeInformation><RunTimeCountersPerThread Thread="0" ActualRows="4000" ActualExecutions="1" ActualElapsedms="12" /></RunTimeInformation>
  <NestedLoops>
    <RelOp NodeId="1" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan" EstimateRows="20">
      <RunTimeInformation>
        <RunTimeCountersPerThread Thread="1" ActualRows="10" ActualExecutions="1" ActualElapsedms="3" />
        <RunTimeCountersPerThread Thread="2" ActualRows="10" ActualExecutions="1" ActualElapsedms="5" />
      </RunTimeInformation>
      <IndexScan><Object Schema="[dbo]" Table="[a]" Index="[PK_a]" /></IndexScan>
    </RelOp>
    <RelOp NodeId="2" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek" EstimateRows="2" EstimateRebinds="19" EstimateRewinds="0">
      <RunTimeInformation><RunTimeCountersPerThread Thread="0" ActualRows="4000" ActualExecutions="20" ActualElapsedms="9" /></RunTimeInformation>
      <IndexScan><Object Schema="[dbo]" Table="[b]" Index="[PK_b]" /></IndexScan>
    </RelOp>
  </NestedLoops>
</RelOp></QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let r = analyze_result("q", xml, 99.0, 0);
        assert_eq!(r.total_execution_time_ms, 12.0);
        assert_eq!(r.estimated_total_rows, 40.0);
        assert_eq!(r.actual_total_rows, 4000.0);
        let nodes: Vec<_> = r
            .node_telemetry
            .iter()
            .map(|n| {
                (
                    n.table_name.as_str(),
                    n.estimated_rows,
                    n.actual_rows,
                    n.loops,
                    n.read_time_ms,
                )
            })
            .collect();
        assert_eq!(
            nodes,
            vec![
                ("", 40.0, Some(4000.0), Some(1), Some(12.0)),
                ("a", 20.0, Some(20.0), Some(2), Some(5.0)),
                // Two rows per execution, twenty executions.
                ("b", 40.0, Some(4000.0), Some(20), Some(9.0)),
            ]
        );
        let targets: Vec<_> = r.discrepancies.iter().map(|d| d.target.as_str()).collect();
        assert_eq!(targets, vec!["Nested Loops", "b"]);
    }

    #[test]
    fn suggests_an_index_only_for_filtered_scans() {
        let index = "Crear un índice en 'orders' sobre las columnas usadas en WHERE o JOIN para evitar escaneo completo de tabla (tipo 'ALL').".to_string();
        let filtered = analysis("q", SHOWPLAN.to_string());
        assert!(filtered.potential_optimizations.contains(&index));

        let start = SHOWPLAN.find("<Predicate>").unwrap();
        let end = SHOWPLAN.find("</Predicate>").unwrap() + "</Predicate>".len();
        let unfiltered = format!("{}{}", &SHOWPLAN[..start], &SHOWPLAN[end..]);
        let a = analysis("q", unfiltered);
        assert!(!a.potential_optimizations.contains(&index));
        assert!(a
            .potential_optimizations
            .contains(&crate::db::explain::unfiltered_scan_note("orders")));
    }

    #[test]
    fn unreadable_xml_keeps_native_node() {
        let a = analysis("q", "no es un plan".into());
        assert!(a.execution_plan.is_empty());
        assert!(a.json_plan.is_none());
        assert_eq!(a.visual_nodes[0].access_type, "SHOWPLAN_XML");
    }
}
