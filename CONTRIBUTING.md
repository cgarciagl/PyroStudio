# Contributing to PyroStudio

> 🇪🇸 [Leer en español](CONTRIBUTING.es.md)

Thanks for your interest in **PyroStudio**, a fast, native desktop client for **MariaDB, MySQL, PostgreSQL, SQL Server, Oracle, Firebird and SQLite**, built on **Tauri v2 (Rust)** and **React 19 (TypeScript + Tailwind CSS)**.

To keep the product secure, fast and consistent, every contribution follows the guidelines below. The full rules for the code base are in [`AGENTS.md`](AGENTS.md).

---

## 📜 Code of Conduct

We are committed to an inclusive, respectful and professional environment for everyone, whatever their experience, identity or background. Constructive communication and mutual respect are expected in issues, pull requests and every discussion channel.

---

## 💬 Bugs, ideas and security

- **Bugs:** use the [bug report template](.github/ISSUE_TEMPLATE/bug_report.yml). Include your operating system, PyroStudio version, database engine and connection type (direct TCP, TLS, SSH, local file or HTTP tunnel).
- **Ideas:** use the [feature request template](.github/ISSUE_TEMPLATE/feature_request.yml).
- **Vulnerabilities:** don't open a public issue. Follow the [Security Policy](SECURITY.md).

Never paste passwords, tokens or connection strings with credentials in an issue.

---

## 🛠️ Local Development Requirements

1. **Node.js** (CI uses Node.js 24) and **pnpm**. The pnpm version comes from `packageManager` in `package.json`; `corepack enable` installs it for you.
2. **Rust** (latest stable, with `rustfmt`).
3. Native tools for your operating system:
   - **Windows:** C++ Build Tools (Visual Studio Installer with the "Desktop development with C++" workload).
   - **macOS:** Xcode Command Line Tools (`xcode-select --install`).
   - **Linux:** `sudo apt install build-essential libwebkit2gtk-4.1-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`.
4. **PHP**, only if you change the HTTP tunnel scripts in `tunnel/`.

---

## 🔄 Contribution Workflow

1. **Fork** the repository and clone your copy:
   ```bash
   git clone https://github.com/YOUR_USER/PyroStudio.git
   cd PyroStudio
   ```
2. **Install frontend dependencies:**
   ```bash
   pnpm install
   ```
3. **Create a descriptive branch** from `main`:
   ```bash
   git checkout -b feature/new-feature
   # or
   git checkout -b fix/bug-fix
   ```
4. **Run the app in development mode:**
   ```bash
   pnpm run tauri:dev
   ```
   Use `pnpm run tauri:dev` and `pnpm run tauri:build`, not `pnpm exec tauri`: these scripts sync the version before calling Tauri.

---

## ⚠️ Critical Project Rules (see AGENTS.md)

Pull requests that break these rules will be asked for changes:

1. **Production builds:**
   - **NEVER** run `cargo build --release` inside `src-tauri` to produce user binaries. It skips the embedded frontend assets.
   - Always use `pnpm run build` followed by `pnpm run tauri:build --no-bundle` (Windows) or `pnpm run tauri:build` (macOS).
2. **Credential security:**
   - Passwords, tokens and private keys are **NEVER** stored in `localStorage` or sent in plain text to the frontend. The frontend only keeps a `credentialId`.
   - Always use the AES-256-GCM encrypted vault (`credentials.rs`). IPC responses such as `ConnectionInfo` and `ConnectionConfig` skip secrets with `#[serde(skip_serializing)]`.
3. **No native browser dialogs:**
   - **NEVER** use `alert()`, `confirm()`, `prompt()` or `window.alert()`. They freeze the WebView in Tauri on WebKit/WebKitGTK.
   - Use `ConfirmModal` or the global actions `useUIStore.getState().showAlert(...)` and `showConfirm(...)`.
4. **Tables without a primary key:** respect the `noPrimaryKeyMode` preference (Full Row or Strict). **NEVER** use the first column as an arbitrary primary key fallback.
5. **Connection pool:** never run `USE database` on the shared pool without acquiring the connection. Qualify queries with escaped identifiers (`qualify_table(db, table)`).
6. **Table mode and query mode parity:** `DataGridCanvas.tsx` is shared by the table viewer and the query editor. Don't duplicate editing logic in `QueryEditorTab.tsx`, and check that a change in one mode is applied to the other when it makes sense.
7. **Spanish and English (i18n):** every new view, setting or fix is implemented in **both** `es` and `en`. No literal user-facing text: use `useTranslation` or `i18n.t`, and add every key to `src/i18n/locales/es/` and `src/i18n/locales/en/` with the same `{{...}}` placeholders.
8. **Minimal interface:** read [`docs/DESIGN_GUIDE.md`](docs/DESIGN_GUIDE.md) before changing a view. Use the primitives in `src/components/ui/styles.ts` and the theme tokens, one orange accent for the main action, and nothing purely decorative (gradients, glows, pulsing icons, hover scaling).
9. **Untrusted Markdown:** AI responses are rendered with `src/utils/safeMarkdown.ts`. Never use `marked` directly with `dangerouslySetInnerHTML`.

