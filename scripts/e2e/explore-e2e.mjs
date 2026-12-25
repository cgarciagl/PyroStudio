#!/usr/bin/env node
/**
 * Data profile, charts and "Open in Python" journey on a real server, against the
 * compiled PyroStudio binary (tauri-driver + Xvfb, see run-tauri-driver.sh).
 *
 * Opens a table, waits for its profile, follows the rows behind a figure, draws the
 * charts of the table and of a query result, asks the AI (a stand-in for Ollama that
 * keeps what it receives) and previews the notebook. Prints
 * how long each read takes, so it also measures tables of millions of rows.
 *
 * Environment:
 *   TAURI_DRIVER_URL   default http://127.0.0.1:4444
 *   PYRO_E2E_BINARY    default src-tauri/target/debug/pyro-studio
 *   PYRO_E2E_ENGINE    postgres (default), mariadb, sqlserver, oracle, firebird or sqlite
 *   PYRO_E2E_CONN      user/password@host:port/database (service name on Oracle)
 *   PYRO_E2E_SQLITE    SQLite file, default e2e-shop.sqlite
 *   PYRO_E2E_TABLE     table with numbers and labels, default orders
 *   PYRO_E2E_X, PYRO_E2E_Y, PYRO_E2E_GROUP
 *                      its columns to chart, default id, total and status
 *   PYRO_E2E_DATE      its date column; without it the chart over time is skipped
 *   PYRO_E2E_SECRET    text of a personal value that must never reach the AI, such as "@example.com";
 *                      the query must have a column with it, which is masked in its notebook
 *   PYRO_E2E_AI_URL, PYRO_E2E_AI_MODEL
 *                      a real Ollama, such as http://127.0.0.1:11434, and its model
 *   PYRO_E2E_QUERY     query whose result is profiled, default those columns
 *   PYRO_E2E_ONLY=pivot
 *                      only the pivot table, of the table and of the query
 *   PYRO_E2E_CHECK     module whose default function gets the helpers, to check more in that case
 *   PYRO_E2E_FULL=1    also profiles the whole table
 *   PYRO_E2E_LANG      es (default) or en
 *   PYRO_E2E_WIDTH     window width, default the one of the app
 *   PYRO_E2E_NOTEBOOK=1
 *                      also creates the notebook and saves a chart; the dialogs need someone, or a
 *                      stand-in for the desktop portal, to answer it
 *                      PYRO_E2E_NOTEBOOK=query does it only for the query, not for the table
 *   PYRO_E2E_THEME     light or dark (default)
 *   PYRO_E2E_SHOTS     folder for screenshots, default e2e-shots-explore
 *
 * Start tauri-driver with empty XDG_DATA_HOME and XDG_CONFIG_HOME folders so
 * the app starts cleanly.
 */

import fs from "node:fs";
import http from "node:http";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");
const SHOTS = path.resolve(process.env.PYRO_E2E_SHOTS || "e2e-shots-explore");
const LANG = process.env.PYRO_E2E_LANG === "en" ? "en" : "es";
const ENGINE = { postgres: "pg", mysql: "my", mariadb: "my", sqlserver: "ms", oracle: "ora", firebird: "fb", sqlite: "lite" }[
  process.env.PYRO_E2E_ENGINE || "postgres"
];
if (!ENGINE) throw new Error("PYRO_E2E_ENGINE must be postgres, mariadb, sqlserver, oracle, firebird or sqlite");
const DEFAULT_CONN = {
  pg: "postgres/pyro@127.0.0.1:5432/postgres",
  my: "root/pyro@127.0.0.1:3306/shop",
  ms: "sa/PyroPass123!@127.0.0.1:1433/shop",
  ora: "pyro/PyroPass1@127.0.0.1:1521/FREEPDB1",
  fb: "SYSDBA/masterkey@127.0.0.1:3050//var/lib/firebird/data/pyro.fdb",
  lite: "-/-@-:0/-",
}[ENGINE];
const conn = /^([^/]+)\/([^@]*)@([^:/]+):(\d+)\/(.+)$/.exec(process.env.PYRO_E2E_CONN || DEFAULT_CONN);
if (!conn) throw new Error("PYRO_E2E_CONN must be user/password@host:port/database");
const [, USER, PASSWORD, HOST, PORT, DATABASE] = conn;
const SQLITE_FILE = path.resolve(process.env.PYRO_E2E_SQLITE || "e2e-shop.sqlite");
const TABLE = process.env.PYRO_E2E_TABLE || "orders";
const X = process.env.PYRO_E2E_X || "id";
const Y = process.env.PYRO_E2E_Y || "total";
const GROUP = process.env.PYRO_E2E_GROUP || "status";
const AI_URL = process.env.PYRO_E2E_AI_URL;
const DATE = process.env.PYRO_E2E_DATE;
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

