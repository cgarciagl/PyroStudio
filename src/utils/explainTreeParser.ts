import type { ExplainNode, ExplainPlanTreeNode, ExplainRow } from "../types/database";
import i18n from "../i18n";

/**
 * Builds a hierarchical ExplainPlanTreeNode tree from either:
 * 1. MySQL / MariaDB EXPLAIN FORMAT=JSON payload
 * 2. Fallback: Tabular ExplainRow[] / ExplainNode[]
 */
export interface SqliteExplainRow {
  id: number;
  parent: number;
  detail: string;
  notused?: number;
}

export function buildExplainTree(params: {
  jsonPlan?: any;
  visualNodes?: ExplainNode[];
  executionPlan?: ExplainRow[];
  sqliteRows?: SqliteExplainRow[];
}): ExplainPlanTreeNode {
  const { jsonPlan, visualNodes, executionPlan, sqliteRows } = params;

  // 1. Try SQLite Plan if provided
  if (sqliteRows && sqliteRows.length > 0) {
    return buildTreeFromSqliteExplainRows(sqliteRows);
  }

  // PostgreSQL EXPLAIN (FORMAT JSON): [{ "Plan": { "Node Type": …, "Plans": […] } }]
  if (Array.isArray(jsonPlan) && jsonPlan[0]?.Plan) {
    return buildTreeFromPostgresPlan(jsonPlan[0].Plan, "pg-1");
  }

  // SQL Server: the operator tree read from SHOWPLAN_XML.
  if (jsonPlan?.engine === "sqlserver" && Array.isArray(jsonPlan.statements)) {
    const statements = jsonPlan.statements.filter((s: any) => s?.plan);
    if (statements.length === 1) return buildTreeFromSqlServerOp(statements[0].plan, "mssql-1");
    if (statements.length > 1) {
      return {
        id: "mssql-batch",
        name: "Query Execution Plan",
        operationType: "query_block",
        flags: [],
        children: statements.map((s: any, i: number) => buildTreeFromSqlServerOp(s.plan, `mssql-${i + 1}`)),
      };
    }
  }

  // Firebird: the explained plan as the server prints it (`SET EXPLAIN ON`).
  if (jsonPlan?.engine === "firebird" && Array.isArray(jsonPlan.expressions) && jsonPlan.expressions.length > 0) {
    const expressions = jsonPlan.expressions.map((e: any, i: number) => buildTreeFromFirebirdOp(e, `fb-${i + 1}`));
    if (expressions.length === 1) return expressions[0];
    return {
      id: "fb-root",
      name: "Query Execution Plan",
      operationType: "query_block",
      flags: [],
      children: expressions,
    };
  }

  // DuckDB: one node per operator, already nested by the backend.
  if (visualNodes && visualNodes.length > 0 && isDuckDbPlan(jsonPlan)) {
    if (visualNodes.length === 1) return buildTreeFromDuckDbNode(visualNodes[0]);
    return {
      id: "duckdb-root",
      name: "Query Execution Plan",
      operationType: "query_block",
      flags: [],
      children: visualNodes.map(buildTreeFromDuckDbNode),
    };
  }

  // 1. Try parsing from JSON Plan if valid. Firebird's and SQL Server's JSON
  // are not a MySQL query_block: their tree comes from visualNodes.
  if (
    jsonPlan &&
    typeof jsonPlan === "object" &&
    jsonPlan.engine !== "firebird" &&
    jsonPlan.engine !== "sqlserver"
  ) {
    const rootBlock = jsonPlan.query_block || jsonPlan;
    if (rootBlock && typeof rootBlock === "object") {
      const parsed = parseQueryBlock(rootBlock, "root-1");
      if (parsed) return parsed;
    }
  }

  // 2. Fallback: Parse from structured executionPlan / visualNodes
  if (visualNodes && visualNodes.length > 0) {
    return buildTreeFromVisualNodes(visualNodes);
  }

  if (executionPlan && executionPlan.length > 0) {
    return buildTreeFromExplainRows(executionPlan);
  }

  // 3. Fallback: Empty node
  return {
    id: "empty",
    name: i18n.t("queryEditor:editor.planEmpty"),
    operationType: "other",
    flags: [],
    children: [],
  };
}

