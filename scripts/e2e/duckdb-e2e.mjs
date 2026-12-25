#!/usr/bin/env node
/**
 * DuckDB journey against the compiled PyroStudio binary (tauri-driver + Xvfb, see
 * run-tauri-driver.sh): creates a file from the connection form, fills it, edits cells,
 * changes a table, reads a plan, backs it up both ways, restores the SQL file into a
 * new schema, copies tables to another file and opens the copy.
 *
 * The file dialogs need someone, or a stand-in for the desktop portal, to answer them:
 * "open" must answer the newest file of PYRO_E2E_FILES and "save" the suggested name there.
 *
 * Environment:
 *   TAURI_DRIVER_URL  default http://127.0.0.1:4444
 *   PYRO_E2E_BINARY   default src-tauri/target/debug/pyro-studio
 *   PYRO_E2E_FILES    empty folder for the files of the journey
 *   PYRO_E2E_LOCKED   a DuckDB file that another program has open for writing (optional)
 *   PYRO_E2E_CONN     user/password@host:port/database of a MariaDB server; its tables clientes
 *                     and ventas are replaced (optional)
 *   PYRO_E2E_THEME    light or dark (default)
 *   PYRO_E2E_SHOTS    folder for screenshots, default e2e-shots-duckdb
 *
 * Start tauri-driver with empty XDG_DATA_HOME, XDG_CONFIG_HOME and XDG_CACHE_HOME folders.
 */

