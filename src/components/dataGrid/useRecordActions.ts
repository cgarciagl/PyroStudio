import { rowKeyOf } from "./rowIdentity";
import {
  Item,
  EditableGridCell,
} from "@glideapps/glide-data-grid";
import type {
  PrimaryKeyCondition,
} from "../../types/database";
import { dbService } from "../../services/tauriDb";
import { useUIStore } from "../../stores/uiStore";
import {
  type StagedCellUpdate,
  type StagedRowDelete,
  areValuesEqual,
  useStagedChangesStore,
} from "../../stores/stagedChangesStore";
import {
  standardizeNumericString,
} from "../../utils/pasteParser";
import {
  formatCellForSql,
} from "../../utils/formatCopy";

import { qualifiedTable } from "../../services/sqlLiterals";





import type { GridEditingParams } from "./useGridEditing";
import { isNumericColumnType } from "../../utils/columnTypes";
import { errorText } from "../../utils/errors";
import { wholeRowKey } from "../../utils/rowKeys";
import i18n from "../../i18n";
export type RecordActionsParams = Pick<
  GridEditingParams,
  | "activePkColumns"
  | "clearTableChanges"
  | "dataResult"
  | "database"
  | "dialect"
  | "displayRows"
  | "generateSqlForTable"
  | "hasPrimaryKey"
  | "isEditingAllowed"
  | "loadData"
  | "onRefresh"
  | "pageOffset"
  | "pageSize"
  | "selectedRowIndex"
  | "setIsApplyingStaged"
  | "setIsNewRecordModalOpen"
  | "setSaveStatus"
  | "stageBatchRowDeletes"
  | "stagedChangeCount"
  | "table"
> & {
  clearSelection: () => void;
  getSelectedRowIndices: (contextRow?: number | null) => number[];
  onCellEdited: (cell: Item, newValue: EditableGridCell) => Promise<void>;
};

/**
 * Row-level actions: stage row deletions, save or create a record and apply
 * or discard every staged change of the table.
 */
