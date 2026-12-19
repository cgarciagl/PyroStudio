import i18n from "../i18n";

/**
 * Names and template words PyroStudio proposes for new objects, in the active
 * language (`objects:defaults.*`). A name still equal to the proposal in any
 * language (or to an older Spanish default) counts as "not chosen by the user".
 */
export type DefaultNameKind =
  | "procedure"
  | "function"
  | "package"
  | "trigger"
  | "view"
  | "viewPlaceholder"
  | "viewFromQuery"
  | "column"
  | "table"
  | "indexPlaceholder"
  | "queryFile"
  | "tableFile"
  | "tablesFile"
  | "reportFile";

export type TemplateWord =
  | "procedureComment"
  | "greeting"
  | "valueLabel"
  | "hello"
  | "resultParam"
  | "resultColumn"
  | "greetFunction"
  | "nameParam"
  | "triggerExample"
  | "createdColumn"
  | "columnWord";

const LANGS = ["es", "en", "pt"] as const;
const LEGACY: Partial<Record<DefaultNameKind, string[]>> = {
  procedure: ["nuevo_procedimiento"],
  function: ["nueva_funcion"],
  trigger: ["nuevo_trigger"],
};

export function defaultName(kind: DefaultNameKind): string {
  return i18n.t(`objects:defaults.names.${kind}` as never);
}

export function templateWord(word: TemplateWord): string {
  return i18n.t(`objects:defaults.templates.${word}` as never);
}

export function isDefaultName(name: string | undefined | null, kind: DefaultNameKind): boolean {
  if (!name) return false;
  const lower = name.toLowerCase();
  const known = [
    ...LANGS.map((lng) => i18n.t(`objects:defaults.names.${kind}` as never, { lng }) as string),
    ...(LEGACY[kind] ?? []),
  ];
  return known.some((n) => n.toLowerCase() === lower);
}
