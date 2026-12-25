#!/usr/bin/env node
/**
 * Local analysis journey against the compiled PyroStudio binary (tauri-driver + Xvfb,
 * see run-tauri-driver.sh): opens a CSV without a connection, connects, brings a table
 * and the result of a query, joins them, exports to Parquet, saves a local copy,
 * disconnects and opens the copy again.
 *
 * The file dialogs need someone, or a stand-in for the desktop portal, to answer them:
 * "open" must answer the newest file of PYRO_E2E_FILES and "save" the suggested name there.
 *
 * Environment:
 *   TAURI_DRIVER_URL  default http://127.0.0.1:4444
 *   PYRO_E2E_BINARY   default src-tauri/target/debug/pyro-studio
 *   PYRO_E2E_CONN     user/password@host:port/database of a MariaDB server with the table
 *                     clientes(id, ciudad, segmento, ...)
 *   PYRO_E2E_FILES    folder with ventas_2026.csv(folio; fecha; cliente_id; canal; importe)
 *   PYRO_E2E_THEME    light or dark (default)
 *   PYRO_E2E_SHOTS    folder for screenshots, default e2e-shots-local-analysis
 *
 * Start tauri-driver with empty XDG_DATA_HOME, XDG_CONFIG_HOME and XDG_CACHE_HOME folders.
 */

import fs from "node:fs";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");
const SHOTS = path.resolve(process.env.PYRO_E2E_SHOTS || "e2e-shots-local-analysis");
const FILES = path.resolve(process.env.PYRO_E2E_FILES || "e2e-files");
const conn = /^([^/]+)\/([^@]*)@([^:/]+):(\d+)\/(.+)$/.exec(process.env.PYRO_E2E_CONN || "root/pyro@127.0.0.1:3306/tienda");
if (!conn) throw new Error("PYRO_E2E_CONN must be user/password@host:port/database");
const [, USER, PASSWORD, HOST, PORT, DATABASE] = conn;
fs.mkdirSync(SHOTS, { recursive: true });

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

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

const { sessionId: sid } = await wd("POST", "/session", {
  capabilities: { alwaysMatch: { "tauri:options": { application: BIN } } },
});
const js = (script, ...args) => wd("POST", `/session/${sid}/execute/sync`, { script, args });

async function waitFor(fn, label, timeoutMs = 20_000) {
  const deadline = Date.now() + timeoutMs;
  let last;
  while (Date.now() < deadline) {
    try {
      const value = await fn();
      if (value) return value;
    } catch (error) {
      last = error;
    }
    await sleep(200);
  }
  throw new Error(`Timed out waiting for ${label}${last ? `: ${last.message}` : ""}`);
}

const VISIBLE = "(e) => e.getClientRects().length > 0";
/** Clicks the first enabled button whose text or label matches, inside `scope`. */
const press = (pattern, scope = "body") =>
  js(
    `const re = new RegExp(arguments[0], 'i');
     const b = [...document.querySelectorAll(arguments[1] + ' button')].filter(${VISIBLE}).find((b) => !b.disabled &&
       (re.test((b.textContent || '').trim()) || re.test(b.getAttribute('aria-label') || '')));
     if (!b) return false;
     b.scrollIntoView({ block: 'center' }); b.click(); return true;`,
    pattern,
    scope,
  );
const click = (pattern, scope) => waitFor(() => press(pattern, scope), `button ${pattern}`);
const text = (selector = "body") =>
  js(`return [...document.querySelectorAll(arguments[0])].filter(${VISIBLE}).map((e) => e.innerText).join("\\n")`, selector);
const waitText = (pattern, selector = "body", timeoutMs) =>
  waitFor(async () => new RegExp(pattern, "i").test(await text(selector)), `text ${pattern}`, timeoutMs);
const fill = (selector, value) =>
  js(
    `const e = [...document.querySelectorAll(arguments[0])].find(${VISIBLE});
     if (!e) return false;
     Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, arguments[1]);
     e.dispatchEvent(new Event('input', { bubbles: true })); return true;`,
    selector,
    value,
  );
const fillByLabel = (label, value) =>
  js(
    `const lab = [...document.querySelectorAll('label')].filter(${VISIBLE}).find((l) => new RegExp(arguments[0], 'i').test(l.textContent));
     const e = lab?.querySelector('input') || lab?.parentElement.querySelector('input');
     if (!e) return false;
     Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, arguments[1]);
     e.dispatchEvent(new Event('input', { bubbles: true })); return true;`,
    label,
    value,
  );
const setSql = (sql) =>
  js(
    `const ed = [...document.querySelectorAll('.cm-content')].find(${VISIBLE});
     ed.focus(); document.execCommand('selectAll');
     const data = new DataTransfer(); data.setData('text/plain', arguments[0]);
     ed.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));`,
    sql,
  );
async function shot(name) {
  await sleep(700);
  const image = await wd("GET", `/session/${sid}/screenshot`);
  fs.writeFileSync(path.join(SHOTS, `${name}.png`), Buffer.from(image, "base64"));
}