---

## 🧪 Required Validation and Tests

Before sending a pull request, run **all** local checks:

```bash
# 1. Check Rust formatting
cargo fmt --check --manifest-path src-tauri/Cargo.toml

# 2. Check that the Rust backend compiles
cargo check --manifest-path src-tauri/Cargo.toml

# 3. Run Rust unit tests
cargo test --manifest-path src-tauri/Cargo.toml

# 4. Check that the version is the same in package.json, Cargo.toml and Cargo.lock
pnpm run version:check

# 5. Run frontend tests (Vitest), including i18n key parity and the style guide test
pnpm test

# 6. Check TypeScript types and the Vite bundle
pnpm run build
```

If you change the HTTP tunnel (`tunnel/`), also run:

```bash
php tunnel/tests/tunnel_test.php
php tunnel/tests/tunnel_hosts_test.php
```

### What CI checks

The pipeline in `.github/workflows/ci.yml` runs on every pull request to `main`:

- **Rust:** `cargo fmt --check`, `cargo check` and `cargo test` on Windows, macOS and Ubuntu 24.04.
- **Frontend:** `pnpm install --frozen-lockfile`, `pnpm run version:check`, `pnpm test` and `pnpm run build`.
- **PHP tunnel:** `php -l` on each tunnel script and the tunnel security tests.
- **Integration:** tests against real PostgreSQL, MariaDB/MySQL and Oracle servers, including the `DatabaseBackend` contract suite.

---

## 🔏 Release signing (`TAURI_SIGNING_PRIVATE_KEY`)

The `.github/workflows/release.yml` workflow **requires** the `TAURI_SIGNING_PRIVATE_KEY` secret before building: if it is missing, the pipeline fails in `validate-version` and never publishes unsigned official artifacts. Unsigned local test builds must not be announced or uploaded as official updates.

1. Generate the key pair (once, on a trusted machine):
   ```bash
   pnpm exec tauri signer generate -w ~/.tauri/pyrostudio.key
   ```
   Choose a strong password. This creates `pyrostudio.key` (private) and `pyrostudio.key.pub` (public).
2. On GitHub: *Settings → Secrets and variables → Actions → New repository secret*:
   - `TAURI_SIGNING_PRIVATE_KEY`: the full contents of `pyrostudio.key`.
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: the password you chose.
3. The public key (`pyrostudio.key.pub`) goes in `plugins.updater.pubkey` in `src-tauri/tauri.conf.json` (with `bundle.createUpdaterArtifacts: true`).
4. Keep the private key outside the repository (password manager or vault). If it is lost, installed clients can't validate updates signed with a new key. If it leaks, rotate it and publish a version with the new public key.

> This signature validates Tauri updates; it does **not** replace operating system code signing (Authenticode on Windows, notarization on macOS).

---

## 🗒️ Release Notes

`package.json` is the single source of truth for the version; `pnpm run version:sync` copies it to `src-tauri/Cargo.toml` and `Cargo.lock`. The full release procedure is in [`AGENTS.md`](AGENTS.md).

Each version has its notes in `docs/RELEASE_NOTES_X.Y.Z.md` (or `docs/RELEASE_NOTES_X.Y.md` for `vX.Y.0`). The release workflow uses them as the body of the GitHub release (`scripts/release-notes.mjs`; preview with `node scripts/release-notes.mjs vX.Y.Z`).

**Release notes are always written in English**, like the header and footer in `.github/release-body-header.md` and `.github/release-body-footer.md`.

---

## 📝 Commits and Pull Requests

- **Clear, atomic commits:** use short messages following [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `perf:`), with a scope when it helps, for example `fix(grid): clear selection when discarding changes`.
- **Fill in the pull request template:** it lists the checks above and the security checklist.
- **Describe your tests:** which scenarios you tried, on which operating system and against which engine (MariaDB, MySQL, PostgreSQL, Oracle or SQLite).
- **Link the issue:** if your pull request fixes an existing issue, link it with `Fixes #123`.

---

## 📄 License

PyroStudio is distributed under the MIT License. See [`LICENSE`](LICENSE).
