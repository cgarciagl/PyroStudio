import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, CheckCircle2, ChevronRight, FolderOpen, X } from "lucide-react";
import { SettingRow } from "../settings/controls";
import { iconBtn, secondaryBtn } from "../ui/styles";

/**
 * A folder or file chosen in the system dialog. It cannot be typed: the backend
 * only accepts paths that came from a dialog in this session.
 */
export const PathRow: React.FC<{
  title: string;
  description?: string;
  value: string;
  empty?: string;
  onPick: () => void;
  onClear?: () => void;
  children?: React.ReactNode;
}> = ({ title, description, value, empty, onPick, onClear, children }) => {
  const { t } = useTranslation("backup");
  return (
    <SettingRow
      title={title}
      description={description}
      below={
        <>
          <div className="flex items-center gap-1 text-[11px]">
            <span
              className={`min-w-0 break-all select-text ${value ? "font-mono text-fg" : "text-fg-subtle"}`}
              data-path={title}
            >
              {value || (empty ?? t("common.noFolder"))}
            </span>
            {value && onClear && (
              <button
                type="button"
                className={iconBtn}
                onClick={onClear}
                title={t("common.clear")}
                aria-label={`${t("common.clear")}: ${title}`}
              >
                <X className="w-3 h-3" />
              </button>
            )}
          </div>
          {children}
        </>
      }
    >
      <button type="button" className={secondaryBtn} onClick={onPick} aria-label={`${t("common.choose")} ${title}`}>
        <FolderOpen className="w-3.5 h-3.5" />
        {t("common.choose")}
      </button>
    </SettingRow>
  );
};

/** Options most people leave as they are, closed until asked for. */
export const AdvancedGroup: React.FC<{ title: string; children: React.ReactNode }> = ({ title, children }) => {
  const [open, setOpen] = useState(false);
  return (
    <section data-advanced>
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex items-center gap-1 -ml-1 mb-1.5 py-0.5 pr-2 rounded text-xs font-medium text-fg-muted hover:text-fg"
      >
        <ChevronRight className={`w-3.5 h-3.5 transition-transform ${open ? "rotate-90" : ""}`} />
        {title}
      </button>
      {open && <div className="rounded-lg border border-line bg-raised divide-y divide-line">{children}</div>}
    </section>
  );
};

type Fact = [label: string, value: React.ReactNode] | false | null | undefined | "";

/** Outcome of an operation: a title, its figures and any detail below. */
export const ResultCard: React.FC<{
  ok: boolean;
  title: string;
  facts: Fact[];
  action?: React.ReactNode;
  children?: React.ReactNode;
}> = ({ ok, title, facts, action, children }) => (
  <div role="status" className="rounded-lg border border-line-strong bg-raised p-4 space-y-3 text-xs text-fg" data-result>
    <div className="flex flex-wrap items-center justify-between gap-2 min-h-7">
      <span className="flex items-center gap-2 text-sm font-semibold">
        {ok ? (
          <CheckCircle2 className="w-4 h-4 text-success shrink-0" />
        ) : (
          <AlertCircle className="w-4 h-4 text-warning shrink-0" />
        )}
        {title}
      </span>
      {action}
    </div>
    <dl className="grid grid-cols-[repeat(auto-fill,minmax(120px,1fr))] gap-x-4 gap-y-2.5">
      {facts.map(
        (fact) =>
          fact && (
            <div key={fact[0]} className="min-w-0">
              <dt className="text-[11px] text-fg-muted">{fact[0]}</dt>
              <dd className="break-words select-text">{fact[1]}</dd>
            </div>
          ),
      )}
    </dl>
    {children}
  </div>
);

/** Long value (path, coordinates, identifier) under the figures of a result. */
export const ResultLine: React.FC<{ label: string; children: React.ReactNode }> = ({ label, children }) => (
  <div>
    <div className="text-[11px] text-fg-muted">{label}</div>
    <div className="font-mono text-[11px] break-all select-text">{children}</div>
  </div>
);

export const ProblemList: React.FC<{ title: string; items: string[] }> = ({ title, items }) =>
  items.length === 0 ? null : (
    <div className="border-t border-line pt-3">
      <div className="font-medium text-danger mb-1">{title}</div>
      <ul className="max-h-36 overflow-y-auto space-y-1 font-mono text-[11px] break-all select-text">
        {items.map((item, index) => (
          <li key={index}>{item}</li>
        ))}
      </ul>
    </div>
  );
