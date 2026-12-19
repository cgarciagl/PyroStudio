// Runs before i18n loads: the suite was written against a Spanish system, so the
// "follow the operating system" default resolves to Spanish here, whatever the
// locale of the machine running the tests. Tests that need another system language
// override navigator.languages themselves (see i18n/__tests__/systemLanguage.test.ts).
const languages = ["es-MX", "es"];
const nav = (globalThis as { navigator?: Navigator }).navigator;
if (nav) {
  Object.defineProperty(nav, "languages", { configurable: true, get: () => languages });
  Object.defineProperty(nav, "language", { configurable: true, get: () => languages[0] });
} else {
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: { languages, language: languages[0] },
  });
}