/** DuckDB's JSON: `[{ name, children, extra_info }]`, or `{ operator: [...] }` once executed. */
export function isDuckDbPlan(jsonPlan: any): boolean {
  const operators = Array.isArray(jsonPlan) ? jsonPlan : jsonPlan?.operator;
  return Array.isArray(operators) && !!operators[0] && "extra_info" in operators[0];
}

/** Rows from which a sort is worth pointing out. */
const DUCKDB_LARGE_SORT = 100_000;

function duckDbOperation(node: ExplainNode): ExplainPlanTreeNode["operationType"] {
  const operator = node.select_type.toUpperCase();
  if (operator.includes("JOIN") || operator.includes("PRODUCT")) return "nested_loop";
  if (operator.includes("GROUP_BY") || operator.includes("AGGREGATE")) return "aggregate";
  if (operator.includes("ORDER_BY")) return node.estimated_rows >= DUCKDB_LARGE_SORT ? "ordering" : "other";
  if (operator.includes("FILTER")) return "filter";
  if (operator.includes("UNION")) return "union";
  return "other";
}

function buildTreeFromDuckDbNode(node: ExplainNode): ExplainPlanTreeNode {
  const isScan = node.access_type !== node.select_type;
  // Not "table_scan", which is shown as a problem: here it is the normal way to read.
  const byIndex = isScan && node.access_type.includes("Index");
  return {
    id: `duckdb-${node.id}`,
    name: node.select_type,
    operationType: isScan ? (byIndex ? "index_scan" : "table") : duckDbOperation(node),
    tableName: node.table_name !== node.select_type ? node.table_name : undefined,
    accessType: isScan ? node.access_type : undefined,
    rowsExamined: node.estimated_rows,
    rowsProduced: node.actual_rows,
    flags: node.flags,
    condition: node.attached_condition,
    children: node.children.map(buildTreeFromDuckDbNode),
  };
}

/**
 * Parses MySQL / MariaDB optimizer JSON query_block into an ExplainPlanTreeNode.
 */
function parseQueryBlock(block: any, id: string): ExplainPlanTreeNode | null {
  if (!block || typeof block !== "object") return null;

  const cost = block.cost_info?.query_cost;
  const selectId = block.select_id !== undefined ? String(block.select_id) : undefined;

  const rootNode: ExplainPlanTreeNode = {
    id: `qb-${id}`,
    name: selectId ? `Query Block (SELECT #${selectId})` : "Query Block (SELECT)",
    operationType: "query_block",
    cost: cost ? `Cost: ${cost}` : undefined,
    flags: [],
    children: [],
  };

  // Inspect wrappers: ordering_operation, grouping_operation, duplicates_removal, etc.
  let currentParent = rootNode;

  if (block.ordering_operation) {
    const op = block.ordering_operation;
    const flags: string[] = [];
    if (op.using_filesort) flags.push("Using filesort");
    const sortNode: ExplainPlanTreeNode = {
      id: `${id}-order`,
      name: "Sort Operation",
      operationType: "ordering",
      cost: op.cost_info?.sort_cost ? `Sort Cost: ${op.cost_info.sort_cost}` : undefined,
      flags,
      children: [],
    };
    currentParent.children.push(sortNode);
    currentParent = sortNode;
    unwrapInnerOperations(op, currentParent, `${id}-order`);
  } else if (block.grouping_operation) {
    const op = block.grouping_operation;
    const flags: string[] = [];
    if (op.using_filesort) flags.push("Using filesort");
    if (op.using_temporary_table) flags.push("Using temporary table");
    const groupNode: ExplainPlanTreeNode = {
      id: `${id}-group`,
      name: "Grouping / Aggregate",
      operationType: "grouping",
      cost: op.cost_info?.sort_cost ? `Cost: ${op.cost_info.sort_cost}` : undefined,
      flags,
      children: [],
    };
    currentParent.children.push(groupNode);
    currentParent = groupNode;
    unwrapInnerOperations(op, currentParent, `${id}-group`);
  } else {
    unwrapInnerOperations(block, currentParent, id);
  }

  // Inspect subqueries if any
  if (Array.isArray(block.subqueries)) {
    block.subqueries.forEach((sq: any, idx: number) => {
      const subBlock = sq.query_block || sq;
      const subNode = parseQueryBlock(subBlock, `${id}-sq-${idx}`);
      if (subNode) {
        rootNode.children.push({
          ...subNode,
          name: `Subquery: ${subNode.name}`,
          operationType: "subquery",
        });
      }
    });
  }

  return rootNode;
}

