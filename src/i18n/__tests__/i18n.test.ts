import { describe, it, expect } from "vitest";
import i18n, { INTERFACE_LANGUAGES, resources, resolveLanguage } from "../index";

function collectEntries(obj: Record<string, unknown>, prefix = ""): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(obj)) {
    const fullKey = prefix ? `${prefix}.${key}` : key;
    if (value && typeof value === "object" && !Array.isArray(value)) {
      Object.assign(out, collectEntries(value as Record<string, unknown>, fullKey));
    } else {
      out[fullKey] = value;
    }
  }
  return out;
}

function extractPlaceholders(value: unknown): string[] {
  if (typeof value !== "string") return [];
  const matches = value.match(/\{\{\s*([^}\s]+)\s*\}\}/g) ?? [];
  return [...new Set(matches.map((m) => m.replace(/[{}]/g, "").trim()))].sort();
}

type Lang = keyof typeof resources;

describe("i18n quality and parity", () => {
  const esNamespaces = Object.keys(resources.es).sort();
  const otherLanguages = INTERFACE_LANGUAGES.filter((l) => l !== "es") as Lang[];

  it("should ship a dictionary for every interface language", () => {
    expect(Object.keys(resources).sort()).toEqual([...INTERFACE_LANGUAGES].sort());
  });

  for (const lang of otherLanguages) {
    it(`should have identical namespaces in es and ${lang}`, () => {
      expect(Object.keys(resources[lang]).sort()).toEqual(esNamespaces);
    });
  }

  it("should register all namespaces in i18next config", () => {
    const configured = Array.isArray(i18n.options.ns)
      ? [...i18n.options.ns].sort()
      : [String(i18n.options.ns)];
    expect(configured).toEqual(esNamespaces);
  });

  it("should resolve explicit languages consistently", () => {
    expect(resolveLanguage("es")).toBe("es");
    expect(resolveLanguage("en")).toBe("en");
    expect(resolveLanguage("pt")).toBe("pt");
  });

  for (const lang of otherLanguages) {
    for (const ns of esNamespaces) {
      it(`should have identical keys, non-empty values, and matching placeholders in "${lang}:${ns}"`, () => {
        const esEntries = collectEntries(resources.es[ns as keyof typeof resources.es] as Record<string, unknown>);
        const otherEntries = collectEntries(
          (resources[lang] as Record<string, unknown>)[ns] as Record<string, unknown>,
        );

        const esKeys = Object.keys(esEntries).sort();
        expect(Object.keys(otherEntries).sort()).toEqual(esKeys);

        for (const key of esKeys) {
          const esVal = esEntries[key];
          const otherVal = otherEntries[key];
          if (typeof esVal === "string") {
            expect(esVal.trim().length, `Empty es value at ${ns}:${key}`).toBeGreaterThan(0);
          }
          if (typeof otherVal === "string") {
            expect(otherVal.trim().length, `Empty ${lang} value at ${ns}:${key}`).toBeGreaterThan(0);
          }
          expect(
            extractPlaceholders(otherVal),
            `Placeholder mismatch at ${lang}:${ns}:${key}`,
          ).toEqual(extractPlaceholders(esVal));
        }
      });
    }
  }
});
