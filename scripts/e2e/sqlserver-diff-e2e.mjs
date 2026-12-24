#!/usr/bin/env node
/**
 * SQL Server E2E: real execution plans and schema diff, against the compiled
 * PyroStudio binary (tauri-driver + Xvfb, see run-tauri-driver.sh).
 *
 * 1. EXPLAIN a join + aggregate and press "Ejecutar con ANALYZE": the actual
 *    plan (rows, executions, time per operator) must appear.
 * 2. Compare schemas pyro_da -> pyro_db, preview the migration, open it in
 *    the editor and run it; a second comparison must find them identical.
 *
 * Fixtures: scripts/e2e/fixtures/plans-sqlserver.sql (database `shop`) and
 * scripts/e2e/fixtures/schema-diff-sqlserver.sql (schemas pyro_da / pyro_db),
 * e.g. sqlcmd -C -S localhost -U sa -P ... -i <file>. Reload the second one
 * before each run: the journey migrates pyro_db.
 *
 * Environment:
 *   TAURI_DRIVER_URL   default http://127.0.0.1:4444
 *   PYRO_E2E_BINARY    default src-tauri/target/debug/pyro-studio
 *   PYRO_E2E_CONN      user/password@host:port/database
 *                      default sa/PyroPass123!@127.0.0.1:1433/shop
 *   PYRO_E2E_SHOTS     folder for screenshots and report.json, default e2e-shots-mssql-diff
 */

import fs from "node:fs";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");
const SHOTS = path.resolve(process.env.PYRO_E2E_SHOTS || "e2e-shots-mssql-diff");
const LANG = process.env.PYRO_E2E_LANG === "en" ? "en" : "es";
const ENGINE = "ms";
const conn = /^([^/]+)\/([^@]*)@([^:/]+):(\d+)\/(.+)$/.exec(
  process.env.PYRO_E2E_CONN || "sa/PyroPass123!@127.0.0.1:1433/shop",
);
if (!conn) throw new Error("PYRO_E2E_CONN must be user/password@host:port/database");
const [, USER, PASSWORD, HOST, PORT, DATABASE] = conn;
const SQLITE_FILE = "";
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

const pageText = (selector = "body") => js(`return [...document.querySelectorAll(arguments[0])].filter(e=>e.getClientRects().length>0).map(e=>e.innerText).join("\\n")`, selector);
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
  console.log(`[E2E][${ENGINE}] ok  ${name}`);
}


const setSql = (sql) => js(
  `const ed = [...document.querySelectorAll('.cm-content')].find((e) => e.getClientRects().length > 0);
   ed.focus(); document.execCommand('selectAll');
   const dt = new DataTransfer(); dt.setData('text/plain', arguments[0]);
   ed.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));`, sql);
const fillByLabel = (labelRe, value) => js(
  `const re = new RegExp(arguments[0], 'i');
   const lab = [...document.querySelectorAll('label')].find(l => re.test(l.textContent||'') && l.getClientRects().length>0);
   if (!lab) return false;
   const e = lab.parentElement.querySelector('input');
   Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, arguments[1]);
   e.dispatchEvent(new Event('input', { bubbles: true }));
   return true;`, labelRe, value);
