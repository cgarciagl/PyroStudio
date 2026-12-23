#!/usr/bin/env node
/**
 * Query plan E2E journey on every engine, against the compiled PyroStudio
 * binary (tauri-driver + Xvfb, see run-tauri-driver.sh).
 *
 * Loads 12 queries (point lookups, joins, aggregates, sorts, CTE, EXISTS,
 * correlated subquery, view, UNION, LIKE) into the editor, runs EXPLAIN on
 * each and reads the relational table and the hierarchical tree. Writes one
 * screenshot per view and report.json with the text of each plan, to review
 * the summary (access, estimated rows, index) and the notes.
 *
 * Fixtures (same `shop` data on every engine): scripts/e2e/fixtures/plans-*.sql
 *   PostgreSQL  psql -f plans-postgres.sql        (schema `shop`)
 *   MariaDB     mariadb < plans-mariadb.sql        (database `shop`, needs the Sequence engine)
 *   SQL Server  sqlcmd -C -i plans-sqlserver.sql   (database `shop`, schema dbo)
 *   Oracle      sqlplus user/pass@db @plans-oracle.sql
 *   SQLite      sqlite3 e2e-shop.sqlite < plans-sqlite.sql
 *
 * Environment:
 *   TAURI_DRIVER_URL   default http://127.0.0.1:4444
 *   PYRO_E2E_BINARY    default src-tauri/target/debug/pyro-studio
 *   PYRO_E2E_ENGINE    postgres (default), mariadb, sqlserver, oracle or sqlite
 *   PYRO_E2E_CONN      user/password@host:port/database (service name on Oracle)
 *   PYRO_E2E_SQLITE    SQLite file, default e2e-shop.sqlite
 *   PYRO_E2E_SHOTS     folder for screenshots and report.json, default e2e-shots-plans
 *
 * Start tauri-driver with empty XDG_DATA_HOME and XDG_CONFIG_HOME folders so
 * the app starts cleanly.
 */

import fs from "node:fs";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");
const SHOTS = path.resolve(process.env.PYRO_E2E_SHOTS || "e2e-shots-plans");
const LANG = process.env.PYRO_E2E_LANG === "en" ? "en" : "es";
const ENGINE = { postgres: "pg", mysql: "my", mariadb: "my", sqlserver: "ms", oracle: "ora", sqlite: "lite" }[
  process.env.PYRO_E2E_ENGINE || "postgres"
];
if (!ENGINE) throw new Error("PYRO_E2E_ENGINE must be postgres, mariadb, sqlserver, oracle or sqlite");
const DEFAULT_CONN = {
  pg: "postgres/pyro@127.0.0.1:5432/postgres",
  my: "root/pyro@127.0.0.1:3306/shop",
  ms: "sa/PyroPass123!@127.0.0.1:1433/shop",
  ora: "pyro/PyroPass1@127.0.0.1:1521/FREEPDB1",
  lite: "-/-@-:0/-",
}[ENGINE];
const conn = /^([^/]+)\/([^@]*)@([^:/]+):(\d+)\/(.+)$/.exec(process.env.PYRO_E2E_CONN || DEFAULT_CONN);
if (!conn) throw new Error("PYRO_E2E_CONN must be user/password@host:port/database");
const [, USER, PASSWORD, HOST, PORT, DATABASE] = conn;
const SQLITE_FILE = path.resolve(process.env.PYRO_E2E_SQLITE || "e2e-shop.sqlite");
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


let QS = ["SELECT * FROM customers WHERE id = 42", "SELECT * FROM customers WHERE city = 'Lima'", "SELECT o.id, c.name FROM orders o JOIN customers c ON c.id = o.customer_id WHERE o.customer_id = 77", "SELECT c.city, count(*) AS n, sum(o.total) FROM orders o JOIN customers c ON c.id = o.customer_id GROUP BY c.city ORDER BY n DESC", "SELECT * FROM orders WHERE status = 'paid' ORDER BY created DESC", "WITH t AS (SELECT customer_id, sum(total) s FROM orders GROUP BY customer_id) SELECT c.name, t.s FROM t JOIN customers c ON c.id = t.customer_id WHERE t.s > 5000", "SELECT * FROM customers c WHERE EXISTS (SELECT 1 FROM orders o WHERE o.customer_id = c.id AND o.status = 'new')", "SELECT o.id, (SELECT count(*) FROM order_lines l WHERE l.order_id = o.id) AS n_lines FROM orders o WHERE o.id < 100", "SELECT * FROM v_big", "SELECT product, sum(qty) FROM order_lines GROUP BY product", "SELECT id FROM orders UNION SELECT id FROM customers", "SELECT * FROM order_lines WHERE product LIKE 'prod 1%'"];
if (ENGINE === "pg") QS = QS.map((q) => q.replace(/\b(FROM|JOIN) (customers|orders|order_lines|v_big)\b/g, "$1 shop.$2"));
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
  let i = 0;
  for (const sql of QS) {
    const name = String(++i).padStart(2, "0");
    await step(`plan ${name}`, async () => {
      await setSql(sql);
      await sleep(400);
      await js("const b=[...document.querySelectorAll(\"button[title]\")].find(b=>/EXPLAIN/.test(b.title) && b.getClientRects().length>0); b.click(); return true;");
      await sleep(1500);
      await waitFor(() => js("return [...document.querySelectorAll('.pyro-query-plan')].some(e=>e.getClientRects().length>0)"), "plan viewer", 30_000);
      await sleep(800);
      await clickButton("^(Tabla relacional|Relational table)$");
      await sleep(400);
      report[name] = { sql, table: await pageText(".pyro-query-plan") };
      await shot(`${name}-1-table`);
      await clickButton("^(Árbol jerárquico|Hierarchical tree)$");
      await sleep(600);
      report[name].tree = await pageText(".pyro-query-plan");
      await shot(`${name}-2-tree`);
    });
  }
  fs.writeFileSync(path.join(SHOTS, "report.json"), JSON.stringify(report, null, 2));
  console.log(`PASS ${steps.join(", ")}`);
} catch (e) {
  console.error("FAIL", e.message);
  try { await shot("zz-failure"); } catch {}
  fs.writeFileSync(path.join(SHOTS, "report.json"), JSON.stringify(report, null, 2));
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
