import type { PrimaryKeyCondition } from "../types/database";
import { isIntegerColumnType, isNumericColumnType } from "./columnTypes";
import i18n from "../i18n";

export interface ParsedPasteCell {
  col: number;
  row: number;
  columnName: string;
  originalValue: any;
  proposedValue: any;
  isPk: boolean;
  typeWarning?: string;
  primaryKeys: PrimaryKeyCondition[];
}

export interface PasteValidationResult {
  totalCells: number;
  affectedRowsCount: number;
  changes: ParsedPasteCell[];
  errors: string[];
  warnings: string[];
  pkColumnsAffected: string[];
}

/**
 * Coerces a raw clipboard string value according to SQL semantics:
 * - "\N" -> null
 * - Literal quoted strings e.g. '"NULL"' -> 'NULL'
 * - '""' -> ''
 * - "NULL" (case insensitive) -> null
 * - Unquoted string -> trimmed string
 */
export const coercePasteValue = (raw: string): any => {
  const trimmed = raw.trim();

  // Explicit NULL markers
  if (trimmed === "\\N" || trimmed.toUpperCase() === "NULL") {
    return null;
  }

  // Quoted literals: preserve quotes unwrapped
  if (
    (trimmed.startsWith('"') && trimmed.endsWith('"') && trimmed.length >= 2) ||
    (trimmed.startsWith("'") && trimmed.endsWith("'") && trimmed.length >= 2)
  ) {
    return trimmed.slice(1, -1);
  }

  return raw;
};

/**
 * Standardizes numeric strings by ensuring dot decimal separator and no thousands separators:
 * - "1234,56" -> "1234.56"
 * - "1,234,567.89" -> "1234567.89"
 * - "1.234.567,89" -> "1234567.89"
 */
export const standardizeNumericString = (val: string): string => {
  const trimmed = val.trim();
  if (!trimmed) return trimmed;
  if (/^-?\d+,\d+$/.test(trimmed)) {
    return trimmed.replace(",", ".");
  }
  if (/^-?\d{1,3}(,\d{3})+(\.\d+)?$/.test(trimmed)) {
    return trimmed.replace(/,/g, "");
  }
  if (/^-?\d{1,3}(\.\d{3})+(,\d+)?$/.test(trimmed)) {
    return trimmed.replace(/\./g, "").replace(",", ".");
  }
  return trimmed;
};

/**
 * Validates a value against an expected SQL column type
 */
export const checkTypeCompatibility = (
  value: any,
  colType?: string,
): string | undefined => {
  if (value === null || value === undefined || !colType) return undefined;
  const upperType = colType.toUpperCase();

  // Integer types
  if (isIntegerColumnType(upperType)) {
    const rawStr = typeof value === "string" ? standardizeNumericString(value) : String(value);
    const num = Number(rawStr);
    if (isNaN(num) || !Number.isInteger(num)) {
      return i18n.t("dataGrid:runtime.paste.notInteger", { value: String(value), type: colType });
    }
  }

  // Decimal / Float / Double / Numeric
  if (isNumericColumnType(upperType) && !isIntegerColumnType(upperType)) {
    const rawStr = typeof value === "string" ? standardizeNumericString(value) : String(value);
    const num = Number(rawStr);
    if (isNaN(num)) {
      return i18n.t("dataGrid:runtime.paste.notNumber", { value: String(value), type: colType });
    }
  }

  // Date / Datetime
  if (upperType.includes("DATE") || upperType.includes("TIME")) {
    const str = String(value).trim();
    if (str !== "" && isNaN(Date.parse(str)) && !/^\d{4}-\d{2}-\d{2}/.test(str)) {
      return i18n.t("dataGrid:runtime.paste.dateMismatch", { value: String(value), type: colType });
    }
  }

  return undefined;
};

/**
 * Parses and validates a 2D matrix of values pasted at target [col, row].
 */
