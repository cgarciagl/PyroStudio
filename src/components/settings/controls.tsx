import React from "react";
import { selectClass } from "../ui/styles";
import { foldText } from "./searchText";

/** Marks the parts of `text` that match the current search. */
export function Highlight({ text, query }: { text: string; query?: string }) {
  const q = foldText(query?.trim() ?? "");
  const at = q ? foldText(text).indexOf(q) : -1;
  if (at < 0) return <>{text}</>;
  const chars = Array.from(text);
  return (
    <>
      {chars.slice(0, at).join("")}
      <mark className="rounded-sm bg-accent/30 text-fg">{chars.slice(at, at + q.length).join("")}</mark>
      {chars.slice(at + q.length).join("")}
    </>
  );
}

interface SettingRowProps {
  title: React.ReactNode;
  description?: React.ReactNode;
  /** Shown next to the title when the value differs from the original one. */
  badge?: React.ReactNode;
  /** The control, always on the right. */
  children?: React.ReactNode;
  /** Full-width content under the row (long inputs, chips…). */
  below?: React.ReactNode;
}

/** One setting: name and explanation on the left, control on the right. */
export function SettingRow({ title, description, badge, children, below }: SettingRowProps) {
  return (
    <div className="px-4 py-3 space-y-2.5" data-setting-row>
      <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 min-h-8">
        <div className="flex-1 min-w-[200px]">
          <div className="text-xs font-medium text-fg">
            {title}
            {badge}
          </div>
          {description && <div className="text-[11px] text-fg-muted mt-0.5 leading-snug">{description}</div>}
        </div>
        {children && <div className="shrink-0 max-w-full">{children}</div>}
      </div>
      {below}
    </div>
  );
}

/** Rows that belong together, with an optional heading. */
export function SettingGroup({ title, description, children }: { title?: React.ReactNode; description?: React.ReactNode; children: React.ReactNode }) {
  return (
    <section>
      {title && <h4 className="text-xs font-medium text-fg-muted mb-1.5">{title}</h4>}
      {description && <p className="text-[11px] text-fg-muted mb-2 leading-snug">{description}</p>}
      <div className="rounded-lg border border-line bg-raised divide-y divide-line">{children}</div>
    </section>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative block disabled:opacity-50 w-9 h-5 rounded-full border transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent ${
        checked ? "bg-accent-solid border-accent-solid" : "bg-line-strong border-line-strong"
      }`}
    >
      <span
        className={`absolute top-px left-px w-4 h-4 rounded-full bg-white shadow-sm transition-transform ${checked ? "translate-x-4" : ""}`}
      />
    </button>
  );
}

export interface Option<T extends string | number | boolean> {
  value: T;
  label: string;
}

/** Two to four short, mutually exclusive choices. */
export function Segmented<T extends string | number | boolean>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: Option<T>[];
  onChange: (value: T) => void;
  label: string;
}) {
  return (
    <div role="group" aria-label={label} className="inline-flex rounded-md border border-line-strong bg-canvas p-0.5">
      {options.map((o) => (
        <button
          key={String(o.value)}
          type="button"
          aria-pressed={o.value === value}
          onClick={() => o.value !== value && onChange(o.value)}
          className={`px-2.5 py-1 rounded text-xs whitespace-nowrap border transition-colors disabled:opacity-50 ${
            o.value === value
              ? "bg-elevated border-line-strong text-fg font-medium"
              : "border-transparent text-fg-muted hover:text-fg"
          }`}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function SelectControl<T extends string | number>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: Option<T>[];
  onChange: (value: T) => void;
  label: string;
}) {
  return (
    <select
      aria-label={label}
      value={String(value)}
      onChange={(e) => {
        const next = options.find((o) => String(o.value) === e.target.value);
        if (next) onChange(next.value);
      }}
      className={`${selectClass} min-w-32`}
    >
      {options.map((o) => (
        <option key={String(o.value)} value={String(o.value)}>
          {o.label}
        </option>
      ))}
    </select>
  );
}
