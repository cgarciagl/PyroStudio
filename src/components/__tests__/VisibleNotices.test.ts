import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";

const readComponent = (relativePath: string) =>
  fs.readFileSync(path.resolve(__dirname, "..", relativePath), "utf8");

describe("visibilidad de avisos y errores en contenedores desplazables", () => {
  it("fija los resultados de prueba y guardado de ConnectionModal fuera del área desplazable", () => {
    const modal = readComponent("ConnectionModal.tsx");
    const tls = readComponent("connection/TlsSection.tsx");

    expect(tls).not.toContain("testResult");
    expect(tls).not.toContain("saveSuccessMsg");

    expect(modal).toContain("data-connection-feedback");
    expect(modal).toContain("form.testResult");
    expect(modal).toContain("form.saveSuccessMsg");
    expect(modal.indexOf("data-connection-feedback")).toBeGreaterThan(
      modal.indexOf("<TlsSection"),
    );
    expect(modal.indexOf("data-connection-feedback")).toBeLessThan(
      modal.indexOf("{/* Footer */}"),
    );
  });

  it("mantiene fijo el aviso de error de conexión en WelcomeView al desplazarse", () => {
    const welcome = readComponent("WelcomeView.tsx");
    expect(welcome).toContain("data-home-error");
    expect(welcome).toMatch(/data-home-error[\s\S]{0,160}sticky/);
    expect(welcome).toContain('role="alert"');
  });

  it("fija los resultados de prueba y guardado de AiSettingsModal encima del pie", () => {
    const ai = readComponent("AiSettingsModal.tsx");
    expect(ai).toContain("data-ai-feedback");
    expect(ai.indexOf("data-ai-feedback")).toBeLessThan(ai.indexOf("{/* Footer */}"));
  });

  it("mantiene visibles los errores de CreateTableModal y SqlExportModal fuera del scroll", () => {
    const createTable = readComponent("CreateTableModal.tsx");
    const sqlExport = readComponent("SqlExportModal.tsx");

    expect(createTable).toContain("Error message (pinned above footer)");
    expect(createTable.indexOf("Error message (pinned above footer)")).toBeLessThan(
      createTable.indexOf("{/* Modal Footer */}"),
    );

    expect(sqlExport).toContain("Error Message (pinned above scrollable body)");
    expect(sqlExport.indexOf("Error Message (pinned above scrollable body)")).toBeLessThan(
      sqlExport.indexOf("overflow-y-auto"),
    );
  });

  it("mantiene visibles los errores de TestDataModal, IndexManagerTab y BackupRestore", () => {
    const testData = readComponent("TestDataModal.tsx");
    expect(testData).toContain("data-testdata-error");
    expect(testData.indexOf("data-testdata-error")).toBeGreaterThan(
      testData.indexOf("overflow-y-auto"),
    );

    const indexMgr = readComponent("IndexManagerTab.tsx");
    expect(indexMgr).toContain("Error (pinned above footer)");
    expect(indexMgr.indexOf("Error (pinned above footer)")).toBeLessThan(
      indexMgr.indexOf("{/* Footer */}"),
    );

    for (const file of [
      "backupRestore/BackupResults.tsx",
      "backupRestore/RestoreResults.tsx",
      "backupRestore/VerifyTab.tsx",
      "backupRestore/ProfilesTab.tsx",
    ]) {
      const src = readComponent(file);
      expect(src).toContain('role="alert"');
      expect(src).toContain("sticky top-0");
    }
  });
});