function unwrapInnerOperations(container: any, parent: ExplainPlanTreeNode, id: string) {
  // Nested Loop
  if (Array.isArray(container.nested_loop)) {
    const joinNode: ExplainPlanTreeNode = {
      id: `${id}-nl`,
      name: "Nested Loop Join",
      operationType: "nested_loop",
      flags: [],
      children: [],
    };
    parent.children.push(joinNode);

    container.nested_loop.forEach((step: any, idx: number) => {
      if (step.table) {
        const tblNode = parseTableObject(step.table, `${id}-nl-${idx}`);
        if (tblNode) joinNode.children.push(tblNode);
      } else if (step.grouping_operation) {
        unwrapInnerOperations(step, joinNode, `${id}-nl-${idx}`);
      }
    });
    return;
  }

  // Direct Table
  if (container.table) {
    const tblNode = parseTableObject(container.table, `${id}-tbl`);
    if (tblNode) parent.children.push(tblNode);
    return;
  }

  // Union
  if (container.union_result) {
    const union = container.union_result;
    const unionNode: ExplainPlanTreeNode = {
      id: `${id}-union`,
      name: union.table_name || "<union_result>",
      operationType: "union",
      flags: union.using_temporary_table ? ["Using temporary table"] : [],
      children: [],
    };
    if (Array.isArray(union.query_specifications)) {
      union.query_specifications.forEach((qs: any, idx: number) => {
        const qb = qs.query_block || qs;
        const sub = parseQueryBlock(qb, `${id}-u-${idx}`);
        if (sub) unionNode.children.push(sub);
      });
    }
    parent.children.push(unionNode);
  }
}

function parseTableObject(table: any, id: string): ExplainPlanTreeNode {
  const access = (table.access_type || "ALL").toUpperCase();
  const tableName = table.table_name || "—";
  const keyUsed = table.key && table.key !== "NULL" ? table.key : undefined;
  const possible = Array.isArray(table.possible_keys)
    ? table.possible_keys
    : typeof table.possible_keys === "string"
    ? [table.possible_keys]
    : undefined;

  let opType: ExplainPlanTreeNode["operationType"] = "table";
  if (access === "ALL") opType = "table_scan";
  else if (access === "INDEX") opType = "index_scan";
  else if (access === "RANGE") opType = "range_scan";
  else if (access === "REF" || access === "EQ_REF" || access === "CONST") opType = "index_scan";

  const flags: string[] = [];
  if (table.using_index) flags.push("Using index (Covering)");
  if (table.using_filesort) flags.push("Using filesort");
  if (table.using_temporary_table) flags.push("Using temporary");
  if (table.attached_condition) flags.push("Attached condition");

  const cost = table.cost_info?.eval_cost || table.cost_info?.read_cost;

  const node: ExplainPlanTreeNode = {
    id,
    name: `${opType === "table_scan" ? "Full Table Scan" : opType === "range_scan" ? "Index Range Scan" : "Index Lookup"} on ${tableName}`,
    operationType: opType,
    tableName,
    accessType: access,
    keyUsed,
    possibleKeys: possible,
    keyLen: table.key_length,
    refColumns: Array.isArray(table.ref) ? table.ref : table.ref ? [table.ref] : undefined,
    rowsExamined: Number(table.rows_examined_per_scan) || undefined,
    rowsProduced: Number(table.rows_produced_per_join) || undefined,
    filteredPercent: table.filtered !== undefined ? Number(table.filtered) : undefined,
    cost: cost ? `Cost: ${cost}` : undefined,
    flags,
    condition: table.attached_condition,
    children: [],
  };

  // Check materialized subqueries inside table
  if (table.materialized_from_subquery) {
    const subQ = table.materialized_from_subquery.query_block || table.materialized_from_subquery;
    const subNode = parseQueryBlock(subQ, `${id}-mat`);
    if (subNode) {
      node.children.push({
        ...subNode,
        name: `Materialized Subquery: ${subNode.name}`,
        operationType: "subquery",
      });
    }
  }

  return node;
}

