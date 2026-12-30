// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import i18n from "../../../i18n";
import { DEFAULT_PREFERENCES, usePreferenceStore } from "../../../stores/preferenceStore";
import { useAiStore } from "../../../stores/aiStore";
import { useUIStore, type SettingsSection } from "../../../stores/uiStore";
import { SettingsModal } from "../../SettingsModal";
import { foldText, matchesQuery } from "../searchText";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("9.9.9") }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve([])) }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let host: HTMLDivElement;
const onClose = vi.fn();

const open = async (section: SettingsSection) => {
  useUIStore.setState({ settingsModalInitialTab: section, activeDialog: null });
  await act(async () => root.render(<SettingsModal isOpen onClose={onClose} />));
};
const type = async (el: HTMLInputElement, value: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
const click = async (el: Element | null | undefined) => {
  expect(el).toBeTruthy();
  await act(async () => (el as HTMLElement).click());
};
const byLabel = (label: string) => host.querySelector<HTMLElement>(`[aria-label="${label}"]`);
const buttonWith = (text: string) => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === text);
const goTo = (id: SettingsSection) => click(host.querySelector(`[data-section="${id}"]`));
const visibleText = () =>
  [...host.querySelectorAll<HTMLElement>("[data-setting-row]")].filter((r) => !r.closest("[hidden]")).map((r) => r.textContent).join("\n");

beforeEach(async () => {
  await i18n.changeLanguage("es");
  onClose.mockClear();
  useAiStore.getState().saveConfig({ enabled: true, provider: "gemini", model: "m1", custom_endpoint: undefined, privacy_mode: false, providers: undefined });
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("Settings: every setting stays reachable", () => {
  // If a redesign drops one of these, this list must change on purpose.
  const EXPECTED: Partial<Record<SettingsSection, string[]>> = {
    appearance: ["Tema", "Idioma", "Tamaño de la interfaz"],
    editor: ["Tamaño de letra del editor", "Números de línea", "Autocompletado", "Snippets", "Tiempo límite de una sentencia",
      "Palabras clave", "Funciones", "Sangría", "Listas de columnas", "AND / OR", "Líneas entre sentencias", "Operadores", "Recibir consultas del navegador"],
    grid: ["Tamaño de letra de la rejilla", "Altura de las filas", "Filas por página", "Cargar más filas al desplazarte", "Dividir los CSV grandes"],
    safety: ["Modo seguro", "Confirmar en producción", "Tablas sin clave primaria", "Avisar si una transacción sigue abierta"],
    tunnel: ["pyro_tunnel.php", "pyro_tunnel_sqlite.php", "pyro_tunnel_pgsql.php", "pyro_tunnel_oci.php", "pyro_tunnel_fb.php", "pyro_tunnel_mssql.php"],
    about: ["Versión 9.9.9", "Buscar actualizaciones al iniciar", "Consejos", "Introducción", "Acerca de Pyro Studio", "Detalle del registro"],
    ai: ["Usar funciones de IA", "Modo privado", "Proveedor", "Clave de API", "Modelo"],
    shortcuts: ["Paleta de comandos global", "Ejecutar consulta", "Cerrar pestaña activa"],
  };

  it("shows them all in their section", async () => {
    await open("appearance");
    for (const [section, titles] of Object.entries(EXPECTED)) {
      await goTo(section as SettingsSection);
      const text = visibleText();
      for (const title of titles) expect(text, `${section}: ${title}`).toContain(title);
    }
    await goTo("workspace");
    const workspace = host.querySelector("[data-workspace-settings]")!.textContent;
    for (const text of ["Abrir workspace…", "Importar .pyrows…", "Elegir carpeta y crear", "Variables de entorno", "Se comparte en la carpeta"]) {
      expect(workspace).toContain(text);
    }
  });

  it("keeps the eight AI providers and the advanced options", async () => {
    await open("ai");
    const options = [...host.querySelectorAll<HTMLOptionElement>("[data-ai-provider] option")].map((o) => o.value);
    expect(options.sort()).toEqual(["anthropic", "custom", "gemini", "mock", "none", "ollama", "openai", "openrouter"]);
    await click(buttonWith("Opciones avanzadas"));
    expect(visibleText()).toContain("Temperatura");
    expect(visibleText()).toContain("Longitud máxima");
    expect(buttonWith("Probar conexión")).toBeTruthy();
  });
});

describe("Settings: search and reset", () => {
  it("matches without accents or word order and keeps positions", () => {
    expect(foldText("Tamaño İ")).toHaveLength(8);
    expect(matchesQuery("LIMITE tiempo", "Tiempo límite")).toBe(true);
    expect(matchesQuery("otra cosa", "Tiempo límite")).toBe(false);
  });

  it("finds a setting of another section and changes it from the results", async () => {
    usePreferenceStore.getState().setSafeMode(false);
    await open("appearance");
    await type(host.querySelector("[data-settings-search]")!, "truncate");
    await click(byLabel("Modo seguro"));
    expect(usePreferenceStore.getState().safeModeEnabled).toBe(true);
  });

  it("resets only the current section, after confirming", async () => {
    usePreferenceStore.getState().setDefaultPageSize(500);
    usePreferenceStore.getState().setEditorLineNumbers(false);
    await open("grid");
    await click(buttonWith("Restablecer esta sección"));
    const dialog = useUIStore.getState().activeDialog!;
    expect(dialog.details).toBe("Filas por página: 500 → 100");
    expect(usePreferenceStore.getState().defaultPageSize).toBe(500);
    await act(async () => dialog.onConfirm?.());
    expect(usePreferenceStore.getState().defaultPageSize).toBe(DEFAULT_PREFERENCES.defaultPageSize);
    expect(usePreferenceStore.getState().editorLineNumbers).toBe(false);
  });
});

describe("Settings: AI drafts are not lost", () => {
  it("opens without changes, and closing does not ask", async () => {
    await open("ai");
    await click(byLabel("Cerrar configuración"));
    expect(useUIStore.getState().activeDialog).toBeNull();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("keeps the draft between sections and asks before closing", async () => {
    await open("ai");
    await type(byLabel("Modelo") as HTMLInputElement, "m2");
    await goTo("grid");
    await goTo("ai");
    expect((byLabel("Modelo") as HTMLInputElement).value).toBe("m2");

    await click(byLabel("Cerrar configuración"));
    expect(onClose).not.toHaveBeenCalled();
    const dialog = useUIStore.getState().activeDialog!;
    expect(dialog.message).toContain("Inteligencia artificial");
    await act(async () => dialog.onConfirm?.());
    expect(useAiStore.getState().config.model).toBe("m2");
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("discards on request, and returning to the saved values is not a change", async () => {
    await open("ai");
    const model = byLabel("Modelo") as HTMLInputElement;
    await type(model, "m2");
    expect(buttonWith("Descartar")).toBeTruthy();
    await click(buttonWith("Descartar"));
    expect(model.value).toBe("m1");
    expect(buttonWith("Descartar")).toBeFalsy();
  });
});
