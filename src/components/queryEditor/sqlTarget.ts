/**
 * Table (and optional database) a statement reads from or writes to, used to make
 * query results editable. Comments are ignored; only the first FROM/UPDATE/INTO counts.
 */
export function extractTargetTableAndDb(sqlText: string): { db: string | null; table: string | null } {
  if (!sqlText) return { db: null, table: null };
  const clean = sqlText
    .replace(/\/\*[\s\S]*?\*\//g, " ")
    .replace(/--.*$/gm, " ")
    .replace(/#.*$/gm, " ");

  const match = clean.match(
    /\b(FROM|UPDATE|INTO)\s+[`"]?([a-zA-Z0-9_$]+)[`"]?(?:\s*\.\s*[`"]?([a-zA-Z0-9_$]+)[`"]?)?/i,
  );
  if (!match) return { db: null, table: null };
  // `FROM range(10)`: the rows come from a function, not from a table.
  const calls = /^\s*\(/.test(clean.slice(match.index! + match[0].length));
  if (calls && match[1].toUpperCase() === "FROM") return { db: null, table: null };
  if (match[3]) return { db: match[2], table: match[3] };
  return { db: null, table: match[2] };
}
