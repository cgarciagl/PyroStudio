import { create } from "zustand";
import type { PrimaryKeyCondition } from "../types/database";
import { SQL_LITERALS, qualifiedTable, type SqlLiteralRules } from "../services/sqlLiterals";

export interface StagedCellUpdate {
  type: "cell_update";
  database: string;
  table: string;
  rowIndex: number;
  /** Stable row identity (see rowIdentity.ts); falls back to rowIndex when absent. */
  rowKey?: string;
  colIndex: number;
  columnName: string;
  originalValue: any;
  stagedValue: any;
  primaryKeys: PrimaryKeyCondition[];
}

export interface StagedRowInsert {
  type: "row_insert";
  tempId: string;
  database: string;
  table: string;
  values: Record<string, any>;
}

export interface StagedRowDelete {
  type: "row_delete";
  database: string;
  table: string;
  rowIndex: number;
  rowKey?: string;
  originalRow: any[];
  primaryKeys: PrimaryKeyCondition[];
  /** True when `primaryKeys` comes from a real table primary key (safe to batch with `IN (...)`). */
  hasPrimaryKey?: boolean;
}

export type StagedChange = StagedCellUpdate | StagedRowInsert | StagedRowDelete;

interface StagedChangesState {
  // Keyed by `${database}.${table}`
  changesByTable: Record<string, StagedChange[]>;

  stageCellUpdate: (change: Omit<StagedCellUpdate, "type">) => void;
  stageBatchCellUpdates: (changes: Omit<StagedCellUpdate, "type">[]) => void;
  stageRowInsert: (change: Omit<StagedRowInsert, "type">) => void;
  stageRowDelete: (change: Omit<StagedRowDelete, "type">) => void;
  stageBatchRowDeletes: (changes: Omit<StagedRowDelete, "type">[]) => void;
  unstageCellUpdate: (
    database: string,
    table: string,
    rowIndex: number,
    colIndex: number,
    rowKey?: string,
  ) => void;
  unstageRowDelete: (database: string, table: string, rowIndex: number, rowKey?: string) => void;
  unstageRowInsert: (database: string, table: string, tempId: string) => void;
  clearTableChanges: (database: string, table: string) => void;
  clearAll: () => void;
  getTableChanges: (database: string, table: string) => StagedChange[];
  hasPendingChanges: (database: string, table: string) => boolean;
  /** Statements that apply the staged changes, in the session's SQL syntax. */
  generateSqlForTable: (database: string, table: string, rules?: SqlLiteralRules) => string[];
}

const tableKey = (db: string, tbl: string) => `${db}.${tbl}`;

export const formatSqlValue = (val: any, rules: SqlLiteralRules = SQL_LITERALS.mysql): string => {
  if (val === null || val === undefined) return "NULL";
  if (typeof val === "boolean") return rules.booleanLiteral?.(val) ?? (val ? "1" : "0");
  if (typeof val === "number") return isNaN(val) ? "NULL" : String(val);
  if (typeof val === "object") return rules.stringLiteral(JSON.stringify(val));
  return rules.stringLiteral(String(val));
};

/** ` WHERE pk1 = v1 AND pk2 IS NULL`, or empty when there is no key. */
const keyColumn = (rules: SqlLiteralRules, column: string, value: unknown): string => {
  const quoted = rules.quoteIdentifier(column);
  return rules.keyColumn ? rules.keyColumn(quoted, value) : quoted;
};

const singleRow = (rules: SqlLiteralRules, head: string, target: string, filter: string): string =>
  rules.singleRowStatement
    ? `${rules.singleRowStatement(head, target, filter)};`
    : `${head}${filter}${rules.singleRowLimit};`;

const keyCondition = (pk: PrimaryKeyCondition, rules: SqlLiteralRules): string | null => {
  if (pk.value === null || pk.value === undefined) return `${rules.quoteIdentifier(pk.column)} IS NULL`;
  const literal = formatSqlValue(pk.value, rules);
  if (pk.columnType && rules.keyCondition) {
    const condition = rules.keyCondition(rules.quoteIdentifier(pk.column), literal, pk.columnType);
    if (condition !== undefined) return condition;
  }
  return `${keyColumn(rules, pk.column, pk.value)} = ${literal}`;
};

