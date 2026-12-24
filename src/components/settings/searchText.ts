/**
 * Lower case without accents, one output character per input character, so a
 * position found in the folded text is valid in the original one.
 */
export function foldText(text: string): string {
  return Array.from(text)
    .map((c) => Array.from(c.normalize("NFD"))[0].toLowerCase()[0])
    .join("");
}

/** Every word of the query appears somewhere in the given texts. */
export function matchesQuery(query: string, ...texts: (string | undefined)[]): boolean {
  const haystack = foldText(texts.filter(Boolean).join(" "));
  return foldText(query.trim())
    .split(/\s+/)
    .every((word) => haystack.includes(word));
}
