import { useCallback } from "react";
import { GridCellKind, type GridCell, type Item } from "@glideapps/glide-data-grid";
import type { TableDataResult } from "../../types/database";
import type { StagedCellUpdate } from "../../stores/stagedChangesStore";
import { formatCellDisplay } from "./cellFormat";
import { withEnumValues } from "./enumCells";
import { rowKeyOf } from "./rowIdentity";
import {
  exactNumber,
  isBooleanColumnType,
  isJsonColumnType,
  isNumericColumnType,
  isReadOnlyColumnType,
} from "../../utils/columnTypes";

export interface CellContentParams {
  activeFont: string;
  /** Grid font size; secondary markers (NULL, blobs) are drawn 1px smaller. */
  fontSize: number;
  dataResult: TableDataResult | null;
  displayRows: any[][];
  effectiveColumnNames: string[];
  getRawColIndex: (visualCol: number) => number;
  isEditingAllowed: boolean;
  isLight: boolean;
  stagedDeletedRows: Set<string>;
  /** Primary key columns, used to identify rows (staged changes). */
  activePkColumns: string[];
  stagedUpdatesMap: Map<string, StagedCellUpdate>;
  /** Allowed values of enum columns, by lowercase column name. */
  enumByColumn?: Map<string, string[]>;
}

/**
 * Glide cell supplier: formats each value for the canvas and highlights
 * staged edits and rows marked for deletion.
 */
