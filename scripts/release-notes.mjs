// Arma el cuerpo de la release de GitHub para un tag vX.Y.Z.
//
// Busca las notas de la versión en este orden:
//   1. docs/RELEASE_NOTES_X.Y.Z.md
//   2. docs/RELEASE_NOTES_X.Y.md   (solo si el parche es 0: v2.0.0 → RELEASE_NOTES_2.0.md)
//   3. La sección «## [X.Y.Z]» de CHANGELOG.md (formato Keep a Changelog), si existe
//   4. El archivo pasado con --fallback (en CI: notas autogeneradas por GitHub)
// y las envuelve con .github/release-body-header.md y .github/release-body-footer.md.
//
// Uso: node scripts/release-notes.mjs v2.0.0 [--fallback archivo.md] [--out cuerpo.md]
// Sin --out escribe en stdout. La fuente usada se informa en stderr.
//
// Idioma: las notas de versión (y el encabezado/pie) se escriben SIEMPRE en inglés.

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

function argValue(name) {
  const index = process.argv.indexOf(name);
  return index === -1 ? undefined : process.argv[index + 1];
}

const tag = process.argv[2];
const semver = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;
const match = tag && tag.match(semver);
if (!match) {
  console.error(`Uso: node scripts/release-notes.mjs vX.Y.Z [--fallback archivo] [--out archivo]`);
  process.exit(1);
}
const [, major, minor, patch] = match;
const core = `${major}.${minor}.${patch}`;

const read = (relative) => readFileSync(path.join(root, relative), "utf8").replace(/\r\n/g, "\n");
const exists = (relative) => existsSync(path.join(root, relative));

// Quita el título «# ...» inicial: la release ya lleva su propio título.
function stripTitle(markdown) {
  return markdown.replace(/^\s*# [^\n]*\n+/, "").trim();
}

function changelogSection(markdown) {
  const escaped = core.replace(/\./g, "\\.");
  const heading = new RegExp(`^## \\[?v?${escaped}\\]?(?=[\\s(—-]|$)[^\\n]*\\n`, "m");
  const start = markdown.search(heading);
  if (start === -1) return undefined;
  const body = markdown.slice(start).replace(heading, "");
  const next = body.search(/^## /m);
  const section = (next === -1 ? body : body.slice(0, next)).trim();
  return section || undefined;
}

function findNotes() {
  const candidates = [`docs/RELEASE_NOTES_${core}.md`];
  if (patch === "0") candidates.push(`docs/RELEASE_NOTES_${major}.${minor}.md`);
  for (const file of candidates) {
    if (exists(file)) return { source: file, notes: stripTitle(read(file)) };
  }
  if (exists("CHANGELOG.md")) {
    const section = changelogSection(read("CHANGELOG.md"));
    if (section) return { source: `CHANGELOG.md (## ${core})`, notes: section };
  }
  const fallback = argValue("--fallback");
  if (fallback && existsSync(fallback)) {
    const notes = readFileSync(fallback, "utf8").replace(/\r\n/g, "\n").trim();
    if (notes) return { source: `${fallback} (respaldo)`, notes };
  }
  return { source: "ninguna (solo encabezado y pie)", notes: "" };
}

const { source, notes } = findNotes();
const header = exists(".github/release-body-header.md") ? read(".github/release-body-header.md") : "";
const footer = exists(".github/release-body-footer.md") ? read(".github/release-body-footer.md") : "";

const body = [header.replaceAll("{{VERSION}}", tag).trim(), notes, footer.replaceAll("{{VERSION}}", tag).trim()]
  .filter(Boolean)
  .join("\n\n---\n\n") + "\n";

const out = argValue("--out");
if (out) writeFileSync(out, body);
else process.stdout.write(body);
console.error(`Notas de la release ${tag}: ${source}`);
