import i18n from "../i18n";
import type { OpenTab } from "../types/database";

type TitleParams = Record<string, string | number>;

// Keys arrive as plain strings (stored with the session), not as typed literals.
const translate = (key: string, params?: TitleParams): string =>
  (i18n.t as unknown as (k: string, o?: TitleParams) => string)(key, params);

/**
 * Title fields for a tab whose name comes from the catalog: the key is kept so the
 * title follows a live language switch. `suffix` is appended as is (e.g. " (shop)").
 */
export function keyedTitle(
  key: string,
  params?: TitleParams,
  suffix = "",
): Pick<OpenTab, "title" | "titleKey" | "titleParams" | "titleSuffix"> {
  return {
    title: `${translate(key, params)}${suffix}`,
    titleKey: key,
    ...(params ? { titleParams: params } : {}),
    ...(suffix ? { titleSuffix: suffix } : {}),
  };
}

/** Title shown for a tab, in the active language when it came from the catalog. */
export function tabTitle(tab: Pick<OpenTab, "title" | "titleKey" | "titleParams" | "titleSuffix">): string {
  if (!tab.titleKey || !i18n.exists(tab.titleKey)) return tab.title;
  return `${translate(tab.titleKey, tab.titleParams)}${tab.titleSuffix ?? ""}`;
}

/** Drops the catalog link once the user (or a saved query) gives the tab its own name. */
export function plainTitle(title: string): Pick<OpenTab, "title" | "titleKey" | "titleParams" | "titleSuffix"> {
  return { title, titleKey: undefined, titleParams: undefined, titleSuffix: undefined };
}