const primaryKeyFilter = (primaryKeys: PrimaryKeyCondition[], rules: SqlLiteralRules): string => {
  const conditions = primaryKeys
    .map((pk) => keyCondition(pk, rules))
    .filter((condition): condition is string => condition !== null);
  return conditions.length > 0 ? ` WHERE ${conditions.join(" AND ")}` : "";
};

/** Identity of the row a change refers to. */
export const stagedRowKey = (c: { rowKey?: string; rowIndex: number }): string =>
  c.rowKey ?? `idx:${c.rowIndex}`;

export const areValuesEqual = (a: any, b: any): boolean => {
  if (a === b) return true;
  if ((a === null || a === undefined) && (b === null || b === undefined)) return true;
  if (a === null || a === undefined || b === null || b === undefined) return false;
  if (typeof a === "object" && typeof b === "object") {
    try {
      return JSON.stringify(a) === JSON.stringify(b);
    } catch {
      return false;
    }
  }
  return String(a) === String(b);
};

function mergeCellUpdate(
  currentList: StagedChange[],
  change: Omit<StagedCellUpdate, "type">,
): StagedChange[] {
  const rk = stagedRowKey(change);
  const priorCell = currentList.find(
    (c): c is StagedCellUpdate =>
      c.type === "cell_update" && stagedRowKey(c) === rk && c.columnName === change.columnName,
  );
  const priorRowChange = currentList.find(
    (c): c is StagedCellUpdate | StagedRowDelete =>
      (c.type === "cell_update" || c.type === "row_delete") && stagedRowKey(c) === rk,
  );

  const originalValue = priorCell ? priorCell.originalValue : change.originalValue;
  const primaryKeys = priorRowChange ? priorRowChange.primaryKeys : change.primaryKeys;

  // Remove any prior staged update for the exact same cell
  const filtered = currentList.filter(
    (c) =>
      !(
        c.type === "cell_update" &&
        stagedRowKey(c) === rk &&
        c.columnName === change.columnName
      ),
  );

  // If reverting back to original value, simply unstage
  if (areValuesEqual(change.stagedValue, originalValue)) {
    return filtered;
  }

  return [
    ...filtered,
    { ...change, originalValue, primaryKeys, type: "cell_update" },
  ];
}

function mergeBatchCellUpdates(
  currentList: StagedChange[],
  batch: Omit<StagedCellUpdate, "type">[],
): StagedChange[] {
  const cellKey = (rk: string, col: string) => `${rk}\0${col}`;
  const priorCellByKey = new Map<string, StagedCellUpdate>();
  const priorPkByRowKey = new Map<string, PrimaryKeyCondition[]>();

  for (const c of currentList) {
    if (c.type === "cell_update" || c.type === "row_delete") {
      const rk = stagedRowKey(c);
      if (!priorPkByRowKey.has(rk)) {
        priorPkByRowKey.set(rk, c.primaryKeys);
      }
      if (c.type === "cell_update") {
        priorCellByKey.set(cellKey(rk, c.columnName), c);
      }
    }
  }

  const touchedKeys = new Set<string>();
  const incomingByKey = new Map<string, StagedCellUpdate>();

  for (const change of batch) {
    const rk = stagedRowKey(change);
    const ck = cellKey(rk, change.columnName);
    touchedKeys.add(ck);

    const priorCell = incomingByKey.get(ck) ?? priorCellByKey.get(ck);
    const originalValue = priorCell ? priorCell.originalValue : change.originalValue;
    const primaryKeys = priorPkByRowKey.get(rk) ?? priorCell?.primaryKeys ?? change.primaryKeys;
    if (!priorPkByRowKey.has(rk)) {
      priorPkByRowKey.set(rk, primaryKeys);
    }

    if (areValuesEqual(change.stagedValue, originalValue)) {
      incomingByKey.delete(ck);
    } else {
      incomingByKey.set(ck, { ...change, originalValue, primaryKeys, type: "cell_update" });
    }
  }

  const filtered = currentList.filter(
    (c) => !(c.type === "cell_update" && touchedKeys.has(cellKey(stagedRowKey(c), c.columnName))),
  );
  return [...filtered, ...incomingByKey.values()];
}