export function useRecordActions({
  activePkColumns,
  clearSelection,
  clearTableChanges,
  dataResult,
  database,
  dialect,
  displayRows,
  generateSqlForTable,
  getSelectedRowIndices,
  hasPrimaryKey,
  isEditingAllowed,
  loadData,
  onRefresh,
  pageOffset,
  pageSize,
  selectedRowIndex,
  setIsApplyingStaged,
  setIsNewRecordModalOpen,
  setSaveStatus,
  stageBatchRowDeletes,
  stagedChangeCount,
  table,
}: RecordActionsParams) {
  // Stage Row Deletion for all selected rows instead of deleting immediately
  const handleStageDeleteRow = (contextRow?: number | null) => {
    if (!dataResult) return;

    if (!isEditingAllowed) {
      useUIStore.getState().showAlert({
        title: i18n.t("dataGrid:runtime.blockedTitle"),
        message: i18n.t("dataGrid:runtime.blockedModify"),
        variant: "warning",
        icon: "alert",
      });
      return;
    }

    const rowIndices = getSelectedRowIndices(contextRow);
    if (rowIndices.length === 0) return;

    const lowerCols = dataResult.columns.map((c) => c.toLowerCase());

    if (hasPrimaryKey) {
      for (const pkCol of activePkColumns) {
        const pkIdx = lowerCols.indexOf(pkCol.toLowerCase());
        if (pkIdx === -1) {
          useUIStore.getState().showAlert({
            title: i18n.t("dataGrid:runtime.missingColumnTitle"),
            message: i18n.t("dataGrid:runtime.missingPkInResults", { column: pkCol }),
            variant: "danger",
            icon: "alert",
          });
          return;
        }
      }
    }

    const changesToStage: Omit<StagedRowDelete, "type">[] = [];

    for (const rIdx of rowIndices) {
      const currentRow = displayRows[rIdx];
      if (!currentRow) continue;

      const primaryKeys: PrimaryKeyCondition[] = [];
      if (hasPrimaryKey) {
        for (const pkCol of activePkColumns) {
          const pkIdx = lowerCols.indexOf(pkCol.toLowerCase());
          const pkVal = currentRow[pkIdx];
          primaryKeys.push({ column: pkCol, value: pkVal });
        }
      } else {
        primaryKeys.push(...wholeRowKey(dataResult.columns, currentRow, dataResult.column_types));
      }

      changesToStage.push({
        database,
        table,
        rowIndex: rIdx,
        rowKey: rowKeyOf(currentRow, dataResult.columns, activePkColumns),
        originalRow: currentRow,
        primaryKeys,
        hasPrimaryKey,
      });
    }

    if (changesToStage.length > 0) {
      stageBatchRowDeletes(changesToStage);
      clearSelection();

      setSaveStatus({
        success: true,
        message:
          changesToStage.length === 1
            ? i18n.t("dataGrid:runtime.rowMarkedForDelete", { row: rowIndices[0] + 1 })
            : i18n.t("dataGrid:runtime.rowsMarkedForDelete", { n: changesToStage.length }),
      });
      setTimeout(() => setSaveStatus(null), 3000);
    }
  };

  // Save complete row from EditRecordModal
  const handleSaveRow = async (updatedRow: any[]) => {
    if (selectedRowIndex === null || !dataResult || !displayRows[selectedRowIndex]) return;
    const rowData = displayRows[selectedRowIndex];
    const lowerCols = dataResult.columns.map((c) => c.toLowerCase());

    const primaryKeys: PrimaryKeyCondition[] = [];
    if (hasPrimaryKey) {
      for (const pkCol of activePkColumns) {
        const pkIdx = lowerCols.indexOf(pkCol.toLowerCase());
        if (pkIdx === -1 || rowData[pkIdx] === undefined || rowData[pkIdx] === null) {
          return;
        }
        primaryKeys.push({ column: pkCol, value: rowData[pkIdx] });
      }
    } else {
      primaryKeys.push(...wholeRowKey(dataResult.columns, rowData, dataResult.column_types));
    }

    const rk = rowKeyOf(rowData, dataResult.columns, activePkColumns);
    const existingStagedCols = new Set(
      useStagedChangesStore
        .getState()
        .getTableChanges(database, table)
        .filter((ch) => ch.type === "cell_update" && (ch.rowKey ?? `idx:${ch.rowIndex}`) === rk)
        .map((ch) => (ch.type === "cell_update" ? ch.columnName : "")),
    );
    const updates: Omit<StagedCellUpdate, "type">[] = [];
    for (let c = 0; c < dataResult.columns.length; c++) {
      const colName = dataResult.columns[c];
      const oldVal = rowData[c];
      const newVal = updatedRow[c];
      if (!areValuesEqual(oldVal, newVal) || existingStagedCols.has(colName)) {
        updates.push({
          database,
          table,
          rowIndex: selectedRowIndex,
          rowKey: rk,
          colIndex: c,
          columnName: colName,
          originalValue: oldVal,
          stagedValue: newVal,
          primaryKeys,
        });
      }
    }
    if (updates.length > 0) {
      useStagedChangesStore.getState().stageBatchCellUpdates(updates);
    }
  };

  // Create new record
  const handleCreateRecord = async (newRowValues: any[]) => {
    if (!database || !table) {
      throw new Error(i18n.t("dataGrid:runtime.noInsertTarget"));
    }

    const rawCols = dataResult?.columns || [];
    const colsToInsert: string[] = [];
    const valsToInsert: string[] = [];

    for (let i = 0; i < rawCols.length; i++) {
      const colName = rawCols[i];
      let val = newRowValues[i];

      const isPk = activePkColumns.includes(colName);
      if (isPk && (val === null || val === undefined || val === "")) {
        continue;
      }

      const colType = (dataResult?.column_types?.[i] || "").toUpperCase();
      const isColNumeric = isNumericColumnType(colType);
      if (isColNumeric && typeof val === "string") {
        val = standardizeNumericString(val);
      }

      colsToInsert.push(dialect.quoteIdentifier(colName));
      valsToInsert.push(formatCellForSql(val, dialect));
    }

    if (colsToInsert.length === 0) {
      throw new Error(i18n.t("dataGrid:runtime.noInsertValues"));
    }

    const insertSql = `INSERT INTO ${qualifiedTable(dialect, database, table)} (${colsToInsert.join(", ")}) VALUES (${valsToInsert.join(", ")});`;

    try {
      await dbService.executeConfirmedQuery(insertSql, database);
      setSaveStatus({
        success: true,
        message: i18n.t("dataGrid:runtime.inserted", { table }),
      });
      setTimeout(() => setSaveStatus(null), 3500);
      setIsNewRecordModalOpen(false);

      if (onRefresh) {
        onRefresh();
      } else {
        await loadData(pageOffset, pageSize);
      }
    } catch (err: unknown) {
      const msg = errorText(err, i18n.t("dataGrid:runtime.insertFailed"));
      throw new Error(msg);
    }
  };

  // Apply all staged changes transaccationally to MariaDB/MySQL
  const handleApplyStagedChanges = async () => {
    if (stagedChangeCount === 0) return;
    setIsApplyingStaged(true);

    try {
      // Inside the try (#48): a failure generating the SQL must not leave
      // isApplyingStaged stuck on true and the Apply button disabled forever.
      const appliedCount = stagedChangeCount;
      const sqlStatements = generateSqlForTable(database, table, dialect);
      await dbService.executeConfirmedTransaction(database, sqlStatements);
      clearTableChanges(database, table);
      clearSelection();
      setSaveStatus({
        success: true,
        message: i18n.t("dataGrid:runtime.applied", { n: appliedCount, database, table }),
      });
      setTimeout(() => setSaveStatus(null), 4000);
      // Reload fresh data from table
      await loadData(pageOffset, pageSize);
    } catch (err: unknown) {
      const msg = errorText(err, i18n.t("dataGrid:runtime.applyFailed"));
      setSaveStatus({
        success: false,
        message: i18n.t("dataGrid:runtime.txError", { message: msg }),
      });
      setTimeout(() => setSaveStatus(null), 7000);
    } finally {
      setIsApplyingStaged(false);
    }
  };

  // Discard local staged changes and reload table
  const handleDiscardStagedChanges = () => {
    clearTableChanges(database, table);
    clearSelection();
    setSaveStatus({
      success: true,
      message: i18n.t("dataGrid:runtime.discarded"),
    });
    setTimeout(() => setSaveStatus(null), 3000);
    loadData(pageOffset, pageSize);
  };

  return {
    handleStageDeleteRow,
    handleSaveRow,
    handleCreateRecord,
    handleApplyStagedChanges,
    handleDiscardStagedChanges,
  };
}
