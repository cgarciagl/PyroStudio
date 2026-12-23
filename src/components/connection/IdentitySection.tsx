import { useTranslation } from "react-i18next";
import { AlertCircle } from "lucide-react";
import type { EnvironmentTag } from "../../types/database";
import { inputCls, labelCls } from "./formConstants";
import type { ConnectionForm } from "./useConnectionForm";

/** Name and environment. */
export function IdentitySection({ profileName, setProfileName, environment, setEnvironment }: Pick<ConnectionForm, "profileName" | "setProfileName" | "environment" | "setEnvironment">) {
  const { t } = useTranslation("connection");

  return (
    <section className="space-y-3">
      <div className="grid grid-cols-3 gap-3">
        <div className="col-span-2 space-y-1">
          <label className={labelCls}>{t("general.name")}</label>
          <input
            type="text"
            required
            value={profileName}
            onChange={(e) => setProfileName(e.target.value)}
            placeholder={t("general.namePlaceholder")}
            className={inputCls}
          />
        </div>
        <div className="space-y-1">
          <label className={labelCls}>{t("general.environment")}</label>
          <select
            value={environment}
            onChange={(e) => setEnvironment(e.target.value as EnvironmentTag)}
            className={inputCls}
          >
            <option value="local">{t("env.local")}</option>
            <option value="development">{t("env.development")}</option>
            <option value="staging">{t("env.staging")}</option>
            <option value="production">{t("env.production")}</option>
          </select>
        </div>
      </div>

      {environment === "production" && (
        <div className="flex items-start gap-2 text-[11px] text-fg-muted leading-relaxed">
          <AlertCircle className="w-3.5 h-3.5 mt-0.5 text-danger shrink-0" />
          <span>
            {t("general.productionWarning")}
          </span>
        </div>
      )}
    </section>
  );
}
