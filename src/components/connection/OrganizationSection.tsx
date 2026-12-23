import { useState } from "react";
import { useTranslation } from "react-i18next";
import { inputCls, labelCls } from "./formConstants";
import { Disclosure } from "./Disclosure";
import { folderNames, normalizeFolder } from "../../utils/connectionFolders";
import type { ConnectionForm } from "./useConnectionForm";

/** Folder of the connection and read-only mode. */
export function OrganizationSection({ savedProfiles, readOnly, setReadOnly, folder, setFolder }: Pick<ConnectionForm, "savedProfiles" | "readOnly" | "setReadOnly" | "folder" | "setFolder">) {
  const { t } = useTranslation("connection");
  const [open, setOpen] = useState(false);
  const status = [normalizeFolder(folder) ?? t("general.folderPlaceholder"), readOnly ? t("general.readOnly") : ""];

  return (
    <Disclosure title={t("general.organizationTitle")} status={status.filter(Boolean).join(" · ")} open={open} onToggle={() => setOpen(!open)}>
      <div className="space-y-1">
        <label className={labelCls}>{t("general.folder")}</label>
        <input
          type="text"
          list="connection-folders"
          value={folder}
          onChange={(e) => setFolder(e.target.value)}
          placeholder={t("general.folderPlaceholder")}
          className={inputCls}
        />
        <datalist id="connection-folders">
          {folderNames(savedProfiles).map((f) => (
            <option key={f} value={f} />
          ))}
        </datalist>
      </div>

      <label className="flex items-start gap-2 text-xs text-fg cursor-pointer">
        <input
          type="checkbox"
          checked={readOnly}
          onChange={(e) => setReadOnly(e.target.checked)}
          className="mt-0.5 rounded border-line-strong text-accent-text focus:ring-0 bg-raised"
        />
        <span>
          {t("general.readOnly")}
          <span className="block text-[11px] text-fg-muted">
            {t("general.readOnlyHint")}
          </span>
        </span>
      </label>
    </Disclosure>
  );
}
