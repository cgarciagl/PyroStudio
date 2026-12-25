import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { DbEngine } from "../../types/database";
import type { ColumnProfile, DataProfile } from "../../types/dataProfile";
import { binFilter, nullFilter, outlierFilter, valueFilter } from "../../utils/profileFilters";
import { ghostBtn, sectionLabel } from "../ui/styles";
import { ProfileBars, type ProfileBar } from "./ProfileBars";
import { formatCount, formatProfileValue, formatShare, showsValues } from "./profileFormat";

interface DataProfilePanelProps {
  profile: DataProfile;
  engine: DbEngine;
  /** Opens the rows that meet a condition; without it nothing is clickable. */
  onShowRows?: (filter: string) => void;
  onChart: (column: string) => void;
}

const linkBtn = "text-xs text-accent-text hover:underline";

/** One row per column, and the detail of the selected one. */
export function DataProfilePanel({ profile, engine, onShowRows, onChart }: DataProfilePanelProps) {
  const { t } = useTranslation("explore");
  const interesting = profile.columns.find((c) => c.histogram.length > 0 && !c.notes.includes("unique"));
  const [selected, setSelected] = useState<string | null>(null);
  const column = profile.columns.find((c) => c.name === selected) ?? interesting ?? profile.columns[0];

  return (
    <div data-profile-panel className="flex-1 min-h-0 flex flex-col lg:flex-row overflow-auto lg:overflow-hidden">
      <div className="lg:flex-1 min-w-0 overflow-x-auto lg:overflow-auto">
        <table className="w-full text-xs">
          <thead className="sticky top-0 z-10 bg-surface text-fg-muted text-left">
            <tr className="border-b border-line">
              <th className="px-3 py-2 font-medium">{t("profile.column")}</th>
              <th className="px-3 py-2 font-medium">{t("profile.distribution")}</th>
              <th className="px-3 py-2 font-medium text-right">{t("profile.nulls")}</th>
              <th className="px-3 py-2 font-medium text-right">{t("profile.distinct")}</th>
              <th className="px-3 py-2 font-medium">{t("profile.note")}</th>
              <th className="px-3 py-2 font-medium">{t("profile.range")}</th>
            </tr>
          </thead>
          <tbody>
            {profile.columns.map((c) => (
              <ProfileRow
                key={c.name}
                column={c}
                rows={profile.rows}
                active={c === column}
                onSelect={() => setSelected(c.name)}
              />
            ))}
          </tbody>
        </table>
      </div>
      {column && (
        <ColumnDetail
          key={column.name}
          column={column}
          rows={profile.rows}
          engine={engine}
          onShowRows={onShowRows}
          onChart={onChart}
        />
      )}
    </div>
  );
}

