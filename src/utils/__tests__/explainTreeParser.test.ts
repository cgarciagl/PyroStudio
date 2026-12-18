import { describe, it, expect } from "vitest";
import { buildExplainTree, LARGE_SORT_FLAG, LARGE_SORT_ROWS, sqliteExplainRowToPlanRow } from "../explainTreeParser";
import type { ExplainRow } from "../../types/database";

describe("explainTreeParser", () => {
  it("should parse MySQL optimizer JSON plan with nested_loop", () => {
    const jsonPlan = {
      query_block: {
        select_id: 1,
        cost_info: {
          query_cost: "2.40",
        },
        ordering_operation: {
          using_filesort: true,
          nested_loop: [
            {
              table: {
                table_name: "users",
                access_type: "ALL",
                rows_examined_per_scan: 100,
                cost_info: { read_cost: "1.00" },
              },
            },
            {
              table: {
                table_name: "orders",
                access_type: "ref",
                key: "idx_user_id",
                ref: ["shop.users.id"],
                rows_examined_per_scan: 5,
              },
            },
          ],
        },
      },
    };

    const tree = buildExplainTree({ jsonPlan });
    expect(tree).toBeDefined();
    expect(tree.operationType).toBe("query_block");
    expect(tree.children.length).toBe(1);

    const sortNode = tree.children[0];
    expect(sortNode.operationType).toBe("ordering");
    expect(sortNode.flags).toContain("Using filesort");

    const joinNode = sortNode.children[0];
    expect(joinNode.operationType).toBe("nested_loop");
    expect(joinNode.children.length).toBe(2);

    const userTable = joinNode.children[0];
    expect(userTable.tableName).toBe("users");
    expect(userTable.operationType).toBe("table_scan");
    expect(userTable.rowsExamined).toBe(100);

    const orderTable = joinNode.children[1];
    expect(orderTable.tableName).toBe("orders");
    expect(orderTable.operationType).toBe("index_scan");
    expect(orderTable.keyUsed).toBe("idx_user_id");
  });

  it("should fallback to tabular ExplainRow array when jsonPlan is missing", () => {
    const rows: ExplainRow[] = [
      {
        id: 1,
        select_type: "SIMPLE",
        table: "products",
        type: "ALL",
        rows: 500,
        extra: "Using where; Using filesort",
      },
    ];

    const tree = buildExplainTree({ executionPlan: rows });
    expect(tree).toBeDefined();
    expect(tree.children.length).toBe(1);
    expect(tree.children[0].tableName).toBe("products");
    expect(tree.children[0].operationType).toBe("table_scan");
    expect(tree.children[0].flags).toContain("Using filesort");
  });

  it("should return fallback empty node if no data is passed", () => {
    const tree = buildExplainTree({});
    expect(tree.id).toBe("empty");
    expect(tree.children.length).toBe(0);
  });

  it("should parse SQLite EXPLAIN QUERY PLAN hierarchical rows", () => {
    const sqliteRows = [
      { id: 2, parent: 0, detail: "SCAN users" },
      { id: 4, parent: 0, detail: "SEARCH orders USING INDEX idx_orders_user_id (user_id=?)" },
      { id: 7, parent: 0, detail: "USE TEMP B-TREE FOR ORDER BY" },
    ];

    const tree = buildExplainTree({ sqliteRows });
    expect(tree.id).toBe("root-sqlite");
    expect(tree.children.length).toBe(3);

    const scanNode = tree.children[0];
    expect(scanNode.operationType).toBe("table_scan");
    expect(scanNode.tableName).toBe("users");

    const searchNode = tree.children[1];
    expect(searchNode.operationType).toBe("index_scan");
    expect(searchNode.tableName).toBe("orders");
    expect(searchNode.keyUsed).toBe("idx_orders_user_id");
    expect(searchNode.condition).toBe("user_id=?");

    const orderNode = tree.children[2];
    expect(orderNode.operationType).toBe("ordering");
    expect(orderNode.flags).toContain("Using filesort (Temp B-Tree)");
  });

  it("should nest SQLite parent-child relationships correctly", () => {
    const sqliteRows = [
      { id: 2, parent: 0, detail: "CO-ROUTINE (subquery-1)" },
      { id: 4, parent: 2, detail: "SCAN items" },
      { id: 7, parent: 0, detail: "SCAN subquery-1" },
    ];

    const tree = buildExplainTree({ sqliteRows });
    expect(tree.children.length).toBe(2);

    const coroutine = tree.children[0];
    expect(coroutine.operationType).toBe("subquery");
    expect(coroutine.children.length).toBe(1);
    expect(coroutine.children[0].tableName).toBe("items");
    expect(coroutine.children[0].operationType).toBe("table_scan");
  });
});