/**
 * Builds tree from tabular visual nodes
 */
function buildTreeFromVisualNodes(nodes: ExplainNode[]): ExplainPlanTreeNode {
  const rootNode: ExplainPlanTreeNode = {
    id: "root-visual",
    name: "Query Execution Plan",
    operationType: "query_block",
    flags: [],
    children: [],
  };

  // Group nodes by select_type or query id
  const hasMultiple = nodes.length > 1;
  let targetParent = rootNode;

  if (hasMultiple) {
    const joinNode: ExplainPlanTreeNode = {
      id: "join-root",
      name: "Nested Loop / Join Pipeline",
      operationType: "nested_loop",
      flags: [],
      children: [],
    };
    rootNode.children.push(joinNode);
    targetParent = joinNode;
  }

  nodes.forEach((vn) => {
    const access = vn.access_type.toUpperCase();
    let opType: ExplainPlanTreeNode["operationType"] = "table";
    if (access === "ALL") opType = "table_scan";
    else if (access === "INDEX") opType = "index_scan";
    else if (access === "RANGE") opType = "range_scan";
    else if (access === "REF" || access === "EQ_REF" || access === "CONST") opType = "index_scan";

    const label =
      access === "PLAN"
        ? "Native Firebird Execution Plan"
        : opType === "table_scan"
        ? `Full Table Scan on ${vn.table_name}`
        : opType === "range_scan"
        ? `Index Range Scan on ${vn.table_name}`
        : access === "CONST"
        ? `Constant Lookup on ${vn.table_name}`
        : `Index Access (${access}) on ${vn.table_name}`;

    targetParent.children.push({
      id: `vn-${vn.id}`,
      name: label,
      operationType: opType,
      tableName: vn.table_name,
      accessType: access,
      keyUsed: vn.key && vn.key !== "NULL" ? vn.key : undefined,
      possibleKeys: vn.possible_keys,
      keyLen: vn.key_len,
      refColumns: vn.ref_columns,
      rowsExamined: vn.estimated_rows,
      filteredPercent: vn.filtered_percent,
      flags: vn.flags || [],
      condition: vn.attached_condition,
      children: [],
    });
  });

  return rootNode;
}

/**
 * Builds tree from tabular ExplainRow array
 */
