#!/usr/bin/env node
/**
 * Firebird E2E journey against the compiled PyroStudio binary (tauri-driver).
 *
 * Needs the Firebird demo from docs/demo/firebird (the small store of init.sql)
 * and a running tauri-driver under Xvfb, as in run-tauri-driver.sh. Start
 * tauri-driver with empty XDG_DATA_HOME and XDG_CONFIG_HOME folders so the app
 * starts cleanly. It connects through the real connection form, opens a table,
 * runs a query, and visits the server tools and ER diagram.
 *
 * Environment:
 *   TAURI_DRIVER_URL    default http://127.0.0.1:4444
 *   PYRO_E2E_BINARY     default src-tauri/target/debug/pyro-studio
 *   PYRO_E2E_FIREBIRD   user/password@host:port/database
 *                       default SYSDBA/masterkey@127.0.0.1:3050//var/lib/firebird/data/pyro.fdb
 *   PYRO_E2E_SHOTS      folder for the screenshots, default e2e-shots
 *   PYRO_E2E_LANG       es (default) or en: the language picked on the first start
 */

import fs from "node:fs";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");
const SHOTS = path.resolve(process.env.PYRO_E2E_SHOTS || "e2e-shots");
const LANG = process.env.PYRO_E2E_LANG === "en" ? "en" : "es";
const FIREBIRD = process.env.PYRO_E2E_FIREBIRD || "SYSDBA/masterkey@127.0.0.1:3050//var/lib/firebird/data/pyro.fdb";
const match = /^([^/]+)\/([^@]*)@([^:/]+):(\d+)\/(.+)$/.exec(FIREBIRD);
if (!match) throw new Error("PYRO_E2E_FIREBIRD must be user/password@host:port/database");
const [, USER, PASSWORD, HOST, PORT, DATABASE] = match;
// The explorer names the database after its file.
const NODE = DATABASE.split(/[\\/]/).pop();
fs.mkdirSync(SHOTS, { recursive: true });

