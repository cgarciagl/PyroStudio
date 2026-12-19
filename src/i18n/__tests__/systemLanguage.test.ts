import { afterEach, describe, expect, it, vi } from "vitest";
import { detectSystemLanguage, resolveLanguage, setSystemLocale } from "../index";

const setSystem = (languages: string[]) => {
  vi.spyOn(navigator, "languages", "get").mockReturnValue(languages);
  vi.spyOn(navigator, "language", "get").mockReturnValue(languages[0] ?? "");
};

describe("first run follows the operating system language", () => {
  afterEach(async () => {
    setSystemLocale(undefined);
    vi.restoreAllMocks();
    localStorage.clear();
    const { default: i18n } = await import("../index");
    await i18n.changeLanguage("es");
  });

  it.each([
    [["es-MX"], "es"],
    [["es-ES", "en-US"], "es"],
    [["es"], "es"],
    [["pt-BR"], "pt"],
    [["pt-PT"], "pt"],
    [["en-US"], "en"],
    [["en-GB", "es-MX"], "en"],
    [["fr-FR", "es-ES"], "en"],
    [["de-DE"], "en"],
    [["ja-JP"], "en"],
    [[], "en"],
  ])("system %j → %s", (languages, expected) => {
    setSystem(languages);
    expect(detectSystemLanguage()).toBe(expected);
    expect(resolveLanguage("system")).toBe(expected);
  });

  it.each([
    ["pt-BR", ["en-US"], "pt"],
    ["es_MX.UTF-8", ["en-US"], "es"],
    ["fr-FR", ["es-ES"], "en"],
  ])("the OS locale from the backend (%s) wins over navigator %j → %s", (locale, languages, expected) => {
    setSystem(languages);
    setSystemLocale(locale);
    expect(detectSystemLanguage()).toBe(expected);
  });

  it("an empty OS locale falls back to navigator", () => {
    setSystem(["pt-BR"]);
    setSystemLocale("");
    expect(detectSystemLanguage()).toBe("pt");
  });

  it("an explicit choice wins over the system language", () => {
    setSystem(["fr-FR"]);
    expect(resolveLanguage("es")).toBe("es");
    expect(resolveLanguage("pt")).toBe("pt");
  });

  it.each([
    [["pt-BR"], "pt"],
    [["it-IT"], "en"],
    [["es-AR"], "es"],
  ])("with no saved preference, system %j starts the app in %s", async (languages, expected) => {
    setSystem(languages);
    localStorage.clear();
    vi.resetModules();
    const { usePreferenceStore, initPreferencesLanguage } = await import("../../stores/preferenceStore");
    const { default: i18n } = await import("../index");
    initPreferencesLanguage(); // what main.tsx does at startup
    expect(usePreferenceStore.getState().language).toBe("system");
    await vi.waitFor(() => expect(i18n.language).toBe(expected));
    expect(document.documentElement.getAttribute("data-lang")).toBe(expected);
    // Nothing is written until the user picks a language.
    expect(localStorage.getItem("pyro_preferences_v1") ?? "").not.toContain("language");
  });

  it("a saved language is kept on the next start", async () => {
    setSystem(["pt-BR"]);
    localStorage.setItem("pyro_preferences_v1", JSON.stringify({ language: "en" }));
    vi.resetModules();
    const { usePreferenceStore, initPreferencesLanguage } = await import("../../stores/preferenceStore");
    const { default: i18n } = await import("../index");
    initPreferencesLanguage();
    expect(usePreferenceStore.getState().language).toBe("en");
    await vi.waitFor(() => expect(i18n.language).toBe("en"));
  });
});
