import { describe, it, expect } from "vitest";
import fs from "node:fs";
import path from "node:path";

// Tauri adds a hash of every inline <style>/<script> in index.html to the CSP. A hash in
// style-src disables 'unsafe-inline', which blocks the styles CodeMirror injects at runtime
// (the query editor then renders without layout). Keep index.html free of inline blocks.
describe("index.html", () => {
  const html = fs
    .readFileSync(path.resolve(__dirname, "../../index.html"), "utf-8")
    .replace(/<!--[\s\S]*?-->/g, "");

  it("has no inline <style> blocks", () => {
    expect(html).not.toMatch(/<style[\s>]/i);
  });

  it("has no inline <script> blocks", () => {
    const scripts = html.match(/<script\b[^>]*>/gi) ?? [];
    for (const tag of scripts) expect(tag).toMatch(/\ssrc=/i);
  });
});
