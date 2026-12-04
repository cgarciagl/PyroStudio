/**
 * Stable identity for grid rows, used to key staged changes.
 *
 * Staged changes used to be keyed by the row's position in the visible list. That
 * position changes with client search, sorting and paging, so two different records
 * could share a key: a second edit replaced the first one, highlights landed on the
 * wrong row and, worse, edits of two records were merged into a single UPDATE that
 * used the first record's WHERE.
 *
 * Tables with a primary key use the key values (stable across reloads). Without one,
 * each row object gets a session-unique id that is inherited by the copies created
 * when a cell is edited locally.
 */
const ids = new WeakMap<object, string>();
/** Keys handed out before the PK was known; recomputed once PK columns arrive. */
const provisional = new WeakSet<object>();
let seq = 0;

/** Positions of the PK columns in `columns`, or null if the key cannot be resolved yet. */
function pkIndexes(columns: string[] | undefined, pkColumns: string[]): number[] | null {
  if (pkColumns.length === 0 || !columns) return null;
  const lower = columns.map((c) => c.toLowerCase());
  const idx = pkColumns.map((c) => lower.indexOf(c.toLowerCase()));
  return idx.includes(-1) ? null : idx;
}

export function rowKeyOf(
  row: unknown[],
  columns: string[] | undefined,
  pkColumns: string[],
): string {
  const known = ids.get(row);
  const idx = pkIndexes(columns, pkColumns);
  // A cached key is reused unless it was provisional and the PK can now be read.
  // When the PK columns are missing from the result the provisional key is kept, so
  // the identity stays stable instead of changing on every call.
  if (known && (!provisional.has(row) || !idx)) return known;
  let key: string;
  if (idx) {
    key = `pk:${JSON.stringify(idx.map((i) => row[i] ?? null))}`;
    provisional.delete(row);
  } else {
    key = `row:${++seq}`;
    provisional.add(row);
  }
  ids.set(row, key);
  return key;
}

/** The edited copy of a row keeps the identity of the original. */
export function inheritRowKey(from: unknown[] | undefined, to: unknown[]): void {
  if (!from) return;
  const key = ids.get(from);
  if (key) {
    ids.set(to, key);
    if (provisional.has(from)) provisional.add(to);
  }
}
