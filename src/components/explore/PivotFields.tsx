import { useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { Calendar, Check, ChevronDown, Hash, Type, X } from "lucide-react";
import type { ExploreColumn } from "../../utils/exploreChart";
import {
  defaultZone,
  fieldId,
  operationsOf,
  PIVOT_UNITS,
  placeField,
  removeField,
  type PivotLayout,
  type PivotSpot,
  type PivotZone,
} from "../../utils/pivot";
import { menuSeparator, sectionLabel } from "../ui/styles";
import { useFittedMenu } from "../ui/useFittedMenu";
import { fieldLabel, measureLabel } from "./pivotFormat";

const ZONES: PivotZone[] = ["rows", "columns", "values"];
const DROP_HINTS = { rows: "pivot.dropRows", columns: "pivot.dropColumns", values: "pivot.dropValues" } as const;
const KIND_ICONS = { number: Hash, date: Calendar, text: Type };
/** Movement that turns a click into a drag, in px. */
const DRAG_DISTANCE = 4;

interface Drag {
  column: ExploreColumn;
  label: string;
  from?: PivotSpot;
  x: number;
  y: number;
  over: PivotSpot | null;
}

interface PivotFieldsProps {
  columns: ExploreColumn[];
  layout: PivotLayout;
  onChange: (layout: PivotLayout) => void;
}

/** Columns of the table and the three areas they are dragged to. */
export function PivotFields({ columns, layout, onChange }: PivotFieldsProps) {
  const { t } = useTranslation("explore");
  const [menu, setMenu] = useState<{ spot: PivotSpot; x: number; y: number } | null>(null);
  const { drag, start, wasDragged } = usePivotDrag((column, to, from) => {
    if (to) onChange(placeField(layout, column, to, from));
    else if (from) onChange(removeField(layout, from));
  });
  const columnOf = (name: string): ExploreColumn => columns.find((c) => c.name === name) ?? { name, kind: "text" };
  const used = useMemo(
    () => new Set([...layout.rows, ...layout.columns, ...layout.values].map((f) => f.column)),
    [layout],
  );

  const chips = (zone: PivotZone) =>
    zone === "values"
      ? layout.values.map((v) => ({ id: `${v.column} ${v.operation}`, name: v.column, label: measureLabel(v, t) }))
      : layout[zone].map((f) => ({ id: fieldId(f), name: f.column, label: fieldLabel(f, t) }));

  return (
    <div data-pivot-fields className="h-full min-h-0 flex flex-col text-xs select-none">
      <div className="px-3 pt-2.5 pb-1">
        <div className={sectionLabel}>{t("pivot.fields")}</div>
        <p className="text-[11px] text-fg-subtle">{t("pivot.fieldHint")}</p>
      </div>
      <ul className="shrink min-h-[5rem] max-h-[45%] overflow-y-auto px-1.5 pb-1">
        {columns.map((column) => {
          const Icon = KIND_ICONS[column.kind];
          return (
            <li key={column.name}>
              <button
                type="button"
                data-pivot-field={column.name}
                title={column.name}
                onPointerDown={(e) => start(e, { column, label: column.name })}
                onClick={() => {
                  if (wasDragged()) return;
                  const zone = defaultZone(column);
                  onChange(placeField(layout, column, { zone, index: layout[zone].length }));
                }}
                className="w-full flex items-center gap-2 px-1.5 py-1 rounded-md text-left text-fg hover:bg-hover touch-none cursor-grab"
              >
                <Icon className="w-3.5 h-3.5 shrink-0 text-fg-muted" />
                <span className="flex-1 truncate">{column.name}</span>
                {used.has(column.name) && <Check className="w-3.5 h-3.5 shrink-0 text-accent-text" />}
              </button>
            </li>
          );
        })}
      </ul>
      <div className="flex-1 min-h-0 overflow-y-auto border-t border-line px-3 py-2 space-y-2.5">
        {ZONES.map((zone) => {
          const items = chips(zone);
          const isOver = drag?.over?.zone === zone;
          const marker = <div className="h-0.5 rounded bg-accent" />;
          return (
            <div key={zone}>
              <div className={`${sectionLabel} mb-1`}>{t(`pivot.${zone}`)}</div>
              <div
                data-pivot-zone={zone}
                className={`min-h-[2.75rem] rounded-md border border-dashed p-1 space-y-1 transition-colors ${
                  isOver ? "border-accent bg-accent-soft" : "border-line-strong"
                }`}
              >
                {items.map((item, index) => {
                  const spot = { zone, index };
                  const isMoving = drag?.from?.zone === zone && drag.from.index === index;
                  return (
                    <div key={item.id}>
                      {isOver && drag.over!.index === index && marker}
                      <div
                        data-pivot-chip={item.name}
                        className={`flex items-center rounded border border-line bg-raised text-fg ${isMoving ? "opacity-40" : ""}`}
                      >
                        <button
                          type="button"
                          aria-haspopup="menu"
                          aria-label={t("pivot.options", { field: item.label })}
                          title={item.label}
                          onPointerDown={(e) => start(e, { column: columnOf(item.name), label: item.label, from: spot })}
                          onClick={(e) => {
                            if (wasDragged()) return;
                            const box = e.currentTarget.getBoundingClientRect();
                            setMenu({ spot, x: box.left, y: box.bottom + 2 });
                          }}
                          className="flex-1 min-w-0 flex items-center gap-1 pl-2 py-1 text-left touch-none cursor-grab"
                        >
                          <span className="truncate">{item.label}</span>
                          <ChevronDown className="w-3 h-3 shrink-0 text-fg-muted" />
                        </button>
                        <button
                          type="button"
                          aria-label={t("pivot.removeField", { field: item.label })}
                          onClick={() => onChange(removeField(layout, spot))}
                          className="p-1 text-fg-muted hover:text-fg"
                        >
                          <X className="w-3 h-3" />
                        </button>
                      </div>
                    </div>
                  );
                })}
                {isOver && drag.over!.index >= items.length && marker}
                {!items.length && <p className="px-1 py-1.5 text-[11px] text-fg-subtle">{t(DROP_HINTS[zone])}</p>}
              </div>
            </div>
          );
        })}
      </div>
      {menu && (
        <ChipMenu
          {...menu}
          layout={layout}
          columnOf={columnOf}
          onChange={onChange}
          onClose={() => setMenu(null)}
        />
      )}
      {drag &&
        createPortal(
          <div
            className="fixed z-50 pointer-events-none px-2 py-1 rounded border border-accent bg-raised text-fg text-xs shadow-pop"
            style={{ left: drag.x + 10, top: drag.y + 8 }}
          >
            {drag.label}
          </div>,
          document.body,
        )}
    </div>
  );
}

/**
 * Drag with pointer events: the drag and drop of the browser does not reach the page
 * in the Windows app, where the window takes it to receive files.
 */
function usePivotDrag(onDrop: (column: ExploreColumn, to: PivotSpot | null, from?: PivotSpot) => void) {
  const [drag, setDrag] = useState<Drag | null>(null);
  const drop = useRef(onDrop);
  drop.current = onDrop;
  const dragged = useRef(false);
  const stop = useRef<(() => void) | null>(null);
  useEffect(() => () => stop.current?.(), []);

  const start = (event: ReactPointerEvent, item: Pick<Drag, "column" | "label" | "from">) => {
    if (event.button !== 0) return;
    stop.current?.();
    dragged.current = false;
    const [startX, startY] = [event.clientX, event.clientY];
    let current: Drag | null = null;
    const move = (e: PointerEvent) => {
      if (!current && Math.hypot(e.clientX - startX, e.clientY - startY) < DRAG_DISTANCE) return;
      e.preventDefault();
      dragged.current = true;
      current = { ...item, x: e.clientX, y: e.clientY, over: spotAt(e.clientX, e.clientY) };
      setDrag(current);
    };
    const finish = () => {
      stop.current?.();
      if (current) drop.current(current.column, current.over, current.from);
      // Its click comes right away, if at all.
      setTimeout(() => (dragged.current = false));
    };
    const cancel = () => stop.current?.();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && current) cancel();
    };
    stop.current = () => {
      stop.current = null;
      setDrag(null);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", onKey);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", onKey);
  };
  /** The click that ends a drag is not a click. */
  const wasDragged = () => dragged.current;
  return { drag, start, wasDragged };
}

