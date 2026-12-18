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
    expect(
      localizePlanNote(
        "SQL Server sugiere un índice en 'orders' (impacto estimado 84%): CREATE NONCLUSTERED INDEX [IX_orders_status] ON [dbo].[orders] ([status])"
      )
    ).toBe(
      "SQL Server suggests an index on 'orders' (estimated impact 84%): CREATE NONCLUSTERED INDEX [IX_orders_status] ON [dbo].[orders] ([status])"
    );
    // Same text as src-tauri/src/db/firebird/plan.rs.
    expect(
      localizePlanNote(
        "El plan de Firebird es estimado. Revisa el uso de índices y la estrategia de acceso; esta operación no ejecuta la consulta."
      )
    ).toBe("The Firebird plan is an estimate. Check index use and the access strategy; this does not run the query.");
    // Same texts as explain.rs (unfiltered_scan_note) and oracle/explain.rs.
    expect(
      localizePlanNote(
        "La consulta lee todas las filas de 'orders' porque no las filtra: un índice no evita esa lectura. Añade WHERE o LIMIT si no las necesitas todas."
      )
    ).toBe(
      "The query reads every row of 'orders' because it does not filter them: an index cannot avoid that read. Add WHERE or LIMIT if you do not need them all."
    );
    expect(localizePlanNote("TABLE ACCESS FULL en tabla 'ORDERS' (~10000 filas estimadas)")).toBe(
      "TABLE ACCESS FULL on table 'ORDERS' (~10000 estimated rows)"
    );
    expect(
      localizePlanNote(
        "Crear un índice en 'ORDERS' sobre las columnas usadas en WHERE o JOIN para evitar el recorrido completo."
      )
    ).toBe("Create an index on 'ORDERS' over the columns used in WHERE or JOIN to avoid the full scan.");
    expect(localizePlanNote("something else")).toBe("something else");
    await i18n.changeLanguage("es");
    expect(localizePlanNote("Ordenamiento explícito de ~5 filas")).toBe("Ordenamiento explícito de ~5 filas");
  });
});