export function useCellContent({
  activeFont,
  fontSize,
  dataResult,
  displayRows,
  effectiveColumnNames,
  getRawColIndex,
  isEditingAllowed,
  isLight,
  stagedDeletedRows,
  stagedUpdatesMap,
  activePkColumns,
  enumByColumn,
}: CellContentParams) {
  const getBaseCell = useCallback(
    ([col, row]: Item): GridCell => {
      const rowData = displayRows[row];
      const rawColIdx = getRawColIndex(col);
      const colName = effectiveColumnNames[col] || dataResult?.columns[rawColIdx] || "";
      const originalVal = rowData && rawColIdx !== -1 ? rowData[rawColIdx] : null;

      // Check if this cell has a pending staged change
      const rowKey = rowData ? rowKeyOf(rowData, dataResult?.columns, activePkColumns) : "";
      const stagedCell = rowData ? stagedUpdatesMap.get(`${colName}:${rowKey}`) : undefined;
      const isRowDeleted = rowData ? stagedDeletedRows.has(rowKey) : false;

      const value = stagedCell ? stagedCell.stagedValue : originalVal;
      const colType = (rawColIdx !== -1 ? dataResult?.column_types?.[rawColIdx] : "")?.toUpperCase() || "";
      const isReadonly = !isEditingAllowed || isRowDeleted || isReadOnlyColumnType(colType);

      // Style overrides for Staged Changes
      let themeOverride: Record<string, any> | undefined;

      if (isRowDeleted) {
        themeOverride = {
          bgCell: isLight ? "rgba(239, 68, 68, 0.16)" : "rgba(239, 68, 68, 0.22)",
          textDark: isLight ? "#991b1b" : "#f87171",
          baseFontStyle: "line-through 11px monospace",
        };
      } else if (stagedCell) {
        themeOverride = {
          bgCell: isLight ? "rgba(245, 158, 11, 0.22)" : "rgba(245, 158, 11, 0.28)",
          textDark: isLight ? "#92400e" : "#fbbf24",
          baseFontStyle: "bold 11px monospace",
        };
      }

      const isBoolean = isBooleanColumnType(colType);
      const isNumeric =
        !isBoolean && (isNumericColumnType(colType) || typeof originalVal === "number");
      const isJson = isJsonColumnType(colType);

      if (value === null || value === undefined) {
        if (isBoolean && !isRowDeleted && !stagedCell) {
          return {
            kind: GridCellKind.Boolean,
            data: null,
            allowOverlay: false,
            readonly: isReadonly,
            themeOverride,
          };
        }
        return {
          kind: GridCellKind.Text,
          allowOverlay: !isReadonly,
          readonly: isReadonly,
          displayData: "NULL",
          data: "",
          themeOverride: themeOverride || {
            textDark: isLight ? "#8a94a6" : "#8790a3",
            baseFontStyle: `italic ${fontSize - 1}px ${activeFont}`,
          },
        };
      }

      if (isBoolean && !isRowDeleted && !stagedCell) {
        const boolData =
          value === true ||
          value === 1 ||
          value === "1" ||
          String(value).toLowerCase() === "true";
        return {
          kind: GridCellKind.Boolean,
          data: boolData,
          allowOverlay: false,
          readonly: isReadonly,
          themeOverride,
        };
      }

      if (isNumeric && !isRowDeleted) {
        if (value === "") {
          return {
            kind: GridCellKind.Text,
            allowOverlay: !isReadonly,
            readonly: isReadonly,
            displayData: "",
            data: "",
            themeOverride,
          };
        }
        let strVal = typeof value === "string" ? value.trim() : String(value);
        if (/^-?\d+,\d+$/.test(strVal)) {
          strVal = strVal.replace(",", ".");
        } else if (/^-?\d{1,3}(,\d{3})+(\.\d+)?$/.test(strVal)) {
          strVal = strVal.replace(/,/g, "");
        } else if (/^-?\d{1,3}(\.\d{3})+(,\d+)?$/.test(strVal)) {
          strVal = strVal.replace(/\./g, "").replace(",", ".");
        }

        const numVal = typeof value === "number" ? value : exactNumber(strVal);
        if (numVal !== null && !isNaN(numVal)) {
          return {
            kind: GridCellKind.Number,
            data: numVal,
            displayData: strVal,
            contentAlign: "right",
            thousandSeparator: false,
            decimalSeparator: ".",
            allowNegative: true,
            allowOverlay: !isReadonly,
            readonly: isReadonly,
            themeOverride,
          };
        }
      }

      if (value === "") {
        return {
          kind: GridCellKind.Text,
          allowOverlay: !isReadonly,
          readonly: isReadonly,
          displayData: "",
          data: "",
          themeOverride,
        };
      }

      if (value === "NULL") {
        return {
          kind: GridCellKind.Text,
          allowOverlay: !isReadonly,
          readonly: isReadonly,
          displayData: '"NULL"',
          data: "NULL",
          themeOverride: themeOverride || {
            textDark: isLight ? "#0f172a" : "#e2e8f0",
            baseFontStyle: `${fontSize - 1}px ${activeFont}`,
          },
        };
      }

      if (isJson) {
        const { displayData, fullData } = formatCellDisplay(value, true);
        return {
          kind: GridCellKind.Text,
          allowOverlay: !isReadonly,
          readonly: isReadonly,
          displayData,
          data: fullData,
          themeOverride: themeOverride || {
            textDark: isLight ? "#0284c7" : "#38bdf8",
            baseFontStyle: `${fontSize - 1}px ${activeFont}`,
          },
        };
      }

      const { displayData, fullData } = formatCellDisplay(value, false);

      return {
        kind: GridCellKind.Text,
        allowOverlay: !isReadonly,
        readonly: isReadonly,
        displayData,
        data: fullData,
        themeOverride,
      };
    },
    [
      displayRows,
      dataResult,
      effectiveColumnNames,
      getRawColIndex,
      isEditingAllowed,
      stagedUpdatesMap,
      stagedDeletedRows,
      activePkColumns,
      isLight,
      activeFont,
      fontSize,
    ],
  );

  const getCellContent = useCallback(
    (item: Item): GridCell => {
      const cell = getBaseCell(item);
      if (!enumByColumn?.size || cell.kind !== GridCellKind.Text || cell.readonly) return cell;
      const [col] = item;
      const rawColIdx = getRawColIndex(col);
      const colName = effectiveColumnNames[col] || dataResult?.columns[rawColIdx] || "";
      const values = enumByColumn.get(colName.toLowerCase());
      return values ? withEnumValues(cell, values) : cell;
    },
    [getBaseCell, enumByColumn, getRawColIndex, effectiveColumnNames, dataResult],
  );
  return getCellContent;
}