const ANALYSIS = "[data-local-analysis]";
const idle = () => waitFor(async () => !/Cancelar/.test(await text(`${ANALYSIS} [data-view-toolbar]`)), "the analysis to finish", 60_000);
const run = async (sql) => {
  await setSql(sql);
  await click("^Ejecutar$", ANALYSIS);
  await sleep(200);
  await idle();
};
/** Makes `name` the file the "open" dialog answers. */
const newest = (name) => {
  const now = new Date();
  fs.utimesSync(path.join(FILES, name), now, now);
};

async function step(name, fn) {
  const started = Date.now();
  await fn();
  if (await js("return Boolean(document.querySelector('[data-error-boundary]'))")) throw new Error(`ErrorBoundary after: ${name}`);
  console.log(`[E2E] ok  ${name} (${Date.now() - started} ms)`);
}

try {
  await js(
    `localStorage.setItem("pyro_preferences_v1", JSON.stringify({ language: "es", theme: arguments[0] })); location.reload();`,
    process.env.PYRO_E2E_THEME || "dark",
  );
  await sleep(3000);
  await press("^Español");
  await sleep(500);
  await press("^Omitir introducción$");
  await sleep(500);
  await wd("POST", `/session/${sid}/window/rect`, { width: 1360, height: 820 });

  await step("open a CSV without a connection", async () => {
    await shot("00-inicio");
    await click("^Análisis local$");
    await waitText("Consulta archivos y tablas juntos");
    await shot("01-vacio");
    newest("ventas_2026.csv");
    await click("^Abrir archivos$");
    await waitText("Resultados \\(100\\)");
    await click("^Ver columnas de ventas_2026$");
    if (!/folio\s*varchar/.test(await text("[data-analysis-sources]"))) throw new Error("the folio lost its zeros");
    await shot("02-csv");
  });

  await step("ask to connect before bringing a table", async () => {
    await click("^Traer tabla$");
    await waitText("conéctate primero");
    await click("^Cancelar$", "[role=dialog]");
  });

  await step("connect and keep the analysis", async () => {
    await click("^Conexiones$");
    await click("^Nueva conexión$");
    await sleep(800);
    await click("^MariaDB / MySQL$");
    await sleep(300);
    await fill("input[placeholder='127.0.0.1']", HOST);
    await fill("input[type=number]", PORT);
    await fill("input[placeholder='root']", USER);
    await fill("input[type=password]", PASSWORD);
    await fillByLabel("Base de datos", DATABASE);
    await click("^Guardar y conectar$", "[role=dialog]");
    await waitText("clientes", "aside", 30_000);
    await waitText("Análisis local");
  });

  await step("bring a table from its menu", async () => {
    await waitFor(
      () =>
        js(`const e = [...document.querySelectorAll('aside *')].find((e) => e.children.length === 0 && e.textContent.trim() === 'clientes');
            if (!e) return false;
            const b = e.getBoundingClientRect();
            e.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: b.x + 20, clientY: b.y + 8 }));
            return Boolean(document.querySelector('[data-table-context-menu]'));`),
      "table menu",
    );
    await shot("03-menu");
    await click("^Traer a análisis local", "[data-table-context-menu]");
    await waitText("Columnas \\(7 de 7\\)");
    await shot("04-traer");
    await click("^Traer$", "[role=dialog]");
    await waitText("400", "[data-analysis-source=clientes]");
    await idle();
  });

  await step("join the CSV with the table", async () => {
    await run(
      `SELECT c.ciudad, c.segmento, count(*) AS ventas, sum(v.importe) AS importe
FROM ventas_2026 v
JOIN clientes c ON c.id = v.cliente_id
GROUP BY ALL
ORDER BY importe DESC;`,
    );
    await waitText("Resultados \\(18\\)");
    await shot("05-cruce");
    await click("^Gráfica$", ANALYSIS);
    await waitFor(() => js(`return Boolean(document.querySelector('${ANALYSIS} canvas'))`), "chart");
    await shot("06-grafica");
    await click("^Perfil$", ANALYSIS);
    await waitFor(() => js("return Boolean(document.querySelector('[data-profile-panel]'))"), "profile");
    await click("^Tabla dinámica$", ANALYSIS);
    await waitFor(() => js(`return document.querySelector('${ANALYSIS}').innerText.includes("Valores")`), "pivot table");
    await shot("06b-tabla-dinamica");
    await click("^Resultados", ANALYSIS);
  });

  await step("export to Parquet", async () => {
    await click("^Exportar$", ANALYSIS);
    await waitText("18 filas exportadas a", ANALYSIS);
    const file = fs.readdirSync(FILES).find((name) => name.endsWith(".parquet"));
    if (!file || fs.readFileSync(path.join(FILES, file)).subarray(0, 4).toString() !== "PAR1") throw new Error("no Parquet file");
  });

  const names = () => fs.readdirSync(FILES).map((n) => `${n} [${fs.readFileSync(path.join(FILES, n)).subarray(0, 4).toString("latin1").replace(/[^ -~]/g, ".")}]`).join(" | ");
  const soft = async (name, fn) => {
    try { await step(name, fn); } catch (error) { console.log(`[E2E] PROBLEM ${name}: ${error.message}`); await shot(`zz-${name.replace(/\W+/g, "-")}`); }
    console.log("      files:", names());
  };
  const plan = (value) => fs.writeFileSync(process.env.PYRO_PLAN, value);
  for (const [label, value] of [["no extension", "resumen sin extensión"], ["typed csv", "resumen escrito.csv"], ["chosen csv type", "type:CSV"]]) {
    await soft(`analysis export: ${label}`, async () => {
      const before = fs.readdirSync(FILES).length;
      plan(value);
      await click("^Exportar$", ANALYSIS);
      await waitFor(() => fs.readdirSync(FILES).filter((n) => !n.endsWith(".partial")).length > before, "a new file");
    });
  }
  await soft("open the table", async () => {
    await js(`const e = [...document.querySelectorAll('aside *')].find((e) => e.children.length === 0 && e.textContent.trim() === 'clientes'); e.click(); e.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));`);
    await waitText("Importar / Exportar");
  });
  for (const [label, value] of [["typed parquet", "clientes escrito.parquet"], ["chosen parquet type", "type:Parquet"], ["typed gz", "clientes escrito.csv.gz"]]) {
    await soft(`table export: ${label}`, async () => {
      const before = fs.readdirSync(FILES).length;
      plan(value);
      await click("Importar / Exportar");
      await sleep(400);
      if (!(await press("^Exportar \\(Excel, CSV o Parquet"))) throw new Error("no export entry");
      await waitFor(() => fs.readdirSync(FILES).filter((n) => !n.endsWith(".partial")).length > before, "a new file");
      await sleep(800);
      await shot(`tabla-${label.replace(/ /g, "-")}`);
    });
  }
  await js(`[...document.querySelectorAll('body *')].find((e) => e.children.length === 0 && e.textContent.trim() === 'Análisis local' && e.getClientRects().length)?.click()`);
  await sleep(500);

  await step("show an error and block the writes", async () => {
    await run("SELECT nada FROM clientes");
    await waitText("nada", `${ANALYSIS} [role=alert]`);
    await shot("07-error");
    await run("COPY clientes TO 'x.csv'");
    await waitText("COPY no se puede usar", `${ANALYSIS} [role=alert]`);
  });

  await step("cancel a long query", async () => {
    await setSql("SELECT count(*) FROM range(100000000) a(i), range(1000000) b(j) WHERE (i * j) % 7 = 3");
    await click("^Ejecutar$", ANALYSIS);
    await sleep(1500);
    await shot("08-consultando");
    await click("^Cancelar$", ANALYSIS);
    await waitText("Operación cancelada", `${ANALYSIS} [role=alert]`);
  });

  await step("bring the result of a query", async () => {
    await click("^Nueva consulta$");
    await sleep(1000);
    await setSql("SELECT segmento, avg(limite_credito) AS promedio FROM clientes GROUP BY segmento");
    await click("^Ejecutar");
    await waitText("Resultados \\(3\\)");
    await shot("09-consulta");
    await click("^Análisis local$", "[data-sql-results]");
    await waitText("Se ejecuta la consulta completa");
    if (!(await fillByLabel("Nombre en el análisis", "promedios"))) throw new Error("name field");
    await click("^Traer$", "[role=dialog]");
    await waitText("promedios", "[data-analysis-sources]");
    await idle();
  });

  await step("save a copy, disconnect and open it again", async () => {
    await click("^Guardar copia$", ANALYSIS);
    await waitText("Copia guardada en", ANALYSIS);
    await shot("10-guardada");
    await click("MariaDB / MySQL", "aside");
    await click("^Desconectar$");
    // The analysis was the active tab, so it stays on screen.
    await waitText("Desconectado");
    await run("SELECT count(*) AS filas FROM ventas_2026 JOIN clientes c ON c.id = cliente_id");
    await waitText("Resultados \\(1\\)");
    await click("^Empezar de nuevo$", ANALYSIS);
    await waitText("Consulta archivos y tablas juntos");
    newest(fs.readdirSync(FILES).find((name) => name.endsWith(".duckdb")));
    await click("^Abrir copia$", ANALYSIS);
    await waitText("promedios", "[data-analysis-sources]");
    await run("SELECT segmento, count(*) AS clientes FROM clientes GROUP BY ALL ORDER BY ALL");
    await waitText("Resultados \\(3\\)");
    await shot("11-copia-sin-conexion");
  });
  console.log("[E2E] local analysis journey passed");
} catch (error) {
  await shot("zz-failure").catch(() => {});
  console.error(error);
  process.exitCode = 1;
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
