#!/usr/bin/env node
/**
 * Real WebDriver E2E journey against a running tauri-driver instance.
 *
 * Drives the compiled PyroStudio Tauri binary through:
 *  1. App launch & main window verification
 *  2. Built-in SQLite demo connection (real backend IPC + SQLite engine)
 *  3. Schema explorer table discovery and opening a table in the grid
 *  4. Reading, writing and a failing query from the SQL editor
 *  5. Disconnecting
 *
 * Usage:
 *   TAURI_DRIVER_URL=http://127.0.0.1:4444 PYRO_E2E_BINARY=src-tauri/target/debug/pyro-studio \
 *     node scripts/e2e/desktop-e2e.mjs
 *
 * On failure, saves a screenshot to PYRO_E2E_SHOTS (default e2e-shots-desktop).
 */

import fs from "node:fs";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");

async function wd(method, endpoint, body) {
  const res = await fetch(`${DRIVER}${endpoint}`, {
    method,
    headers: { "Content-Type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
  });
  const json = await res.json();
  if (!res.ok || json.value?.error) {
    throw new Error(`WebDriver ${method} ${endpoint} failed: ${JSON.stringify(json)}`);
  }
  return json.value;
}

async function waitFor(fn, timeoutMs = 15_000, label = "condition") {
  const deadline = Date.now() + timeoutMs;
  let lastErr;
  while (Date.now() < deadline) {
    try {
      const val = await fn();
      if (val) return val;
    } catch (err) {
      lastErr = err;
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Timed out waiting for ${label}${lastErr ? `: ${lastErr.message}` : ""}`);
}

const session = await wd("POST", "/session", {
  capabilities: {
    alwaysMatch: {
      "tauri:options": { application: BIN },
    },
  },
});
const sid = session.sessionId;
console.log(`[E2E] Opened Tauri WebDriver session ${sid}`);

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const js = (script, ...args) => wd("POST", `/session/${sid}/execute/sync`, { script, args });
const clickButton = (pattern) =>
  js(
    `const re = new RegExp(arguments[0], 'i');
     const button = [...document.querySelectorAll('button')].find((b) => b.getClientRects().length > 0 &&
       [b.textContent, b.getAttribute('aria-label'), b.title].some((text) => re.test((text || '').trim())));
     button?.click();
     return Boolean(button);`,
    pattern,
  );
/** The data grid is a canvas; its cells are mirrored in an accessible table. */
const gridHas = (text) =>
  js("return [...document.querySelectorAll('canvas')].some((c) => c.textContent.includes(arguments[0]))", text);
async function runSql(sql) {
  await js(
    `const editor = [...document.querySelectorAll('.cm-content')].find((e) => e.getClientRects().length > 0);
     editor.focus();
     document.execCommand('selectAll');
     const data = new DataTransfer();
     data.setData('text/plain', arguments[0]);
     editor.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));`,
    sql,
  );
  await sleep(300);
  if (!(await clickButton("^(Run|Ejecutar|Executar)"))) throw new Error("Run button not found");
}

try {
  // 1. Verify window title and rendered React root
  const title = await wd("GET", `/session/${sid}/title`);
  console.log(`[E2E] Window title: ${title}`);
  if (!title || !title.toLowerCase().includes("pyro")) {
    throw new Error(`Unexpected window title: ${title}`);
  }

  await waitFor(async () => {
    const htmlLen = await wd("POST", `/session/${sid}/execute/sync`, {
      script: "return document.getElementById('root')?.innerHTML.length || 0;",
      args: [],
    });
    return htmlLen > 100;
  }, 15_000, "React root render");

  // 2. Click the built-in SQLite demo button (works in both ES & EN)
  const clickedDemo = await waitFor(async () => {
    return await wd("POST", `/session/${sid}/execute/sync`, {
      script: `
        const btns = Array.from(document.querySelectorAll('button'));
        const demo = btns.find((b) => /demo/i.test(b.textContent || ''));
        if (!demo) return false;
        demo.click();
        return true;
      `,
      args: [],
    });
  }, 15_000, "SQLite demo button");
  console.log(`[E2E] Triggered SQLite demo connection: ${clickedDemo}`);

  // 3. The welcome tour covers the workspace on a first start; then the explorer lists the tables
  await waitFor(() => clickButton("^(Skip introduction|Omitir introducción|Pular introdução)$"), 10_000, "welcome tour");
  await waitFor(
    () => js("return [...document.querySelectorAll('aside *')].some((e) => !e.children.length && e.textContent.trim() === 'productos')"),
    20_000,
    "demo tables in the explorer",
  );
  console.log("[E2E] Connected to real SQLite demo backend via Tauri IPC");

  await js(
    `const el = [...document.querySelectorAll('aside *')].find((e) => !e.children.length && e.textContent.trim() === 'productos');
     const target = el.closest('button,[role=treeitem],a') || el;
     for (const type of ['click', 'dblclick']) target.dispatchEvent(new MouseEvent(type, { bubbles: true }));`,
  );
  await waitFor(() => gridHas("nombre"), 15_000, "table grid");
  console.log("[E2E] Table opened in the grid");

  // 4. SQL editor: read, write, read back and a failing query
  await clickButton("^(New query|Nueva consulta|Nova consulta)$");
  await waitFor(() => js("return [...document.querySelectorAll('.cm-content')].some((e) => e.getClientRects().length > 0)"), 15_000, "SQL editor");
  await runSql("SELECT 'e2e-' || (40 + 2) AS answer");
  await waitFor(() => gridHas("e2e-42"), 15_000, "query result");
  await runSql("UPDATE productos SET nombre = 'e2e-' || 'renamed' WHERE id = 1");
  await sleep(1500);
  await runSql("SELECT upper(nombre) AS changed FROM productos WHERE id = 1");
  await waitFor(() => gridHas("E2E-RENAMED"), 15_000, "updated row");
  await runSql("SELECT * FROM pyro_missing_table");
  await waitFor(() => clickButton("^(Original message|Mensaje original|Mensagem original)$"), 15_000, "explained query error");
  await waitFor(() => js("return /no such table: pyro_missing_table/.test(document.body.innerText)"), 15_000, "query error message");
  await runSql("SELECT nombr AS fixed FROM productos WHERE id = 1");
  await waitFor(() => clickButton("^(Change to|Cambiar por|Trocar por) .nombre.$"), 15_000, "suggested column");
  await clickButton("^(Run|Ejecutar|Executar)");
  await waitFor(() => gridHas("e2e-renamed"), 15_000, "corrected query");
  console.log("[E2E] Query, write, error message and suggested fix verified");

  // Verify no fatal ErrorBoundary crash is shown
  const hasErrorBoundary = await wd("POST", `/session/${sid}/execute/sync`, {
    script: "return Boolean(document.querySelector('[data-error-boundary]'));",
    args: [],
  });
  if (hasErrorBoundary) {
    throw new Error("ErrorBoundary triggered during E2E flow");
  }

  // 5. Disconnect, from the menu of the connection in the explorer
  await js("document.querySelector('[data-connection-switcher] button').click()");
  await sleep(300);
  if (!(await clickButton("^(Disconnect|Desconectar)$"))) throw new Error("Disconnect button not found");
  await waitFor(
    () => js("return [...document.querySelectorAll('[role=status]')].some((e) => /^(Disconnected|Desconectado)$/.test(e.textContent.trim()))"),
    15_000,
    "disconnected state",
  );

  console.log("[E2E] Desktop Tauri E2E flow passed.");
} catch (err) {
  // Evidence for CI: what the window showed when the step failed.
  const shots = path.resolve(process.env.PYRO_E2E_SHOTS || "e2e-shots-desktop");
  fs.mkdirSync(shots, { recursive: true });
  const png = await wd("GET", `/session/${sid}/screenshot`).catch(() => null);
  if (png) fs.writeFileSync(path.join(shots, "failure.png"), Buffer.from(png, "base64"));
  throw err;
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
