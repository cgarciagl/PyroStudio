/**
 * True when `sql` is one plain query (SELECT, WITH, TABLE or VALUES).
 * Leading comments are skipped. Anything else, including several statements,
 * counts as a statement that may change data.
 */
export function isQueryStatement(sql: string): boolean {
  let rest = sql.trim();
  for (;;) {
    if (rest.startsWith("--") || rest.startsWith("#")) {
      const end = rest.indexOf("\n");
      rest = end === -1 ? "" : rest.slice(end + 1).trimStart();
    } else if (rest.startsWith("/*")) {
      const end = rest.indexOf("*/");
      rest = end === -1 ? "" : rest.slice(end + 2).trimStart();
    } else {
      break;
    }
  }
  const body = rest.replace(/[;\s]+$/, "");
  if (!body || body.includes(";")) return false;
  const lead = /^[A-Za-z]+/.exec(body)?.[0].toUpperCase();
  return lead === "SELECT" || lead === "WITH" || lead === "TABLE" || lead === "VALUES";
}
