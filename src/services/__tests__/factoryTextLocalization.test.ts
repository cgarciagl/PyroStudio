import { afterEach, describe, expect, it, beforeEach } from "vitest";
import i18n from "../../i18n";
import { favoritesStorage, localizePresetFavorite } from "../favoritesStorage";
import { DEFAULT_SNIPPETS, localizeDefaultSnippet } from "../snippetsStorage";

describe("factory saved queries and snippets follow the active language", () => {
  beforeEach(() => localStorage.clear());
  afterEach(async () => {
    await i18n.changeLanguage("es");
  });

  it("the Spanish catalog matches the factory text exactly", () => {
    for (const fav of favoritesStorage.getFavorites().filter((f) => favoritesStorage.isPreset(f.id))) {
      const key = `favorites:presets.${fav.id.replace("fav-preset-", "")}`;
      expect(i18n.t(`${key}.title` as never, { lng: "es" })).toBe(fav.title);
      expect(i18n.t(`${key}.description` as never, { lng: "es" })).toBe(fav.description);
    }
    for (const s of DEFAULT_SNIPPETS) {
      expect(localizeDefaultSnippet(s)).toEqual(s);
    }
  });

  it("untouched presets switch language; edited text is kept", async () => {
    await i18n.changeLanguage("en");
    const sizes = favoritesStorage.getFavorites().find((f) => f.id === "fav-preset-table-sizes")!;
    expect(sizes.title).toBe("Table and data size");
    expect(sizes.sql).toContain("'Size (MB)'");

    // Saved while in English, read back in Portuguese: still recognised as factory text.
    await i18n.changeLanguage("pt");
    expect(localizePresetFavorite(sizes).title).toBe("Tamanho de tabelas e dados");

    const edited = localizePresetFavorite({ ...sizes, title: "Mis tablas" });
    expect(edited.title).toBe("Mis tablas");
  });

  it("untouched snippets switch language, including their placeholders", async () => {
    await i18n.changeLanguage("en");
    const select = localizeDefaultSnippet(DEFAULT_SNIPPETS[0]);
    expect(select.name).toBe("SELECT with filter");
    expect(select.body).toContain("${table}");
    const custom = localizeDefaultSnippet({ ...DEFAULT_SNIPPETS[0], body: "SELECT 1;" });
    expect(custom.body).toBe("SELECT 1;");
    expect(custom.name).toBe("SELECT with filter");
  });
});
