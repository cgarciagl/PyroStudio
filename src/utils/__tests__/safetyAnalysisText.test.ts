import { describe, expect, it } from "vitest";
import i18n from "../../i18n";
import { localizeSafetyAnalysis } from "../safetyAnalysisText";
import type { SqlSafetyAnalysis } from "../../types/database";

const deleteNoWhere: SqlSafetyAnalysis = {
  is_destructive: true,
  danger_level: "Critical",
  operation: "DELETE (Sin WHERE)",
  message: "¡ALERTA CRÍTICA! 'DELETE' sin cláusula WHERE eliminará TODOS los registros de la tabla.",
  requires_explicit_confirmation: true,
  is_uncertain: false,
  affected_scope: "Tabla Completa",
  message_key: "deleteWithoutWhere",
  scope_key: "wholeTable",
  operation_key: "deleteWithoutWhere",
  i18n_params: {},
};

describe("localizeSafetyAnalysis", () => {
  it("traduce mensaje, alcance y operación al inglés", () => {
    const t = i18n.getFixedT("en", "modals");
    const out = localizeSafetyAnalysis(t, deleteNoWhere);
    expect(out.message).toMatch(/^CRITICAL ALERT!/);
    expect(out.scope).toBe("Whole table");
    expect(out.operation).toBe("DELETE (no WHERE)");
  });

  it("mantiene el español con la interfaz en español", () => {
    const t = i18n.getFixedT("es", "modals");
    const out = localizeSafetyAnalysis(t, deleteNoWhere);
    expect(out.message).toBe(deleteNoWhere.message);
    expect(out.scope).toBe("Tabla Completa");
    expect(out.operation).toBe("DELETE (Sin WHERE)");
  });

  it("interpola parámetros y traduce el motivo de sintaxis no cerrada", () => {
    const t = i18n.getFixedT("en", "modals");
    const out = localizeSafetyAnalysis(t, {
      ...deleteNoWhere,
      danger_level: "Medium",
      operation: "MALFORMED_SQL",
      message: "Sintaxis SQL malformada…",
      affected_scope: "No evaluado / Error sintáctico",
      message_key: "malformedSql",
      scope_key: "notEvaluatedSyntax",
      operation_key: null,
      i18n_params: { reasonKey: "stringLiteral" },
    });
    expect(out.message).toBe(
      "Malformed or incomplete SQL syntax (unclosed string literal). Safe Mode's conservative policy applies.",
    );
    expect(out.operation).toBe("MALFORMED_SQL");
  });

  it("usa los textos del backend cuando no hay claves", () => {
    const t = i18n.getFixedT("en", "modals");
    const out = localizeSafetyAnalysis(t, {
      ...deleteNoWhere,
      message: "texto",
      operation: "OP",
      affected_scope: undefined,
      message_key: undefined,
      scope_key: undefined,
      operation_key: undefined,
      i18n_params: undefined,
    });
    expect(out).toEqual({ operation: "OP", message: "texto", scope: undefined });
  });
});
