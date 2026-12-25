import { useTranslation } from "react-i18next";
import { inputCls, monoInput } from "./formConstants";
import { Disclosure } from "./Disclosure";
import type { ConnectionForm } from "./useConnectionForm";

/** Cifrado TLS y verificación del certificado. */
export function TlsSection({ tlsConfigured, setTlsConfigured, tlsEnabled, setTlsEnabled, tlsCaCertPath, setTlsCaCertPath, tlsVerifyCertificate, setTlsVerifyCertificate, advancedSections, toggleSection, isFileEngine, transport }: Pick<ConnectionForm, "tlsConfigured" | "setTlsConfigured" | "tlsEnabled" | "setTlsEnabled" | "tlsCaCertPath" | "setTlsCaCertPath" | "tlsVerifyCertificate" | "setTlsVerifyCertificate" | "advancedSections" | "toggleSection" | "isFileEngine" | "transport">) {
  const { t } = useTranslation("connection");

  if (transport === "http" || isFileEngine) return null;

  return (
    <Disclosure
      title={t("tls.title")}
      status={!tlsConfigured ? t("tls.statusAuto") : tlsEnabled ? t("tls.statusRequired") : t("tls.statusDisabled")}
      open={advancedSections.tls}
      onToggle={() => toggleSection("tls")}
    >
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
    </Disclosure>
  );
}
