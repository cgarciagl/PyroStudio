// The few WebDriver calls of explore-e2e.mjs, answered by the app's WebView2 over CDP.
import http from "node:http";
import { spawn, execFileSync } from "node:child_process";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let app, ws, id = 0, pressed = false, x = 0, y = 0;
const waiting = new Map();
const cdp = (method, params = {}) => new Promise((ok, no) => {
  const n = ++id;
  waiting.set(n, [ok, no]);
  ws.send(JSON.stringify({ id: n, method, params }));
  setTimeout(() => waiting.delete(n) && no(new Error("cdp timeout " + method)), 30000);
});
// With PYRO_MOUSE=os the pointer is the one of Windows, not one simulated inside the page.
let mouse, answered;
const os = (line) => new Promise((ok, no) => {
  const late = setTimeout(() => no(new Error("mouse timeout " + line)), 20000);
  answered = (text) => { clearTimeout(late); console.log("[mouse]", line, "->", text); ok(text); };
  if (line) mouse.stdin.write(line + "\n");
});
async function startMouse() {
  mouse = spawn("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "wintest\\mouse.ps1", "-AppId", String(app.pid)], { stdio: ["pipe", "pipe", "inherit"] });
  let rest = "";
  mouse.stdout.on("data", (d) => { const lines = (rest + d).split(/\r?\n/); rest = lines.pop(); lines.filter(Boolean).forEach((l) => answered?.(l)); });
  await os("");
}
const calls = {
  async session() {
    app = spawn(process.env.PYRO_BIN, [], { stdio: "ignore" });
    let target;
    for (let i = 0; i < 100 && !target; i++) {
      await sleep(500);
      target = await fetch("http://127.0.0.1:9333/json").then((r) => r.json()).then((l) => l.find((t) => t.type === "page" && t.url.includes("tauri"))).catch(() => null);
    }
    if (!target) throw new Error("no page; app exit code " + app.exitCode);
    ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
    ws.onmessage = (m) => {
      const d = JSON.parse(m.data);
      if (d.method === "Runtime.exceptionThrown") console.log("PAGE EXCEPTION", d.params.exceptionDetails.exception?.description?.slice(0, 300));
      const w = waiting.get(d.id);
      waiting.delete(d.id);
      if (w) d.error ? w[1](new Error(d.error.message)) : w[0](d.result);
    };
    await cdp("Runtime.enable");
    return { sessionId: "win" };
  },
  async sync({ script, args }) {
    const r = await cdp("Runtime.evaluate", { expression: `(function(){${script}\n}).apply(null,${JSON.stringify(args)})`, returnByValue: true, userGesture: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
    return r.result.value ?? null;
  },
  async actions({ actions }) {
    if (actions[0].type === "key") {
      const named = { "\uE007": ["Enter", 13, "\r"], "\uE00C": ["Escape", 27] };
      for (const a of actions[0].actions) {
        if (!named[a.value]) { if (a.type === "keyDown") await cdp("Input.insertText", { text: a.value }); continue; }
        const [key, code, text] = named[a.value] ?? [a.value, 0, a.value];
        await cdp("Input.dispatchKeyEvent", a.type === "keyDown"
          ? { type: text ? "keyDown" : "rawKeyDown", key, code: named[a.value] ? key : "", windowsVirtualKeyCode: code, ...(text ? { text } : {}) }
          : { type: "keyUp", key, windowsVirtualKeyCode: code });
      }
      return null;
    }
    let clicks = 0;
    if (process.env.PYRO_MOUSE === "os") {
      if (!mouse) await startMouse();
      const ratio = (await cdp("Runtime.evaluate", { expression: "devicePixelRatio", returnByValue: true })).result.value;
      for (const a of actions[0].actions) {
        if (a.type === "pointerMove") { if (!pressed) await os("front"); await os(`move ${Math.round(a.x * ratio)} ${Math.round(a.y * ratio)}`); }
        else { pressed = a.type === "pointerDown"; await os(pressed ? "down" : "up"); }
      }
      return null;
    }
    for (const a of actions[0].actions) {
      if (a.type === "pointerDown") clicks++;
      if (a.type === "pointerMove") [x, y] = [a.x, a.y];
      const type = { pointerMove: "mouseMoved", pointerDown: "mousePressed", pointerUp: "mouseReleased" }[a.type];
      await cdp("Input.dispatchMouseEvent", { type, x, y, ...(a.type === "pointerMove" ? {} : { button: "left", clickCount: clicks }), buttons: a.type === "pointerDown" || (a.type === "pointerMove" && pressed) ? 1 : 0 });
      if (a.type !== "pointerMove") pressed = a.type === "pointerDown";
    }
    return null;
  },
  rect: async ({ width, height }) => cdp("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false }),
  screenshot: async () => (await cdp("Page.captureScreenshot", { format: "png" })).data,
  win: async () => { mouse?.kill(); mouse = null; try { execFileSync("taskkill", ["/F", "/PID", String(app.pid), "/T"]); } catch {} return null; },
};
http.createServer((req, res) => {
  let body = "";
  req.on("data", (p) => (body += p));
  req.on("end", async () => {
    try {
      res.end(JSON.stringify({ value: await calls[req.url.split("/").pop()](body ? JSON.parse(body) : {}) }));
    } catch (e) {
      res.statusCode = 500;
      res.end(JSON.stringify({ value: { error: e.message } }));
    }
  });
}).listen(4444, "127.0.0.1");