function mergeRowDelete(
  currentList: StagedChange[],
  change: Omit<StagedRowDelete, "type">,
): StagedChange[] {
  const rk = stagedRowKey(change);
  const priorRowChange = currentList.find(
    (c): c is StagedCellUpdate | StagedRowDelete =>
      (c.type === "cell_update" || c.type === "row_delete") && stagedRowKey(c) === rk,
  );
  const primaryKeys = priorRowChange ? priorRowChange.primaryKeys : change.primaryKeys;
  const filtered = currentList.filter(
    (c) =>
      !(
        (c.type === "cell_update" || c.type === "row_delete") &&
        stagedRowKey(c) === rk
      ),
  );
  return [...filtered, { ...change, primaryKeys, type: "row_delete" }];
}

function mergeBatchRowDeletes(
  currentList: StagedChange[],
  batch: Omit<StagedRowDelete, "type">[],
): StagedChange[] {
  const priorPkByRowKey = new Map<string, PrimaryKeyCondition[]>();
  for (const c of currentList) {
    if (c.type === "cell_update" || c.type === "row_delete") {
      const rk = stagedRowKey(c);
      if (!priorPkByRowKey.has(rk)) {
        priorPkByRowKey.set(rk, c.primaryKeys);
      }
    }
  }

  const incomingByRowKey = new Map<string, StagedRowDelete>();
  for (const change of batch) {
    const rk = stagedRowKey(change);
    const existing = incomingByRowKey.get(rk);
    const primaryKeys = priorPkByRowKey.get(rk) ?? existing?.primaryKeys ?? change.primaryKeys;
    incomingByRowKey.set(rk, { ...change, primaryKeys, type: "row_delete" });
  }

  const filtered = currentList.filter(
    (c) =>
      !(
        (c.type === "cell_update" || c.type === "row_delete") &&
        incomingByRowKey.has(stagedRowKey(c))
      ),
  );
  return [...filtered, ...incomingByRowKey.values()];
}

const SINGLE_PK_DELETE_BATCH_SIZE = 500;
const COMPOSITE_PK_DELETE_BATCH_SIZE = 200;

function canBatchPrimaryKeyDelete(del: StagedRowDelete, rules: SqlLiteralRules): boolean {
  if (!del.hasPrimaryKey || del.primaryKeys.length === 0) return false;
  for (const pk of del.primaryKeys) {
    if (pk.value === null || pk.value === undefined) return false;
    const quoted = rules.quoteIdentifier(pk.column);
    if (keyColumn(rules, pk.column, pk.value) !== quoted) return false;
    if (pk.columnType && rules.keyCondition) {
      const literal = formatSqlValue(pk.value, rules);
      if (rules.keyCondition(quoted, literal, pk.columnType) !== undefined) return false;
    }
  }
  return true;
}

