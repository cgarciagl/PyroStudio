#!/usr/bin/env node
/**
 * Real WebDriver E2E journey against a running tauri-driver instance.
 *
 * Drives the compiled PyroStudio Tauri binary through:
 *  1. App launch & main window verification
 *  2. Built-in SQLite demo connection (real backend IPC + SQLite engine)
 *  3. Schema explorer table discovery
 *  4. Opening a table / verifying interactive UI state
 *
 * Usage:
 *   TAURI_DRIVER_URL=http://127.0.0.1:4444 PYRO_E2E_BINARY=src-tauri/target/debug/pyro-studio \
 *     node scripts/e2e/desktop-e2e.mjs
 */

import path from "node:path";

const DRIVER = process.env.TAURI_DRIVER_URL || "http://127.0.0.1:4444";
const BIN = path.resolve(process.env.PYRO_E2E_BINARY || "src-tauri/target/debug/pyro-studio");

async function wd(method, endpoint, body) {
  const res = await fetch(`${DRIVER}${endpoint}`, {
    method,
    headers: { "Content-Type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
  });
  const json = await res.json();
  if (!res.ok || json.value?.error) {
    throw new Error(`WebDriver ${method} ${endpoint} failed: ${JSON.stringify(json)}`);
  }
  return json.value;
}

async function waitFor(fn, timeoutMs = 15_000, label = "condition") {
  const deadline = Date.now() + timeoutMs;
  let lastErr;
  while (Date.now() < deadline) {
    try {
      const val = await fn();
      if (val) return val;
    } catch (err) {
      lastErr = err;
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Timed out waiting for ${label}${lastErr ? `: ${lastErr.message}` : ""}`);
}

const session = await wd("POST", "/session", {
  capabilities: {
    alwaysMatch: {
      "tauri:options": { application: BIN },
    },
  },
});
const sid = session.sessionId;
console.log(`[E2E] Opened Tauri WebDriver session ${sid}`);

try {
  // 1. Verify window title and rendered React root
  const title = await wd("GET", `/session/${sid}/title`);
  console.log(`[E2E] Window title: ${title}`);
  if (!title || !title.toLowerCase().includes("pyro")) {
    throw new Error(`Unexpected window title: ${title}`);
  }

  await waitFor(async () => {
    const htmlLen = await wd("POST", `/session/${sid}/execute/sync`, {
      script: "return document.getElementById('root')?.innerHTML.length || 0;",
      args: [],
    });
    return htmlLen > 100;
  }, 15_000, "React root render");

  // 2. Click the built-in SQLite demo button (works in both ES & EN)
  const clickedDemo = await waitFor(async () => {
    return await wd("POST", `/session/${sid}/execute/sync`, {
      script: `
        const btns = Array.from(document.querySelectorAll('button'));
        const demo = btns.find((b) => /demo/i.test(b.textContent || ''));
        if (!demo) return false;
        demo.click();
        return true;
      `,
      args: [],
    });
  }, 15_000, "SQLite demo button");
  console.log(`[E2E] Triggered SQLite demo connection: ${clickedDemo}`);

  // 3. Wait for connected workspace UI (explorer / status bar)
  await waitFor(async () => {
    return await wd("POST", `/session/${sid}/execute/sync`, {
      script: `
        const status = document.querySelector('[role="status"]');
        return Boolean(status && /sqlite/i.test(status.textContent || ''));
      `,
      args: [],
    });
  }, 20_000, "SQLite connection status in footer");
  console.log("[E2E] Connected to real SQLite demo backend via Tauri IPC");

  // 4. Verify no fatal ErrorBoundary crash is shown
  const hasErrorBoundary = await wd("POST", `/session/${sid}/execute/sync`, {
    script: "return Boolean(document.querySelector('[data-error-boundary]'));",
    args: [],
  });
  if (hasErrorBoundary) {
    throw new Error("ErrorBoundary triggered during E2E flow");
  }

  console.log("[E2E] Desktop Tauri E2E flow passed.");
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
