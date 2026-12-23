#!/usr/bin/env node
/**
 * Language E2E journey: runs the compiled PyroStudio binary in one UI language
 * against one engine and checks that the visible text is in that language.
 *
 * Steps: onboarding, connection form, connect, explorer, table viewer tabs,
 * query errors, EXPLAIN, every tool of the Tools menu, every Settings tab, and a
 * live language switch (a backend error must follow the new language).
 *
 * After each step it collects the visible text (plus title, placeholder and
 * aria-label attributes) and records:
 *   - leaked translation keys (`namespace.someKey.path`)       → failure
 *   - words of another language (Spanish in en/pt, pt/es in en) → failure
 *   - text that spills out of its box without an ellipsis       → warning
 *   - labels cut with an ellipsis                               → warning
 *   - button labels that wrap onto a second line                → warning
 * Writes report.json and one screenshot per step to PYRO_E2E_SHOTS.
 *
 * Environment:
 *   TAURI_DRIVER_URL   default http://127.0.0.1:4444
 *   PYRO_E2E_BINARY    default src-tauri/target/debug/pyro-studio
 *   PYRO_E2E_LANG      en (default) or pt
 *   PYRO_E2E_ENGINE    mariadb (default), postgres, sqlserver, oracle, firebird or sqlite
 *   PYRO_E2E_CONN      user/password@host:port/database (Oracle: service; Firebird: file path)
 *   PYRO_E2E_SQLITE    SQLite file (engine sqlite)
 *   PYRO_E2E_TABLE     table to open, default customers (CUSTOMER on the Firebird demo)
 *   PYRO_E2E_SCHEMA    schema to select first in the explorer (default shop on PostgreSQL)
 *   PYRO_E2E_SHOTS     output folder, default e2e-shots-i18n-<lang>-<engine>
 *
 * Start tauri-driver with empty XDG_DATA_HOME and XDG_CONFIG_HOME folders so the
 * app starts with the onboarding (see run-tauri-driver.sh).
 */

import fs from "node:fs";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");
const LANG = process.env.PYRO_E2E_LANG === "pt" ? "pt" : "en";
const ENGINE = process.env.PYRO_E2E_ENGINE || "mariadb";
const DEFAULTS = {
  mariadb: ["root/pyro@127.0.0.1:3306/shop", "MariaDB / MySQL", /MariaDB|MySQL/],
  postgres: ["postgres/pyro@127.0.0.1:5432/postgres", "PostgreSQL", /PostgreSQL \d+/],
  sqlserver: ["sa/PyroPass123!@127.0.0.1:1433/shop", "SQL Server", /SQL Server \d+/],
  oracle: ["pyro/PyroPass1@127.0.0.1:1521/FREEPDB1", "Oracle", /Oracle/],
  firebird: ["SYSDBA/masterkey@127.0.0.1:3050//var/lib/firebird/data/pyro.fdb", "Firebird", /Firebird \d+/],
  sqlite: ["-/-@-:0/-", "SQLite", /SQLite/],
};
if (!DEFAULTS[ENGINE]) throw new Error(`Unknown PYRO_E2E_ENGINE ${ENGINE}`);
const [DEFAULT_CONN, ENGINE_BUTTON, VERSION_RE] = DEFAULTS[ENGINE];
const conn = /^([^/]+)\/([^@]*)@([^:/]+):(\d+)\/(.+)$/.exec(process.env.PYRO_E2E_CONN || DEFAULT_CONN);
if (!conn) throw new Error("PYRO_E2E_CONN must be user/password@host:port/database");
const [, USER, PASSWORD, HOST, PORT, DATABASE] = conn;
const TABLE = process.env.PYRO_E2E_TABLE || (ENGINE === "firebird" ? "CUSTOMER" : "customers");
const SCHEMA = process.env.PYRO_E2E_SCHEMA ?? (ENGINE === "postgres" ? "shop" : "");
const QUALIFIED = SCHEMA ? `${SCHEMA}.${TABLE}` : TABLE;
const SQLITE_FILE = path.resolve(process.env.PYRO_E2E_SQLITE || "e2e-shop.sqlite");
const SHOTS = path.resolve(process.env.PYRO_E2E_SHOTS || `e2e-shots-i18n-${LANG}-${ENGINE}`);
fs.mkdirSync(SHOTS, { recursive: true });

