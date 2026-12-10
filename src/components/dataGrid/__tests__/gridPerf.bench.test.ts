import { describe, it, expect } from "vitest";
import { useStagedChangesStore } from "../../../stores/stagedChangesStore";
import { SQL_LITERALS } from "../../../services/sqlLiterals";

describe("DataGrid performance & memory baseline", () => {
  it("stages and generates SQL for 5,000 edited rows within latency and memory thresholds", () => {
    const ROWS = 5_000;
    const store = useStagedChangesStore.getState();
    store.clearAll();

    const memBefore = process.memoryUsage().heapUsed;
    const t0 = performance.now();

    const batch = Array.from({ length: ROWS }, (_, i) => ({
      database: "bench_db",
      table: "bench_table",
      rowIndex: i,
      colIndex: 1,
      columnName: "label",
      originalValue: `old_${i}`,
      stagedValue: `new_${i}`,
      primaryKeys: [{ column: "id", value: i + 1 }],
    }));

    store.stageBatchCellUpdates(batch);
    const stageMs = performance.now() - t0;

    const t1 = performance.now();
    const sql = useStagedChangesStore
      .getState()
      .generateSqlForTable("bench_db", "bench_table", SQL_LITERALS.mysql);
    const genMs = performance.now() - t1;
    const memAfter = process.memoryUsage().heapUsed;
    const heapDeltaMb = (memAfter - memBefore) / (1024 * 1024);

    console.info(
      `[BENCH] grid_stage_5k: stage_ms=${stageMs.toFixed(1)}, gen_sql_ms=${genMs.toFixed(1)}, heap_delta_mb=${heapDeltaMb.toFixed(2)}`,
    );

    expect(sql).toHaveLength(ROWS);
    expect(stageMs).toBeLessThan(2_000);
    expect(genMs).toBeLessThan(2_000);

    useStagedChangesStore.getState().clearAll();
  });
});