function buildTreeFromExplainRows(rows: ExplainRow[]): ExplainPlanTreeNode {
  const rootNode: ExplainPlanTreeNode = {
    id: "root-rows",
    name: "Query Execution Plan",
    operationType: "query_block",
    flags: [],
    children: [],
  };

  const hasMultiple = rows.length > 1;
  let targetParent = rootNode;

  if (hasMultiple) {
    const joinNode: ExplainPlanTreeNode = {
      id: "join-root-rows",
      name: "Join Pipeline",
      operationType: "nested_loop",
      flags: [],
      children: [],
    };
    rootNode.children.push(joinNode);
    targetParent = joinNode;
  }

  rows.forEach((r, idx) => {
    const access = (r.type || "ALL").toUpperCase();
    let opType: ExplainPlanTreeNode["operationType"] = "table";
    if (access === "ALL") opType = "table_scan";
    else if (access === "INDEX") opType = "index_scan";
    else if (access === "RANGE") opType = "range_scan";
    else if (access === "REF" || access === "EQ_REF" || access === "CONST") opType = "index_scan";

    const flags: string[] = [];
    if (r.extra) {
      if (r.extra.includes("Using filesort")) flags.push("Using filesort");
      if (r.extra.includes("Using temporary")) flags.push("Using temporary");
      if (r.extra.includes("Using index")) flags.push("Using index (Covering)");
      if (r.extra.includes("Using where")) flags.push("Using where");
    }

    const possible = r.possible_keys
      ? r.possible_keys.split(",").map((k) => k.trim()).filter(Boolean)
      : undefined;

    targetParent.children.push({
      id: `row-${idx + 1}`,
      name: `${opType === "table_scan" ? "Full Table Scan" : "Index Access"} on ${r.table}`,
      operationType: opType,
      tableName: r.table,
      accessType: access,
      keyUsed: r.key && r.key !== "NULL" ? r.key : undefined,
      possibleKeys: possible,
      keyLen: r.key_len,
      refColumns: r.ref ? [r.ref] : undefined,
      rowsExamined: r.rows,
      filteredPercent: r.filtered,
      flags,
      children: [],
    });
  });

  return rootNode;
}



/**
 * Parses SQLite detail string into an ExplainPlanTreeNode metadata.
 */
