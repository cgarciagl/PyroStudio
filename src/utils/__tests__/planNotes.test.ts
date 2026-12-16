import { describe, expect, it } from "vitest";
import i18n from "../../i18n";
import { localizePlanNote } from "../planNotes";

describe("localizePlanNote", () => {
  it("translates the backend's plan notes and keeps unknown text", async () => {
    await i18n.changeLanguage("en");
    expect(localizePlanNote("Seq Scan en tabla 'customers' (~2000 filas leídas)")).toBe(
      "Seq Scan on 'customers' (~2000 rows read)"
    );
    expect(localizePlanNote("La consulta está optimizada y utiliza los índices disponibles eficazmente.")).toBe(
      "The query is optimized and uses the available indexes well."
    );
    expect(localizePlanNote("Full Scan en tabla 'SALES' (lectura completa sin índice)")).toBe(
      "Full scan on 'SALES' (read entirely, no index)"
    );
    expect(localizePlanNote("something else")).toBe("something else");
    await i18n.changeLanguage("es");
    expect(localizePlanNote("Ordenamiento explícito de ~5 filas")).toBe("Ordenamiento explícito de ~5 filas");
  });
});