function buildDeleteStatements(
  deletes: StagedRowDelete[],
  target: string,
  rules: SqlLiteralRules,
): string[] {
  const statements: string[] = [];
  const batchGroups = new Map<string, StagedRowDelete[]>();
  const singleRowDeletes: StagedRowDelete[] = [];

  for (const del of deletes) {
    const filter = primaryKeyFilter(del.primaryKeys, rules);
    if (!filter) {
      throw new Error(`Refusing to generate DELETE without WHERE clause for ${target}.`);
    }
    if (canBatchPrimaryKeyDelete(del, rules)) {
      const sig = del.primaryKeys.map((pk) => pk.column).join("\0");
      const group = batchGroups.get(sig);
      if (group) group.push(del);
      else batchGroups.set(sig, [del]);
    } else {
      singleRowDeletes.push(del);
    }
  }

  for (const group of batchGroups.values()) {
    if (group.length === 1) {
      const filter = primaryKeyFilter(group[0].primaryKeys, rules);
      statements.push(singleRow(rules, `DELETE FROM ${target}`, target, filter));
      continue;
    }

    const pkColumns = group[0].primaryKeys.map((pk) => rules.quoteIdentifier(pk.column));
    if (pkColumns.length === 1) {
      for (let i = 0; i < group.length; i += SINGLE_PK_DELETE_BATCH_SIZE) {
        const chunk = group.slice(i, i + SINGLE_PK_DELETE_BATCH_SIZE);
        const literals = chunk.map((del) => formatSqlValue(del.primaryKeys[0].value, rules));
        statements.push(`DELETE FROM ${target} WHERE ${pkColumns[0]} IN (${literals.join(", ")});`);
      }
    } else {
      const prefix = rules.tupleInPrefix ?? "";
      const colTuple = `(${pkColumns.join(", ")})`;
      for (let i = 0; i < group.length; i += COMPOSITE_PK_DELETE_BATCH_SIZE) {
        const chunk = group.slice(i, i + COMPOSITE_PK_DELETE_BATCH_SIZE);
        const tuples = chunk.map(
          (del) => `(${del.primaryKeys.map((pk) => formatSqlValue(pk.value, rules)).join(", ")})`,
        );
        statements.push(`DELETE FROM ${target} WHERE ${colTuple} IN (${prefix}${tuples.join(", ")});`);
      }
    }
  }

  for (const del of singleRowDeletes) {
    const filter = primaryKeyFilter(del.primaryKeys, rules);
    statements.push(singleRow(rules, `DELETE FROM ${target}`, target, filter));
  }

  return statements;
}