export function parseSqliteDetail(detail: string): {
  name: string;
  operationType: ExplainPlanTreeNode["operationType"];
  tableName?: string;
  accessType?: string;
  keyUsed?: string;
  flags: string[];
  condition?: string;
} {
  const flags: string[] = [];
  let tableName: string | undefined;
  let keyUsed: string | undefined;
  let condition: string | undefined;
  let accessType: string | undefined;
  let operationType: ExplainPlanTreeNode["operationType"] = "other";

  const upper = detail.toUpperCase();

  const condMatch = detail.match(/\(([^)]+)\)$/);
  if (condMatch) {
    condition = condMatch[1].trim();
  }

  if (upper.includes("USE TEMP B-TREE FOR ORDER BY")) {
    operationType = "ordering";
    flags.push("Using filesort (Temp B-Tree)");
  } else if (upper.includes("USE TEMP B-TREE FOR GROUP BY")) {
    operationType = "grouping";
    flags.push("Using temporary table (Temp B-Tree)");
  } else if (upper.includes("USE TEMP B-TREE FOR DISTINCT")) {
    operationType = "temporary";
    flags.push("Using temporary table (Temp B-Tree)");
  } else if (upper.startsWith("COMPOUND QUERY") || upper.includes("UNION")) {
    operationType = "union";
  } else if (upper.includes("SUBQUERY") || upper.startsWith("CO-ROUTINE")) {
    operationType = "subquery";
  } else if (upper.startsWith("SCAN")) {
    accessType = upper.includes("INDEX") ? "INDEX" : "ALL";
    operationType = accessType === "INDEX" ? "index_scan" : "table_scan";
    const tblMatch = detail.match(/SCAN(?: TABLE)?\s+([^\s]+)/i);
    if (tblMatch) tableName = tblMatch[1];
    const idxMatch = detail.match(/USING (?:COVERING |AUTOMATIC COVERING )?INDEX\s+([^\s(]+)/i);
    if (idxMatch) keyUsed = idxMatch[1];
    if (upper.includes("COVERING INDEX")) flags.push("Using index (Covering)");
    if (upper.includes("AUTOMATIC")) flags.push("Automatic index");
  } else if (upper.startsWith("SEARCH")) {
    operationType = "index_scan";
    accessType = "REF";
    const tblMatch = detail.match(/SEARCH(?: TABLE)?\s+([^\s]+)/i);
    if (tblMatch) tableName = tblMatch[1];
    if (upper.includes("INTEGER PRIMARY KEY")) {
      keyUsed = "PRIMARY KEY";
      accessType = "EQ_REF";
    } else {
      const idxMatch = detail.match(/USING (?:COVERING |AUTOMATIC COVERING )?INDEX\s+([^\s(]+)/i);
      if (idxMatch) keyUsed = idxMatch[1];
    }
    if (upper.includes("COVERING INDEX")) flags.push("Using index (Covering)");
    if (upper.includes("AUTOMATIC")) flags.push("Automatic index");
  }

  let name = detail;
  if (tableName && operationType === "table_scan") {
    name = `Full Table Scan on ${tableName}`;
  } else if (tableName && operationType === "index_scan") {
    name = keyUsed ? `Index Access on ${tableName} (${keyUsed})` : `Index Access on ${tableName}`;
  }

  return {
    name,
    operationType,
    tableName,
    accessType,
    keyUsed,
    flags,
    condition,
  };
}

/**
 * One SQLite EXPLAIN QUERY PLAN step as a tabular plan row, so the summary
 * (access type, indexes, filesort, temporary tables) reads it like the
 * other engines. SQLite gives no row estimates: `rows` stays 0.
 */
export function sqliteExplainRowToPlanRow(row: SqliteExplainRow): ExplainRow {
  const meta = parseSqliteDetail(row.detail);
  return {
    id: row.id,
    select_type: meta.operationType.toUpperCase(),
    table: meta.tableName ?? row.detail,
    type: meta.accessType ?? "",
    key: meta.keyUsed,
    rows: 0,
    extra: meta.flags.length > 0 ? meta.flags.join("; ") : undefined,
  };
}

/**
 * Builds a hierarchical tree from SQLite EXPLAIN QUERY PLAN rows (columns: id, parent, detail).
 */
export function buildTreeFromSqliteExplainRows(rows: SqliteExplainRow[]): ExplainPlanTreeNode {
  if (!rows || rows.length === 0) {
    return {
      id: "empty",
      name: i18n.t("queryEditor:editor.planEmpty"),
      operationType: "other",
      flags: [],
      children: [],
    };
  }

  const nodeMap = new Map<number, ExplainPlanTreeNode>();
  const childrenMap = new Map<number, ExplainPlanTreeNode[]>();

  for (const r of rows) {
    const meta = parseSqliteDetail(r.detail);
    const node: ExplainPlanTreeNode = {
      id: `sqlite-${r.id}`,
      name: meta.name,
      operationType: meta.operationType,
      tableName: meta.tableName,
      accessType: meta.accessType,
      keyUsed: meta.keyUsed,
      flags: meta.flags,
      condition: meta.condition,
      children: [],
    };
    nodeMap.set(r.id, node);
    if (!childrenMap.has(r.parent)) {
      childrenMap.set(r.parent, []);
    }
    childrenMap.get(r.parent)!.push(node);
  }

  for (const [id, node] of nodeMap.entries()) {
    if (childrenMap.has(id)) {
      node.children = childrenMap.get(id)!;
    }
  }

  const rootNodes = rows
    .filter((r) => r.parent === 0 || !nodeMap.has(r.parent))
    .map((r) => nodeMap.get(r.id)!);

  return {
    id: "root-sqlite",
    name: "SQLite Execution Plan",
    operationType: "query_block",
    flags: [],
    children: rootNodes,
  };
}

const POSTGRES_NODE_OPERATION: Record<string, ExplainPlanTreeNode["operationType"]> = {
  "Seq Scan": "table_scan",
  "Index Scan": "index_scan",
  "Index Only Scan": "index_scan",
  "Bitmap Index Scan": "index_scan",
  "Bitmap Heap Scan": "range_scan",
  "Nested Loop": "nested_loop",
  "Hash Join": "nested_loop",
  "Merge Join": "nested_loop",
  Sort: "ordering",
  "Incremental Sort": "ordering",
  Aggregate: "aggregate",
  HashAggregate: "aggregate",
  GroupAggregate: "grouping",
  Group: "grouping",
  Append: "union",
  "Merge Append": "union",
  SubqueryScan: "subquery",
  "Subquery Scan": "subquery",
  Materialize: "temporary",
  Hash: "temporary",
  Result: "filter",
};

/** SQL Server physical operators, by the plan-tree category they belong to. */
function sqlServerOperation(physical: string, logical: string): ExplainPlanTreeNode["operationType"] {
  if (["Table Scan", "Clustered Index Scan", "Columnstore Index Scan"].includes(physical)) return "table_scan";
  if (physical.includes("Seek")) return "range_scan";
  if (physical === "Index Scan" || physical === "Key Lookup" || physical === "RID Lookup") return "index_scan";
  if (logical.includes("Join") || logical.includes("Semi")) return "nested_loop";
  if (physical === "Sort") return "ordering";
  if (logical.includes("Aggregate")) return "aggregate";
  if (physical === "Filter") return "filter";
  if (physical === "Concatenation") return "union";
  if (physical.includes("Spool") || physical === "Hash Match") return "temporary";
  return "other";
}

/**
 * Rows from which an explicit sort is flagged as a large sort in
 * PostgreSQL and SQL Server plans, like the backend's own warning: sorting a
 * handful of grouped rows is not worth an index.
 */
export const LARGE_SORT_ROWS = 1000;

/**
 * Flag of a large sort in PostgreSQL and SQL Server plans. "Using filesort"
 * is MySQL's own wording, kept for MySQL; these engines get a neutral flag
 * the plan tree translates.
 */
export const LARGE_SORT_FLAG = "Large sort";

/** One SQL Server `<RelOp>` and the operators that feed it. */
function buildTreeFromSqlServerOp(op: any, id: string): ExplainPlanTreeNode {
  const physical = String(op?.physical_op ?? "Operator");
  const logical = String(op?.logical_op ?? "");
  const table: string | undefined = op?.object?.table ?? undefined;
  const operationType = sqlServerOperation(physical, logical);
  const children: any[] = Array.isArray(op?.children) ? op.children : [];
  return {
    id,
    name: table ? `${physical} on ${table}` : logical && logical !== physical ? `${physical} (${logical})` : physical,
    operationType,
    tableName: table,
    accessType: operationType === "table_scan" ? "ALL" : undefined,
    keyUsed: op?.object?.index ?? undefined,
    rowsProduced: typeof op?.estimated_rows === "number" ? op.estimated_rows : undefined,
    cost: typeof op?.estimated_cost === "number" ? `Cost: ${op.estimated_cost}` : undefined,
    flags: physical === "Sort" && Number(op?.estimated_rows) >= LARGE_SORT_ROWS ? [LARGE_SORT_FLAG] : [],
    children: children.map((child, i) => buildTreeFromSqlServerOp(child, `${id}-${i}`)),
  };
}

/** One PostgreSQL plan node and its children, as the plan tree shows them. */
export function buildTreeFromPostgresPlan(node: any, id: string): ExplainPlanTreeNode {
  const nodeType = String(node?.["Node Type"] ?? "Plan");
  const relation = node?.["Relation Name"] as string | undefined;
  const flags: string[] = [];
  if (nodeType === "Sort" && Number(node?.["Plan Rows"]) >= LARGE_SORT_ROWS) flags.push(LARGE_SORT_FLAG);
  if (nodeType === "Index Only Scan") flags.push("Using index (Covering)");
  if (node?.["Join Type"]) flags.push(`${node["Join Type"]} join`);
  const condition = node?.["Index Cond"] ?? node?.["Hash Cond"] ?? node?.["Filter"] ?? node?.["Join Filter"];
  const children: any[] = Array.isArray(node?.Plans) ? node.Plans : [];
  return {
    id,
    name: relation ? `${nodeType} on ${relation}` : nodeType,
    operationType: POSTGRES_NODE_OPERATION[nodeType] ?? "other",
    tableName: relation,
    accessType: nodeType === "Seq Scan" ? "ALL" : undefined,
    keyUsed: node?.["Index Name"],
    rowsProduced: typeof node?.["Plan Rows"] === "number" ? node["Plan Rows"] : undefined,
    cost: typeof node?.["Total Cost"] === "number" ? `Cost: ${node["Total Cost"]}` : undefined,
    flags,
    condition: condition ? String(condition) : undefined,
    children: children.map((child, i) => buildTreeFromPostgresPlan(child, `${id}-${i}`)),
  };
}

const FIREBIRD_TABLE = /^(Table|Procedure) "((?:[^"]|"")+)"(?: as "((?:[^"]|"")+)")? (.+)$/;
const FIREBIRD_INDEX = /^Index "((?:[^"]|"")+)" (.+)$/;
const fbName = (quoted: string) => quoted.replace(/""/g, '"');

