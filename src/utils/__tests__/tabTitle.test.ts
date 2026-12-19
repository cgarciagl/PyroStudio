import { afterEach, describe, expect, it } from "vitest";
import i18n from "../../i18n";
import { useUIStore } from "../../stores/uiStore";
import { keyedTitle, tabTitle } from "../tabTitle";

describe("tab titles follow the interface language", () => {
  afterEach(async () => {
    await i18n.changeLanguage("es");
    useUIStore.setState({ tabs: [], activeTabId: null });
  });

  it("re-translates a catalog title and keeps the literal suffix", async () => {
    await i18n.changeLanguage("pt");
    const fields = keyedTitle("shell:app.tabTitles.health", undefined, " (shop)");
    const pt = fields.title;
    await i18n.changeLanguage("en");
    const en = tabTitle(fields);
    expect(en).not.toBe(pt);
    expect(en).toBe(`${i18n.t("shell:app.tabTitles.health")} (shop)`);
  });

  it("passes the parameters again", async () => {
    await i18n.changeLanguage("en");
    const fields = keyedTitle("shell:app.queryTabTitle", { n: 3 });
    await i18n.changeLanguage("pt");
    expect(tabTitle(fields)).toBe(i18n.t("shell:app.queryTabTitle", { n: 3 }));
    expect(tabTitle(fields)).toContain("3");
  });

  it("a renamed tab keeps the name the user gave it", async () => {
    await i18n.changeLanguage("en");
    useUIStore.getState().openTab({ id: "q1", type: "query", database: "shop", ...keyedTitle("shell:app.queryTabTitle", { n: 1 }) });
    useUIStore.getState().renameTab("q1", "Monthly sales");
    await i18n.changeLanguage("pt");
    expect(tabTitle(useUIStore.getState().tabs[0])).toBe("Monthly sales");
  });

  it("a duplicated tab gets the copy suffix in the active language", async () => {
    await i18n.changeLanguage("en");
    useUIStore.getState().openTab({ id: "q1", type: "query", database: "shop", ...keyedTitle("shell:app.queryTabTitle", { n: 1 }) });
    useUIStore.getState().duplicateTab("q1");
    const copy = useUIStore.getState().tabs[1];
    expect(tabTitle(copy)).toBe(`${i18n.t("shell:app.queryTabTitle", { n: 1 })} (Copy)`);
  });
});
