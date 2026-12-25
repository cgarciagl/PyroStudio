# Guía de Contribución a PyroStudio

> 🇬🇧 [Read in English](CONTRIBUTING.md)

¡Gracias por tu interés en **PyroStudio**! Es un cliente de escritorio nativo y rápido para **MariaDB, MySQL, PostgreSQL, SQL Server, Oracle, Firebird y SQLite**, construido sobre **Tauri v2 (Rust)** y **React 19 (TypeScript + Tailwind CSS)**.

Para mantener la seguridad, velocidad y coherencia del producto, todas las contribuciones siguen las directrices de abajo. Las reglas completas del código están en [`AGENTS.md`](AGENTS.md).

---

## 📜 Código de Conducta

Nos comprometemos a mantener un entorno inclusivo, respetuoso y profesional para todos, independientemente de su experiencia, identidad o procedencia. Se espera comunicación constructiva y respeto mutuo en los issues, pull requests y cualquier canal de discusión.

---

## 💬 Errores, ideas y seguridad

- **Errores:** usa la [plantilla de reporte de error](.github/ISSUE_TEMPLATE/bug_report.yml). Incluye tu sistema operativo, la versión de PyroStudio, el motor de base de datos y el tipo de conexión (TCP directo, TLS, SSH, archivo local o túnel HTTP).
- **Ideas:** usa la [plantilla de nueva funcionalidad](.github/ISSUE_TEMPLATE/feature_request.yml).
- **Vulnerabilidades:** no abras un issue público. Sigue la [Política de Seguridad](SECURITY.md).

Nunca pegues contraseñas, tokens ni cadenas de conexión con credenciales en un issue.

---

## 🛠️ Requisitos de Desarrollo Local

1. **Node.js** (la CI usa Node.js 24) y **pnpm**. La versión de pnpm sale de `packageManager` en `package.json`; `corepack enable` la instala por ti.
2. **Rust** (la versión stable más reciente, con `rustfmt`).
3. Herramientas nativas según tu sistema operativo:
   - **Windows:** C++ Build Tools (Visual Studio Installer con el workload "Desarrollo para el escritorio con C++").
   - **macOS:** Xcode Command Line Tools (`xcode-select --install`).
   - **Linux:** `sudo apt install build-essential libwebkit2gtk-4.1-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`.
4. **PHP**, solo si cambias los scripts del túnel HTTP en `tunnel/`.

---

## 🔄 Flujo de Trabajo para Contribuir

1. **Haz un fork** del repositorio y clona tu copia:
   ```bash
   git clone https://github.com/TU_USUARIO/PyroStudio.git
   cd PyroStudio
   ```
2. **Instala las dependencias del frontend:**
   ```bash
   pnpm install
   ```
3. **Crea una rama descriptiva** desde `main`:
   ```bash
   git checkout -b feature/nueva-funcionalidad
   # o
   git checkout -b fix/correccion-error
   ```
4. **Ejecuta la aplicación en modo desarrollo:**
   ```bash
   pnpm run tauri:dev
   ```
   Usa `pnpm run tauri:dev` y `pnpm run tauri:build`, no `pnpm exec tauri`: estos scripts sincronizan la versión antes de llamar a Tauri.

---

## ⚠️ Reglas Críticas del Proyecto (ver AGENTS.md)

A los pull requests que no cumplan estas reglas se les pedirán cambios:

1. **Compilación de producción:**
   - **NUNCA** ejecutes `cargo build --release` dentro de `src-tauri` para generar binarios de usuario. Omite los assets embebidos del frontend.
   - Usa siempre `pnpm run build` seguido de `pnpm run tauri:build --no-bundle` (Windows) o `pnpm run tauri:build` (macOS).
2. **Seguridad de credenciales:**
   - Las contraseñas, tokens y claves privadas **NUNCA** se guardan en `localStorage` ni se envían en texto plano al frontend. El frontend solo guarda un `credentialId`.
   - Usa siempre la bóveda cifrada AES-256-GCM (`credentials.rs`). Las respuestas IPC como `ConnectionInfo` y `ConnectionConfig` omiten los secretos con `#[serde(skip_serializing)]`.
3. **Sin diálogos nativos del navegador:**
   - **NUNCA** uses `alert()`, `confirm()`, `prompt()` ni `window.alert()`. Congelan el WebView en Tauri bajo WebKit/WebKitGTK.
   - Usa `ConfirmModal` o las acciones globales `useUIStore.getState().showAlert(...)` y `showConfirm(...)`.
4. **Tablas sin clave primaria:** respeta la preferencia `noPrimaryKeyMode` (Fila Completa o Estricto). **NUNCA** uses la primera columna como clave primaria de respaldo arbitraria.
5. **Pool de conexiones:** nunca ejecutes `USE database` sobre el pool compartido sin reservar la conexión. Califica las consultas con identificadores escapados (`qualify_table(db, table)`).
6. **Paridad entre Modo Tabla y Modo Consulta:** `DataGridCanvas.tsx` es compartido por el visor de tablas y el editor de consultas. No dupliques lógica de edición en `QueryEditorTab.tsx`, y revisa que un cambio en un modo se aplique al otro cuando tenga sentido.
7. **Español e inglés (i18n):** toda vista, ajuste o corrección nueva se implementa en **ambos** idiomas, `es` y `en`. Nada de textos literales visibles al usuario: usa `useTranslation` o `i18n.t`, y agrega cada clave en `src/i18n/locales/es/` y `src/i18n/locales/en/` con los mismos placeholders `{{...}}`.
8. **Interfaz minimalista:** lee [`docs/DESIGN_GUIDE.md`](docs/DESIGN_GUIDE.md) antes de cambiar una vista. Usa las primitivas de `src/components/ui/styles.ts` y los tokens de tema, un solo acento naranja para la acción principal, y nada puramente decorativo (gradientes, brillos, iconos pulsantes, escalado en hover).
9. **Markdown no confiable:** las respuestas de IA se muestran con `src/utils/safeMarkdown.ts`. Nunca uses `marked` directamente con `dangerouslySetInnerHTML`.

