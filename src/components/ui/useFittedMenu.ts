import { useLayoutEffect, useState, type RefObject } from "react";

/** Minimum gap between a floating menu and the window edges, in px. */
export const MENU_MARGIN = 10;

/**
 * Places a floating menu at (x, y) keeping it fully on screen, and reports whether it
 * should switch to a two-column layout: when its single-column height does not fit
 * the window (laptops, small or split screens) and there is room for a wider menu.
 *
 * The menu must start hidden (`visibility: hidden`); the hook reveals it once placed.
 * It opens upward when there is no room below the pointer.
 */
export function useFittedMenu(
  ref: RefObject<HTMLElement | null>,
  x: number,
  y: number,
  options: { minTwoColumnWidth?: number; canUseColumns?: boolean } = {},
): { twoColumns: boolean } {
  const { minTwoColumnWidth = 440, canUseColumns = true } = options;
  const [twoColumns, setTwoColumns] = useState(false);

  // A new position is a new opening: start again from one column.
  useLayoutEffect(() => {
    setTwoColumns(false);
  }, [x, y]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const available = window.innerHeight - MENU_MARGIN * 2;
    const roomForColumns = window.innerWidth - MENU_MARGIN * 2 >= minTwoColumnWidth;
    if (!twoColumns && canUseColumns && roomForColumns && el.scrollHeight > available) {
      setTwoColumns(true); // re-render in columns, then place it
      return;
    }
    const { width, height } = el.getBoundingClientRect();
    const top = y + height + MENU_MARGIN <= window.innerHeight ? y : y - height;
    el.style.left = `${Math.max(MENU_MARGIN, Math.min(x, window.innerWidth - width - MENU_MARGIN))}px`;
    el.style.top = `${Math.max(MENU_MARGIN, Math.min(top, window.innerHeight - height - MENU_MARGIN))}px`;
    el.style.visibility = "visible";
  }, [ref, x, y, twoColumns, canUseColumns, minTwoColumnWidth]);

  return { twoColumns };
}
