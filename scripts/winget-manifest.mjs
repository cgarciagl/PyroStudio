// Genera los manifiestos de winget de una versión YA publicada en GitHub.
//
// Uso: node scripts/winget-manifest.mjs vX.Y.Z [--out carpeta]
// Lee la release pública (URL, fecha y SHA-256 del instalador NSIS) y escribe
//   <carpeta>/manifests/c/cgarciagl/PyroStudio/X.Y.Z/*.yaml
// No envía nada: los pasos para probarlos y mandarlos están en docs/WINGET.md.

import { createHash } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";

const REPO = "cgarciagl/PyroStudio";
const ID = "cgarciagl.PyroStudio";
const SCHEMA = "1.12.0";

const tag = process.argv[2] ?? "";
if (!/^v\d+\.\d+\.\d+$/.test(tag)) {
  console.error("Uso: node scripts/winget-manifest.mjs vX.Y.Z [--out carpeta]");
  process.exit(1);
}
const version = tag.slice(1);
const outIndex = process.argv.indexOf("--out");
const out = outIndex === -1 ? "dist-winget" : process.argv[outIndex + 1];

async function get(url) {
  const response = await fetch(url, { headers: { "User-Agent": "winget-manifest" } });
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
  return response;
}

const release = await (await get(`https://api.github.com/repos/${REPO}/releases/tags/${tag}`)).json();
if (release.draft || release.prerelease) throw new Error(`${tag} no es una release publicada.`);
const installer = release.assets.find((asset) => asset.name.endsWith("_x64-setup.exe"));
if (!installer) throw new Error(`${tag} no tiene el instalador _x64-setup.exe.`);

// El hash se calcula sobre lo que se descarga, que es lo que comprobará winget.
const bytes = Buffer.from(await (await get(installer.browser_download_url)).arrayBuffer());
const sha256 = createHash("sha256").update(bytes).digest("hex").toUpperCase();
if (installer.digest && installer.digest.toLowerCase() !== `sha256:${sha256.toLowerCase()}`) {
  throw new Error("El hash del instalador descargado no coincide con el que publica GitHub.");
}

const manifest = (type, body) =>
  `# yaml-language-server: $schema=https://aka.ms/winget-manifest.${type}.${SCHEMA}.schema.json

PackageIdentifier: ${ID}
PackageVersion: ${version}
${body.trim()}
ManifestType: ${type}
ManifestVersion: ${SCHEMA}
`;

const files = {
  [`${ID}.yaml`]: manifest("version", "DefaultLocale: en-US"),
  // Instalador NSIS de Tauri: por usuario, sin administrador; winget ya usa /S.
  [`${ID}.installer.yaml`]: manifest(
    "installer",
    `
InstallerType: nullsoft
Scope: user
UpgradeBehavior: install
ProductCode: Pyro Studio
ReleaseDate: ${release.published_at.slice(0, 10)}
Installers:
- Architecture: x64
  InstallerUrl: ${installer.browser_download_url}
  InstallerSha256: ${sha256}
`,
  ),
  [`${ID}.locale.en-US.yaml`]: manifest(
    "defaultLocale",
    `
PackageLocale: en-US
Publisher: Pyro Studio Team
PublisherUrl: https://github.com/cgarciagl
PublisherSupportUrl: https://github.com/${REPO}/issues
PackageName: Pyro Studio
PackageUrl: https://github.com/${REPO}
License: MIT
LicenseUrl: https://github.com/${REPO}/blob/${tag}/LICENSE
ShortDescription: Fast desktop client for MariaDB, MySQL, PostgreSQL, SQL Server, Oracle, Firebird and SQLite.
Tags:
- database
- firebird
- mariadb
- mysql
- oracle
- postgresql
- sql
- sql-server
- sqlite
ReleaseNotesUrl: https://github.com/${REPO}/releases/tag/${tag}
`,
  ),
};

const dir = path.join(out, "manifests", "c", "cgarciagl", "PyroStudio", version);
mkdirSync(dir, { recursive: true });
for (const [name, content] of Object.entries(files)) writeFileSync(path.join(dir, name), content);
console.log(dir);
