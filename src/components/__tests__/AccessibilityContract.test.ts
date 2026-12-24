import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";

const readComponent = (relativePath: string) =>
  fs.readFileSync(path.resolve(__dirname, "..", relativePath), "utf8");

describe("contratos de accesibilidad de componentes críticos", () => {
  it("expone el diálogo con nombre y descripción accesibles", () => {
    const source = readComponent("ui/Modal.tsx");
    expect(source).toContain('role="dialog"');
    expect(source).toContain('aria-modal="true"');
    expect(source).toContain("aria-labelledby={titleId}");
    expect(source).toContain("aria-describedby=");
    expect(source).toContain("describedBy?: string");
  });

  it("contiene el foco y lo restaura solo si el origen sigue disponible", () => {
    const source = readComponent("ui/Modal.tsx");
    expect(source).toContain('e.key !== "Tab"');
    expect(source).toContain("e.currentTarget.contains(document.activeElement)");
    expect(source).toContain("previousFocusRef.current?.isConnected");
    expect(source).toContain('e.key === "Escape" && closeOnEscape');
  });

  it("asocia el mensaje de confirmación al diálogo y anuncia su actualización", () => {
    const source = readComponent("ConfirmModal.tsx");
    expect(source).toContain("describedBy={messageId}");
    expect(source).toContain('aria-live={variant === "danger" ? "assertive" : "polite"}');
    expect(source).toContain("aria-atomic=\"true\"");
  });

  it("publica estado de conexión y nombres accesibles para reconexión/latencia", () => {
    const source = readComponent("StatusFooter.tsx");
    expect(source).toContain('role="status"');
    expect(source).toContain('aria-live="polite"');
    expect(source).toContain("aria-busy={isReconnecting}");
    expect(source).toContain('t("statusBar.measuringLatency")');
  });


  it("hace accesible el diálogo de configuración y su navegación por teclado", () => {
    const source = readComponent("SettingsModal.tsx");
    expect(source).toContain('role="dialog"');
    expect(source).toContain('aria-modal="true"');
    expect(source).toContain("aria-labelledby={titleId}");
    expect(source).toContain("aria-describedby={descriptionId}");
    expect(source).toContain('aria-label={t("settings:navAriaLabel")}');
    expect(source).toContain('aria-current={activeTab === "appearance" ? "page" : undefined}');
    expect(source).toContain("previousFocusRef.current?.isConnected");
    expect(source).toContain('e.key !== "Tab"');
    expect(source).toContain('e.key === "Escape"');
  });

  it("mantiene contraste WCAG AA (>= 4.5:1) en texto principal y secundario en temas oscuro y claro", () => {
    const css = fs.readFileSync(path.resolve(__dirname, "../../App.css"), "utf8");

    const hexToLuminance = (hex: string): number => {
      const clean = hex.replace("#", "").trim();
      const r = parseInt(clean.slice(0, 2), 16) / 255;
      const g = parseInt(clean.slice(2, 4), 16) / 255;
      const b = parseInt(clean.slice(4, 6), 16) / 255;
      const linear = (c: number) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
      return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    };

    const contrastRatio = (fg: string, bg: string): number => {
      const l1 = hexToLuminance(fg);
      const l2 = hexToLuminance(bg);
      const lighter = Math.max(l1, l2);
      const darker = Math.min(l1, l2);
      return (lighter + 0.05) / (darker + 0.05);
    };

    const extractToken = (block: string, token: string): string => {
      const m = block.match(new RegExp(`${token}:\\s*(#[0-9a-fA-F]{6})`));
      expect(m, `Falta token ${token}`).not.toBeNull();
      return m![1];
    };

    const darkStart = css.indexOf(":root {");
    const lightStart = css.indexOf('[data-theme="light"],');
    expect(darkStart).toBeGreaterThan(-1);
    expect(lightStart).toBeGreaterThan(darkStart);

    const darkBlock = css.slice(darkStart, lightStart);
    const lightBlock = css.slice(lightStart, lightStart + 1500);

    for (const [label, block] of [
      ["dark", darkBlock],
      ["light", lightBlock],
    ] as const) {
      const surface = extractToken(block, "--pyro-surface");
      const canvas = extractToken(block, "--pyro-canvas");
      const fg = extractToken(block, "--pyro-fg");
      const fgMuted = extractToken(block, "--pyro-fg-muted");
      const fgSubtle = extractToken(block, "--pyro-fg-subtle");
      const accentText = extractToken(block, "--pyro-accent-text");
      const accentFg = extractToken(block, "--pyro-accent-fg");
      for (const token of ["--pyro-accent-solid", "--pyro-accent-solid-hover", "--pyro-danger-solid"]) {
        expect(contrastRatio(accentFg, extractToken(block, token)), `${label} accent-fg/${token}`).toBeGreaterThanOrEqual(4.5);
      }

      expect(contrastRatio(fg, surface), `${label} fg/surface`).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(fg, canvas), `${label} fg/canvas`).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(fgMuted, surface), `${label} fg-muted/surface`).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(fgSubtle, surface), `${label} fg-subtle/surface`).toBeGreaterThanOrEqual(3.0);
      expect(contrastRatio(accentText, surface), `${label} accent-text/surface`).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("expone foco visible de teclado y soporta escalado de interfaz", () => {
    const styles = readComponent("ui/styles.ts");
    expect(styles).toMatch(/focus(?:-visible)?:outline|focus(?:-visible)?:ring|focus:border/);

    const prefStore = fs.readFileSync(
      path.resolve(__dirname, "../../stores/preferenceStore.ts"),
      "utf8",
    );
    expect(prefStore).toContain("uiScale");
  });
});