function ProfileRow({
  column,
  rows,
  active,
  onSelect,
}: {
  column: ColumnProfile;
  rows: number;
  active: boolean;
  onSelect: () => void;
}) {
  const { t } = useTranslation("explore");
  const bars = showsValues(column) ? column.top_values : column.histogram;
  const top = column.top_values[0];
  const range = showsValues(column)
    ? t("profile.topValue", { value: top.value, percent: formatShare(top.count, rows - column.nulls) })
    : column.min !== null
      ? t("profile.rangeValue", { min: formatProfileValue(column.min), max: formatProfileValue(column.max) })
      : column.kind === "other"
        ? t("profile.presenceOnly")
        : column.kind === "empty"
          ? "—"
          : t("profile.varied");
  return (
    <tr
      onClick={onSelect}
      data-active={active || undefined}
      className={`border-b border-line cursor-pointer transition-colors ${active ? "bg-elevated" : "hover:bg-hover"}`}
    >
      <td className={`px-3 py-2 border-l-2 ${active ? "border-l-accent" : "border-l-transparent"}`}>
        <button type="button" onClick={onSelect} aria-pressed={active} className="block text-left max-w-[10rem]">
          <span className="block font-mono font-medium text-fg truncate" title={column.name}>{column.name}</span>
          <span className="block font-mono text-[11px] text-fg-subtle truncate" title={column.data_type}>
            {column.data_type}
          </span>
        </button>
      </td>
      <td className="px-3 py-2">
        {bars.length > 0 ? (
          <ProfileBars bars={bars.map(({ count }) => ({ count, title: "" }))} active={active} />
        ) : (
          <span className="text-fg-subtle">{t("profile.noChart")}</span>
        )}
      </td>
      <td className="px-3 py-2 text-right tabular-nums whitespace-nowrap">
        {t("profile.percent", { value: formatShare(column.nulls, rows) })}
        <span aria-hidden="true" className="block mt-1 ml-auto w-14 h-[3px] bg-line">
          <span className="block h-full bg-warning" style={{ width: `${rows ? (column.nulls / rows) * 100 : 0}%` }} />
        </span>
      </td>
      <td className="px-3 py-2 text-right tabular-nums" title={column.approximate ? t("profile.approximate") : undefined}>
        {column.distinct === null ? "—" : `${column.approximate ? "≈ " : ""}${formatCount(column.distinct)}`}
      </td>
      <td className="px-3 py-2 text-fg-muted whitespace-nowrap">
        {column.notes.map((note) => (
          <span key={note} className="flex items-center gap-1.5">
            <span
              aria-hidden="true"
              className={`w-1.5 h-1.5 rounded-full ${note === "unique" ? "bg-fg-subtle" : "bg-warning"}`}
            />
            {t(`profile.notes_${note}`)}
          </span>
        ))}
      </td>
      <td className="px-3 py-2 font-mono text-[11px] text-fg-muted">
        <span className="block max-w-[16rem] truncate" title={range}>{range}</span>
      </td>
    </tr>
  );
}

