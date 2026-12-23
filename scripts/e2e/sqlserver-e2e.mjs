#!/usr/bin/env node
/**
 * SQL Server E2E journey against the compiled PyroStudio binary (tauri-driver).
 *
 * Needs the SQL Server demo from docs/demo/sqlserver and a running
 * tauri-driver under Xvfb, as in run-tauri-driver.sh.
 *
 * Environment:
 *   TAURI_DRIVER_URL   default http://127.0.0.1:4444
 *   PYRO_E2E_BINARY    default src-tauri/target/debug/pyro-studio
 *   PYRO_E2E_MSSQL     user/password@host:port/database
 *                      default sa/PyroPass123!@127.0.0.1:1433/master
 *   PYRO_E2E_SHOTS     folder for the screenshots, default e2e-shots-mssql
 *   PYRO_E2E_LANG      es (default) or en
 */

import fs from "node:fs";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");
const SHOTS = path.resolve(process.env.PYRO_E2E_SHOTS || "e2e-shots-mssql");
const LANG = process.env.PYRO_E2E_LANG === "en" ? "en" : "es";
const MSSQL = process.env.PYRO_E2E_MSSQL || "sa/PyroPass123!@127.0.0.1:1433/master";
const match = /^([^/]+)\/([^@]*)@([^:/]+):(\d+)\/(.+)$/.exec(MSSQL);
if (!match) throw new Error("PYRO_E2E_MSSQL must be user/password@host:port/database");
const [, USER, PASSWORD, HOST, PORT, DATABASE] = match;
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

const setInput = (selector, value) =>
  js(
    `const el = document.querySelector(arguments[0]);
     if (!el) return false;
     const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
     setter.call(el, arguments[1]);
     el.dispatchEvent(new Event('input', { bubbles: true }));
     el.dispatchEvent(new Event('change', { bubbles: true }));
     return true;`,
    selector,
    value,
  );

async function shot(name) {
  const b64 = await wd("GET", `/session/${sid}/screenshot`);
  fs.writeFileSync(path.join(SHOTS, `${name}.png`), Buffer.from(b64, "base64"));
}

try {
  await waitFor(() => js("return document.body.innerText.length > 0"), "app render");
  await sleep(1000);
  if (LANG === "en") await clickButton("^English$");
  await clickButton("^(Omitir|Skip|Empezar|Start)");
  await sleep(500);

  await clickButton("Nueva conexi|New connection");
  await sleep(500);
  await clickButton("SQL Server");
  await sleep(300);

  await setInput('input[name="host"], input[placeholder*="127.0.0.1"], input[placeholder*="localhost"]', HOST);
  await setInput('input[name="port"]', PORT);
  await setInput('input[name="user"], input[placeholder*="sa"]', USER);
  await setInput('input[type="password"]', PASSWORD);
  await setInput('input[name="database"]', DATABASE);
  await shot("01-connection-form");

  await clickButton("^(Guardar y conectar|Save and connect)$", true);
  await waitFor(
    () => js("return /dbo/i.test(document.body.innerText)"),
    "SQL Server dbo schema in sidebar",
    25_000,
  );
  await shot("02-connected-sidebar");

  console.log("SQL Server E2E journey passed. Screenshots saved in", SHOTS);
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