import fs from "node:fs";
import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");
const SHOTS = path.resolve(process.env.PYRO_E2E_SHOTS || "e2e-shots-duckdb");
const FILES = path.resolve(process.env.PYRO_E2E_FILES || "e2e-files");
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

  const SEED = `CREATE TABLE clientes (
  id INTEGER PRIMARY KEY,
  nombre VARCHAR NOT NULL,
  ciudad VARCHAR,
  activo BOOLEAN DEFAULT true,
  etiquetas VARCHAR[],
  direccion STRUCT(calle VARCHAR, cp VARCHAR)
);
CREATE TABLE ventas (
  id INTEGER PRIMARY KEY,
  cliente_id INTEGER REFERENCES clientes (id),
  fecha DATE,
  importe DECIMAL(12,2)
);
INSERT INTO clientes SELECT i, 'Cliente ' || i, ['Mérida', 'Puebla', 'Tijuana', 'León'][i % 4 + 1], i % 5 <> 0,
  ['mayoreo', 'zona ' || i % 3], {'calle': 'Calle ' || i, 'cp': lpad((i * 37)::VARCHAR, 5, '0')}
FROM range(1, 201) t(i);
INSERT INTO ventas SELECT i, i % 200 + 1, DATE '2026-01-01' + (i % 300)::INTEGER, (i * 7 % 5000) + 0.5
FROM range(1, 5001) t(i);
CREATE INDEX ventas_fecha ON ventas (fecha);
CREATE VIEW ventas_por_ciudad AS
  SELECT ciudad, sum(importe) AS total FROM ventas v JOIN clientes c ON c.id = v.cliente_id GROUP BY ciudad;`;
  const openForm = async () => {
    await press("^Conexiones$");
    await click("^Nueva conexión$");
    await sleep(800);
    await click("^DuckDB$");
    await sleep(400);
  };
  const tableMenu = (name) =>
    waitFor(
      () =>
        js(
          `const e = [...document.querySelectorAll('aside *')].find((e) => e.children.length === 0 && e.textContent.trim() === arguments[0]);
           if (!e) return false;
           const b = e.getBoundingClientRect();
           e.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: b.x + 20, clientY: b.y + 8 }));
           return Boolean(document.querySelector('[data-table-context-menu]'));`,
          name,
        ),
      `menu of ${name}`,
    );
  const openTable = async (name) => {
    await tableMenu(name);
    await click("^Abrir (tabla|vista)$", "[data-table-context-menu]");
  };
  /** Double click on the canvas of the data grid, in pixels from its corner. */
  const doubleClick = async (dx, dy) => {
    const box = await js(
      `const c = [...document.querySelectorAll('canvas')].find((c) => c.getClientRects().length > 0 && c.clientHeight > 100);
       const b = c.getBoundingClientRect(); return { x: b.x, y: b.y };`,
    );
    const at = { x: Math.round(box.x + dx), y: Math.round(box.y + dy) };
    const press = [{ type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }];
    await wd("POST", `/session/${sid}/actions`, {
      actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [{ type: "pointerMove", duration: 50, ...at }, ...press, ...press] }],
    });
  };
  const keys = (value) =>
    wd("POST", `/session/${sid}/actions`, {
      actions: [{ type: "key", id: "keyboard", actions: [...value].flatMap((k) => [{ type: "keyDown", value: k }, { type: "keyUp", value: k }]) }],
    });
  const run = async (sql) => {
    await setSql(sql);
    await click("^Ejecutar");
  };

  if (process.env.PYRO_E2E_LOCKED) {
    await step("explain that another program has the file open", async () => {
      await openForm();
      await fill("[data-sqlite-file]", process.env.PYRO_E2E_LOCKED);
      await click("^Guardar y conectar$", "[role=dialog]");
      await waitText("otro programa", "[role=dialog]");
      await shot("00-archivo-ocupado");
      await js("location.reload()");
      await sleep(3000);
    });
  }

  await step("create a file from the form", async () => {
    await openForm();
    await shot("01-formulario");
    await click("^Nuevo…$", "[role=dialog]");
    await waitFor(() => js("return /\\.duckdb$/.test(document.querySelector('[data-sqlite-file]').value)"), "the new file");
    await click("^Guardar y conectar$", "[role=dialog]");
    await waitText("DuckDB v?2", "body", 30_000);
    await shot("02-conectado");
  });

  await step("run a script", async () => {
    await click("^Nueva consulta$");
    await waitFor(() => js("return Boolean(document.querySelector('.cm-content'))"), "SQL editor");
    await run(SEED);
    await waitText("5,000", "aside");
    await shot("03-script");
  });

  await step("close the file and open it again", async () => {
    // A schema with the name of the file makes the app attach it under another name.
    await run("CREATE SCHEMA nueva");
    await sleep(1500);
    await js("document.querySelector('[data-connection-switcher] button').click()");
    await click("^Desconectar$");
    await waitText("Desconectado");
    await click("^Reanudar$");
    await waitText("5,000", "aside", 30_000);
    await click("^Nueva consulta$");
    await waitFor(() => js("return Boolean(document.querySelector('.cm-content'))"), "SQL editor");
    await run("SELECT current_database(), schema_name FROM duckdb_schemas() WHERE database_name = 'nueva_db' AND schema_name = 'nueva'");
    await waitText("Resultados \\(1\\)");
    await shot("03b-reabierto");
    await run("DROP SCHEMA nueva CASCADE");
    await sleep(800);
    await press("^Ejecutar", "[role=dialog]");
    await sleep(1000);
  });

  await step("show lists and structs", async () => {
    await openTable("clientes");
    await sleep(1500);
    await shot("04-tabla");
  });

  const applyEdits = () => click("^Aplicar cambios");
  await step("edit cells and explain what DuckDB does not allow", async () => {
    await doubleClick(250, 60);
    await sleep(400);
    await shot("05-editando");
    await keys("Ana Ruiz\uE007");
    await waitText("1 cambio pendiente");
    await applyEdits();
    await waitText("1 cambio\\(s\\) aplicados");
    // The sales reference this client, and a list is changed by writing the row again.
    await doubleClick(860, 60);
    await sleep(400);
    await keys("[nuevo, 'con, coma']\uE007");
    await waitText("1 cambio pendiente");
    await applyEdits();
    await waitText("Otra tabla hace referencia a esta fila", "main");
    await shot("05b-lista-referida");
    await press("^Descartar");
  });

  await step("add a unique column to a table that others reference", async () => {
    await click("^Estructura");
    await click("^Columna$");
    await sleep(600);
    await fill("[role=dialog] input[placeholder*='telefono']", "rfc");
    await js("[...document.querySelectorAll('[role=dialog] label')].find((l) => /UNIQUE/.test(l.textContent)).click()");
    await shot("06-agregar-columna");
    await click("^Añadir columna \\(ALTER", "[role=dialog]");
    await waitText("Estructura \\(7\\)");
    await shot("07-estructura");
  });

  await step("see indexes, relations and DDL", async () => {
    await openTable("ventas");
    await sleep(800);
    await click("^Índices");
    await waitText("ventas_fecha", "main");
    await shot("08-indices");
    await click("^Relaciones");
    await waitText("cliente_id", "main");
    await click("^DDL");
    await waitText("REFERENCES", "main");
    await shot("09-ddl");
  });

  await step("read a plan", async () => {
    await click("^Nueva consulta$");
    await sleep(800);
    await setSql("SELECT c.ciudad, sum(v.importe) AS total FROM ventas v JOIN clientes c ON c.id = v.cliente_id WHERE v.importe > 100 GROUP BY ALL ORDER BY total DESC");
    await js("[...document.querySelectorAll('button[title*=EXPLAIN]')].find((b) => b.getClientRects().length > 0).click()");
    await waitText("SEQ_SCAN|Sequential Scan", "main");
    await shot("10-plan");
    await run("FROM ventas SELECT fecha, imprte");
    await waitText("imprte");
    await shot("11-error");
  });

  const openBackup = async () => {
    await click("^Herramientas$", "aside");
    await click("^Respaldar / restaurar");
    await sleep(800);
  };
  await step("copy the file", async () => {
    await openBackup();
    await shot("12-respaldo");
    await click("^Copia del archivo$", "[role=dialog]");
    await shot("13-respaldo-copia");
    await click("^Crear respaldo$", "[role=dialog]");
    await waitText("Copia de DuckDB completada", "[role=dialog]");
    await shot("14-copia-lista");
  });

  await step("write a SQL dump and restore it into a new schema", async () => {
    await click("^Archivo SQL$", "[role=dialog]");
    await click("^Crear respaldo$", "[role=dialog]");
    await sleep(2500);
    await shot("15-sql-listo");
    await click("^Restaurar$", "[role=dialog]");
    await click("^Elegir…$", "[role=dialog]");
    await click("^Base nueva$", "[role=dialog]");
    await fill("[role=dialog] input[placeholder*='tienda_copia']", "copia");
    await sleep(500);
    await shot("16-restaurar");
    await click("^Restaurar$", "[role=dialog] footer, [role=dialog] > div > div:last-child");
    await sleep(2500);
    await shot("17-restaurado");
    await click("^Cerrar$", "[role=dialog]");
    await sleep(500);
    await run("SELECT schema_name, table_name, estimated_size FROM duckdb_tables() ORDER BY ALL");
    // Two in each schema: the restore did not touch the original.
    await waitText("Resultados \\(4\\)");
    await shot("18-esquemas");
  });

  await step("change the design of a table with rows and references", async () => {
    await click("^Herramientas$", "aside");
    await click("^Diagrama ER");
    await sleep(2500);
    await shot("19-er");
    await click("^Diseñar$", "main");
    await click("^clientes", "main").catch(() => {});
    await waitText("Nombre de la tabla", "main");
    const retype = await js(
      `const e = [...document.querySelectorAll('main input')].find((e) => e.value === "BOOLEAN");
       if (!e) return false;
       Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, "VARCHAR");
       e.dispatchEvent(new Event('input', { bubbles: true })); return true;`,
    );
    if (!retype) throw new Error("no column type to change");
    await shot("20-disenador");
    await click("^Revisar migración$");
    await waitText("activo", "[role=dialog]");
    await shot("20b-migracion");
    await click("^Ejecutar UP$", "[role=dialog]");
    await sleep(800);
    await shot("20c-confirmar");
    await click("^Aplicar$", "[role=dialog]");
    await waitFor(async () => !/Revisar migración DDL/.test(await text("[role=dialog]")), "the migration to finish");
    await shot("20d-aplicada");
    await click("^Nueva consulta$");
    await sleep(800);
    await run("SELECT data_type, (SELECT count(*) FROM ventas) AS ventas FROM duckdb_columns() WHERE schema_name = 'main' AND table_name = 'clientes' AND column_name = 'activo'");
    await waitText("Resultados \\(1\\)");
    await shot("20e-comprobar");
  });

  if (process.env.PYRO_E2E_CONN) {
    const [, user, password, host, port, TARGET] = /^([^/]+)\/([^@]*)@([^:/]+):(\d+)\/(.+)$/.exec(process.env.PYRO_E2E_CONN);
    await step("copy the tables to MariaDB", async () => {
      await click("DuckDB · Local", "aside");
      await click("^Nueva conexión");
      await sleep(800);
      await click("^MariaDB / MySQL$", "[role=dialog]");
      await fill("input[placeholder='127.0.0.1']", host);
      await fill("input[type=number]", port);
      await fill("input[placeholder='root']", user);
      await fill("input[type=password]", password);
      await click("^Solo guardar$", "[role=dialog]");
      await sleep(1200);
      await keys("\uE00C");
      await waitFor(async () => !(await text("[role=dialog]")), "the form to close");
      await click("^Herramientas$", "aside");
      await click("^Migración y transferencia", "aside");
      await sleep(1500);
      const choose = (index, pattern) =>
        waitFor(
          () =>
            js(
              `const e = [...document.querySelectorAll('main select')].filter((e) => e.getClientRects().length > 0)[arguments[0]];
               const o = [...e.options].find((o) => new RegExp(arguments[1]).test(o.textContent));
               if (!o) return false;
               Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(e, o.value);
               e.dispatchEvent(new Event('change', { bubbles: true })); return true;`,
              index,
              pattern,
            ),
          `option ${pattern}`,
        );
      await choose(2, "Servidor MariaDB");
      await choose(3, `^${TARGET}\\b`);
      await shot("21-transferencia");
      await click("^Seleccionar objetos", "main");
      await waitText("Tablas \\(2/2\\)", "main");
      await shot("22-objetos");
      await click("^Opciones y revisión", "main");
      await sleep(800);
      await shot("23-opciones");
      await click("^Ejecutar migración", "main");
      await sleep(800);
      await press("^Iniciar migración$", "[role=dialog]");
      await waitText("Migración completada", "main", 60_000);
      await shot("24-transferido");
    });
  }
  console.log("[E2E] DuckDB journey passed");
} catch (error) {
  await shot("zz-failure").catch(() => {});
  console.error(error);
  process.exitCode = 1;
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