function ColumnDetail({
  column,
  rows,
  engine,
  onShowRows,
  onChart,
}: {
  column: ColumnProfile;
  rows: number;
  engine: DbEngine;
  onShowRows?: (filter: string) => void;
  onChart: (column: string) => void;
}) {
  const { t } = useTranslation("explore");
  const show = (filter: string | null) => (filter && onShowRows ? () => onShowRows(filter) : undefined);
  const bars: ProfileBar[] = column.histogram.map((bin) => ({
    count: bin.count,
    title: t("profile.binTitle", {
      from: formatProfileValue(bin.from),
      to: formatProfileValue(bin.to),
      rows: formatCount(bin.count),
    }),
    onClick: show(binFilter(engine, column, bin)),
  }));
  const last = column.histogram[column.histogram.length - 1];
  const facts: [string, string][] =
    column.min === null
      ? []
      : [
          [t("profile.min"), formatProfileValue(column.min)],
          [t("profile.max"), formatProfileValue(column.max)],
          ...(column.mean !== null
            ? ([
                [t("profile.mean"), formatProfileValue(column.mean)],
                [t("profile.stdDev"), formatProfileValue(column.std_dev)],
              ] as [string, string][])
            : []),
          [
            t("profile.middleHalf"),
            t("profile.rangeValue", { min: formatProfileValue(column.p25), max: formatProfileValue(column.p75) }),
          ],
          [t("profile.p95"), formatProfileValue(column.p95)],
        ];
  const { outliers } = column;
  const present = rows - column.nulls;

  return (
    <aside
      data-profile-detail
      className="lg:w-80 shrink-0 border-t lg:border-t-0 lg:border-l border-line bg-raised p-4 lg:overflow-y-auto space-y-4 text-xs"
    >
      <div className="flex items-center justify-between gap-2">
        <h2 className="font-mono text-sm font-semibold text-fg truncate" title={column.name}>{column.name}</h2>
        {column.kind !== "other" && column.kind !== "empty" && (
          <button type="button" className={ghostBtn} onClick={() => onChart(column.name)}>{t("profile.chart")}</button>
        )}
      </div>

      {bars.length > 1 && (
        <div>
          <ProfileBars bars={bars} className="h-32 w-full border-b border-line-strong" />
          <div className="flex justify-between gap-2 mt-1 text-[11px] text-fg-muted tabular-nums">
            <span>{formatProfileValue(column.histogram[0].from)}</span>
            <span className="text-fg">{t("profile.median", { value: formatProfileValue(column.median) })}</span>
            <span>{formatProfileValue(last.to)}</span>
          </div>
          {onShowRows && <p className="mt-1 text-[11px] text-fg-subtle">{t("profile.clickBar")}</p>}
        </div>
      )}

      {facts.length > 0 && (
        <section>
          <h3 className={sectionLabel}>{t("profile.summary")}</h3>
          <dl className="mt-2 grid grid-cols-2 gap-x-3 gap-y-2.5">
            {facts.map(([label, value]) => (
              <div key={label} className="min-w-0">
                <dt className="text-[11px] text-fg-muted">{label}</dt>
                <dd className="font-mono text-fg break-words">{value}</dd>
              </div>
            ))}
          </dl>
        </section>
      )}

      {outliers && (
        <section>
          <h3 className={sectionLabel}>{t("profile.outliers")}</h3>
          <p className="mt-1.5 text-fg">
            {t(
              outliers.below !== null && outliers.above !== null
                ? "profile.outliersBoth"
                : outliers.above !== null
                  ? "profile.outliersAbove"
                  : "profile.outliersBelow",
              {
                rows: formatCount(outliers.count),
                percent: formatShare(outliers.count, present),
                below: formatProfileValue(outliers.below),
                above: formatProfileValue(outliers.above),
              },
            )}
          </p>
          {onShowRows && (
            <button type="button" className={`mt-1 ${linkBtn}`} onClick={show(outlierFilter(engine, column))}>
              {t("profile.showRows")}
            </button>
          )}
        </section>
      )}

      {column.top_values.length > 0 && (
        <section>
          <h3 className={sectionLabel}>{t("profile.frequent")}</h3>
          <ul className="mt-1.5 space-y-0.5">
            {column.top_values.map((item) => {
              const onClick = show(valueFilter(engine, column, item));
              const title = t("profile.valueTitle", { value: item.value, rows: formatCount(item.count) });
              const content = (
                <>
                  <span
                    aria-hidden="true"
                    className="absolute inset-y-0 left-0 bg-hover rounded-sm"
                    style={{ width: `${(item.count / column.top_values[0].count) * 100}%` }}
                  />
                  <span className="relative truncate font-mono text-fg">
                    {item.value.trim() ? item.value : JSON.stringify(item.value)}
                    {item.truncated && "…"}
                  </span>
                  <span className="relative shrink-0 tabular-nums text-fg-muted">
                    {t("profile.percent", { value: formatShare(item.count, present) })}
                  </span>
                </>
              );
              const row = "relative w-full flex items-center justify-between gap-2 px-1.5 py-1 text-left";
              return (
                <li key={item.value}>
                  {onClick ? (
                    <button type="button" className={`${row} hover:text-accent-text`} onClick={onClick} title={title}>
                      {content}
                    </button>
                  ) : (
                    <div className={row} title={title}>{content}</div>
                  )}
                </li>
              );
            })}
          </ul>
        </section>
      )}

      {column.nulls > 0 && (
        <section>
          <h3 className={sectionLabel}>{t("profile.nullRows")}</h3>
          <p className="mt-1.5 text-fg">
            {t("profile.nullCount", { rows: formatCount(column.nulls), percent: formatShare(column.nulls, rows) })}
          </p>
          {onShowRows && (
            <button type="button" className={`mt-1 ${linkBtn}`} onClick={show(nullFilter(engine, column))}>
              {t("profile.showRows")}
            </button>
          )}
        </section>
      )}
    </aside>
  );
}
