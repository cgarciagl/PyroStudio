import i18n from "../i18n";

/**
 * The backend writes plan bottlenecks and suggestions in Spanish (the AI
 * context reads them too). This puts the known ones in the interface
 * language; anything else is shown as it came.
 */
type NoteKey =
  | "fullTableScan" | "fullScan" | "missingIndex" | "seqScan" | "fullIndexScan" | "filesort" | "temporary" | "explicitSort"
  | "indexForScan" | "indexForSeqScan" | "indexForFilesort" | "avoidTemporary" | "indexForOrderBy" | "optimized"
  | "firebirdEstimated" | "oracleFullScan" | "indexForOracleScan" | "unfilteredScan";

const PATTERNS: { re: RegExp; key: NoteKey; names: string[] }[] = [
  { re: /^Full Table Scan en tabla '(.*)' \(~(\d+) filas examinadas\)$/, key: "fullTableScan", names: ["table", "rows"] },
  { re: /^Full Scan en tabla '(.*)' \(lectura completa sin índice\)$/, key: "fullScan", names: ["table"] },
  { re: /^Seq Scan en tabla '(.*)' \(~(\d+) filas leídas\)$/, key: "seqScan", names: ["table", "rows"] },
  { re: /^TABLE ACCESS FULL en tabla '(.*)' \(~(\d+) filas estimadas\)$/, key: "oracleFullScan", names: ["table", "rows"] },
  { re: /^Full Index Scan en tabla '(.*)' \(escaneo de todo el árbol de índice\)$/, key: "fullIndexScan", names: ["table"] },
  { re: /^Operación 'Using filesort' en tabla '(.*)': ordenamiento en memoria\/disco$/, key: "filesort", names: ["table"] },
  { re: /^Operación 'Using temporary' en tabla '(.*)': creación de tabla temporal$/, key: "temporary", names: ["table"] },
  { re: /^Ordenamiento explícito de ~(\d+) filas$/, key: "explicitSort", names: ["rows"] },
  { re: /^Crear un índice en '(.*)' sobre las columnas usadas en WHERE o JOIN para evitar escaneo completo de tabla \(tipo 'ALL'\)\.$/, key: "indexForScan", names: ["table"] },
  { re: /^Crear un índice en '(.*)' sobre las columnas usadas en WHERE o JOIN para evitar el recorrido secuencial\.$/, key: "indexForSeqScan", names: ["table"] },
  { re: /^Crear un índice en '(.*)' sobre las columnas usadas en WHERE o JOIN para evitar el recorrido completo\.$/, key: "indexForOracleScan", names: ["table"] },
  { re: /^La consulta lee todas las filas de '(.*)' porque no las filtra: un índice no evita esa lectura\. Añade WHERE o LIMIT si no las necesitas todas\.$/, key: "unfilteredScan", names: ["table"] },
  { re: /^Agregar un índice compuesto en '(.*)' que incluya las columnas de ORDER BY para evitar 'Using filesort'\.$/, key: "indexForFilesort", names: ["table"] },
  { re: /^Optimizar cláusulas GROUP BY \/ DISTINCT en '(.*)' para evitar la creación de tablas temporales en disco\.$/, key: "avoidTemporary", names: ["table"] },
  { re: /^SQL Server sugiere un índice en '(.*)' \(impacto estimado (\d+)%\): (.*)$/, key: "missingIndex", names: ["table", "impact", "sql"] },
  { re: /^Un índice con las columnas de ORDER BY puede entregar las filas ya ordenadas\.$/, key: "indexForOrderBy", names: [] },
  { re: /^El plan de Firebird es estimado\. Revisa el uso de índices y la estrategia de acceso; esta operación no ejecuta la consulta\.$/, key: "firebirdEstimated", names: [] },
  { re: /^La consulta está optimizada y utiliza los índices disponibles eficazmente\.$/, key: "optimized", names: [] },
];

export function localizePlanNote(text: string): string {
  for (const { re, key, names } of PATTERNS) {
    const match = re.exec(text);
    if (!match) continue;
    const values = Object.fromEntries(names.map((name, i) => [name, match[i + 1]]));
    return i18n.t(`diagnostics:plan.notes.${key}`, { table: "", rows: "", ...values });
  }
  return text;
}