/** Index scans that reach one table, without crossing into another table. */
function firebirdIndexes(node: any, out: { name: string; scan: string }[] = []) {
  for (const child of Array.isArray(node?.children) ? node.children : []) {
    const op = String(child?.operation ?? "");
    if (FIREBIRD_TABLE.test(op)) continue;
    const index = FIREBIRD_INDEX.exec(op);
    if (index) out.push({ name: fbName(index[1]), scan: index[2] });
    firebirdIndexes(child, out);
  }
  return out;
}

/** The access code of a table, the same one the backend puts in its rows. */
function firebirdAccess(access: string, indexes: { scan: string }[]): string {
  if (access.startsWith("Full Scan")) return "ALL";
  if (indexes.some((i) => i.scan.startsWith("Unique Scan"))) return "EQ_REF";
  if (indexes.some((i) => i.scan.startsWith("Range Scan"))) return "RANGE";
  if (indexes.some((i) => i.scan.startsWith("Full Scan"))) return "INDEX";
  return "REF";
}

function firebirdOperation(op: string): ExplainPlanTreeNode["operationType"] {
  if (op === "Select Expression") return "query_block";
  if (op === "Sub-query" || op === "Cursor") return "subquery";
  if (op.includes("Join")) return "nested_loop";
  if (op.startsWith("Sort") || op.startsWith("Unique Sort")) return "ordering";
  if (op.startsWith("Aggregate")) return "aggregate";
  if (op.startsWith("Window")) return "grouping";
  if (op.startsWith("Union") || op.startsWith("Recursion")) return "union";
  if (op.startsWith("Filter")) return "filter";
  if (op.startsWith("Record Buffer")) return "temporary";
  return "other";
}