// Stand-in for Ollama: answers something fixed, or what a real one says, and keeps every request.
const aiRequests = [];
const ai = http.createServer((req, res) => {
  let body = "";
  req.on("data", (part) => (body += part));
  req.on("end", async () => {
    aiRequests.push(body);
    res.setHeader("Content-Type", "application/json");
    if (AI_URL) {
      const answer = await fetch(AI_URL + req.url, { method: "POST", headers: { "Content-Type": "application/json" }, body });
      const text = await answer.text();
      console.log(`[E2E] AI answer: ${text}`);
      res.statusCode = answer.status;
      res.end(text);
      return;
    }
    const content = "### What stands out\n- **descuento** is empty in 70% of the rows.\n- **total** has outliers: check them with `ORDER BY total DESC`.";
    res.end(JSON.stringify({ choices: [{ message: { role: "assistant", content }, finish_reason: "stop" }] }));
  });
});
await new Promise((resolve) => ai.listen(0, "127.0.0.1", resolve));
const aiConfig = { enabled: true, provider: "ollama", model: process.env.PYRO_E2E_AI_MODEL || "test", custom_endpoint: `http://127.0.0.1:${ai.address().port}`, privacy_mode: true };
await js(`localStorage.setItem("pyro_ai_config_v2", arguments[0])`, JSON.stringify(aiConfig));
// The walkthrough matches the interface in PYRO_E2E_LANG. A first run follows the OS
// language, so pick that language explicitly (as a user would) and reload first.
await js(
  `const key = "pyro_preferences_v1";
  const prefs = JSON.parse(localStorage.getItem(key) || "{}");
  { localStorage.setItem(key, JSON.stringify({ ...prefs, language: arguments[0], theme: arguments[1] })); location.reload(); }`,
  LANG,
  process.env.PYRO_E2E_THEME || "dark",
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

if (process.env.PYRO_E2E_WIDTH) {
  await wd("POST", `/session/${sid}/window/rect`, { width: Number(process.env.PYRO_E2E_WIDTH), height: 800 });
}
const steps = [];
async function step(name, fn) {
  const started = Date.now();
  await fn();
  await noCrash(name);
  steps.push(`${name} (${Date.now() - started} ms)`);
  console.log(`[E2E][${ENGINE}] ok  ${name}`);
}

/** Ends the journey, from wherever it is asked to. */
class Finished extends Error {}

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
try {
  await step("app renders", async () => {
    await waitFor(() => js("return (document.getElementById('root')?.innerHTML.length || 0) > 100"), "React root");
    await sleep(1500);
    await clickButton(LANG === "en" ? "^English" : "^Español");
    await sleep(500);
    await clickButton("^(Omitir introducción|Skip introduction)$");
  });
  await step("connect", async () => {
    await clickButton("^(Nueva conexión|New connection)$");
    await sleep(1000);
    await clickButton(ENGINE === "pg" ? "^PostgreSQL$" : ENGINE === "my" ? "^MariaDB / MySQL$" : ENGINE === "lite" ? "^SQLite$" : ENGINE === "ora" ? "^Oracle$" : ENGINE === "fb" ? "^Firebird$" : "^SQL Server$");
    await sleep(500);
    if (ENGINE === "lite") { await fill("input[placeholder*='.sqlite3']", SQLITE_FILE); } else {
    await fill("input[placeholder='127.0.0.1']", HOST);
    await fill("input[type=number]", PORT);
    await fill("input[placeholder='root'], input[placeholder='SYSDBA']", USER);
    await fill("input[type=password]", PASSWORD);
    if (ENGINE === "fb") await fill("input[placeholder*='fdb'], input[placeholder*='employee']", DATABASE);
    else if (!(await fillByLabel(ENGINE === "ora" ? "Servicio|Service" : "Base de datos|Database", DATABASE))) throw new Error("db field"); }
    await shot("00-form");
    await clickButton("^(Guardar y conectar|Save and connect)$", true);
    await waitText(ENGINE === "pg" ? "PostgreSQL \\d+" : ENGINE === "my" ? "MariaDB|MySQL" : ENGINE === "lite" ? "SQLite" : ENGINE === "ora" ? "Oracle" : ENGINE === "fb" ? "Firebird \\d+" : "SQL Server \\d+", "version", "body", 30_000);
    await sleep(1500);
    if (!(await pageText(".cm-content"))) { await clickButton("^Nueva consulta$"); await sleep(1000); }
    await shot("00-connected");
  });
  await step("open the table", async () => {
    await waitFor(() => clickText(TABLE, "aside"), "table in the explorer", 30_000);
    await waitFor(() => clickButton("^(Perfil|Profile)$"), "profile tab");
  });
  const panel = "[data-table-profile]";
  const idle = (scope) => waitFor(async () => !(await js(
    "return [...document.querySelectorAll(arguments[0] + ' .animate-spin, ' + arguments[0] + ' [role=status]')].some((e) => e.getClientRects().length && !e.closest('[data-chart-image]'))", scope)), `${scope} to finish`, 600_000);
  const pivotTable = async (name, isTable) => {
    const pivotButton = "^(Tabla dinámica|Pivot table)$";
    const cells = () => js(
      `const grid = [...document.querySelectorAll('[data-pivot-grid]')].find((e) => e.getClientRects().length);
       return grid ? [...grid.querySelectorAll('tr')].map((r) => [...r.cells].map((c) => c.innerText.trim())) : null;`);
    /** Takes a column with the mouse and leaves it in an area. */
    const dragTo = async (column, zone) => {
      const [from, to] = await waitFor(() => js(
        `const see = (s) => [...document.querySelectorAll(s)].find((e) => e.getClientRects().length);
         const field = see('[data-pivot-field="' + arguments[0] + '"]'); field?.scrollIntoView({ block: 'center' });
         const box = [field, see('[data-pivot-zone="' + arguments[1] + '"]')].map((e) => e && e.getBoundingClientRect());
         return box.every(Boolean) && box.map((b) => ({ x: Math.round(b.x + 40), y: Math.round(b.y + Math.min(b.height - 4, 30) / 1.5) }));`, column, zone), `${column} and ${zone}`);
      await wd("POST", `/session/${sid}/actions`, { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
        { type: "pointerMove", duration: 30, ...from }, { type: "pointerDown", button: 0 },
        { type: "pointerMove", duration: 100, x: from.x + 5, y: from.y + 10 }, { type: "pointerMove", duration: 200, ...to }] }] });
      if (zone === "values") await shot(`${name} drag`.replace(/ /g, "-"));
      await wd("POST", `/session/${sid}/actions`, { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
        { type: "pointerUp", button: 0 }] }] });
      const isThere = await waitFor(() => js(
        `return [...document.querySelectorAll('[data-pivot-zone="' + arguments[1] + '"] [data-pivot-chip="' + arguments[0] + '"]')].some((e) => e.getClientRects().length)`, column, zone), `${column} in ${zone}`);
      if (!isThere) throw new Error(`${column} was not left in ${zone}`);
    };
    await step(name, async () => {
      await waitFor(() => clickButton(pivotButton, !isTable), "pivot tab");
      await dragTo(GROUP, "rows");
      if (DATE) await dragTo(DATE, "columns");
      await dragTo(Y, "values");
      const started = Date.now();
      await sleep(400);
      await waitFor(async () => !(await js("return [...document.querySelectorAll('[data-pivot] .animate-spin')].some((e) => e.getClientRects().length)")), "every row added up", 600_000);
      const table = await waitFor(cells, "pivot table", 120_000);
      console.log(`[E2E] pivot read in ${Date.now() - started} ms: ${(await pageText("[data-pivot] > div")).split("\n")[0]}`);
      console.log(`[E2E] ${table.slice(0, 2).concat(table.slice(-1)).map((r) => r.join(" | ")).join("\n[E2E] ")}`);
    });
    await shot(name.replace(/ /g, "-"));
    await step(`${name} average`, async () => {
      const before = JSON.stringify(await cells());
      const started = Date.now();
      await js(`[...document.querySelectorAll('[data-pivot-zone=values] [data-pivot-chip] button')].find((e) => e.getClientRects().length).click()`);
      await sleep(200);
      await shot(`${name} menu`.replace(/ /g, "-"));
      await js(`[...document.querySelectorAll('[data-pivot-menu] [role=menuitemradio]')].find((e) => /^(Promedio|Average)$/.test(e.textContent)).click()`);
      await waitFor(async () => JSON.stringify(await cells()) !== before, "averages");
      if (Date.now() - started > 5000) throw new Error("changing the operation read the table again");
    });
    await shot(`${name} average`.replace(/ /g, "-"));
    await step(`${name} copy`, async () => {
      // The clipboard asks for a click of the user, not of a script.
      const at = await js(
        `const b = [...document.querySelectorAll('[data-pivot] button')].find((e) => e.getClientRects().length && /^(Copiar tabla|Copy table)$/.test(e.getAttribute('aria-label')));
         const box = b.getBoundingClientRect(); return { x: Math.round(box.x + 8), y: Math.round(box.y + 8) };`);
      await wd("POST", `/session/${sid}/actions`, { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
        { type: "pointerMove", duration: 20, ...at }, { type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }] }] });
      await waitText("Tabla copiada|Table copied", "copied notice");
    });
    if (process.env.PYRO_E2E_NOTEBOOK) {
      await step(`${name} save`, async () => {
        await clickButton("^(Guardar en Excel|Save to Excel)$");
        await waitText("Tabla guardada en|Table saved to", "saved notice");
      });
    }
    if (!isTable) return;
    await step(`${name} rows of a figure`, async () => {
      await js(`[...document.querySelectorAll('[data-pivot-grid] tbody td')].find((e) => e.getClientRects().length && e.innerText.trim()).click()`);
      await waitFor(() => js("return [...document.querySelectorAll('canvas')].some((c) => c.getClientRects().length && c.textContent.length > 50)"), "filtered grid", 120_000);
      await sleep(800);
      await shot(`${name} rows`.replace(/ /g, "-"));
      await clickButton(pivotButton);
      if (!(await waitFor(cells, "the same table"))) throw new Error("the pivot table was lost");
    });
  };
  const runQuery = async () => {
    await clickButton("^(Nueva consulta|New query)$");
    await waitFor(() => js("return [...document.querySelectorAll('.cm-content')].some((e) => e.getClientRects().length > 0)"), "editor");
    await setSql(process.env.PYRO_E2E_QUERY || `SELECT ${X}, ${Y}, ${GROUP}${DATE ? `, ${DATE}` : ""} FROM ${TABLE}`);
    await sleep(400);
    await clickButton("^(Ejecutar|Run)");
    await waitFor(() => clickButton("^(Perfil|Profile)$", true), "result tabs", 60_000);
  };
  await pivotTable("02 pivot", true);
  if (process.env.PYRO_E2E_ONLY === "pivot") {
    if (process.env.PYRO_E2E_CHECK) await (await import(path.resolve(process.env.PYRO_E2E_CHECK))).default({ js, wd, sid, sleep, shot, step, waitFor, clickButton, clickText, pageText, DATABASE, ENGINE });
    await step("query result", runQuery);
    await pivotTable("15 query pivot", false);
    throw new Finished();
  }
  await clickButton("^(Perfil|Profile)$");
  await step("table profile", async () => {
    await waitFor(() => js("return Boolean(document.querySelector('[data-profile-panel]'))"), "profile", 120_000);
  });
  console.log(`[E2E] ${await pageText(`${panel} [data-inspector-actions]`)}`);
  await js(
    `[...document.querySelectorAll('[data-profile-panel] tbody button')].find((b) => b.textContent.startsWith(arguments[0]))?.click()`, Y);
  await shot("01-profile");
  if (process.env.PYRO_E2E_FULL) {
    await step("whole table profile", async () => {
      await clickButton("^(Analizar toda la tabla|Analyze the whole table)$");
      await sleep(300);
      await idle(panel);
    });
    await shot("02-profile-full");
  }
  await step("chart of the table", async () => {
    await clickButton("^(Gráfica|Chart)$");
    await waitFor(() => js("return Boolean(document.querySelector('[data-explore-chart] canvas'))"), "chart", 60_000);
  });
  await shot("03-histogram");
  const pick = (label, value) => js(
    `const label = [...document.querySelectorAll('[data-explore-chart] label')].find((l) => l.getClientRects().length && new RegExp(arguments[0]).test(l.textContent));
     const select = label.querySelector('select');
     Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(select, arguments[1]);
     select.dispatchEvent(new Event('change', { bubbles: true }));
     return select.value === arguments[1];`, label, value);
  const chart = async (kind, picks, name) => {
    await step(name, async () => {
      await waitFor(() => clickButton(kind), `${kind} button`);
      for (const [label, value] of picks) {
        await sleep(100);
        if (!(await pick(label, value))) throw new Error(`Column ${value} not offered`);
      }
      await waitFor(() => js("return [...document.querySelectorAll('[data-explore-chart] canvas')].some((c) => c.getClientRects().length)"), name, 60_000);
      await idle("[data-explore-chart]");
    });
    await shot(name.replace(/ /g, "-"));
  };
  const scatter = [["^(Horizontal)", X], ["^(Vertical)", Y], ["^(Color)", GROUP]];
  const violin = [["^(Columna|Column)", Y], ["^(Comparar|Compare)", GROUP]];
  await chart("^(Dispersión|Scatter)", scatter, "04 scatter");
  /** Looks for a point with the mouse, reads its tooltip and clicks it. */
  const openPoint = async (name, arrived) => {
    await step(name, async () => {
      const box = await js(
        `const c = [...document.querySelectorAll('[data-explore-chart] canvas')].find((e) => e.getClientRects().length);
         const b = c.getBoundingClientRect(); return { x: b.x, y: b.y, w: b.width, h: b.height };`);
      const pointer = (x, y, press) => wd("POST", `/session/${sid}/actions`, { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
        { type: "pointerMove", duration: 20, x, y },
        ...(press ? [{ type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }] : [])] }] });
      const tooltip = () => js(
        `const c = [...document.querySelectorAll('[data-explore-chart] canvas')].find((e) => e.getClientRects().length);
         const tip = [...c.parentElement.parentElement.children].find((e) => e !== c.parentElement && getComputedStyle(e).visibility !== 'hidden' && e.innerText);
         return tip ? tip.innerText : '';`);
      let text = "";
      let at;
      search: for (let fy = 0.45; fy < 0.9; fy += 0.07) {
        for (let x = Math.round(box.x + box.w * 0.08); x < box.x + box.w * 0.6; x += 5) {
          at = [x, Math.round(box.y + box.h * fy)];
          await pointer(...at);
          text = await tooltip();
          if (text) break search;
        }
      }
      if (!text) throw new Error("no point showed its values");
      console.log(`[E2E] point: ${text.replace(/\n/g, " | ")}`);
      await shot(`${name.replace(/ /g, "-")}-tooltip`);
      await pointer(...at, true);
      await waitFor(arrived, "row of the point", 60_000);
      await sleep(800);
      await shot(name.replace(/ /g, "-"));
    });
  };
  const visibleGrid = () => js("return [...document.querySelectorAll('canvas')].some((c) => c.getClientRects().length && c.textContent.length > 50)");
  await openPoint("04 open point", visibleGrid);
  await clickButton("^(Gráfica|Chart)$");
  await chart("^(Violín|Violin)", violin, "05 violin");
  await chart("^(Histograma|Histogram)$", violin, "06 stacked histogram");
  const timeline = [["^(Fecha|Date)", DATE], ["^(Medir|Measure)", Y]];
  const map = "^(Correlaciones|Correlations)$";
  const overTime = "^(En el tiempo|Over time)$";
  if (DATE) await chart(overTime, timeline, "06 over time");
  const openPair = async (name) => {
    await chart(map, [], `${name} correlations`);
    await step(`${name} pair of the map`, async () => {
      const box = await js(
        `const c = [...document.querySelectorAll('[data-explore-chart] canvas')].find((e) => e.getClientRects().length);
         const b = c.getBoundingClientRect(); return { x: b.x, y: b.y, w: b.width, h: b.height };`);
      const isScatter = () => js(
        `return [...document.querySelectorAll('[data-explore-chart] label')].some((l) => l.getClientRects().length && /^(Horizontal)/.test(l.textContent))`);
      for (const fy of [0.3, 0.5, 0.7]) for (const fx of [0.4, 0.55, 0.7]) {
        await wd("POST", `/session/${sid}/actions`, { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
          { type: "pointerMove", duration: 50, x: Math.round(box.x + box.w * fx), y: Math.round(box.y + box.h * fy) },
          { type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }] }] });
        await sleep(200);
        if (await isScatter()) return;
      }
      throw new Error("no cell of the map opened its scatter plot");
    });
    await shot(`${name.replace(/ /g, "-")}-pair`);
  };
  await openPair("06");
  await step("copy the chart", async () => {
    await clickButton("^(Copiar imagen|Copy image)$");
    await waitText("Imagen copiada|Image copied", "copied notice");
  });
  if (process.env.PYRO_E2E_NOTEBOOK) {
    await step("save the chart", async () => {
      await clickButton("^(Guardar imagen|Save image)$");
      await waitText("Imagen guardada en|Image saved to", "saved notice");
    });
  }
  const explain = async (name) => {
    await step(name, async () => {
      const before = aiRequests.length;
      await waitFor(() => clickButton("^(Explicar con IA|Explain with AI)$"), "AI button");
      await waitFor(() => js("return Boolean(document.querySelector('[data-explain-profile] pre'))"), "summary");
      if (aiRequests.length !== before) throw new Error("something was sent before asking");
      await shot(`${name.replace(/ /g, "-")}-sent`);
      const summary = await js("return document.querySelector('[data-explain-profile] pre').textContent");
      await clickButton("^(Enviar y explicar|Send and explain)$");
      await waitFor(() => js(`return [...document.querySelectorAll('[role=dialog] button')].some((b) => /^(Volver a preguntar|Ask again)$/.test(b.textContent))`), "answer", AI_URL ? 600_000 : 20_000);
      const sent = aiRequests.slice(before).join("");
      if (!sent.includes(JSON.stringify(summary.split("\n")[1]).slice(1, -1))) throw new Error("the summary shown is not the one sent");
      if (process.env.PYRO_E2E_SECRET && sent.includes(process.env.PYRO_E2E_SECRET)) throw new Error("a personal value reached the AI");
      await shot(name.replace(/ /g, "-"));
      await clickButton("^(Cerrar|Close)$", true);
      await sleep(300);
    });
  };
  await clickButton("^(Perfil|Profile)$");
  await explain("07 explain table");
  await step("rows behind a figure", async () => {
    await clickButton("^(Perfil|Profile)$");
    await sleep(300);
    const clicked = await js(
      `const link = document.querySelector('[data-profile-detail] ul button') || [...document.querySelectorAll('[data-profile-detail] button')].find((b) => /^(Ver esas filas|Show those rows)$/.test(b.textContent));
       link?.click(); return Boolean(link);`);
    if (!clicked) return;
    await waitFor(() => js("return [...document.querySelectorAll('canvas')].some((c) => c.getClientRects().length && c.textContent.length > 50)"), "filtered grid", 120_000);
    await shot("07-rows");
  });
  await step("open in Python", async () => {
    await clickButton("^(Perfil|Profile)$");
    await clickButton("^(Abrir en Python|Open in Python)$");
    await waitText("import pandas", "notebook preview");
    await shot("08-python");
    if (process.env.PYRO_E2E_NOTEBOOK !== "1") await clickButton("^(Cancelar|Cancel)$", true);
  });
  if (process.env.PYRO_E2E_NOTEBOOK === "1") {
    await step("create the notebook", async () => {
      await clickButton("^(Elegir carpeta y crear|Choose folder and create)$");
      if (process.env.PYRO_E2E_FULL) { await sleep(5000); await shot("08-python-progress"); }
      await waitFor(() => js("return Boolean(document.querySelector('[data-notebook-done]'))"), "notebook", 900_000);
    });
    console.log(`[E2E] ${(await pageText("[data-notebook-done]")).replace(/\n+/g, " ")}`);
    await shot("08-python-done");
    await clickButton("^(Cerrar|Close)$", true);
  }
  await step("query result", async () => {
    await runQuery();
    await waitFor(() => js("return [...document.querySelectorAll('[data-profile-panel]')].some((e) => e.getClientRects().length)"), "result profile");
    await shot("09-query-profile");
    // The column header menu leads to the chart of that column.
    await clickButton("^(Resultados|Results)");
    const header = await waitFor(() => js(
      `const grid = [...document.querySelectorAll('canvas')].find((c) => c.getClientRects().length && c.textContent.includes(arguments[0]));
       const box = grid?.getBoundingClientRect();
       return box && { x: Math.round(box.x + 169), y: Math.round(box.y + 16) };`, X), "result grid");
    await sleep(800);
    await wd("POST", `/session/${sid}/actions`, { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
      { type: "pointerMove", duration: 50, x: header.x, y: header.y },
      { type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }] }] });
    await sleep(500);
    await shot("09-header-menu");
    if (!(await clickButton("^(Graficar esta columna|Chart this column)$"))) throw new Error("chart option of the header menu not found");
  });
  await chart("^(Violín|Violin)", violin, "10 query violin");
  await chart("^(Dispersión|Scatter)", scatter, "10 query scatter");
  await openPoint("10 query open point", visibleGrid);
  await clickButton("^(Gráfica|Chart)$", true);
  await waitFor(async () => /Horizontal/.test(await pageText("[data-explore-chart]")), "the same chart again");
  if (DATE) await chart(overTime, timeline, "11 query over time");
  await openPair("12 query");
  await clickButton("^(Perfil|Profile)$", true);
  await explain("13 explain query");
  await step("query in Python", async () => {
    await clickButton("^(Abrir en Python|Open in Python)$", true);
    await waitText("import pandas", "notebook preview");
    if (process.env.PYRO_E2E_SECRET) {
      await js(`[...document.querySelectorAll('label')].find((l) => /Enmascarar|Mask/.test(l.textContent))?.querySelector('input').click()`);
      await waitFor(() => js(`return Boolean(document.querySelector('[role=dialog] button[aria-pressed=true]'))`), "personal column of the query");
    }
    await shot("14-query-python");
    if (process.env.PYRO_E2E_NOTEBOOK) {
      await clickButton("^(Elegir carpeta y crear|Choose folder and create)$");
      await waitFor(() => js("return Boolean(document.querySelector('[data-notebook-done]'))"), "notebook", 120_000);
      await shot("14-query-python-done");
    }
  });
  throw new Finished();
} catch (e) {
  if (e instanceof Finished) {
    console.log(`PASS ${steps.join(", ")}`);
  } else {
    console.error("FAIL", e.message);
    process.exitCode = 1;
    try { await shot("zz-failure"); } catch {}
  }
} finally {
  ai.close();
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