---

## 🧪 Validación y Pruebas Obligatorias

Antes de enviar un pull request, corre **todas** las comprobaciones locales:

```bash
# 1. Comprobar el formato del código Rust
cargo fmt --check --manifest-path src-tauri/Cargo.toml

# 2. Comprobar que el backend de Rust compila
cargo check --manifest-path src-tauri/Cargo.toml

# 3. Ejecutar las pruebas unitarias de Rust
cargo test --manifest-path src-tauri/Cargo.toml

# 4. Comprobar que la versión coincide en package.json, Cargo.toml y Cargo.lock
pnpm run version:check

# 5. Ejecutar las pruebas del frontend (Vitest), incluidas la paridad de claves i18n y la guía de estilo
pnpm test

# 6. Comprobar los tipos de TypeScript y el empaquetado de Vite
pnpm run build
```

Si cambias el túnel HTTP (`tunnel/`), corre también:

```bash
php tunnel/tests/tunnel_test.php
php tunnel/tests/tunnel_hosts_test.php
```

### Qué revisa la CI

El pipeline de `.github/workflows/ci.yml` corre en cada pull request hacia `main`:

- **Rust:** `cargo fmt --check`, `cargo check` y `cargo test` en Windows, macOS y Ubuntu 24.04.
- **Frontend:** `pnpm install --frozen-lockfile`, `pnpm run version:check`, `pnpm test` y `pnpm run build`.
- **Túnel PHP:** `php -l` en cada script del túnel y las pruebas de seguridad del túnel.
- **Integración:** pruebas contra servidores reales de PostgreSQL, MariaDB/MySQL y Oracle, incluida la suite de contrato de `DatabaseBackend`.

---

## 🔏 Firma de releases (`TAURI_SIGNING_PRIVATE_KEY`)

El workflow `.github/workflows/release.yml` exige de forma **obligatoria** el secreto `TAURI_SIGNING_PRIVATE_KEY` antes de compilar: si no está configurado, el pipeline falla en `validate-version` y nunca publica artefactos oficiales sin firma. Los builds de prueba locales sin firma no deben anunciarse ni subirse como actualizaciones oficiales.

1. Genera el par de claves (una sola vez, en una máquina de confianza):
   ```bash
   pnpm exec tauri signer generate -w ~/.tauri/pyrostudio.key
   ```
   Elige una contraseña robusta. Se crean `pyrostudio.key` (privada) y `pyrostudio.key.pub` (pública).
2. En GitHub: *Settings → Secrets and variables → Actions → New repository secret*:
   - `TAURI_SIGNING_PRIVATE_KEY`: contenido completo de `pyrostudio.key`.
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: la contraseña elegida.
3. La clave pública (`pyrostudio.key.pub`) se configura en `plugins.updater.pubkey` dentro de `src-tauri/tauri.conf.json` (con `bundle.createUpdaterArtifacts: true`).
4. Guarda la clave privada fuera del repositorio (gestor de contraseñas o bóveda). Si se pierde, los clientes instalados no podrán validar actualizaciones firmadas con una clave nueva; si se filtra, rótala y publica una versión con la nueva clave pública.

> Esta firma valida las actualizaciones de Tauri; **no** sustituye a la firma de código del sistema operativo (Authenticode en Windows, notarización en macOS).

---

## 🗒️ Notas de versión

`package.json` es la única fuente de verdad de la versión; `pnpm run version:sync` la copia a `src-tauri/Cargo.toml` y `Cargo.lock`. El procedimiento completo de release está en [`AGENTS.md`](AGENTS.md).

Cada versión lleva sus notas en `docs/RELEASE_NOTES_X.Y.Z.md` (o `docs/RELEASE_NOTES_X.Y.md` para `vX.Y.0`). El workflow de release las usa como cuerpo de la release de GitHub (`scripts/release-notes.mjs`; vista previa con `node scripts/release-notes.mjs vX.Y.Z`).

**Las notas de versión se escriben siempre en inglés**, igual que el encabezado y el pie en `.github/release-body-header.md` y `.github/release-body-footer.md`.

---

## 📝 Commits y Pull Requests

- **Commits claros y atómicos:** usa mensajes cortos siguiendo [Conventional Commits](https://www.conventionalcommits.org/es/) (`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `perf:`), con un ámbito cuando ayude, por ejemplo `fix(grid): limpiar selección al descartar cambios`.
- **Llena la plantilla del pull request:** incluye las comprobaciones de arriba y la lista de verificación de seguridad.
- **Describe tus pruebas:** qué escenarios probaste, en qué sistema operativo y contra qué motor (MariaDB, MySQL, PostgreSQL, Oracle o SQLite).
- **Vincula el issue:** si tu pull request resuelve un issue existente, vincúlalo con `Fixes #123`.

---

## 📄 Licencia

PyroStudio se distribuye bajo la licencia MIT. Ver [`LICENSE`](LICENSE).