function spotAt(x: number, y: number): PivotSpot | null {
  const area = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-pivot-zone]");
  if (!area) return null;
  const chips = [...area.querySelectorAll("[data-pivot-chip]")].map((chip) => chip.getBoundingClientRect());
  return { zone: area.dataset.pivotZone as PivotZone, index: chips.filter((box) => box.top + box.height / 2 < y).length };
}

interface ChipMenuProps {
  spot: PivotSpot;
  x: number;
  y: number;
  layout: PivotLayout;
  columnOf: (name: string) => ExploreColumn;
  onChange: (layout: PivotLayout) => void;
  onClose: () => void;
}

function ChipMenu({ spot, x, y, layout, columnOf, onChange, onClose }: ChipMenuProps) {
  const { t } = useTranslation("explore");
  const ref = useRef<HTMLDivElement>(null);
  useFittedMenu(ref, x, y, { canUseColumns: false });
  const items = layout[spot.zone];
  const item = items[spot.index];

  useEffect(() => {
    const opener = document.activeElement as HTMLElement | null;
    ref.current?.querySelector<HTMLElement>("button")?.focus();
    const outside = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Element)) onClose();
    };
    document.addEventListener("mousedown", outside);
    return () => {
      document.removeEventListener("mousedown", outside);
      if (opener?.isConnected) opener.focus();
    };
    // Only when it opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (!item) return null;
  const column = columnOf(item.column);
  const replace = (change: object) =>
    onChange({ ...layout, [spot.zone]: items.map((f, i) => (i === spot.index ? { ...f, ...change } : f)) });
  const others = [...layout.rows, ...layout.columns].filter((f) => f !== item && f.column === item.column);
  const choices: { id: string; label: string; isActive: boolean; choose: () => void }[] =
    "operation" in item
      ? item.column
        ? operationsOf(column)
            .filter((o) => o === item.operation || !layout.values.some((v) => v.column === item.column && v.operation === o))
            .map((operation) => ({
              id: operation,
              label: t(`pivot.op_${operation}`),
              isActive: item.operation === operation,
              choose: () => replace({ operation }),
            }))
        : []
      : item.unit
        ? PIVOT_UNITS.filter((unit) => !others.some((f) => f.unit === unit)).map((unit) => ({
            id: unit,
            label: t(`pivot.unit_${unit}`),
            isActive: item.unit === unit,
            choose: () => replace({ unit }),
          }))
        : [];
  const moveTo = (to: PivotSpot) => onChange(placeField(layout, column, to, spot));
  const entries = [
    ...ZONES.filter((zone) => zone !== spot.zone).map((zone) => ({
      id: zone,
      label: t("pivot.moveTo", { zone: t(`pivot.${zone}`) }),
      choose: () => moveTo({ zone, index: layout[zone].length }),
    })),
    ...(spot.index > 0
      ? [{ id: "up", label: t("pivot.moveUp"), choose: () => moveTo({ zone: spot.zone, index: spot.index - 1 }) }]
      : []),
    ...(spot.index < items.length - 1
      ? [{ id: "down", label: t("pivot.moveDown"), choose: () => moveTo({ zone: spot.zone, index: spot.index + 2 }) }]
      : []),
    { id: "remove", label: t("pivot.remove"), choose: () => onChange(removeField(layout, spot)) },
  ];
  const entryClass = "w-full px-3 py-1 text-left flex items-center gap-2 text-fg hover:bg-hover focus:bg-hover focus:outline-none";

  return createPortal(
    <div
      ref={ref}
      role="menu"
      data-pivot-menu
      style={{ visibility: "hidden" }}
      className="fixed z-50 min-w-[190px] py-1 rounded-lg border border-line bg-raised shadow-pop text-xs"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
        if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
        e.preventDefault();
        const buttons = [...e.currentTarget.querySelectorAll("button")];
        const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
        buttons[(at + (e.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length].focus();
      }}
    >
      {choices.length > 0 && (
        <>
          <div className={`${sectionLabel} px-3 py-1`}>
            {t(spot.zone === "values" ? "pivot.operation" : "pivot.groupBy")}
          </div>
          {choices.map((choice) => (
            <button
              key={choice.id}
              type="button"
              role="menuitemradio"
              aria-checked={choice.isActive}
              className={entryClass}
              onClick={() => {
                choice.choose();
                onClose();
              }}
            >
              <Check className={`w-3.5 h-3.5 shrink-0 text-accent-text ${choice.isActive ? "" : "invisible"}`} />
              {choice.label}
            </button>
          ))}
          <div className={menuSeparator} />
        </>
      )}
      {entries.map((entry) => (
        <button
          key={entry.id}
          type="button"
          role="menuitem"
          className={entryClass}
          onClick={() => {
            entry.choose();
            onClose();
          }}
        >
          {entry.label}
        </button>
      ))}
    </div>,
    document.body,
  );
}
