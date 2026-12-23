import { useEffect, useRef, type KeyboardEvent } from "react";
import type { LucideIcon } from "lucide-react";
import { menuIcon, menuItem, menuSeparator } from "../ui/styles";
import { MENU_MARGIN, useFittedMenu } from "../ui/useFittedMenu";

export interface MenuAction {
  id: string;
  label: string;
  icon: LucideIcon;
  danger?: boolean;
  run: () => void;
}

export interface ExplorerMenuState {
  x: number;
  y: number;
  title?: string;
  /** Kind of object, shown next to its name. */
  badge?: string;
  /** null draws a separator. */
  items: (MenuAction | null)[];
  /** Button that opened the menu: it closes it by itself. */
  anchor?: HTMLElement;
}

/** Floating menu of the explorer, for right clicks and for the "New" button. */
export function ExplorerMenu({ menu, onClose }: { menu: ExplorerMenuState; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useFittedMenu(ref, menu.x, menu.y, { canUseColumns: false });

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    ref.current?.querySelector<HTMLElement>("[role=menuitem]")?.focus({ preventScroll: true });
    const onMouseDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (!ref.current?.contains(target) && !menu.anchor?.contains(target)) onClose();
    };
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key !== "Escape") return;
      onClose();
      previous?.focus({ preventScroll: true });
    };
    window.addEventListener("mousedown", onMouseDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [menu, onClose]);

  const moveFocus = (e: KeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const items = [...(ref.current?.querySelectorAll<HTMLElement>("[role=menuitem]") ?? [])];
    const step = e.key === "ArrowDown" ? 1 : -1;
    const next = items.indexOf(document.activeElement as HTMLElement) + step;
    items[(next + items.length) % items.length]?.focus();
  };

  return (
    <div
      ref={ref}
      role="menu"
      data-explorer-menu
      onKeyDown={moveFocus}
      onContextMenu={(e) => e.preventDefault()}
      style={{ top: menu.y, left: menu.x, visibility: "hidden", maxHeight: `calc(100vh - ${MENU_MARGIN * 2}px)` }}
      className="fixed z-50 min-w-[200px] overflow-y-auto bg-raised border border-line shadow-modal rounded-lg py-1 text-xs text-fg select-none"
    >
      {menu.title && (
        <div className="px-3 py-1 mb-1 border-b border-line flex items-center justify-between gap-3 text-[11px] text-fg-muted">
          <span className="truncate max-w-[180px] font-mono">{menu.title}</span>
          <span>{menu.badge}</span>
        </div>
      )}
      {menu.items.map((item, i) =>
        item === null ? (
          <div key={`separator-${i}`} className={menuSeparator} />
        ) : (
          <button
            key={item.id}
            type="button"
            role="menuitem"
            data-menu-item={item.id}
            onClick={() => {
              onClose();
              item.run();
            }}
            className={`${menuItem} focus:outline-none focus-visible:bg-hover ${item.danger ? "text-danger" : ""}`}
          >
            <item.icon className={item.danger ? "w-3.5 h-3.5 shrink-0" : menuIcon} />
            <span>{item.label}</span>
          </button>
        ),
      )}
    </div>
  );
}