export const parseClipboardMatrix = ({
  targetCol,
  targetRow,
  matrix,
  columns,
  columnTypes,
  rawColumns,
  displayRows,
  activePkColumns,
  hasPrimaryKey,
  isEditingAllowed,
}: {
  targetCol: number;
  targetRow: number;
  matrix: readonly (readonly string[])[];
  columns: string[];
  columnTypes?: string[];
  rawColumns?: string[];
  displayRows: any[][];
  activePkColumns: string[];
  hasPrimaryKey: boolean;
  isEditingAllowed: boolean;
}): PasteValidationResult => {
  const errors: string[] = [];
  const warnings: string[] = [];
  const changes: ParsedPasteCell[] = [];
  const affectedRowsSet = new Set<number>();
  const pkColumnsAffectedSet = new Set<string>();

  if (!isEditingAllowed) {
    errors.push(i18n.t("dataGrid:runtime.paste.blocked"));
    return {
      totalCells: 0,
      affectedRowsCount: 0,
      changes: [],
      errors,
      warnings,
      pkColumnsAffected: [],
    };
  }

  if (targetRow < 0 || targetCol < 0 || matrix.length === 0) {
    errors.push(i18n.t("dataGrid:runtime.paste.invalidTarget"));
    return {
      totalCells: 0,
      affectedRowsCount: 0,
      changes: [],
      errors,
      warnings,
      pkColumnsAffected: [],
    };
  }

  const targetRawColumns = rawColumns || columns;
  const rawLowerCols = targetRawColumns.map((c) => c.toLowerCase());

  for (let r = 0; r < matrix.length; r++) {
    const gridRow = targetRow + r;
    if (gridRow >= displayRows.length) {
      warnings.push(
        i18n.t("dataGrid:runtime.paste.truncated", { n: matrix.length - r }),
      );
      break;
    }

    const rowData = displayRows[gridRow];
    if (!rowData) continue;

    // Snapshot original primary keys for this row
    const primaryKeys: PrimaryKeyCondition[] = [];
    let validRowPk = true;

    if (hasPrimaryKey) {
      for (const pkCol of activePkColumns) {
        const pkIdx = rawLowerCols.indexOf(pkCol.toLowerCase());
        if (pkIdx === -1) {
          validRowPk = false;
          break;
        }
        const pkVal = rowData[pkIdx];
        if (pkVal === undefined || pkVal === null) {
          validRowPk = false;
          break;
        }
        primaryKeys.push({ column: pkCol, value: pkVal });
      }
    } else {
      for (let idx = 0; idx < targetRawColumns.length; idx++) {
        primaryKeys.push({
          column: targetRawColumns[idx],
          value: rowData[idx] ?? null,
        });
      }
    }

    if (!validRowPk) {
      warnings.push(
        i18n.t("dataGrid:runtime.paste.rowSkipped", { row: gridRow + 1 }),
      );
      continue;
    }

    const rowValues = matrix[r];
    for (let c = 0; c < rowValues.length; c++) {
      const gridCol = targetCol + c;
      if (gridCol >= columns.length) {
        // Exceeded available columns in table, ignore trailing clipboard columns
        continue;
      }

      const colName = columns[gridCol];
      const colType = columnTypes?.[gridCol];
      const isPk = activePkColumns.includes(colName);
      if (isPk) {
        pkColumnsAffectedSet.add(colName);
      }

      const rawColIdx = rawLowerCols.indexOf(colName.toLowerCase());
      const originalVal = rawColIdx !== -1 ? rowData[rawColIdx] : rowData[gridCol];

      let proposedVal = coercePasteValue(rowValues[c]);
      const upperColType = colType?.toUpperCase() || "";
      const isColNumeric = isNumericColumnType(upperColType);
      if (isColNumeric && typeof proposedVal === "string") {
        proposedVal = standardizeNumericString(proposedVal);
      }

      const typeWarning = checkTypeCompatibility(proposedVal, colType);
      if (typeWarning) {
        warnings.push(i18n.t("dataGrid:runtime.paste.typeWarning", { row: gridRow + 1, column: colName, warning: typeWarning }));
      }

      changes.push({
        col: gridCol,
        row: gridRow,
        columnName: colName,
        originalValue: originalVal,
        proposedValue: proposedVal,
        isPk,
        typeWarning,
        primaryKeys,
      });

      affectedRowsSet.add(gridRow);
    }
  }

  const pkColumnsAffected = Array.from(pkColumnsAffectedSet);
  if (pkColumnsAffected.length > 0) {
    warnings.unshift(
      i18n.t("dataGrid:runtime.paste.pkOverwrite", { columns: pkColumnsAffected.join(", ") }),
    );
  }

  return {
    totalCells: changes.length,
    affectedRowsCount: affectedRowsSet.size,
    changes,
    errors,
    warnings,
    pkColumnsAffected,
  };
};

