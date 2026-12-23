import type { KeyboardEvent, MouseEvent, ReactNode } from "react";
import { ChevronDown, ChevronRight, Plus } from "lucide-react";
import { useTranslation } from "react-i18next";

const TREE_ROW = "[data-tree-row]";

/**
 * Keyboard use of the tree: arrows move between visible rows, Enter or Space opens one,
 * and Right/Left unfold and fold groups. Goes on the element that holds the rows.
 */
export function handleTreeKeyDown(e: KeyboardEvent<HTMLElement>) {
  const row = e.target as HTMLElement;
  if (!row.matches(TREE_ROW)) return;
  const rows = [...e.currentTarget.querySelectorAll<HTMLElement>(TREE_ROW)];
  const index = rows.indexOf(row);
  const isOpen = row.getAttribute("aria-expanded");
  switch (e.key) {
    case "ArrowDown":
      rows[index + 1]?.focus();
      break;
    case "ArrowUp":
      rows[index - 1]?.focus();
      break;
    case "ArrowRight":
    case "ArrowLeft":
      if (isOpen === (e.key === "ArrowRight" ? "false" : "true")) row.querySelector<HTMLElement>("[data-tree-toggle]")?.click();
      break;
    case "Enter":
    case " ":
      row.click();
      break;
    default:
      return;
  }
  e.preventDefault();
}

const focusRing = "focus:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-accent";

interface TreeItemProps {
  icon: ReactNode;
  label: string;
  title?: string;
  isActive?: boolean;
  /** Extra text after the name. */
  detail?: ReactNode;
  /** Right side of the row: counts, status, hover actions. */
  trailing?: ReactNode;
  onOpen: () => void;
  onMenu?: (e: MouseEvent) => void;
}

/** One object of the tree. */
export function TreeItem({ icon, label, title, isActive, detail, trailing, onOpen, onMenu }: TreeItemProps) {
  return (
    <div
      role="treeitem"
      data-tree-row
      tabIndex={-1}
      aria-selected={!!isActive}
      title={title}
      onClick={onOpen}
      onContextMenu={onMenu}
      className={`group flex items-center justify-between gap-1 px-1.5 py-0.5 rounded text-[11px] cursor-pointer transition-colors ${focusRing} ${
        isActive ? "bg-hover text-fg border-l-2 border-accent pl-1" : "text-fg-muted hover:bg-hover hover:text-fg"
      }`}
    >
      <span className="flex items-center gap-1.5 min-w-0">
        {icon}
        <span className="truncate font-mono">{label}</span>
        {detail}
      </span>
      {trailing && <span className="flex items-center gap-1 shrink-0">{trailing}</span>}
    </div>
  );
}

interface TreeGroupProps {
  id: string;
  icon: ReactNode;
  label: string;
  count: number;
  isOpen: boolean;
  onToggle: () => void;
  /** Opens the object browser; without it the whole header folds and unfolds. */
  onBrowse?: () => void;
  browseTitle?: string;
  onCreate?: () => void;
  createTitle?: string;
  children: ReactNode;
}

/** Foldable group of objects of one kind. */
export function TreeGroup(props: TreeGroupProps) {
  const { id, icon, label, count, isOpen, onToggle, onBrowse, browseTitle, onCreate, createTitle, children } = props;
  const { t } = useTranslation("shell");
  const Chevron = isOpen ? ChevronDown : ChevronRight;
  return (
    <div data-tree-group={id}>
      <div
        role="treeitem"
        data-tree-row
        tabIndex={0}
        aria-expanded={isOpen}
        aria-selected={false}
        title={browseTitle}
        onClick={onBrowse ?? onToggle}
        className={`group flex items-center gap-1.5 px-1.5 py-1 rounded text-[11px] text-fg-muted hover:text-fg hover:bg-hover cursor-pointer ${focusRing}`}
      >
        <span
          data-tree-toggle
          onClick={(e) => {
            e.stopPropagation();
            onToggle();
          }}
          title={isOpen ? t("sidebar.collapse") : t("sidebar.expand")}
          className="p-0.5 hover:text-fg"
        >
          <Chevron className="w-3 h-3" />
        </span>
        {icon}
        <span className="flex-1 min-w-0 truncate font-medium">
          {label} <span className="font-normal">{count}</span>
        </span>
        {onCreate && (
          <button
            type="button"
            tabIndex={-1}
            onClick={(e) => {
              e.stopPropagation();
              onCreate();
            }}
            title={createTitle}
            aria-label={createTitle}
            className="p-0.5 rounded opacity-0 group-hover:opacity-100 hover:bg-surface"
          >
            <Plus className="w-3 h-3" />
          </button>
        )}
      </div>
      {isOpen && <div role="group" className="ml-3 pl-1.5 mt-0.5 border-l border-line space-y-0.5">{children}</div>}
    </div>
  );
}