async function wd(method, endpoint, body) {
  const res = await fetch(`${DRIVER}${endpoint}`, {
    method,
    headers: { "Content-Type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
  });
  const json = await res.json();
  if (!res.ok || json.value?.error) {
    throw new Error(`WebDriver ${method} ${endpoint} failed: ${JSON.stringify(json).slice(0, 400)}`);
  }
  return json.value;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const session = await wd("POST", "/session", {
  capabilities: { alwaysMatch: { "tauri:options": { application: BIN } } },
});
const sid = session.sessionId;
const js = (script, ...args) => wd("POST", `/session/${sid}/execute/sync`, { script, args });
// The walkthrough matches the interface in PYRO_E2E_LANG. A first run follows the OS
// language, so pick that language explicitly (as a user would) and reload first.
await js(
  `const key = "pyro_preferences_v1";
  const prefs = JSON.parse(localStorage.getItem(key) || "{}");
  if (prefs.language !== arguments[0]) { localStorage.setItem(key, JSON.stringify({ ...prefs, language: arguments[0] })); location.reload(); }`,
  LANG,
);
await new Promise((resolve) => setTimeout(resolve, 3000));

async function waitFor(fn, label, timeoutMs = 20_000) {
  const deadline = Date.now() + timeoutMs;
  let lastErr;
  while (Date.now() < deadline) {
    try {
      const val = await fn();
      if (val) return val;
    } catch (err) {
      lastErr = err;
    }
    await sleep(300);
  }
  throw new Error(`Timed out waiting for ${label}${lastErr ? `: ${lastErr.message}` : ""}`);
}

/** Clicks the first button whose text (or aria-label) matches; `last` picks the last one. */
const clickButton = (pattern, last = false) =>
  js(
    `const re = new RegExp(arguments[0], 'i');
     const all = [...document.querySelectorAll('button,[role=menuitem],[role=tab]')]
       .filter((b) => b.getClientRects().length > 0)
       .filter((b) => re.test((b.textContent || '').trim()) || re.test(b.getAttribute('aria-label') || ''));
     const b = arguments[1] ? all[all.length - 1] : all[0];
     if (!b) return false;
     b.scrollIntoView({ block: 'center' });
     b.click();
     return true;`,
    pattern,
    last,
  );

/** Clicks the innermost element whose whole text is `text` inside `scope`. */
const clickText = (text, scope = "body") =>
  js(
    `const els = [...document.querySelectorAll(arguments[1] + ' *')].filter(
       (e) => (e.textContent || '').trim() === arguments[0] &&
         [...e.children].every((c) => (c.textContent || '').trim() !== arguments[0]));
     const el = els[els.length - 1];
     if (!el) return false;
     el.scrollIntoView({ block: 'center' });
     (el.closest('button,a,[role=treeitem],[role=tab],[role=menuitem]') || el).click();
     return true;`,
    text,
    scope,
  );

/** Sets a React-controlled input through the native setter. */
const fill = (selector, value) =>
  js(
    `const e = document.querySelector(arguments[0]);
     if (!e) return false;
     Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, arguments[1]);
     e.dispatchEvent(new Event('input', { bubbles: true }));
     e.dispatchEvent(new Event('change', { bubbles: true }));
     return true;`,
    selector,
    value,
  );

const pageText = (selector = "body") => js(`return document.querySelector(arguments[0])?.innerText || ''`, selector);
const waitText = (pattern, label, selector = "body", timeoutMs) =>
  waitFor(async () => new RegExp(pattern, "i").test(await pageText(selector)), label, timeoutMs);

async function shot(name) {
  await sleep(600);
  const b64 = await wd("GET", `/session/${sid}/screenshot`);
  fs.writeFileSync(path.join(SHOTS, `${name}.png`), Buffer.from(b64, "base64"));
}

async function noCrash(step) {
  const crashed = await js("return Boolean(document.querySelector('[data-error-boundary]'))");
  if (crashed) throw new Error(`ErrorBoundary shown after: ${step}`);
}

async function openTool(label) {
  await clickButton("^(Herramientas|Tools)");
  await sleep(500);
  if (!(await clickButton(`^${label}`))) throw new Error(`Tool menu item not found: ${label}`);
}

const steps = [];
async function step(name, fn) {
  const started = Date.now();
  await fn();
  await noCrash(name);
  steps.push(`${name} (${Date.now() - started} ms)`);
  console.log(`[E2E][firebird] ok  ${name}`);
}

try {
  await step("app renders", async () => {
    await waitFor(() => js("return (document.getElementById('root')?.innerHTML.length || 0) > 100"), "React root");
    await sleep(1500);
    await clickButton(LANG === "en" ? "^English" : "^Español");
    await sleep(500);
    await clickButton("^(Omitir introducción|Skip introduction)$");
  });

  await step("connect through the form", async () => {
    await clickButton("^(Nueva conexión|New connection)$");
    await sleep(1000);
    await clickButton("^Firebird$");
    await sleep(500);
    await fill("input[placeholder='127.0.0.1']", HOST);
    await fill("input[type=number]", PORT);
    await fill("input[placeholder='root'], input[placeholder='SYSDBA']", USER);
    await fill("input[type=password]", PASSWORD);
    await fill("input[placeholder*='fdb'], input[placeholder*='employee']", DATABASE);
    await shot("01-connection-form");
    await clickButton("^(Conectar|Connect)$", true);
    await waitText("Firebird \\d+\\.\\d+", "Firebird version in the status bar", "body", 30_000);
    await waitText(NODE, "database node in the explorer", "aside");
  });

  await step("explore the database", async () => {
    // The tree opens the database by itself; a click would close it again.
    await sleep(1500);
    if (!/CUSTOMERS/.test(await pageText("aside"))) await clickText(NODE, "aside");
    await waitText("CUSTOMERS", "tables in the explorer", "aside");
    for (const name of ["CATEGORIES", "COUNTRIES", "ORDERS", "ORDER_ITEMS", "PRODUCTS"]) {
      if (!new RegExp(name).test(await pageText("aside"))) throw new Error(`Missing table ${name}`);
    }
  });

  await step("open a table in the grid", async () => {
    await clickText("CUSTOMERS", "aside");
    await waitText("8 (de|of) 8", "eight customer rows", "main");
    await shot("02-table-grid");
  });

  await step("run a query in the editor", async () => {
    await clickButton("^(Nueva consulta|New query)$");
    await waitFor(() => js("return Boolean(document.querySelector('.cm-content'))"), "SQL editor");
    const sql = [
      "SELECT c.COUNTRY_CODE, COUNT(o.ID) AS ORDERS, SUM(o.TOTAL) AS SALES",
      "FROM CUSTOMERS c",
      "LEFT JOIN ORDERS o ON o.CUSTOMER_ID = c.ID",
      "GROUP BY c.COUNTRY_CODE",
      "ORDER BY SALES DESC NULLS LAST",
    ].join("\n");
    await js(
      `const ed = [...document.querySelectorAll('.cm-content')].find((e) => e.getClientRects().length > 0);
       ed.focus();
       document.execCommand('selectAll');
       const dt = new DataTransfer();
       dt.setData('text/plain', arguments[0]);
       ed.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));`,
      sql,
    );
    await clickButton("^(Ejecutar|Run)");
    await waitText("\\d+ (fila|row)", "query result rows", "main", 30_000);
    await shot("03-query-editor");
  });

  await step("dashboard", async () => {
    await openTool("(Panel de control|Dashboard)");
    await waitText("Firebird", "dashboard metrics", "main", 30_000);
    await shot("04-dashboard");
  });

  await step("locks inspector", async () => {
    await openTool("(Inspector de bloqueos|Locks inspector)");
    await waitText("(Transacciones|Transactions)", "locks report", "main", 30_000);
    await shot("05-locks");
  });

  await step("slow queries", async () => {
    await openTool("(Consultas lentas|Slow queries)");
    await waitText("(SQL|Consulta|Query)", "slow query list", "main", 30_000);
    await shot("06-slow-queries");
  });

  await step("users and privileges", async () => {
    await openTool("(Usuarios y privilegios|Users & privileges)");
    await waitText("SYSDBA", "SYSDBA user listed", "main", 30_000);
    await shot("07-users");
  });

  await step("ER diagram", async () => {
    await openTool("(Diagrama ER|ER diagram)");
    await waitFor(
      () => js("return /ORDER_ITEMS/.test(document.querySelector('main')?.innerText || '') || /ORDER_ITEMS/.test(document.querySelector('main svg')?.textContent || '')"),
      "ER diagram tables",
      30_000,
    );
    await shot("08-er-diagram");
  });

  console.log(`\n[E2E][firebird] PASS (${steps.length} steps): ${steps.join(", ")}`);
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
