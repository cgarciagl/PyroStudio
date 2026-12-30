// Extension + PyroStudio on Windows: node bridge.mjs <exe> <extension folder>
import { createRequire } from "node:module";
import { execSync, spawn } from "node:child_process";
import fs from "node:fs";
const pw = createRequire(process.cwd() + "/pwtmp/x.js")("playwright");
const [exe, ext] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const sh = (c) => { try { return execSync(c, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim(); } catch (e) { return "ERR " + (e.stderr || e.message).trim(); } };
const count = () => sh('powershell -NoProfile -Command "@(Get-Process pyro-studio -ErrorAction SilentlyContinue).Count"');
const pids = () => sh('powershell -NoProfile -Command "(Get-Process pyro-studio -ErrorAction SilentlyContinue | % { \\"$($_.Id):$($_.MainWindowTitle)\\" }) -join \',\'"');
let bad = 0;
const check = (name, ok, extra = "") => { if (!ok) bad++; console.log(ok ? "PASS" : "FAIL", name, extra); };
async function app() {
  for (let i = 0; i < 90; i++) {
    try { const b = await pw.chromium.connectOverCDP("http://127.0.0.1:9333"); const p = b.contexts()[0].pages()[0]; if (p && await p.evaluate(() => !!document.querySelector("#root *"))) return p; } catch {}
    await sleep(500);
  }
  throw new Error("app without CDP");
}
const invoke = (p, c, a) => p.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a), [c, a ?? {}]);
const KEY = "HKCU\\Software\\Google\\Chrome\\NativeMessagingHosts\\com.pyrostudio.bridge";
const shot = (p, n) => p.screenshot({ path: `C:\\pt\\out\\${n}.png` });

spawn(exe, { detached: true, stdio: "ignore" }).unref();
let p = await app();
await p.evaluate(() => localStorage.setItem("pyro_e2e", "1"));
check("off by default", (await invoke(p, "get_browser_link")) === false && sh(`reg query "${KEY}" /ve`).startsWith("ERR"));
await invoke(p, "set_browser_link", { enabled: true });
const reg = sh(`reg query "${KEY}" /ve`); console.log(reg);
const file = reg.split("REG_SZ")[1]?.trim(); console.log(fs.readFileSync(file, "utf8"));
check("registry points to the manifest", fs.existsSync(file));
for (const v of ["Google\\Chrome for Testing", "Google\\ChromeForTesting", "Chromium"]) sh(`reg copy "${KEY}" "HKCU\\Software\\${v}\\NativeMessagingHosts\\com.pyrostudio.bridge" /f`);

const launch = async () => {
  const ctx = await pw.chromium.launchPersistentContext("C:\\pt\\prof" + Date.now(), { headless: false, args: [`--disable-extensions-except=${ext}`, `--load-extension=${ext}`] });
  const sw = ctx.serviceWorkers()[0] || (await ctx.waitForEvent("serviceworker"));
  sw.on("console", (m) => console.log("  sw:", m.text()));
  await sleep(1000);
  return { ctx, sw };
};
const send = async (sw, sql) => { const t = Date.now(); const r = await sw.evaluate((s) => sendToPyroStudio(s), sql); console.log("  answer", r, Date.now() - t, "ms"); return r; };
let { ctx, sw } = await launch();
const SQL = "DELETE FROM alumnos -- prueba ñ\nWHERE id = 7;";

check("open app takes it", (await send(sw, SQL)) === null);
await sleep(800); await shot(p, "1-waiting");
check("told to connect", (await p.evaluate(() => document.body.innerText)).match(/arrived from the browser|Llegó una consulta/) !== null);
check("still one window", count() === "1", pids());

sh("taskkill /F /IM pyro-studio.exe"); await sleep(2000);
check("app closed", count() === "0");
check("closed app starts and takes it", (await send(sw, SQL)) === null);
p = await app(); await sleep(1500); await shot(p, "2-cold");
check("cold start told", (await p.evaluate(() => document.body.innerText)).match(/arrived from the browser|Llegó una consulta/) !== null);

{ const t = Date.now(); const closed = await Promise.race([ctx.close().then(() => true), sleep(20000).then(() => false)]); check("the browser closes", closed, `${Date.now() - t} ms`); console.log(sh('powershell -NoProfile -Command "@(Get-Process chrome -ErrorAction SilentlyContinue).Count"'), 'chrome processes'); await sleep(3000); }
check("closing the browser leaves the app open", count() === "1", pids());

({ ctx, sw } = await launch());
const big = Array.from({ length: 4000 }, (_, i) => `SELECT ${i} FROM t; -- ñ`).join("\n");
check("100 KB query", (await send(sw, big)) === null, big.length);
check("too large", (await send(sw, "x".repeat(6 * 1024 * 1024))) === "errorTooLarge");
await p.evaluate(() => 0);
await invoke(p, "set_browser_link", { enabled: false });
check("keys removed", sh(`reg query "${KEY}" /ve`).startsWith("ERR") && !fs.existsSync(file));
check("extension explains it", (await send(sw, SQL)) === "errorNotLinked");
await Promise.race([ctx.close(), sleep(10000)]);
console.log(bad ? `RESULT ${bad} failures` : "RESULT all passed");
process.exit(0);
