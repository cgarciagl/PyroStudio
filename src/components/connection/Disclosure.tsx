import type { ReactNode } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";

interface DisclosureProps {
  title: ReactNode;
  /** Current value, readable while folded. */
  status?: ReactNode;
  open: boolean;
  onToggle: () => void;
  children: ReactNode;
}

/** Foldable group of optional fields; the header always tells their current value. */
export function Disclosure({ title, status, open, onToggle, children }: DisclosureProps) {
  const Chevron = open ? ChevronDown : ChevronRight;
  return (
    <section>
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={open}
        className="w-full flex items-center justify-between gap-3 py-0.5 text-left text-[11px] font-medium text-fg-muted hover:text-fg"
      >
        <span className="flex items-center gap-1.5 shrink-0">
          <Chevron className="w-3.5 h-3.5" />
          {title}
        </span>
        <span className="font-normal truncate">{status}</span>
      </button>
      {open && <div className="mt-2.5 space-y-3 pl-5">{children}</div>}
    </section>
  );
}
