// Walks the redesigned screens of the compiled app. Windows: WebView2 over CDP + real file dialogs
// (dialogs.ps1). Linux: tauri-driver + portal.py. Usage: node walk.mjs ENGINE [part-regex]
import fs from "node:fs";
import path from "node:path";
import { spawn, execFileSync } from "node:child_process";
const [, , ENG, ONLY] = process.argv;
const WIN = process.platform === "win32";
const W = process.env.WORK || (WIN ? "C:\\pt" : "/tmp/pt");
const OUT = path.join(W, "out", ENG), FILES = path.join(W, "Respaldos de prueba", ENG), ANSWER = path.join(W, `answer-${ENG}.txt`);
for (const d of [OUT, FILES]) fs.mkdirSync(d, { recursive: true });
const BIN = process.env.PYRO_BIN;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const problems = [];
const say = (...a) => console.log(...a);
const bad = (what) => { problems.push(what); say("PROBLEM", ENG, what); };

let js, press, png, stop;
if (WIN) {
  const app = spawn(BIN, [], { detached: true, stdio: "ignore", env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9333" } });
  let target;
  for (let i = 0; i < 80 && !target; i++) { await sleep(500); target = await fetch("http://127.0.0.1:9333/json").then((r) => r.json()).then((l) => l.find((t) => t.type === "page")).catch(() => null); }
  if (!target) { console.log("app exit code", app.exitCode, app.signalCode); process.exit(2); }
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r, x) => { ws.onopen = r; ws.onerror = x; });
  let id = 0; const wait = new Map();
  ws.onmessage = (m) => { const d = JSON.parse(m.data);
    if (d.id) { const w = wait.get(d.id); wait.delete(d.id); d.error ? w[1](new Error(d.error.message)) : w[0](d.result); }
    else if (d.method === "Runtime.exceptionThrown") say("  PAGE EXCEPTION", d.params.exceptionDetails.exception?.description?.slice(0, 300) || d.params.exceptionDetails.text);
    else if (d.method === "Runtime.consoleAPICalled" && d.params.type === "error") say("  CONSOLE", d.params.args.map((a) => a.value ?? a.description ?? "").join(" ").slice(0, 300)); };
  const cdp = (method, params = {}) => new Promise((r, x) => { const n = ++id; wait.set(n, [r, x]); ws.send(JSON.stringify({ id: n, method, params })); setTimeout(() => wait.delete(n) && x(new Error("cdp timeout " + method)), 30000); });
  await cdp("Runtime.enable"); await cdp("Page.enable");
  js = async (s, ...a) => { const r = await cdp("Runtime.evaluate", { expression: `(function(){${s}}).apply(null,${JSON.stringify(a)})`, returnByValue: true, userGesture: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text); return r.result.value; };
  const VK = { Escape: 27, Enter: 13, p: 80, ",": 188 };
  press = async (k, ctrl) => { const e = { key: k, code: k.length === 1 ? (k === "," ? "Comma" : "Key" + k.toUpperCase()) : k, windowsVirtualKeyCode: VK[k], modifiers: ctrl ? 2 : 0 };
    await cdp("Input.dispatchKeyEvent", { type: ctrl ? "rawKeyDown" : "keyDown", ...e, ...(k === "Enter" ? { text: "\r" } : {}) }); await cdp("Input.dispatchKeyEvent", { type: "keyUp", ...e }); };
  png = async (f) => fs.writeFileSync(f, Buffer.from((await cdp("Page.captureScreenshot", { format: "png" })).data, "base64"));
  stop = async () => { try { execFileSync("taskkill", ["/PID", String(app.pid), "/T"], { stdio: "ignore" }); } catch {} await sleep(1500); if (app.exitCode === null) { try { execFileSync("taskkill", ["/F", "/PID", String(app.pid), "/T"], { stdio: "ignore" }); } catch {} } };
} else {
  const X = `/tmp/pt/xdg-${ENG}`, n = [...ENG].reduce((a, c) => a + c.charCodeAt(0), 0) % 90, PORT = 4600 + n * 2, D = `:${200 + n}`;
  fs.rmSync(X, { recursive: true, force: true }); for (const d of ["d", "c", "k"]) fs.mkdirSync(`${X}/${d}`, { recursive: true });
  const kids = [spawn("Xvfb", [D, "-screen", "0", "1440x900x24"], { stdio: "ignore" })]; await sleep(800);
  kids.push(spawn("tauri-driver", ["--port", PORT, "--native-port", PORT + 1], { detached: true, stdio: "ignore", env: { ...process.env, DISPLAY: D, XDG_DATA_HOME: `${X}/d`, XDG_CONFIG_HOME: `${X}/c`, XDG_CACHE_HOME: `${X}/k`, LANG: "es_MX.UTF-8", WEBKIT_DISABLE_COMPOSITING_MODE: "1" } }));
  kids.push(spawn("/usr/bin/python3.12", ["/tmp/cap/portal2.py", FILES, ANSWER], { stdio: ["ignore", fs.openSync(`/tmp/pt/portal-${ENG}.log`, "w"), "inherit"] })); await sleep(1500);
  const wd = async (m, e, b) => { const r = await fetch(`http://127.0.0.1:${PORT}${e}`, { method: m, headers: { "Content-Type": "application/json" }, body: b ? JSON.stringify(b) : undefined }); const j = await r.json(); if (!r.ok || j.value?.error) throw new Error(JSON.stringify(j).slice(0, 300)); return j.value; };
  const sid = (await wd("POST", "/session", { capabilities: { alwaysMatch: { "tauri:options": { application: BIN } } } })).sessionId;
  js = (s, ...a) => wd("POST", `/session/${sid}/execute/sync`, { script: s, args: a });
  const K = { Escape: "\uE00C", Enter: "\uE007" };
  press = (k, ctrl) => { const v = [...(ctrl ? ["\uE009"] : []), K[k] || k]; return wd("POST", `/session/${sid}/actions`, { actions: [{ type: "key", id: "kb", actions: [...v.map((x) => ({ type: "keyDown", value: x })), ...v.reverse().map((x) => ({ type: "keyUp", value: x }))] }] }); };
  png = async (f) => fs.writeFileSync(f, Buffer.from(await wd("GET", `/session/${sid}/screenshot`), "base64"));
  stop = async () => { await wd("DELETE", `/session/${sid}`).catch(() => {}); await sleep(400); try { process.kill(-kids[1].pid); } catch {} kids[0].kill(); kids[2].kill(); };
}

const waitFor = async (f, l, t = 30000) => { const d = Date.now() + t; let e; while (Date.now() < d) { try { const v = await f(); if (v) return v; } catch (x) { e = x; } await sleep(200); } throw new Error("timeout " + l + (e ? ": " + e.message : "")); };
const VIS = `const vis=e=>e.getClientRects().length>0;const setv=(e,v)=>{const P=e.tagName==='TEXTAREA'?HTMLTextAreaElement:e.tagName==='SELECT'?HTMLSelectElement:HTMLInputElement;Object.getOwnPropertyDescriptor(P.prototype,'value').set.call(e,v);e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}));};`;
const click = (p, scope = "body", last = false, t = 8000) => waitFor(() => js(VIS + `const re=new RegExp(arguments[0],'i');const a=[...document.querySelectorAll(['button','[role=menuitem]','[role=tab]','[role=option]','[role=switch]'].map(s=>arguments[1]+' '+s).join(','))].filter(b=>vis(b)&&!b.disabled).filter(b=>re.test((b.innerText||'').trim())||re.test(b.getAttribute('aria-label')||'')||re.test(b.title||''));const b=arguments[2]?a[a.length-1]:a[0];if(!b)return false;b.scrollIntoView({block:'nearest'});b.click();return true`, p, scope, last), "click " + p, t);
const fill = (s, v) => waitFor(() => js(VIS + `const e=[...document.querySelectorAll(arguments[0])].find(vis);if(!e)return false;setv(e,arguments[1]);return true`, s, v), "fill " + s, 8000);
const label = (re, v) => waitFor(() => js(VIS + `const l=[...document.querySelectorAll('label')].find(l=>new RegExp(arguments[0],'i').test(l.textContent)&&vis(l));const e=l&&l.parentElement.querySelector('input,select');if(!e)return false;setv(e,arguments[1]);return true`, re, v), "label " + re, 8000);
const body = (scope = "body") => js(`return document.querySelector(arguments[0])?.innerText||''`, scope);
const text = (re, l, t, scope) => waitFor(async () => new RegExp(re, "i").exec(await body(scope)), l || re, t);
const D = "[role=dialog]";
say("up");
let count = 0;
const shot = async (name, ms = 900) => { await sleep(ms); await png(path.join(OUT, `${String(++count).padStart(2, "0")}-${name}.png`)); say("shot", ENG, name); };
/** Screenshot plus automatic checks: alerts, raw translation keys, cut buttons, sideways scroll. */
const look = async (name, ms) => {
  await shot(name, ms);
  const r = await js(VIS + `const T=e=>(e.innerText||'').trim().replace(/\\s+/g,' ');const all=[...document.querySelectorAll('[role=alert],[aria-live=assertive]')].filter(vis).map(T).filter(Boolean);
   const keys=(document.body.innerText.match(/\\b[a-z][A-Za-z]+(?:[.:][a-z][A-Za-z]+){2,}\\b/g)||[]).slice(0,5);
   const top=[...document.querySelectorAll('[role=dialog]')].filter(vis).pop()||document.body;
   const cut=[...top.querySelectorAll('button,label,h1,h2,h3')].filter(e=>vis(e)&&e.scrollWidth>e.clientWidth+2&&getComputedStyle(e).overflowX!=='visible'&&T(e)).map(T).slice(0,6);
   const off=[...top.querySelectorAll('button')].filter(e=>{const b=e.getBoundingClientRect();return vis(e)&&T(e)&&(b.right>innerWidth+1||b.left<-1)}).map(T).slice(0,5);
   return {all:[...new Set(all)].slice(0,5).map(s=>s.slice(0,260)),keys,cut,off,sx:document.documentElement.scrollWidth>innerWidth+1}`);
  if (r.all.length) say("  ALERT", name, JSON.stringify(r.all));
  if (r.keys.length) say("  KEYS?", name, JSON.stringify(r.keys));
  if (r.cut.length) say("  CUT", name, JSON.stringify(r.cut));
  if (r.off.length || r.sx) say("  OFFSCREEN", name, JSON.stringify(r.off), r.sx);
};
const close = async () => { for (let i = 0; i < 3; i++) { if (!(await js(VIS + `return [...document.querySelectorAll('[role=dialog],[role=alertdialog]')].filter(vis).length`))) return; await js("document.activeElement?.blur()"); await press("Escape"); await sleep(600); } bad("dialog does not close with Escape"); await click("^(Cerrar|Cancelar)$", D).catch(() => {}); };
const part = async (name, f) => { if (ONLY && !new RegExp(ONLY).test(name)) return; say("==", ENG, name); try { await f(); } catch (e) { bad(`${name}: ${e.message.slice(0, 250)}`); await shot("error-" + name).catch(() => {}); await close().catch(() => {}); } };
const palette = async (q) => { await press("p", true); await waitFor(() => js("return document.activeElement?.tagName==='INPUT'"), "palette"); await sleep(200); await js(VIS + "setv(document.activeElement,arguments[0])", q); await sleep(500); await press("Enter"); await sleep(400); };
const tool = async (l) => { await click("^(Herramientas)$", "aside"); await sleep(400); await click("^" + l, "aside"); await sleep(400); await js(`const b=[...document.querySelectorAll('aside button,aside [role=tab]')].find(b=>/^Objetos$/.test(b.innerText.trim()));b&&b.click()`); };
const tools = async () => { await click("^Herramientas$", "aside"); await sleep(600); const l = await js(VIS + `return [...document.querySelectorAll('aside button')].filter(vis).map(b=>b.innerText.trim().split('\\n')[0]).filter(Boolean)`); await click("^Objetos$", "aside"); return l; };
const obj = (t) => waitFor(() => js(VIS + `const e=[...document.querySelectorAll('aside *')].filter(e=>!e.children.length&&e.textContent.trim()===arguments[0]&&vis(e))[0];if(!e)return false;(e.closest('button,[role=treeitem]')||e).click();return true`, t), "obj " + t);
const sql = (q) => waitFor(() => js(VIS + `const ed=[...document.querySelectorAll('.cm-content')].find(vis);if(!ed)return false;ed.focus();document.execCommand('selectAll');const dt=new DataTransfer();dt.setData('text/plain',arguments[0]);ed.dispatchEvent(new ClipboardEvent('paste',{clipboardData:dt,bubbles:true,cancelable:true}));return true`, q), "editor");
const answer = (p) => (p ? fs.writeFileSync(ANSWER, p) : fs.rmSync(ANSWER, { force: true }));
const result = async (scope = "[data-backup-content]") => (await body(scope)).replace(/\s+/g, " ");
const card = async () => (await body("[data-result]")).replace(/\s+/g, " ").slice(0, 400);
const tab = (id) => js(`document.querySelector('[role=dialog] [data-section="'+arguments[0]+'"]').click()`, id);
const files = () => fs.readdirSync(FILES, { recursive: true }).map(String);
const pathOf = (title) => js(`return document.querySelector('[data-path="'+arguments[0]+'"]')?.innerText||''`, title);
const picked = async (title, l) => waitFor(async () => /[\\/]/.test(await pathOf(title)) && pathOf(title), l || "path " + title, 40000);

const FB = WIN ? "C:\\fbdata\\pyro.fdb" : "/var/lib/firebird/data/pyro.fdb", FBDIR = path[WIN ? "win32" : "posix"].dirname(FB) + (WIN ? "\\" : "/");
const C = {
  maria: ["MariaDB / MySQL", { port: 3306, user: "root", pass: "pyro" }, "tienda", "productos", "SELECT nombr FROM productos"],
  sqlite: ["SQLite", { file: path.join(W, "tienda.sqlite3") }, null, "productos", "SELECT * FROM producto"],
  postgres: ["PostgreSQL", { port: 5432, user: "pyro", pass: "pyro", db: "pyrodemo" }, "shop", "orders", "SELECT statuss FROM shop.orders"],
  sqlserver: ["SQL Server", { port: 1433, user: "sa", pass: "PyroPass1!", db: "ragnos" }, "dbo", "customers", "SELECT nombre FROM customers"],
  firebird: ["Firebird", { port: 3050, user: "SYSDBA", pass: "masterkey", fdb: FB }, null, "CUSTOMERS", "SELECT NOMBRE FROM CUSTOMERS"],
  oracle: ["Oracle", { port: 1521, user: "system", pass: "pyroadmin", db: "FREEPDB1" }, "PYRO", "CUSTOMERS", "SELECT NOMBRE FROM CUSTOMERS"],
}[ENG];

const connect = async (o) => {
  await click("^Nueva conexión$"); await sleep(700); await click(`^${C[0]}$`, D); await sleep(400);
  await label("^Nombre", ENG + " prueba").catch(() => {});
  if (o.file) await fill("input[data-sqlite-file]", o.file);
  else {
    await fill("input[placeholder='127.0.0.1']", "127.0.0.1"); await fill(D + " input[type=number]", String(o.port));
    await fill(["root", "SYSDBA", "postgres", "sa", "system", "SYSTEM"].map((x) => `input[placeholder='${x}']`).join(","), o.user); await fill(D + " input[type=password]", o.pass);
    if (o.fdb) await fill("input[placeholder*='fdb'],input[placeholder*='employee']", o.fdb); else if (o.db) await label("Base de datos|Servicio|Service", o.db);
  }
  await look("formulario-conexion", 500);
  await click("^Guardar y conectar$", D, true);
  await waitFor(() => js(`return Boolean(document.querySelector('[data-connection-switcher]'))&&!document.querySelector('[role=dialog]')`), "connected", 45000); await sleep(1800);
};
const pick = async (d) => { await js(`const p=document.querySelector('[data-database-picker] > button');if(p&&p.textContent.trim()!==arguments[0]&&!document.querySelector('[data-database-option]'))p.click()`, d); await sleep(500); await js(`document.querySelector('[data-database-option="'+arguments[0]+'"]')?.click()`, d); await sleep(1500); };
const DONE = "Respaldo completado|Copia de seguridad SQLite completada|No se creó";
const confirm = (b) => click("^" + b + "$", "[role=dialog],[role=alertdialog]".split(",").at(-1), true, 2500).catch(() => click("^" + b + "$", D, true, 4000));

try {
  await waitFor(() => js("return document.getElementById('root')?.innerHTML.length>500"), "root", 60000);
  say("UA", await js("return navigator.userAgent+' '+innerWidth+'x'+innerHeight+' dpr '+devicePixelRatio"));
  await shot("primer-inicio", 1500);
  await js(`localStorage.clear();localStorage.setItem('pyro_preferences_v1',JSON.stringify({language:'es',theme:'dark',onboardingCompleted:true,safeModeEnabled:true,seenHints:arguments[0]}));setTimeout(()=>location.reload(),50)`, JSON.parse(fs.readFileSync(new URL("./hints.json", import.meta.url))));
  await sleep(3000); await waitFor(() => js("return document.getElementById('root')?.innerHTML.length>500"), "root");
  await look("inicio");
  await connect(C[1]); if (C[2]) await pick(C[2]); await look("conectado");
  const all = await tools(); say("TOOLS", all.filter((x) => x.length > 8).join(" | ")); const has = (l) => all.some((x) => x.startsWith(l));

  await part("tabla", async () => { await obj(C[3]); await look("tabla", 2500); await click("^Estructura", "main"); await look("estructura", 2500); });
  await part("error", async () => { await click("^Nueva consulta$"); await sleep(1000); await sql(C[4]); await sleep(300); await click("^Ejecutar", "main"); await look("error-sql", 2500);
    await sql(`SELECT * FROM ${ENG === "postgres" ? "shop." : ""}${C[3]}`); await click("^Ejecutar", "main"); await text("\\d+ filas?", "rows", 20000, "main"); await look("consulta", 700); });
  await part("crear", async () => { await palette("Crear nueva tabla"); await sleep(700); await fill("input[placeholder^='ej. clientes']", ["firebird", "oracle"].includes(ENG) ? "PRUEBA_WIN" : "prueba_win"); await look("crear-tabla", 500); await click("^Ver el SQL", D); await look("crear-tabla-sql", 700); await click("^Crear tabla$", D, true); await waitFor(async () => !(await js(VIS + "return [...document.querySelectorAll('[role=dialog]')].filter(vis).length")), "table created", 15000); await look("crear-tabla-lista", 1800); if (!/prueba_win/i.test(await body("aside"))) bad("the new table is not in the explorer");
    await click("^Estructura", "main"); await sleep(800); await click("^Columna$", "main"); await sleep(600); await label("^Nombre", ["firebird", "oracle"].includes(ENG) ? "NOTA" : "nota"); await label("^Comentario", "Nota libre").catch(() => say("  no comment field")); await look("agregar-columna", 400); await js(VIS + "const f=[...document.querySelectorAll('[role=dialog] form')].filter(vis).pop();f.requestSubmit()"); await waitFor(async () => !(await js(VIS + "return [...document.querySelectorAll('[role=dialog]')].filter(vis).length")), "column added", 10000); await look("columna-agregada", 1500); if (!/nota/i.test(await body("main"))) bad("the new column is not listed"); });
  for (const [k, l] of Object.entries({ panel: "Panel de control", salud: "Monitor de salud", bloqueos: "Inspector de bloqueos", lentas: "Consultas lentas", indices: "Asesor de índices", mantenimiento: "Operaciones y mantenimiento" }))
    if (has(l)) await part(k, async () => { await tool(l); await look(k, k === "panel" ? 5000 : 3500); }); else say("  n/a", k);
  if (has("Usuarios y privilegios")) await part("usuarios", async () => { await tool("Usuarios y privilegios"); await look("usuarios", 3000); await close(); });

  if (has("Exportación SQL")) await part("exportar", async () => { await tool("Exportación SQL"); await look("exportar", 1200); answer(null); const before = files().length; await click("^Guardar archivo .sql$", D); await text("Exportación completada|Error en la exportación", "export", 60000, D); await look("exportar-listo", 800); say("  RESULT", (await body(D)).replace(/\s+/g, " ").slice(0, 330)); if (files().length <= before) bad("export wrote no file"); await close(); });

  if (ENG !== "firebird") await part("respaldo", async () => {
    await tool("Respaldar / restaurar"); await look("respaldar", 1800); await click("^Crear respaldo$", D); await text(DONE, "backup", 90000, D); await look("respaldar-listo", 800); say("  RESULT", await card());
    if (!/completad/.test(await card())) bad("backup failed");
    await tab("restore"); await look("restaurar", 1000);
    if (ENG === "sqlite") return close();
    await click("^Elegir… Archivo", D); await picked("Archivo"); await click("^Base nueva$", D); await sleep(300); await fill("input[aria-label^='Nombre de']", "copia_win"); await look("restaurar-listo", 500);
    say("  FOOTER", (await body(D)).split("\n").slice(-4).join(" / ")); await click("^Restaurar$", D, true); await text("Restauración completada|Restauración terminada con errores|No se completó", "restore", 90000, D); await look("restaurar-hecho", 800); say("  RESULT", await card()); if (!/Restauración completada/.test(await card())) bad("restore: " + (await card())); await close(); });

  if (ENG === "maria") {
    await part("carpeta", async () => {
      await tool("Respaldar / restaurar"); await sleep(1500); await click("^Carpeta comprimida$", D); await sleep(500); answer(FILES); await click("^Elegir… Carpeta de destino", D); await picked("Carpeta de destino"); await look("respaldar-carpeta", 800);
      await click("^Crear respaldo$", D); await text(DONE, "folder backup", 90000, D); await look("respaldar-carpeta-listo", 800); say("  RESULT", await card()); if (!/completado/.test(await card())) bad("folder backup failed");
      const dir = path.join(FILES, path.dirname(files().find((f) => f.endsWith("manifest.json")))); say("  DIR", dir); globalThis.dir = dir;
      await tab("verify"); await sleep(600); answer(dir); await click("^Elegir…", "[data-backup-content]"); await sleep(3500); await look("verificar", 300); await click("^Verificar$", D, true); await text("completo y sin daños|tiene problemas|No se pudo verificar", "verify", 60000, D); await look("verificar-listo", 500); if (!/sin daños/.test(await card())) bad("verify: " + (await card()));
      await tab("restore"); await sleep(500); await click("^Carpeta comprimida$", D); await sleep(400); await click("^Elegir… Carpeta del respaldo", D); await picked("Carpeta del respaldo"); await click("^Base nueva$", D); await sleep(300); await fill("input[aria-label^='Nombre de']", "copia_carpeta"); await look("restaurar-carpeta", 500); await click("^Restaurar$", D, true); await text("Restauración completada|terminada con errores|No se completó", "folder restore", 90000, D); await look("restaurar-carpeta-hecho", 800); say("  RESULT", await card()); if (!/Restauración completada/.test(await card())) bad("folder restore: " + (await card())); await close(); });
    await part("perfiles", async () => {
      await tool("Respaldar / restaurar"); await sleep(1000); await tab("profiles"); await look("perfiles", 1200); await click("^(Crear primer perfil|Nuevo perfil)$", D); await sleep(600); await fill("input[aria-label='Nombre del perfil']", "Respaldo nocturno"); answer(FILES); await click("^Elegir… Carpeta de destino", D); await picked("Carpeta de destino"); await look("perfil-nuevo", 500);
      await click("^Guardar perfil$", D, true); await sleep(1500); await look("perfil-guardado"); await click("^Ejecutar", "[data-backup-content]"); await text("Respaldo ejecutado|No se pudo completar", "run profile", 90000, D); await look("perfil-ejecutado", 700); if (/No se pudo completar/.test(await result())) bad("profile: " + (await result()).slice(0, 300)); await tab("history"); await look("historial", 1200); await close(); });
  }

  if (ENG === "firebird") {
    const RUN = "Terminado en|Operación cancelada|ERROR|No se pudo";
    const go = async (b, name) => { await click("^" + (b === "Respaldar" ? "Crear respaldo" : b) + "$", D, true); const c = await js(VIS + `return [...document.querySelectorAll('[role=dialog],[role=alertdialog]')].filter(vis).some(e=>/¿Reemplazar la base/.test(e.innerText))`); if (c || (await sleep(500), await js(`return /¿Reemplazar la base de datos/.test(document.body.innerText)`))) { await look("fb-confirmar", 400); await js(VIS + `const d=[...document.querySelectorAll('[role=dialog],[role=alertdialog]')].filter(vis).pop();[...d.querySelectorAll('button')].filter(b=>/^Restaurar$/.test(b.innerText.trim())).pop().click()`); } };
    const file = () => js("return document.getElementById('gbak-file').value");
    await part("respaldo", async () => {
      await tool("Respaldar / restaurar"); await look("fb-respaldar", 2500); say("  GBAK", (await result()).slice(0, 260));
      if (!/gbak version|version/i.test(await result())) bad("gbak not detected");
      answer(null); await click("^Examinar$", "[data-backup-content]", true); await waitFor(file, "fbk path", 40000); say("  FILE", await file()); await look("fb-respaldar-listo", 500);
      await go("Respaldar"); await text(RUN, "gbak backup", 90000, D); await look("fb-respaldado", 900); say("  RESULT", (await result()).match(/Terminado en[^·]*(· [\d.,]+ \w+)?/)?.[0]); if (!/Terminado en/.test(await result())) bad("gbak backup: " + (await result()).slice(-400));
      const top = await js(`const c=document.querySelector('[data-backup-content]').getBoundingClientRect();const s=[...document.querySelectorAll('[data-backup-content] span')].find(e=>/^Terminado en/.test(e.innerText));const b=s?.getBoundingClientRect();return b?[Math.round(b.top),Math.round(c.bottom)]:null`); say("  RESULT VISIBLE?", JSON.stringify(top));
      if (!files().some((f) => f.endsWith(".fbk"))) bad("no .fbk on disk");
      await tab("restore"); await look("fb-restaurar", 900); await click("^Examinar$", "[data-backup-content]", true); await waitFor(file, "fbk open", 40000); await fill("input[placeholder*='copia.fdb'],input[aria-label^='Base de datos destino']", FBDIR + "copia.fdb"); await look("fb-restaurar-listo", 400); await go("Restaurar"); await text(RUN, "gbak restore", 90000, D); await look("fb-restaurado", 900); if (!/Terminado en/.test(await result())) bad("gbak restore: " + (await result()).slice(-400));
      // Again without "replace": must explain itself; then with it.
      await go("Restaurar"); await sleep(3500); await look("fb-ya-existe", 500); say("  EXISTS", (await result()).slice(-500)); await click("^Reemplazar si ya existe$", "[data-backup-content]"); await sleep(300); await go("Restaurar"); await text("Terminado en", "gbak replace", 90000, D); await look("fb-reemplazado", 900);
      await fill("input[aria-label^='Base de datos destino']", FB); await go("Restaurar"); await sleep(3000); await look("fb-base-abierta", 300); say("  OPEN DB", (await result()).slice(-330));
      await close(); });
    await part("servidor", async () => { await tool("Respaldar / restaurar"); await sleep(1500); await click("^En el servidor$", "[data-backup-content]"); await sleep(300); await fill("#gbak-file", FBDIR + "servidor.fbk"); await look("fb-servidor", 400); await go("Respaldar"); await text(RUN, "server backup", 90000, D); await look("fb-servidor-listo", 900); if (!/Terminado en/.test(await result())) bad("server backup: " + (await result()).slice(-400)); await close(); });
    await part("singbak", async () => { await tool("Respaldar / restaurar"); await sleep(1500); await fill("input[aria-label='Ruta de gbak']", path.join(W, "no", "gbak")); await js("document.querySelector(\"input[aria-label='Ruta de gbak']\").focus();document.activeElement.blur()"); await look("fb-sin-gbak", 1500); await fill("input[aria-label='Ruta de gbak']", ""); await close(); });
  }

  if (ENG === "maria" || ENG === "sqlite") await part("configuracion", async () => {
    await press(",", true); await waitFor(() => js("return Boolean(document.querySelector('[data-settings-navigation]'))"), "settings");
    for (const id of ["appearance", "editor", "grid", "safety", "workspace", "ai", "tunnel", "shortcuts", "about"]) { await tab(id); await look("config-" + id, 500); }
    await fill("input[aria-label^='Buscar un ajuste']", "csv"); await look("config-buscar", 500); await fill("input[aria-label^='Buscar un ajuste']", ""); await sleep(200); await tab("appearance"); await sleep(300); await click("^Claro$", D); await look("config-claro", 700); await close();
    for (const [l, n] of [["Panel de control", "claro-panel"], ["Respaldar / restaurar", "claro-respaldar"]]) if (has(l)) { await tool(l); await look(n, 3500); await close(); } });
} catch (e) { bad("FATAL " + e.message.slice(0, 400)); await shot("fatal").catch(() => {}); }
say("FILES", JSON.stringify(files().slice(0, 40)));
say(problems.length ? `END ${ENG}: ${problems.length} problem(s)\n - ` + problems.join("\n - ") : `END ${ENG}: ok`);
fs.writeFileSync(path.join(OUT, "problems.json"), JSON.stringify(problems, null, 1));
await stop().catch(() => {});
process.exit(problems.length ? 1 : 0);
