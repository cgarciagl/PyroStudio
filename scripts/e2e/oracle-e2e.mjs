#!/usr/bin/env node
/**
 * Oracle E2E journey against the compiled PyroStudio binary (tauri-driver).
 *
 * Needs the Oracle demo from docs/demo/oracle (schema PYRO) and a running
 * tauri-driver under Xvfb, as in run-tauri-driver.sh. Start tauri-driver with
 * empty XDG_DATA_HOME and XDG_CONFIG_HOME folders: the app restores the tabs of
 * the last session, which would get in the way. It connects through the
 * real connection form, opens a table, runs a query, opens a package, and
 * visits the server tools. Each step is checked and saved as a screenshot.
 *
 * Environment:
 *   TAURI_DRIVER_URL   default http://127.0.0.1:4444
 *   PYRO_E2E_BINARY    default src-tauri/target/debug/pyro-studio
 *   PYRO_E2E_ORACLE    user/password@host:port/service
 *                      default system/pyroadmin@127.0.0.1:1521/FREEPDB1
 *   PYRO_E2E_SHOTS     folder for the screenshots, default e2e-shots
 *   PYRO_E2E_LANG      es (default) or en: the language picked on the first start
 */

import fs from "node:fs";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");
const SHOTS = path.resolve(process.env.PYRO_E2E_SHOTS || "e2e-shots");
const LANG = process.env.PYRO_E2E_LANG === "en" ? "en" : "es";
const ORACLE = process.env.PYRO_E2E_ORACLE || "system/pyroadmin@127.0.0.1:1521/FREEPDB1";
const match = /^([^/]+)\/([^@]*)@([^:/]+):(\d+)\/(.+)$/.exec(ORACLE);
if (!match) throw new Error("PYRO_E2E_ORACLE must be user/password@host:port/service");
const [, USER, PASSWORD, HOST, PORT, SERVICE] = match;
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
  console.log(`[E2E][oracle] ok  ${name}`);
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
    await clickButton("^Oracle$");
    await sleep(500);
    await fill("input[placeholder='127.0.0.1']", HOST);
    await fill("input[type=number]", PORT);
    await fill("input[placeholder='root']", USER);
    await fill("input[type=password]", PASSWORD);
    await fill("input[placeholder='FREEPDB1']", SERVICE);
    await shot("01-connection-form");
    await clickButton("^(Guardar y conectar|Save and connect)$", true);
    await waitText("Oracle \\d+\\.\\d+", "Oracle version in the status bar", "body", 30_000);
    await waitText("PYRO", "PYRO schema in the explorer", "aside");
  });

  await step("explore the schema", async () => {
    // The connection starts on its own schema; the picker is only needed for another one.
    await waitText("CUSTOMERS", "tables in the explorer", "aside");
    for (const name of ["ORDERS", "PRODUCTS", "COUNTRIES"]) {
      if (!new RegExp(name).test(await pageText("aside"))) throw new Error(`Missing table ${name}`);
    }
    await waitText("(Paquetes|Packages) 1", "package folder", "aside");
  });

  await step("open a table in the grid", async () => {
    await clickText("CUSTOMERS", "aside");
    await waitText("3 (de|of) 3", "three customer rows", "main");
    await shot("02-table-grid");
  });

  await step("run a query in the editor", async () => {
    await clickButton("^(Nueva consulta|New query)$");
    await waitFor(() => js("return Boolean(document.querySelector('.cm-content'))"), "SQL editor");
    const sql = [
      "SELECT c.NAME, co.NAME AS COUNTRY, COUNT(o.ID) AS ORDERS, NVL(SUM(o.TOTAL), 0) AS TOTAL",
      "FROM CUSTOMERS c",
      "JOIN COUNTRIES co ON co.CODE = c.COUNTRY_CODE",
      "LEFT JOIN ORDERS o ON o.CUSTOMER_ID = c.ID",
      "GROUP BY c.NAME, co.NAME",
      "ORDER BY TOTAL DESC",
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
    await waitText("3 (fila|row)", "query result rows", "main", 30_000);
    await shot("03-query-editor");
  });

  await step("open a package", async () => {
    await clickText("Paquetes 1", "aside").then((ok) => ok || clickText("Packages 1", "aside"));
    await waitText("PKG_SHOP", "package in the explorer", "aside");
    if (/(Procedimientos|Procedures) ·/.test(await pageText("main"))) {
      throw new Error("The packages folder opened the procedures browser");
    }
    await clickText("PKG_SHOP", "aside");
    await waitFor(
      () => js("return /PACKAGE/i.test([...document.querySelectorAll('.cm-content')].map(e => e.innerText).join('\\n'))"),
      "package source",
    );
    await shot("04-package");
  });

  await step("dashboard", async () => {
    await openTool("(Panel de control|Dashboard)");
    await waitText("Oracle", "dashboard metrics", "main", 30_000);
    await shot("05-dashboard");
  });

  await step("locks inspector", async () => {
    await openTool("(Inspector de bloqueos|Locks inspector)");
    await waitText("(Transacciones|Transactions)", "locks report", "main", 30_000);
    await shot("06-locks");
  });

  await step("slow queries", async () => {
    await openTool("(Consultas lentas|Slow queries)");
    await waitText("(SQL|Consulta|Query)", "slow query list", "main", 30_000);
    await shot("07-slow-queries");
  });

  await step("users and privileges", async () => {
    await openTool("(Usuarios y privilegios|Users & privileges)");
    await waitText("PYRO", "PYRO user listed", "main", 30_000);
    await shot("08-users");
  });

  await step("ER diagram", async () => {
    await openTool("(Diagrama ER|ER diagram)");
    await waitFor(
      () => js("return /ORDER_ITEMS/.test(document.querySelector('main')?.innerText || '') || /ORDER_ITEMS/.test(document.querySelector('main svg')?.textContent || '')"),
      "ER diagram tables",
      30_000,
    );
    await shot("09-er-diagram");
  });

  console.log(`[E2E][oracle] passed ${steps.length} steps; screenshots in ${SHOTS}`);
} catch (err) {
  await shot("failure").catch(() => {});
  throw err;
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
