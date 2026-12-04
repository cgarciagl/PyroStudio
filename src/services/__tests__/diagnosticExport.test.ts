import { describe, it, expect, vi, beforeEach } from "vitest";
import { exportHealthReportHtml, exportIndexAdvisorCsv, downloadFile } from "../diagnosticExport";
import type { HealthReport, IndexAdvisorReport } from "../../types/database";

describe("diagnosticExport", () => {
  let clickedElement: any = null;

  beforeEach(() => {
    clickedElement = null;

    globalThis.URL.createObjectURL = vi.fn().mockReturnValue("blob:mock-url");
    globalThis.URL.revokeObjectURL = vi.fn();

    // Mock document and createElement
    const mockAnchor = {
      href: "",
      download: "",
      click: vi.fn(function (this: any) {
        clickedElement = this;
      }),
    };

    (globalThis as any).document = {
      createElement: vi.fn().mockImplementation((tagName: string) => {
        if (tagName === "a") {
          return { ...mockAnchor };
        }
        return {};
      }),
      body: {
        appendChild: vi.fn(),
        removeChild: vi.fn(),
      },
    };
  });

  it("should generate and trigger download for health report HTML", () => {
    const mockReport: HealthReport = {
      database_name: "ecommerce_db",
      server_version: "10.11.6-MariaDB",
      uptime_seconds: 3600,
      overall_score: 85,
      issues: [
        {
          id: "buf_pool",
          severity: "Information",
          category: "Performance",
          title: "Tasa de Acierto del Buffer Pool Excelente",
          description: "La tasa de aciertos es 99.8%",
          metric_name: "Buffer Pool Hit Rate",
          metric_value: "99.8%",
        },
      ],
      summary: {
        critical_count: 0,
        warning_count: 0,
        info_count: 1,
      },
    };

    exportHealthReportHtml(mockReport);

    expect(globalThis.URL.createObjectURL).toHaveBeenCalled();
    expect(clickedElement).not.toBeNull();
    expect(clickedElement?.download).toContain("health_report_ecommerce_db_");
    expect(clickedElement?.download).toContain(".html");
  });

  it("should generate and trigger download for index advisor CSV", () => {
    const mockReport: IndexAdvisorReport = {
      database_name: "analytics_db",
      recommendations: [
        {
          table_name: "orders",
          recommendation: "Índice redundante detectado",
          reason: "El índice idx_customer es prefijo de idx_customer_date",
          estimated_benefit: "Ahorro de I/O en escrituras",
          potential_cost: "Ninguno",
          sql_proposal: "ALTER TABLE `orders` DROP INDEX `idx_customer`;",
          index_name: "idx_customer",
          columns: ["customer_id"],
          is_redundant: true,
          redundant_with: "idx_customer_date",
        },
      ],
      redundant_indexes_count: 1,
      missing_indexes_count: 0,
      analyzed_tables_count: 5,
    };

    exportIndexAdvisorCsv(mockReport);

    expect(globalThis.URL.createObjectURL).toHaveBeenCalled();
    expect(clickedElement).not.toBeNull();
    expect(clickedElement?.download).toContain("index_advisor_analytics_db_");
    expect(clickedElement?.download).toContain(".csv");
  });

  it("should invoke browser download flow in downloadFile", () => {
    downloadFile("test content", "test.txt", "text/plain");

    expect(globalThis.URL.createObjectURL).toHaveBeenCalled();
    expect(clickedElement?.download).toBe("test.txt");
  });
});

import { buildIndexAdvisorSqlScript } from "../diagnosticExport";

describe("buildIndexAdvisorSqlScript", () => {
  it("prefixes USE with the analyzed database and includes every proposal", () => {
    const script = buildIndexAdvisorSqlScript({
      database_name: "shop`db",
      analyzed_tables_count: 2,
      redundant_indexes_count: 1,
      missing_indexes_count: 1,
      recommendations: [
        { table_name: "orders", index_name: "idx_a", recommendation: "Eliminar", reason: "", estimated_benefit: "", potential_cost: "", sql_proposal: "ALTER TABLE `orders` DROP INDEX `idx_a`;", is_redundant: true },
        { table_name: "items", index_name: "idx_fk", recommendation: "Crear", reason: "", estimated_benefit: "", potential_cost: "", sql_proposal: "ALTER TABLE `items` ADD INDEX `idx_fk` (`order_id`)", is_redundant: false },
      ],
    } as never);
    expect(script).toContain("USE `shop``db`;");
    expect(script).toContain("ALTER TABLE `orders` DROP INDEX `idx_a`;");
    expect(script).toContain("ADD INDEX `idx_fk` (`order_id`);");
  });
});

import { buildHealthReportHtml, escapeHtml } from "../diagnosticExport";

describe("health report HTML escaping (#29)", () => {
  it("escapes markup in database, version and issue fields", () => {
    const evil = `<img src=x onerror="alert(1)">`;
    const report = {
      database_name: evil,
      server_version: evil,
      overall_score: 90,
      summary: { critical_count: 1, warning_count: 0, info_count: 0 },
      issues: [
        {
          title: evil,
          description: evil,
          severity: "Critical",
          metric_name: evil,
          metric_value: evil,
          threshold: evil,
          suggestion: evil,
        },
      ],
    } as unknown as HealthReport;
    const html = buildHealthReportHtml(report);
    expect(html).not.toContain("<img");
    expect(html).toContain("&lt;img src=x onerror=&quot;alert(1)&quot;&gt;");
    expect(escapeHtml(`a&b'`)).toBe("a&amp;b&#39;");
  });
});

import { buildIndexAdvisorCsv } from "../diagnosticExport";

describe("index advisor CSV (#68)", () => {
  it("escapes double quotes in the table name", () => {
    const csv = buildIndexAdvisorCsv({
      database_name: "db",
      recommendations: [
        {
          table_name: 'or"ders',
          recommendation: "r",
          reason: "x",
          estimated_benefit: "b",
          potential_cost: "c",
          sql_proposal: "s",
          index_name: "i",
          columns: [],
          is_redundant: false,
        },
      ],
      redundant_indexes_count: 0,
      missing_indexes_count: 0,
      analyzed_tables_count: 1,
    } as unknown as IndexAdvisorReport);
    expect(csv.split("\n")[1].startsWith('"or""ders",')).toBe(true);
  });
});
