import { useTranslation } from "react-i18next";
import {
  ChevronDown,
  ChevronRight,
} from "lucide-react";
import { inputCls, monoInput } from "./formConstants";
import type { ConnectionForm } from "./useConnectionForm";

/** Cifrado TLS y verificación del certificado. */
export function TlsSection({ tlsConfigured, setTlsConfigured, tlsEnabled, setTlsEnabled, tlsCaCertPath, setTlsCaCertPath, tlsVerifyCertificate, setTlsVerifyCertificate, advancedSections, toggleSection, isSqlite, transport }: Pick<ConnectionForm, "tlsConfigured" | "setTlsConfigured" | "tlsEnabled" | "setTlsEnabled" | "tlsCaCertPath" | "setTlsCaCertPath" | "tlsVerifyCertificate" | "setTlsVerifyCertificate" | "advancedSections" | "toggleSection" | "isSqlite" | "transport">) {
  const { t } = useTranslation("connection");

  if (transport === "http" || isSqlite) return null;

  return (
    <section className="border-t border-line pt-3">
      <button
        type="button"
        onClick={() => toggleSection("tls")}
        className="w-full flex items-center justify-between text-left text-[11px] font-medium text-fg-muted hover:text-fg"
      >
        <span className="flex items-center gap-1.5">
          {advancedSections.tls ? <ChevronDown className="w-3.5 h-3.5" /> : <ChevronRight className="w-3.5 h-3.5" />}
          {t("tls.title")}
        </span>
        <span className="font-normal">
          {!tlsConfigured ? t("tls.statusAuto") : tlsEnabled ? t("tls.statusRequired") : t("tls.statusDisabled")}
        </span>
      </button>

      {advancedSections.tls && (
        <div className="mt-2.5 space-y-2 pl-5">
          <select
            aria-label={t("tls.modeAriaLabel")}
            value={!tlsConfigured ? "auto" : tlsEnabled ? "required" : "disabled"}
            onChange={(event) => {
              setTlsConfigured(event.target.value !== "auto");
              setTlsEnabled(event.target.value === "required");
            }}
            className={inputCls}
          >
            <option value="auto">{t("tls.modeAuto")}</option>
            <option value="required">{t("tls.modeRequired")}</option>
            <option value="disabled">{t("tls.modeDisabled")}</option>
          </select>

          {tlsEnabled && (
            <>
              <label className="flex items-center gap-2 text-xs text-fg cursor-pointer">
                <input
                  type="checkbox"
                  checked={tlsVerifyCertificate}
                  onChange={(event) => setTlsVerifyCertificate(event.target.checked)}
                  className="h-3.5 w-3.5 accent-[var(--color-accent)]"
                />
                {t("tls.verifyCert")}
              </label>
              <input
                type="text"
                value={tlsCaCertPath}
                onChange={(event) => setTlsCaCertPath(event.target.value)}
                placeholder={t("tls.caCertPlaceholder")}
                className={monoInput}
              />
            </>
          )}
        </div>
      )}
    </section>
  );
}
