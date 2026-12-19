/**
 * Guard against user-visible Spanish text written directly in the frontend.
 *
 * Visible text goes through i18next (`t(...)`, `i18n.t(...)`) and the locale
 * dictionaries. This test parses every source file with the TypeScript compiler,
 * looks at string literals, template pieces and JSX text, and fails when one looks
 * Spanish. Text that is Spanish on purpose is listed below with the reason.
 */
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import ts from "typescript";

const SRC = path.resolve(__dirname, "../..");

/** Files whose Spanish literals are i18n fallbacks, legacy values or data. */
const ALLOWED_FILES: Record<string, string> = {
  "services/favoritesStorage.ts": "factory queries stored in Spanish, localized at display time",
  "services/snippetsStorage.ts": "factory snippets stored in Spanish, localized at display time",
  "components/dbTools.ts": "defaultValue of shell:dbTools.* keys",
  "components/filter/filterSql.ts": "defaultValue of filter.operators/groups keys",
  "components/userManager/permissions.ts": "defaultValue of permission group keys",
  "services/ddl/columnPresets.ts": "defaultValue of createTable.presets keys",
  "components/connection/formConstants.ts": "fallback labels; the UI reads header.env.* keys",
  "utils/maskingInference.ts": "column-name words to detect personal data",
  "utils/defaultObjectNames.ts": "older Spanish default names still recognised",
};

/** Literals allowed in one file: [file, exact text, reason]. */
const ALLOWED: [string, string, string][] = [
  ["components/AboutModal.tsx", "Carlos García Trujillo", "author's name"],
  ["components/OnboardingWizard.tsx", "Español", "language name in its own language"],
  ["components/connection/useConnectionForm.ts", "Servidor MariaDB", "recognises an older default profile name"],
];

const SPANISH_WORDS = new Set(
  (
    "abriendo actualizando guardando eliminando conectando cargando ejecutando desconocido desconocida " +
    "completado conexiones conexión consulta consultas columna columnas tabla tablas usuario usuarios " +
    "fila filas servidor esquema esquemas guardar cancelar aceptar cerrar eliminar borrar nuevo nueva " +
    "buscar ejecutar abrir copiar pegar editar agregar añadir datos registros vista vistas seleccione " +
    "escriba ningún ninguna también está están reporte respaldo informe"
  ).split(" "),
);

function looksSpanish(text: string): boolean {
  if (/[áéíóúñÁÉÍÓÚÑ¿¡]/.test(text)) return true;
  return text.split(/[^\p{L}]+/u).some((w) => SPANISH_WORDS.has(w.toLowerCase()));
}

function sourceFiles(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === "__tests__" || entry.name === "locales" ? [] : sourceFiles(full);
    return /\.tsx?$/.test(entry.name) && !/\.(test|spec)\.tsx?$|\.d\.ts$/.test(entry.name) ? [full] : [];
  });
}

/** Literal is the text of a translation call, a console message or an import. */
function isExempt(node: ts.Node, sf: ts.SourceFile): boolean {
  let p: ts.Node | undefined = node.parent;
  for (let depth = 0; p && depth < 6; depth++, p = p.parent) {
    if (ts.isImportDeclaration(p) || ts.isExportDeclaration(p)) return true;
    if (ts.isPropertyAssignment(p) && p.name.getText(sf) === "defaultValue") return true;
    if (ts.isCallExpression(p)) {
      return /^(console\.\w+|(i18n\.)?t|require)$/.test(p.expression.getText(sf));
    }
  }
  return false;
}

export function spanishLiterals(rel: string, source: string): { line: number; text: string }[] {
  const kind = rel.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
  const sf = ts.createSourceFile(rel, source, ts.ScriptTarget.Latest, true, kind);
  const found: { line: number; text: string }[] = [];
  const visit = (node: ts.Node) => {
    let text: string | null = null;
    if (
      ts.isStringLiteral(node) ||
      ts.isNoSubstitutionTemplateLiteral(node) ||
      ts.isTemplateHead(node) ||
      ts.isTemplateMiddle(node) ||
      ts.isTemplateTail(node)
    ) {
      text = node.text;
    } else if (ts.isJsxText(node)) {
      text = node.text.trim();
    }
    if (
      text &&
      looksSpanish(text) &&
      !isExempt(node, sf) &&
      !ALLOWED.some(([file, allowed]) => file === rel && allowed === text)
    ) {
      found.push({ line: sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1, text });
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return found;
}

describe("no Spanish literals outside the dictionaries", () => {
  it("detects visible text and skips translation calls", () => {
    const sample = [
      'const a = <span>Guardar cambios</span>;',
      'const b = t("x", { defaultValue: "Tabla vacía" });',
      'console.warn("consulta lenta");',
      'const c = "Table ready";',
      "const d = `Columna (${x})`;",
    ].join("\n");
    expect(spanishLiterals("x.tsx", sample).map((f) => f.text)).toEqual(["Guardar cambios", "Columna ("]);
  });

  it("every visible string goes through i18next", () => {
    const problems: string[] = [];
    for (const file of sourceFiles(SRC)) {
      const rel = path.relative(SRC, file).split(path.sep).join("/");
      if (rel.startsWith("i18n/") || ALLOWED_FILES[rel]) continue;
      for (const { line, text } of spanishLiterals(rel, fs.readFileSync(file, "utf8"))) {
        problems.push(`src/${rel}:${line}: ${JSON.stringify(text.slice(0, 80))}`);
      }
    }
    expect(problems, "Use t()/i18n.t() with keys in es/en/pt, or list the text in ALLOWED with a reason").toEqual([]);
  });
});

describe("numbers and dates follow the interface language", () => {
  it("never formats with the system locale", () => {
    const offenders: string[] = [];
    for (const file of sourceFiles(SRC)) {
      const rel = path.relative(SRC, file).split(path.sep).join("/");
      fs.readFileSync(file, "utf8")
        .split("\n")
        .forEach((line, i) => {
          if (/\.toLocale(String|DateString|TimeString)\(\)|new Intl\.(NumberFormat|DateTimeFormat)\(\)/.test(line)) {
            offenders.push(`src/${rel}:${i + 1}`);
          }
        });
    }
    expect(offenders, "Pass uiLocale() from src/i18n/format.ts (or i18n.language)").toEqual([]);
  });
});