export const useStagedChangesStore = create<StagedChangesState>((set, get) => ({
  changesByTable: {},

  stageCellUpdate: (change) => {
    const key = tableKey(change.database, change.table);
    set((state) => ({
      changesByTable: {
        ...state.changesByTable,
        [key]: mergeCellUpdate(state.changesByTable[key] || [], change),
      },
    }));
  },

  stageBatchCellUpdates: (changes) => {
    if (changes.length === 0) return;
    set((state) => {
      const newChangesByTable = { ...state.changesByTable };
      const byTable = new Map<string, Omit<StagedCellUpdate, "type">[]>();

      for (const change of changes) {
        const key = tableKey(change.database, change.table);
        const list = byTable.get(key);
        if (list) list.push(change);
        else byTable.set(key, [change]);
      }

      for (const [key, batch] of byTable) {
        newChangesByTable[key] = mergeBatchCellUpdates(newChangesByTable[key] || [], batch);
      }

      return { changesByTable: newChangesByTable };
    });
  },

  stageRowInsert: (change) => {
    const key = tableKey(change.database, change.table);
    set((state) => {
      const currentList = state.changesByTable[key] || [];
      return {
        changesByTable: {
          ...state.changesByTable,
          [key]: [...currentList, { ...change, type: "row_insert" }],
        },
      };
    });
  },

  stageRowDelete: (change) => {
    const key = tableKey(change.database, change.table);
    set((state) => ({
      changesByTable: {
        ...state.changesByTable,
        [key]: mergeRowDelete(state.changesByTable[key] || [], change),
      },
    }));
  },

  stageBatchRowDeletes: (changes) => {
    if (changes.length === 0) return;
    set((state) => {
      const newChangesByTable = { ...state.changesByTable };
      const byTable = new Map<string, Omit<StagedRowDelete, "type">[]>();

      for (const change of changes) {
        const key = tableKey(change.database, change.table);
        const list = byTable.get(key);
        if (list) list.push(change);
        else byTable.set(key, [change]);
      }

      for (const [key, batch] of byTable) {
        newChangesByTable[key] = mergeBatchRowDeletes(newChangesByTable[key] || [], batch);
      }

      return { changesByTable: newChangesByTable };
    });
  },

  unstageCellUpdate: (database, table, rowIndex, colIndex, rowKey) => {
    const key = tableKey(database, table);
    set((state) => {
      const list = state.changesByTable[key] || [];
      return {
        changesByTable: {
          ...state.changesByTable,
          [key]: list.filter(
            (c) =>
              !(
                c.type === "cell_update" &&
                (rowKey !== undefined ? stagedRowKey(c) === rowKey : c.rowIndex === rowIndex) &&
                c.colIndex === colIndex
              ),
          ),
        },
      };
    });
  },

  unstageRowDelete: (database, table, rowIndex, rowKey) => {
    const key = tableKey(database, table);
    set((state) => {
      const list = state.changesByTable[key] || [];
      return {
        changesByTable: {
          ...state.changesByTable,
          [key]: list.filter(
            (c) =>
              !(
                c.type === "row_delete" &&
                (rowKey !== undefined ? stagedRowKey(c) === rowKey : c.rowIndex === rowIndex)
              ),
          ),
        },
      };
    });
  },

  unstageRowInsert: (database, table, tempId) => {
    const key = tableKey(database, table);
    set((state) => {
      const list = state.changesByTable[key] || [];
      return {
        changesByTable: {
          ...state.changesByTable,
          [key]: list.filter((c) => !(c.type === "row_insert" && c.tempId === tempId)),
        },
      };
    });
  },

  clearTableChanges: (database, table) => {
    const key = tableKey(database, table);
    set((state) => {
      const next = { ...state.changesByTable };
      delete next[key];
      return { changesByTable: next };
    });
  },

  clearAll: () => {
    set({ changesByTable: {} });
  },

  getTableChanges: (database, table) => {
    const key = tableKey(database, table);
    return get().changesByTable[key] || [];
  },

  hasPendingChanges: (database, table) => {
    const key = tableKey(database, table);
    const list = get().changesByTable[key];
    return Boolean(list && list.length > 0);
  },

  generateSqlForTable: (database, table, rules = SQL_LITERALS.mysql) => {
    const key = tableKey(database, table);
    const changes = get().changesByTable[key] || [];
    const sqlStatements: string[] = [];

    // Group cell updates by row to generate a single UPDATE statement per row if multiple columns changed
    const updatesByRow: Record<string, StagedCellUpdate[]> = {};
    const deletes: StagedRowDelete[] = [];
    const inserts: StagedRowInsert[] = [];

    for (const change of changes) {
      if (change.type === "cell_update") {
        const rk = stagedRowKey(change);
        (updatesByRow[rk] ||= []).push(change);
      } else if (change.type === "row_delete") {
        deletes.push(change);
      } else if (change.type === "row_insert") {
        inserts.push(change);
      }
    }

    const target = qualifiedTable(rules, database, table);

    // 1. UPDATE statements
    for (const updates of Object.values(updatesByRow)) {
      if (updates.length === 0) continue;

      const filter = primaryKeyFilter(updates[0].primaryKeys, rules);
      if (!filter) {
        throw new Error(`Refusing to generate UPDATE without WHERE clause for ${target}.`);
      }
      const setClauses = updates.map(
        (u) => `${rules.quoteIdentifier(u.columnName)} = ${formatSqlValue(u.stagedValue, rules)}`,
      );
      sqlStatements.push(singleRow(rules, `UPDATE ${target} SET ${setClauses.join(", ")}`, target, filter));
    }

    // 2. DELETE statements
    sqlStatements.push(...buildDeleteStatements(deletes, target, rules));

    // 3. INSERT statements
    for (const ins of inserts) {
      const cols = Object.keys(ins.values);
      if (cols.length === 0) continue;
      const colNames = cols.map(rules.quoteIdentifier).join(", ");
      const valLiterals = cols.map((c) => formatSqlValue(ins.values[c], rules)).join(", ");
      sqlStatements.push(`INSERT INTO ${target} (${colNames}) VALUES (${valLiterals});`);
    }

    return sqlStatements;
  },
}));
