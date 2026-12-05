import React, { useEffect, useRef, useState } from "react";
import {
  GridCellKind,
  type GridCell,
  type ProvideEditorCallback,
  type ProvideEditorComponent,
  type TextCell,
} from "@glideapps/glide-data-grid";
import { enumValuesOf } from "./enumCells";

type EditorProps = {
  readonly value: TextCell;
  readonly onFinishedEditing: (newValue?: TextCell, movement?: readonly [-1 | 0 | 1, -1 | 0 | 1]) => void;
};

/**
 * List of an enum column's values: arrows move, Enter or a click picks,
 * Escape cancels. The values come from the cell (see `withEnumValues`).
 */
export const EnumCellEditor: React.FC<EditorProps> = ({ value, onFinishedEditing }) => {
  const values = enumValuesOf(value) ?? [];
  const [selected, setSelected] = useState(values.includes(value.data) ? value.data : values[0]);
  const listRef = useRef<HTMLSelectElement>(null);
  useEffect(() => listRef.current?.focus(), []);

  const pick = (choice: string) =>
    onFinishedEditing({ ...value, data: choice, displayData: choice }, [0, 0]);

  return (
    <select
      ref={listRef}
      size={Math.min(Math.max(values.length, 2), 8)}
      value={selected}
      onChange={(e) => setSelected(e.target.value)}
      onClick={(e) => {
        const target = e.target as HTMLElement;
        if (target instanceof HTMLOptionElement) pick(target.value);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === "Tab") {
          e.preventDefault();
          e.stopPropagation();
          pick(selected);
        } else if (e.key === "Escape") {
          e.stopPropagation();
          onFinishedEditing(undefined);
        }
      }}
      className="min-w-[160px] max-w-[320px] bg-surface text-fg text-xs font-mono border border-line rounded outline-hidden"
      data-enum-editor
    >
      {values.map((option) => (
        <option key={option} value={option} className="px-2 py-0.5">
          {option}
        </option>
      ))}
    </select>
  );
};

/** Glide editor hook: enum cells get the list, every other cell its usual editor. */
export const provideEnumEditor: ProvideEditorCallback<GridCell> = (cell) => {
  if (cell.kind !== GridCellKind.Text || !enumValuesOf(cell)) return undefined;
  return {
    // Glide types the editor for any cell; this one only receives text cells.
    editor: EnumCellEditor as unknown as ProvideEditorComponent<GridCell>,
    disablePadding: true,
    disableStyling: true,
  };
};