describe("PostgreSQL plans", () => {
  it("flags only large sorts as filesort", () => {
    const sortOf = (rows: number) =>
      buildExplainTree({ jsonPlan: [{ Plan: { "Node Type": "Sort", "Plan Rows": rows } }] }).flags;
    expect(sortOf(4)).not.toContain(LARGE_SORT_FLAG);
    expect(sortOf(LARGE_SORT_ROWS)).toEqual([LARGE_SORT_FLAG]);
  });

  it("builds the tree from EXPLAIN (FORMAT JSON)", () => {
    const tree = buildExplainTree({
      jsonPlan: [
        {
          Plan: {
            "Node Type": "Sort",
            "Plan Rows": 5000,
            "Total Cost": 42.5,
            Plans: [
              { "Node Type": "Seq Scan", "Relation Name": "orders", "Plan Rows": 5000, Filter: "(total > 100)" },
            ],
          },
        },
      ],
    });
    expect(tree.operationType).toBe("ordering");
    expect(tree.flags).toContain(LARGE_SORT_FLAG);
    expect(tree.cost).toBe("Cost: 42.5");
    expect(tree.children).toHaveLength(1);
    expect(tree.children[0]).toMatchObject({
      name: "Seq Scan on orders",
      operationType: "table_scan",
      accessType: "ALL",
      tableName: "orders",
      condition: "(total > 100)",
    });
  });

  it("builds Firebird's nested tree from its explained plan", () => {
    // Firebird 5.0 `SET EXPLAIN ON` for a correlated EXISTS and a hash join.
    const op = (operation: string, ...children: any[]) => (children.length ? { operation, children } : { operation });
    const tree = buildExplainTree({
      jsonPlan: {
        engine: "firebird",
        legacy_plan: "PLAN …",
        expressions: [
          op(
            "Sub-query",
            op("Filter", op('Table "ORDERS" as "O" Access By ID', op("Bitmap", op('Index "RDB$FOREIGN6" Range Scan (full match)')))),
          ),
          op(
            "Select Expression",
            op(
              "Aggregate",
              op(
                "Sort (record length: 382, key length: 328)",
                op(
                  "Hash Join (inner)",
                  op('Table "ORDERS" as "O" Full Scan'),
                  op("Record Buffer (record length: 353)", op('Table "CUSTOMER" as "C" Access By ID', op('Index "RDB$PRIMARY4" Unique Scan'))),
                  op('Procedure "SP_X" as "P" Scan'),
                ),
              ),
            ),
          ),
        ],
      },
      // Ignored: the explained plan already holds the whole tree.
      visualNodes: [],
    });
    expect(tree.id).toBe("fb-root");
    const [sub, main] = tree.children;
    expect([sub.name, sub.operationType]).toEqual(["Sub-query", "subquery"]);
    const orders = sub.children[0].children[0];
    expect([orders.tableName, orders.accessType, orders.operationType, orders.keyUsed]).toEqual([
      "ORDERS (O)",
      "RANGE",
      "range_scan",
      "RDB$FOREIGN6",
    ]);
    expect(main.operationType).toBe("query_block");
    const aggregate = main.children[0];
    const sort = aggregate.children[0];
    const join = sort.children[0];
    expect([aggregate.operationType, sort.operationType, join.name, join.operationType]).toEqual([
      "aggregate",
      "ordering",
      "Hash Join (inner)",
      "nested_loop",
    ]);
    const [scan, buffer, procedure] = join.children;
    expect([scan.tableName, scan.accessType, scan.operationType]).toEqual(["ORDERS (O)", "ALL", "table_scan"]);
    expect(buffer.operationType).toBe("temporary");
    expect([buffer.children[0].tableName, buffer.children[0].accessType, buffer.children[0].keyUsed]).toEqual([
      "CUSTOMER (C)",
      "EQ_REF",
      "RDB$PRIMARY4",
    ]);
    expect([procedure.tableName, procedure.accessType]).toEqual(["SP_X (P)", "PROCEDURE"]);
  });

  it("returns the single Firebird expression as the root", () => {
    const tree = buildExplainTree({
      jsonPlan: {
        engine: "firebird",
        expressions: [{ operation: "Select Expression", children: [{ operation: 'Table "A""B" Full Scan' }] }],
      },
    });
    expect(tree.name).toBe("Select Expression");
    expect(tree.children[0].tableName).toBe('A"B');
  });

  it("builds SQL Server's nested operator tree from its JSON", () => {
    const tree = buildExplainTree({
      jsonPlan: {
        engine: "sqlserver",
        statements: [
          {
            statement: "SELECT …",
            plan: {
              physical_op: "Sort",
              logical_op: "TopN Sort",
              estimated_rows: 10,
              estimated_cost: 0.06,
              children: [
                {
                  physical_op: "Nested Loops",
                  logical_op: "Inner Join",
                  estimated_rows: 120,
                  children: [
                    { physical_op: "Clustered Index Scan", logical_op: "Clustered Index Scan", estimated_rows: 120, object: { table: "orders", index: "PK_orders" } },
                    { physical_op: "Clustered Index Seek", logical_op: "Clustered Index Seek", estimated_rows: 1, object: { table: "customers", index: "PK_customers" } },
                  ],
                },
              ],
            },
          },
        ],
      },
    });
    expect(tree.name).toBe("Sort (TopN Sort)");
    expect(tree.operationType).toBe("ordering");
    // Ten rows are not worth a filesort warning.
    expect(tree.flags).toEqual([]);
    const join = tree.children[0];
    expect(join.operationType).toBe("nested_loop");
    expect(join.children.map((c) => [c.name, c.operationType, c.keyUsed, c.accessType])).toEqual([
      ["Clustered Index Scan on orders", "table_scan", "PK_orders", "ALL"],
      ["Clustered Index Seek on customers", "range_scan", "PK_customers", undefined],
    ]);
  });

  it("reads SQLite plan steps as plan rows with their access type", () => {
    const rows = [
      { id: 2, parent: 0, detail: "SEARCH customers USING INTEGER PRIMARY KEY (rowid=?)" },
      { id: 7, parent: 0, detail: "SEARCH o USING COVERING INDEX ix_orders_customer (customer_id=?)" },
      { id: 3, parent: 0, detail: "SCAN orders" },
      { id: 16, parent: 0, detail: "USE TEMP B-TREE FOR ORDER BY" },
      { id: 8, parent: 0, detail: "USE TEMP B-TREE FOR GROUP BY" },
    ].map(sqliteExplainRowToPlanRow);
    expect(rows.map((r) => [r.table, r.type, r.key])).toEqual([
      ["customers", "EQ_REF", "PRIMARY KEY"],
      ["o", "REF", "ix_orders_customer"],
      ["orders", "ALL", undefined],
      ["USE TEMP B-TREE FOR ORDER BY", "", undefined],
      ["USE TEMP B-TREE FOR GROUP BY", "", undefined],
    ]);
    expect(rows[3].extra).toContain("Using filesort");
    expect(rows[4].extra).toContain("Using temporary");
    expect(rows.every((r) => r.rows === 0)).toBe(true);
  });
});