// Words that betray another language. Portuguese shares many words with Spanish,
// so the pt list only holds Spanish forms that Portuguese spells differently.
const SPANISH_ONLY = [
  "tabla", "tablas", "columna", "columnas", "fila", "filas", "nueva", "nuevo", "conexión", "conexiones",
  "desconocido", "también", "ningún", "ninguna", "datos", "usuario", "usuarios", "ejecutar", "cerrar",
  "seleccione", "escriba", "aquí", "contraseña", "búsqueda", "opción", "opciones",
  "configuración", "base de datos", "clave primaria", "vacío",
];
const PORTUGUESE_ONLY = ["tabela", "tabelas", "coluna", "colunas", "linha", "linhas", "conexão", "não", "você", "dados", "salvar", "configurações"];
const SPANISH_PT_SHARED = ["consulta", "consultas", "servidor", "esquema", "registros", "ejecución", "error al", "sin "];
const foreignFor = (lang) => (lang === "pt" ? SPANISH_ONLY : [...SPANISH_ONLY, ...PORTUGUESE_ONLY, ...SPANISH_PT_SHARED]);
// Reassigned by the live language switch: from then on the UI speaks the other language.
let FOREIGN = foreignFor(LANG);
// Database identifiers and sample data that legitimately contain those words.
const IGNORE_RE = /Servidor MariaDB|information_schema|pg_catalog|\bshop\b|qa_en|`[^`]*`|'[^']*'|"[^"]*"/g;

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

const clickButton = (pattern, last = false) =>
  js(
    `const re = new RegExp(arguments[0], 'i');
     const all = [...document.querySelectorAll('button,[role=menuitem],[role=tab]')]
       .filter((b) => b.getClientRects().length > 0)
       .filter((b) => re.test((b.textContent || '').trim()) || re.test(b.getAttribute('aria-label') || '') || re.test(b.getAttribute('title') || ''));
     const b = arguments[1] ? all[all.length - 1] : all[0];
     if (!b) return false;
     b.scrollIntoView({ block: 'center' });
     b.click();
     return true;`,
    pattern,
    last,
  );

const fill = (selector, value) =>
  js(
    `const e = [...document.querySelectorAll(arguments[0])].find((x) => x.getClientRects().length > 0);
     if (!e) return false;
     Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, arguments[1]);
     e.dispatchEvent(new Event('input', { bubbles: true }));
     e.dispatchEvent(new Event('change', { bubbles: true }));
     return true;`,
    selector,
    value,
  );

const fillByLabel = (labelRe, value) =>
  js(
    `const re = new RegExp(arguments[0], 'i');
     const lab = [...document.querySelectorAll('label')].find((l) => re.test(l.textContent || '') && l.getClientRects().length > 0);
     const e = lab && lab.parentElement.querySelector('input');
     if (!e) return false;
     Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, arguments[1]);
     e.dispatchEvent(new Event('input', { bubbles: true }));
     return true;`,
    labelRe,
    value,
  );

const setSql = (sql) =>
  js(
    `const ed = [...document.querySelectorAll('.cm-content')].find((e) => e.getClientRects().length > 0);
     if (!ed) return false;
     ed.focus(); document.execCommand('selectAll');
     const dt = new DataTransfer(); dt.setData('text/plain', arguments[0]);
     ed.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
     return true;`,
    sql,
  );

const pageText = () => js("return document.body.innerText");
/** Labels of the visible buttons, to find the ones a click revealed. */
const visibleButtons = (scope = "body") =>
  js(
    `return [...document.querySelectorAll(arguments[0] + ' button, ' + arguments[0] + ' [role=menuitem], ' + arguments[0] + ' [role=tab]')]
       .filter((b) => b.getClientRects().length > 0)
       .map((b) => (b.querySelector('.font-medium')?.innerText || b.innerText || '').split('\\n')[0].trim())
       .filter((t) => t && t.length < 48);`,
    scope,
  );
const escapeRe = (t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const press = (key) =>
  wd("POST", `/session/${sid}/actions`, {
    actions: [{ type: "key", id: "kb", actions: [{ type: "keyDown", value: key }, { type: "keyUp", value: key }] }],
  });
const escape = () => press("\uE00C");
/** Closes every open dialog (Escape, then its close button). */
async function closeDialogs() {
  for (let i = 0; i < 4; i++) {
    if (!(await js("return document.querySelectorAll('[role=dialog]').length"))) return;
    await escape();
    await sleep(300);
    await js(
      "const d=[...document.querySelectorAll('[role=dialog]')].pop(); const b=d && [...d.querySelectorAll('button')].find(b=>/^(Close|Fechar|Cerrar|Done|Pronto|Listo|Cancel|Cancelar)$/i.test(b.innerText.trim()) || /close|fechar|cerrar/i.test(b.getAttribute('aria-label')||'')); b && b.click();",
    );
    await sleep(300);
  }
}

/** Visible text, attributes, overflowing and ellipsized elements. */
const collect = () =>
  js(`
    const visible = (e) => e.getClientRects().length > 0;
    const attrs = [...document.querySelectorAll('[title],[placeholder],[aria-label]')].filter(visible)
      .flatMap((e) => ['title', 'placeholder', 'aria-label'].map((a) => e.getAttribute(a)).filter(Boolean));
    const spill = [], cut = [];
    for (const e of document.querySelectorAll('button,[role=tab],[role=menuitem],label,th,h1,h2,h3,span,a')) {
      if (!visible(e) || e.children.length > 2) continue;
      const text = (e.innerText || '').trim();
      if (!text || text.length > 60 || e.scrollWidth <= e.clientWidth + 2) continue;
      const cs = getComputedStyle(e);
      if (e.closest('.cm-editor,[role=grid],table,pre,code,[data-tab-strip]')) continue;
      if (cs.textOverflow === 'ellipsis') cut.push(text);
      else if (cs.overflowX === 'visible' && cs.whiteSpace === 'nowrap') spill.push(text);
    }
    const wrapped = [];
    for (const b of document.querySelectorAll('button,[role=tab]')) {
      const text = (b.innerText || '').trim();
      if (!visible(b) || !text || text.includes(String.fromCharCode(10)) || text.length > 40) continue;
      // Only text nodes: an icon beside the label sits at another height and is not a wrap.
      const walker = document.createTreeWalker(b, NodeFilter.SHOW_TEXT);
      let lines = 0;
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        if (!n.textContent.trim()) continue;
        const range = document.createRange();
        range.selectNodeContents(n);
        const tops = [...range.getClientRects()].filter((r) => r.width > 0).map((r) => r.top).sort((a, x) => a - x);
        let count = tops.length ? 1 : 0;
        for (let i = 1; i < tops.length; i++) if (tops[i] - tops[i - 1] > 4) count++;
        lines = Math.max(lines, count);
      }
      if (lines > 1) wrapped.push(text);
    }
    return { text: document.body.innerText, attrs, spill: [...new Set(spill)], cut: [...new Set(cut)], wrapped: [...new Set(wrapped)] };
  `);

const KEY_RE = /\b[a-z][a-zA-Z0-9]*(?::[a-z][a-zA-Z0-9]*)?(?:\.[a-z][a-zA-Z0-9]*){2,}\b/g;
const report = { lang: LANG, engine: ENGINE, steps: {} };
let failures = 0;

async function check(name) {
  await sleep(700);
  const b64 = await wd("GET", `/session/${sid}/screenshot`);
  const file = `${String(Object.keys(report.steps).length).padStart(2, "0")}-${name.replace(/[^a-z0-9]+/gi, "-")}`;
  fs.writeFileSync(path.join(SHOTS, `${file}.png`), Buffer.from(b64, "base64"));
  const { text, attrs, spill, cut, wrapped } = await collect();
  const all = `${text}\n${attrs.join("\n")}`;
  const keys = [...new Set((all.match(KEY_RE) || []).filter((k) => /[A-Z]/.test(k) && !/\.(rs|ts|tsx|sql|json|csv|xlsx|png)$/.test(k)))];
  const scrubbed = all.replace(IGNORE_RE, " ").toLowerCase();
  const foreign = FOREIGN.filter((w) =>
    new RegExp(`(^|[^\\p{L}])${w.trim()}(?=$|[^\\p{L}])`, "u").test(scrubbed),
  ).map((w) => {
    const line = all.split("\n").find((l) => l.toLowerCase().replace(IGNORE_RE, " ").includes(w.trim()));
    return `${w.trim()} → ${line?.trim().slice(0, 100)}`;
  });
  const crashed = await js("return Boolean(document.querySelector('[data-error-boundary]'))");
  report.steps[name] = { screenshot: `${file}.png`, keys, foreign, spill, cut, wrapped, crashed };
  if (keys.length || foreign.length || crashed) failures++;
  const flag = keys.length || foreign.length || crashed ? "FAIL" : spill.length || wrapped.length ? "warn" : "ok  ";
  console.log(`[i18n][${LANG}/${ENGINE}] ${flag} ${name}${foreign.length ? ` foreign=${foreign.length}` : ""}${keys.length ? ` keys=${keys.join(",")}` : ""}${spill.length ? ` spill=${spill.length}` : ""}${wrapped.length ? ` wrapped=${wrapped.join(" | ")}` : ""}`);
}

async function step(name, fn) {
  try {
    await fn();
    await check(name);
  } catch (err) {
    failures++;
    report.steps[name] = { error: err.message };
    await wd("GET", `/session/${sid}/screenshot`)
      .then((b64) => fs.writeFileSync(path.join(SHOTS, `error-${name.replace(/[^a-z0-9]+/gi, "-")}.png`), Buffer.from(b64, "base64")))
      .catch(() => {});
    console.log(`[i18n][${LANG}/${ENGINE}] ERR  ${name}: ${err.message}`);
    await escape().catch(() => {});
  }
}

const RE = {
  tools: "^(Tools|Ferramentas|Herramientas)",
  settings: "^(Settings|Configurações|Ajustes|Preferencias)",
  run: "^(Run|Executar|Ejecutar)",
  plan: "EXPLAIN",
  newQuery: "^(New query|Nova consulta|Nueva consulta)$",
};

try {
  await step("onboarding", async () => {
    await waitFor(() => js("return (document.getElementById('root')?.innerHTML.length || 0) > 100"), "React root");
    await sleep(1500);
    await clickButton(LANG === "pt" ? "^Português" : "^English");
    await sleep(800);
  });
  await clickButton("^(Skip introduction|Pular introdução|Omitir introducción)$");
  await sleep(800);

  await step("connection form", async () => {
    await clickButton("^(New connection|Nova conexão|Nueva conexión)$");
    await sleep(1000);
    await clickButton(`^${ENGINE_BUTTON.replace(/[/]/g, "\\/")}$`);
    await sleep(600);
    if (ENGINE === "sqlite") {
      await fill("input[data-sqlite-file]", SQLITE_FILE);
    } else {
      await fill("input[placeholder='127.0.0.1']", HOST);
      await fill("input[type=number]", PORT);
      await fill("input[placeholder='root'], input[placeholder='SYSDBA'], input[placeholder='postgres'], input[placeholder='sa']", USER);
      await fill("input[type=password]", PASSWORD);
      if (ENGINE === "firebird") await fill("input[placeholder*='fdb'], input[placeholder*='employee']", DATABASE);
      else await fillByLabel(ENGINE === "oracle" ? "Service|Serviço|Servicio" : "Database|Banco de dados|Base de datos", DATABASE);
    }
  });

  await step("connection test", async () => {
    if (!(await clickButton("^(Test|Testar|Probar)$"))) throw new Error("test button not found");
    await waitFor(async () => /successful|bem-sucedid|sucesso|exitosa|failed|falhou|error|erro/i.test(await pageText()), "test result", 30_000);
  });

  await step("connected", async () => {
    await clickButton("^(Save and connect|Salvar e conectar|Guardar y conectar)$", true);
    await waitFor(async () => VERSION_RE.test(await pageText()), "server version", 40_000);
    await sleep(1500);
  });

  await step("table viewer", async () => {
    if (SCHEMA) {
      // Already open in the picker unless the connection starts on another schema.
      await js(
        `const picker = document.querySelector('[data-database-picker] > button');
         if (picker && picker.textContent.trim() !== arguments[0]) picker.click();`,
        SCHEMA,
      );
      await sleep(500);
      await js(`document.querySelector('[data-database-option="' + arguments[0] + '"]')?.click();`, SCHEMA);
      await sleep(2000);
    }
    await fill("[data-explorer-search] input", TABLE);
    await sleep(1200);
    const opened = await js(
      `const el = [...document.querySelectorAll('aside *, nav *')].filter((e) => e.children.length === 0 && e.textContent.trim() === arguments[0] && e.getClientRects().length > 0)[0];
       if (!el) return false;
       const target = el.closest('button,[role=treeitem],a,div') || el;
       target.dispatchEvent(new MouseEvent('click', { bubbles: true }));
       target.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
       return true;`,
      TABLE,
    );
    if (!opened) throw new Error(`table ${TABLE} not found in the explorer`);
    await sleep(2500);
  });

  const viewerTabs = await js(
    "return [...document.querySelectorAll('main [role=tablist] [role=tab]')].filter((t) => t.getClientRects().length > 0).map((t) => t.innerText.trim()).filter(Boolean)",
  ).catch(() => []);
  for (const tab of viewerTabs.slice(1, 6)) {
    await step(`table tab ${tab}`, async () => {
      await clickButton(`^${escapeRe(tab)}$`);
      await sleep(1500);
    });
  }

  await step("query error", async () => {
    await clickButton(RE.newQuery);
    await sleep(1200);
    await setSql("SELECT * FROM pyro_missing_table_xyz");
    await clickButton(RE.run);
    await sleep(2500);
  });

  await step("query result", async () => {
    await setSql(`SELECT * FROM ${QUALIFIED}`);
    await clickButton(RE.run);
    await sleep(2500);
  });

  await step("explain", async () => {
    await js("const b=[...document.querySelectorAll('button[title]')].find(b=>/EXPLAIN/.test(b.title) && b.getClientRects().length>0); b && b.click(); return Boolean(b);");
    await sleep(3000);
  });

  // Every tool in the Tools menu.
  const before = new Set(await visibleButtons());
  await clickButton(RE.tools);
  await sleep(800);
  const tools = (await visibleButtons()).filter((t) => !before.has(t));
  await escape();
  for (const tool of tools) {
    await step(`tool ${tool}`, async () => {
      await clickButton(RE.tools);
      await sleep(500);
      if (!(await clickButton(`^${escapeRe(tool)}`))) throw new Error("menu item not found");
      await sleep(3500);
    });
    await closeDialogs();
  }

  // Every Settings tab.
  await closeDialogs();
  await clickButton(RE.settings);
  await sleep(1000);
  const settingsTabs = (await visibleButtons("[role=dialog]")).filter((t) => !/^(Done|Concluído|Pronto|Listo|Cerrar|Close|Fechar)$/i.test(t));
  for (const tab of settingsTabs) {
    if (/^(Español|English|Português)/.test(tab)) continue;
    await step(`settings ${tab}`, async () => {
      await clickButton(`^${escapeRe(tab)}$`);
      await sleep(800);
    });
  }

  // Live language switch: the next backend message must follow the new language.
  const other = LANG === "en" ? ["Português", /Banco de dados|Erro|não existe|tabela/i] : ["English", /Database error|doesn't exist|does not exist|Invalid object/i];
  await step(`switch to ${other[0]}`, async () => {
    let found = await clickButton(`^${other[0]}`);
    for (const tab of settingsTabs) {
      if (found) break;
      await clickButton(`^${escapeRe(tab)}$`);
      await sleep(500);
      found = await clickButton(`^${other[0]}`);
    }
    if (!found) throw new Error("language button not found");
    FOREIGN = foreignFor(LANG === "en" ? "pt" : "en");
    await sleep(800);
    await closeDialogs();
    await clickButton(RE.newQuery);
    await sleep(1000);
    await setSql("SELECT * FROM pyro_missing_table_xyz");
    await clickButton(RE.run);
    await sleep(2500);
    const text = await pageText();
    report.liveSwitch = other[1].test(text) ? "ok" : "backend message did not follow the language";
    if (report.liveSwitch !== "ok") failures++;
  });
} catch (err) {
  failures++;
  report.fatal = err.message;
  console.error("FATAL", err.message);
} finally {
  fs.writeFileSync(path.join(SHOTS, "report.json"), JSON.stringify(report, null, 2));
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
console.log(failures ? `FAIL ${failures} step(s) with problems — see ${SHOTS}/report.json` : `PASS ${Object.keys(report.steps).length} steps`);
process.exitCode = failures ? 1 : 0;