/** One operation of Firebird's explained plan and the operations that feed it. */
function buildTreeFromFirebirdOp(op: any, id: string): ExplainPlanTreeNode {
  const operation = String(op?.operation ?? "Plan");
  const children: any[] = Array.isArray(op?.children) ? op.children : [];
  const node: ExplainPlanTreeNode = {
    id,
    name: operation,
    operationType: firebirdOperation(operation),
    flags: [],
    children: children.map((child, i) => buildTreeFromFirebirdOp(child, `${id}-${i}`)),
  };
  const table = FIREBIRD_TABLE.exec(operation);
  if (table) {
    const [, kind, name, alias, access] = table;
    node.tableName = alias ? `${fbName(name)} (${fbName(alias)})` : fbName(name);
    if (kind === "Procedure") {
      node.accessType = "PROCEDURE";
      node.operationType = "other";
    } else {
      const indexes = firebirdIndexes(op);
      node.accessType = firebirdAccess(access, indexes);
      node.operationType =
        node.accessType === "ALL" ? "table_scan" : node.accessType === "RANGE" ? "range_scan" : "index_scan";
      if (indexes.length > 0) node.keyUsed = indexes.map((i) => i.name).join(", ");
    }
    return node;
  }
  const index = FIREBIRD_INDEX.exec(operation);
  if (index) {
    node.keyUsed = fbName(index[1]);
    node.operationType = index[2].startsWith("Range Scan") ? "range_scan" : "index_scan";
  }
  return node;
}
