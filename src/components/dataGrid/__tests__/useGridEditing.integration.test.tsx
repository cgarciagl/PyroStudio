// @vitest-environment jsdom
import { describe, it, expect, beforeEach, vi } from "vitest";
import { act } from "react";
import {
  CompactSelection,
  GridCellKind,
  type EditableGridCell,
  type GridSelection,
} from "@glideapps/glide-data-grid";
import { renderHook } from "../../../test/renderHook";
import { useGridEditing } from "../useGridEditing";
import { useStagedChangesStore } from "../../../stores/stagedChangesStore";
import { dbService } from "../../../services/tauriDb";
import { SQL_LITERALS } from "../../../services/sqlLiterals";
import type { TableDataResult } from "../../../types/database";

function makeBaseParams(
  overrides: Partial<Parameters<typeof useGridEditing>[0]> = {},
): Parameters<typeof useGridEditing>[0] {
  const dataResult: TableDataResult = {
    columns: ["id", "name"],
    column_types: ["INT", "VARCHAR(100)"],
    rows: [
      [1, "Ana"],
      [2, "Luis"],
    ],
    total_rows: 2,
    limit: 100,
    offset: 0,
    execution_time_ms: 1,
  };
  const store = useStagedChangesStore.getState();
  return {
    database: "app_db",
    table: "users",
    dataResult,
    setDataResult: vi.fn(),
    displayRows: dataResult.rows,
    effectiveColumnNames: ["id", "name"],
    getRawColIndex: (visualCol: number) => visualCol,
    activePkColumns: ["id"],
    hasPrimaryKey: true,
    isEditingAllowed: true,
    noPrimaryKeyMode: "use_all_columns",
    dialect: SQL_LITERALS.mysql,
    gridSelection: undefined,
    setGridSelection: vi.fn(),
    selectedCell: { col: 1, row: 0 },
    setSelectedCell: vi.fn(),
    selectedRowIndex: 0,
    setSelectedRowIndex: vi.fn(),
    pendingPasteValidation: null,
    setPendingPasteValidation: vi.fn(),
    setCellContextMenu: vi.fn(),
    setIsApplyingStaged: vi.fn(),
    setIsCopySubmenuOpen: vi.fn(),
    setIsNewRecordModalOpen: vi.fn(),
    setSaveStatus: vi.fn(),
    lastMousePosRef: { current: { x: 0, y: 0 } },
    loadData: vi.fn(async () => {}),
    onRefresh: undefined,
    pageOffset: 0,
    pageSize: 100,
    stagedChangeCount: 0,
    stageCellUpdate: store.stageCellUpdate,
    stageBatchCellUpdates: store.stageBatchCellUpdates,
    stageBatchRowDeletes: store.stageBatchRowDeletes,
    clearTableChanges: store.clearTableChanges,
    generateSqlForTable: store.generateSqlForTable,
    ...overrides,
  };
}

