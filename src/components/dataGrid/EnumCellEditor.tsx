import React, { useEffect, useRef, useState } from "react";
import {
  GridCellKind,
  type GridCell,
  type ProvideEditorCallback,
  type ProvideEditorComponent,
  type TextCell,
} from "@glideapps/glide-data-grid";
import { Check } from "lucide-react";
import { enumValuesOf } from "./enumCells";

type EditorProps = {
  readonly value: TextCell;
  readonly target: { width: number };
  readonly onFinishedEditing: (newValue?: TextCell, movement?: readonly [-1 | 0 | 1, -1 | 0 | 1]) => void;
};

/**
 * List of an enum column's values: arrows move, Enter or a click picks,
 * Escape cancels. The values come from the cell (see `withEnumValues`).
 */
export const EnumCellEditor: React.FC<EditorProps> = ({ value, target, onFinishedEditing }) => {
  const values = enumValuesOf(value) ?? [];
  const current = values.indexOf(value.data);
  const [active, setActive] = useState(Math.max(current, 0));
  const listRef = useRef<HTMLDivElement>(null);
  useEffect(() => listRef.current?.focus(), []);
  useEffect(() => {
    listRef.current?.querySelector(`[data-index="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const pick = (index: number) => {
    const choice = values[index];
    if (choice === undefined) return;
    onFinishedEditing({ ...value, data: choice, displayData: choice }, [0, 0]);
  };

  return (
    <div
      ref={listRef}
      role="listbox"
      tabIndex={0}
      aria-activedescendant={`enum-option-${active}`}
      style={{ minWidth: Math.max(target.width, 160) }}
      className="max-w-[360px] max-h-[240px] overflow-y-auto py-1 bg-surface border border-line rounded-md shadow-pop text-xs text-fg outline-hidden"
      onKeyDown={(e) => {
        if (e.key === "ArrowDown") setActive((i) => Math.min(i + 1, values.length - 1));
        else if (e.key === "ArrowUp") setActive((i) => Math.max(i - 1, 0));
        else if (e.key === "Home") setActive(0);
        else if (e.key === "End") setActive(values.length - 1);
        else if (e.key === "Enter" || e.key === "Tab") pick(active);
        else if (e.key === "Escape") onFinishedEditing(undefined);
        else return;
        e.preventDefault();
        e.stopPropagation();
      }}
      data-enum-editor
    >
      {values.map((option, index) => (
        <div
          key={option}
          id={`enum-option-${index}`}
          role="option"
          aria-selected={index === current}
          data-index={index}
          onMouseEnter={() => setActive(index)}
          onMouseDown={(e) => {
            e.preventDefault();
            pick(index);
          }}
          className={`px-2.5 py-1 flex items-center gap-2 cursor-pointer ${index === active ? "bg-hover" : ""}`}
        >
          <Check className={`w-3.5 h-3.5 shrink-0 ${index === current ? "text-accent-text" : "invisible"}`} />
          <span className="truncate">{option}</span>
        </div>
      ))}
    </div>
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
