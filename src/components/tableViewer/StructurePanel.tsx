import { useTranslation } from "react-i18next";
import { InspectorLoading } from "./InspectorLoading";
import { Edit3, Key, Trash2 } from "lucide-react";
import { dangerGhostBtn, iconBtn, secondaryBtn } from "../ui/styles";
import type { ColumnMetadata } from "../../types/database";

interface StructurePanelProps {
  columns: ColumnMetadata[];
  isLoading: boolean;
  primaryKeyColumns: string[];
  /** Whether the engine can add a primary key in place (not SQLite). */
  canOfferPrimaryKey: boolean;
  onAddPrimaryKey: () => void;
  onEditColumn: (col: ColumnMetadata) => void;
  onDeleteColumn: (name: string) => void;
}

const KEY_LABELS = {
  PRI: "structure.keyPrimary",
  UNI: "structure.keyUnique",
  MUL: "structure.keyIndex",
} as const;

const secondLine = "mt-0.5 text-[11px] text-fg-muted break-words";

/**
 * Column list of a table, with edit / drop per column. Comment, collation and
 * extra go on a second line of the cell they describe; the actions stay in view
 * when the table has to scroll sideways.
 */
export function StructurePanel({
  columns,
  isLoading,
  primaryKeyColumns,
  canOfferPrimaryKey,
  onAddPrimaryKey,
  onEditColumn,
  onDeleteColumn,
}: StructurePanelProps) {
  const { t } = useTranslation("tableViewer");
  if (isLoading) return <InspectorLoading label={t("structure.loading")} />;

  return (
    <div className="space-y-4">
      {primaryKeyColumns.length === 0 && columns.length > 0 && canOfferPrimaryKey && (
        <div className="p-3.5 rounded-lg border border-line bg-raised flex flex-wrap items-center justify-between gap-3 text-xs">
          <div className="flex items-center gap-2.5 flex-1 min-w-[240px]">
            <Key className="w-4 h-4 text-warning shrink-0" />
            <div>
              <span className="font-semibold text-fg">{t("structure.noPkTitle")}</span>
              <p className="text-[11px] text-fg-muted mt-0.5">{t("structure.noPkDesc")}</p>
            </div>
          </div>
          <button type="button" onClick={onAddPrimaryKey} className={secondaryBtn}>
            <Key className="w-3.5 h-3.5" />
            {t("structure.addPkBtn")}
          </button>
        </div>
      )}

      <div className="rounded-lg border border-line bg-surface overflow-x-auto" data-structure-table>
        <table className="w-full text-left text-xs">
          <thead>
            <tr className="border-b border-line bg-raised text-[11px] text-fg-muted select-none whitespace-nowrap">
              <th className="py-2 pl-3 pr-2 w-10 font-medium text-right">#</th>
              <th className="py-2 px-3 font-medium">{t("structure.colName")}</th>
              <th className="py-2 px-3 font-medium">{t("structure.colType")}</th>
              <th className="py-2 px-3 font-medium">{t("structure.key")}</th>
              <th className="py-2 px-3 font-medium">{t("structure.nullable")}</th>
              <th className="py-2 px-3 font-medium">{t("structure.defaultVal")}</th>
              <th className="py-2 px-3 w-20 sticky right-0 bg-raised border-l border-line">
                <span className="sr-only">{t("structure.actions")}</span>
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {columns.map((col) => {
              const keyLabel = KEY_LABELS[col.column_key as keyof typeof KEY_LABELS];
              const hasDefault = col.column_default !== null && col.column_default !== undefined;
              return (
                <tr key={col.name} className="align-top hover:bg-hover transition-colors">
                  <td className="py-2 pl-3 pr-2 text-right font-mono text-[11px] leading-4 text-fg-subtle">
                    {col.ordinal_position}
                  </td>
                  <td className="py-2 px-3 min-w-[130px]">
                    <div className="font-mono font-medium text-fg break-words">{col.name}</div>
                    {col.comment && (
                      <div className={secondLine} title={t("structure.comment")}>
                        {col.comment}
                      </div>
                    )}
                  </td>
                  <td className="py-2 px-3 min-w-[130px] max-w-[320px]">
                    <div className="font-mono text-accent-text break-words">{col.column_type}</div>
                    {(col.collation || col.character_set) && (
                      <div
                        className={`${secondLine} font-mono`}
                        title={t(col.collation ? "structure.collation" : "structure.charset")}
                      >
                        {col.collation || col.character_set}
                      </div>
                    )}
                  </td>
                  <td className="py-2 px-3 whitespace-nowrap text-fg">
                    {keyLabel && (
                      <span className="inline-flex items-center gap-1.5">
                        {col.column_key === "PRI" && <Key className="w-3.5 h-3.5 text-warning shrink-0" />}
                        {t(keyLabel)}
                      </span>
                    )}
                  </td>
                  <td className={`py-2 px-3 ${col.is_nullable ? "text-fg" : "text-fg-muted"}`}>
                    {t(col.is_nullable ? "structure.yes" : "structure.no")}
                  </td>
                  <td className="py-2 px-3 min-w-[110px] max-w-[260px]">
                    {hasDefault ? (
                      <div className="font-mono text-fg break-words">{col.column_default}</div>
                    ) : col.is_nullable ? (
                      <div className="font-mono text-fg-muted italic">NULL</div>
                    ) : (
                      !col.extra && <div className="text-fg-muted">{t("structure.noDefault")}</div>
                    )}
                    {col.extra && (
                      <div
                        className={hasDefault || col.is_nullable ? `${secondLine} font-mono` : "font-mono text-fg-muted break-words"}
                        title={t("structure.extra")}
                      >
                        {col.extra}
                      </div>
                    )}
                  </td>
                  <td className="py-1 px-2 sticky right-0 bg-surface border-l border-line">
                    <div className="flex items-center justify-center gap-0.5">
                      <button
                        type="button"
                        onClick={() => onEditColumn(col)}
                        title={t("structure.editColTitle")}
                        aria-label={`${t("structure.editColTitle")}: ${col.name}`}
                        className={iconBtn}
                      >
                        <Edit3 className="w-3.5 h-3.5" />
                      </button>
                      <button
                        type="button"
                        onClick={() => onDeleteColumn(col.name)}
                        title={t("structure.dropColTitle")}
                        aria-label={`${t("structure.dropColTitle")}: ${col.name}`}
                        className={dangerGhostBtn}
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </div>
  );
}
