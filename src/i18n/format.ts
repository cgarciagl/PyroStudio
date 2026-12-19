import i18n from "./index";

/** Region used when the system locale is in another language than the interface. */
const FALLBACK_REGION: Record<string, string> = { es: "es-419", en: "en-US", pt: "pt-BR" };

/**
 * Locale for numbers and dates: the interface language, keeping the user's
 * region when the system locale is in that same language (es-MX stays es-MX,
 * pt-PT stays pt-PT); otherwise a sensible region for the language.
 */
export function uiLocale(): string {
  const lang = (i18n.language || "es").slice(0, 2);
  const system = typeof navigator !== "undefined" ? [...(navigator.languages ?? []), navigator.language] : [];
  const sameLanguage = system.find((l) => l && l.slice(0, 2).toLowerCase() === lang);
  return sameLanguage ?? FALLBACK_REGION[lang] ?? lang;
}

/** Decimal number with a fixed number of digits, in the interface locale. */
export function formatDecimal(value: number, digits = 1): string {
  return new Intl.NumberFormat(uiLocale(), {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  }).format(value);
}