const report = {};
try {
  await step("app renders", async () => {
    await waitFor(() => js("return (document.getElementById('root')?.innerHTML.length || 0) > 100"), "React root");
    await sleep(1500);
    await clickButton("^Español");
    await sleep(500);
    await clickButton("^(Omitir introducción|Skip introduction)$");
  });
  await step("connect", async () => {
    await clickButton("^(Nueva conexión|New connection)$");
    await sleep(1000);
    await clickButton(ENGINE === "pg" ? "^PostgreSQL$" : ENGINE === "my" ? "^MariaDB / MySQL$" : ENGINE === "lite" ? "^SQLite$" : ENGINE === "ora" ? "^Oracle$" : "^SQL Server$");
    await sleep(500);
    if (ENGINE === "lite") { await fill("input[placeholder^='Selecciona un archivo']", SQLITE_FILE); } else {
    await fill("input[placeholder='127.0.0.1']", HOST);
    await fill("input[type=number]", PORT);
    await fill("input[placeholder='root']", USER);
    await fill("input[type=password]", PASSWORD);
    if (!(await fillByLabel(ENGINE === "ora" ? "Servicio" : "Base de datos", DATABASE))) throw new Error("db field"); }
    await shot("00-form");
    await clickButton("^(Guardar y conectar|Save and connect)$", true);
    await waitText(ENGINE === "pg" ? "PostgreSQL \\d+" : ENGINE === "my" ? "MariaDB|MySQL" : ENGINE === "lite" ? "SQLite" : ENGINE === "ora" ? "Oracle" : "SQL Server \\d+", "version", "body", 30_000);
    await sleep(1500);
    if (!(await pageText(".cm-content"))) { await clickButton("^Nueva consulta$"); await sleep(1000); }
    await shot("00-connected");
  });

  const selectValue = (index, value) => js(
    `const s = [...document.querySelectorAll('[data-schema-diff-config] select')][arguments[0]];
     if (!s || ![...s.options].some(o => o.value === arguments[1])) return false;
     Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(s, arguments[1]);
     s.dispatchEvent(new Event('change', { bubbles: true }));
     return true;`, index, value);
  const explain = async () => {
    await js("const b=[...document.querySelectorAll(\"button[title]\")].find(b=>/EXPLAIN/.test(b.title) && b.getClientRects().length>0); b.click(); return true;");
    await waitFor(() => js("return [...document.querySelectorAll('.pyro-query-plan')].some(e=>e.getClientRects().length>0)"), "plan viewer", 30_000);
    await sleep(800);
  };
  await step("analyze select", async () => {
    await setSql("SELECT c.city, count(*) AS n FROM customers c JOIN orders o ON o.customer_id = c.id WHERE c.id < 500 GROUP BY c.city");
    await explain();
    if (!(await clickButton("^Ejecutar con ANALYZE$"))) throw new Error("no ANALYZE button");
    await waitText("Ejecución real", "analyze result", ".pyro-query-plan", 30_000);
    await sleep(800);
    report.analyzeSelect = await pageText(".pyro-query-plan");
    if (!/Filas reales/.test(report.analyzeSelect)) throw new Error("no actual rows");
    await shot("a1-analyze-select");
  });
  await step("schema diff", async () => {
    await openTool("Diferencias de esquema");
    await waitFor(() => js("return !!document.querySelector('[data-schema-diff-config] select')"), "diff form");
    await sleep(800);
    if (!(await selectValue(0, "pyro_da")) || !(await selectValue(1, "pyro_db"))) {
      const opts = await js("return [...document.querySelectorAll('[data-schema-diff-config] select option')].map(o=>o.value).join(',')");
      throw new Error("schemas not listed: " + opts);
    }
    await sleep(300);
    await clickButton("^Comparar estructuras$");
    await waitText("Diferencias totales", "diff result", "body", 30_000);
    await sleep(800);
    report.diff = await pageText("body");
    await shot("d1-diff");
    await clickButton("Previsualizar migración");
    await waitText("Plan de migración SQL", "migration modal", "body", 30_000);
    await sleep(800);
    report.plan = await pageText("body");
    await shot("d2-plan");
    await clickButton("^Abrir en editor SQL$");
    await sleep(2000);
    await shot("d3-editor");
    await clickButton("^Ejecutar\\s*todo");
    await sleep(2500);
    for (let k = 0; k < 3; k++) {
      if (await clickButton("^(Ejecutar de todos modos|Confirmar|Ejecutar igualmente|Sí, ejecutar)", true)) await sleep(2500);
    }
    await sleep(2000);
    report.applied = await pageText("body");
    await shot("d4-applied");
  });
  await step("schema diff identical", async () => {
    await openTool("Diferencias de esquema");
    await waitFor(() => js("return [...document.querySelectorAll('[data-schema-diff-config] select')].filter(e=>e.getClientRects().length>0).length >= 2"), "diff form 2");
    await sleep(800);
    await js(`const sel = [...document.querySelectorAll('[data-schema-diff-config] select')].filter(e=>e.getClientRects().length>0);
      [[0,'pyro_da'],[1,'pyro_db']].forEach(([i,v]) => { const s = sel[i]; Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(s, v); s.dispatchEvent(new Event('change', { bubbles: true })); });`);
    await sleep(300);
    await clickButton("^Comparar estructuras$", true);
    await waitText("Los esquemas son idénticos|Diferencias totales", "second diff", "body", 30_000);
    await sleep(800);
    report.second = await pageText("body");
    await shot("d5-second");
    if (!/Los esquemas son idénticos/.test(report.second)) throw new Error("schemas still differ");
  });
  fs.writeFileSync(path.join(SHOTS, "report.json"), JSON.stringify(report, null, 2));
  console.log(`PASS ${steps.join(", ")}`);
} catch (e) {
  console.error("FAIL", e.message);
  try { await shot("zz-failure"); } catch {}
  fs.writeFileSync(path.join(SHOTS, "report.json"), JSON.stringify(report, null, 2));
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