describe("useGridEditing + useRecordActions integration", () => {
  beforeEach(() => {
    useStagedChangesStore.getState().clearAll();
  });

  it("keeps dataResult.rows pristine across repeated PK edits and delete", () => {
    const params = makeBaseParams();
    const { result } = renderHook((p) => useGridEditing(p), { initialProps: params });

    act(() => {
      result.current.onCellEdited([0, 0], {
        kind: GridCellKind.Number,
        data: 2,
      } as EditableGridCell);
    });
    act(() => {
      result.current.onCellEdited([0, 0], {
        kind: GridCellKind.Number,
        data: 3,
      } as EditableGridCell);
    });

    // Original row data must never be mutated in place
    expect(params.dataResult!.rows[0][0]).toBe(1);

    const updateSql = useStagedChangesStore.getState().generateSqlForTable("app_db", "users");
    expect(updateSql).toEqual([
      "UPDATE `app_db`.`users` SET `id` = 3 WHERE `id` = 1 LIMIT 1;",
    ]);

    // Deleting the same row must still target original PK id = 1, never id = 2 or 3
    act(() => {
      result.current.handleStageDeleteRow(0);
    });
    const deleteSql = useStagedChangesStore.getState().generateSqlForTable("app_db", "users");
    expect(deleteSql).toEqual([
      "DELETE FROM `app_db`.`users` WHERE `id` = 1 LIMIT 1;",
    ]);
  });

  it("saves EditRecordModal with raw indices even when columns are reordered and allows reverting staged values", async () => {
    // Visual order is ["name", "id"] while raw order is ["id", "name"]
    const params = makeBaseParams({
      effectiveColumnNames: ["name", "id"],
      getRawColIndex: (visualCol: number) => (visualCol === 0 ? 1 : 0),
    });
    const { result } = renderHook((p) => useGridEditing(p), { initialProps: params });

    // Edit literal string "NULL" via handleSaveRow (must stay string "NULL", not SQL NULL)
    await act(async () => {
      await result.current.handleSaveRow([1, "NULL"]);
    });
    const sql1 = useStagedChangesStore.getState().generateSqlForTable("app_db", "users");
    expect(sql1).toEqual([
      "UPDATE `app_db`.`users` SET `name` = 'NULL' WHERE `id` = 1 LIMIT 1;",
    ]);

    // Reverting back to original value "Ana" via EditRecordModal unstages the change
    await act(async () => {
      await result.current.handleSaveRow([1, "Ana"]);
    });
    expect(useStagedChangesStore.getState().getTableChanges("app_db", "users")).toEqual([]);
  });

  it("copies staged values when effectiveDisplayRows is provided", () => {
    const params = makeBaseParams({
      effectiveDisplayRows: [
        [1, "Ana-Edited"],
        [2, "Luis"],
      ],
      selectedCell: { col: 1, row: 0 },
    });
    const { result } = renderHook((p) => useGridEditing(p), { initialProps: params });

    const matrix = result.current.getSelectedDataMatrix();
    expect(matrix.columns).toEqual(["name"]);
    expect(matrix.rows).toEqual([["Ana-Edited"]]);
  });

  it("clears gridSelection, selectedRowIndex, and selectedCell after staging row deletes via handleStageDeleteRow", () => {
    const rowSelection: GridSelection = {
      columns: CompactSelection.empty(),
      rows: CompactSelection.fromSingleSelection([0, 2]),
      current: undefined,
    };
    const params = makeBaseParams({ gridSelection: rowSelection });
    const { result } = renderHook((p) => useGridEditing(p), { initialProps: params });

    act(() => {
      result.current.handleStageDeleteRow(null);
    });

    expect(params.setSelectedRowIndex).toHaveBeenCalledWith(null);
    expect(params.setSelectedCell).toHaveBeenCalledWith(null);
    expect(params.setGridSelection).toHaveBeenCalledTimes(1);
    const cleared = (params.setGridSelection as ReturnType<typeof vi.fn>).mock.calls[0][0] as GridSelection;
    expect(cleared).toBeDefined();
    expect(cleared.rows.length).toBe(0);
    expect(cleared.columns.length).toBe(0);
    expect(cleared.current).toBeUndefined();
  });

  it("clears selection when deleting selected rows via keyboard handleDelete", () => {
    const rowSelection: GridSelection = {
      columns: CompactSelection.empty(),
      rows: CompactSelection.fromSingleSelection([0, 2]),
      current: undefined,
    };
    const params = makeBaseParams({ gridSelection: rowSelection });
    const { result } = renderHook((p) => useGridEditing(p), { initialProps: params });

    act(() => {
      result.current.handleDelete(rowSelection);
    });

    expect(params.setSelectedRowIndex).toHaveBeenCalledWith(null);
    expect(params.setSelectedCell).toHaveBeenCalledWith(null);
    const cleared = (params.setGridSelection as ReturnType<typeof vi.fn>).mock.calls[0][0] as GridSelection;
    expect(cleared.rows.length).toBe(0);
    expect(cleared.columns.length).toBe(0);
    expect(cleared.current).toBeUndefined();
  });

  it("clears selection when applying or discarding staged changes", async () => {
    const execSpy = vi
      .spyOn(dbService, "executeConfirmedTransaction")
      .mockResolvedValue(undefined as never);

    try {
      const rowSelection: GridSelection = {
        columns: CompactSelection.empty(),
        rows: CompactSelection.fromSingleSelection(0),
        current: undefined,
      };
      const params = makeBaseParams({ gridSelection: rowSelection, stagedChangeCount: 1 });
      const { result } = renderHook((p) => useGridEditing(p), { initialProps: params });

      act(() => {
        result.current.handleStageDeleteRow(0);
      });
      (params.setGridSelection as ReturnType<typeof vi.fn>).mockClear();
      (params.setSelectedRowIndex as ReturnType<typeof vi.fn>).mockClear();
      (params.setSelectedCell as ReturnType<typeof vi.fn>).mockClear();

      await act(async () => {
        await result.current.handleApplyStagedChanges();
      });

      expect(execSpy).toHaveBeenCalledTimes(1);
      expect(params.setSelectedRowIndex).toHaveBeenCalledWith(null);
      expect(params.setSelectedCell).toHaveBeenCalledWith(null);
      const clearedAfterApply = (params.setGridSelection as ReturnType<typeof vi.fn>).mock.calls[0][0] as GridSelection;
      expect(clearedAfterApply.rows.length).toBe(0);
      expect(clearedAfterApply.current).toBeUndefined();

      (params.setGridSelection as ReturnType<typeof vi.fn>).mockClear();
      act(() => {
        result.current.handleDiscardStagedChanges();
      });
      const clearedAfterDiscard = (params.setGridSelection as ReturnType<typeof vi.fn>).mock.calls[0][0] as GridSelection;
      expect(clearedAfterDiscard.rows.length).toBe(0);
      expect(clearedAfterDiscard.current).toBeUndefined();
    } finally {
      execSpy.mockRestore();
    }
  });

  it("preserves staged edits and deletions if apply fails, and clears all on discard", async () => {
    const execSpy = vi
      .spyOn(dbService, "executeConfirmedTransaction")
      .mockRejectedValue(new Error("connection lost"));

    try {
      const params = makeBaseParams({ dialect: SQL_LITERALS.postgres });
      const { result } = renderHook((p) => useGridEditing(p), { initialProps: params });

      act(() => {
        result.current.onCellEdited([1, 0], {
          kind: GridCellKind.Text,
          data: "Ana Maria",
          displayData: "Ana Maria",
        } as EditableGridCell);
        result.current.handleStageDeleteRow(1);
      });

      const stagedBefore = useStagedChangesStore.getState().generateSqlForTable("app_db", "users");
      expect(stagedBefore.length).toBe(2);

      await act(async () => {
        await result.current.handleApplyStagedChanges();
      });

      // Failed transaction must NOT discard the user's staged changes
      const stagedAfterFailure = useStagedChangesStore.getState().generateSqlForTable("app_db", "users");
      expect(stagedAfterFailure).toEqual(stagedBefore);

      // Explicit discard clears all staged updates and deletions
      act(() => {
        result.current.handleDiscardStagedChanges();
      });
      expect(useStagedChangesStore.getState().generateSqlForTable("app_db", "users")).toEqual([]);
    } finally {
      execSpy.mockRestore();
    }
  });
});
