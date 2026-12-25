/**
 * `text` in small letters with Turkish's dotted and dotless i alike, for
 * finding and comparing names whatever their case and the language they are
 * in: "İSTANBUL", "Istanbul" and "ıstanbul" are all "istanbul". `toLowerCase`
 * alone makes "İ" an "i" with a dot above, which a typed "i" doesn't find,
 * and a keyboard without "ı" or "İ" types "i" or "I". The server folds names
 * the same way (`catalog::alike`).
 */
export function caseless(text: string): string {
  return text.replace(/[İı]/g, "i").toLowerCase();
}

/** Letters also written with plain ones, as search spells them (catalog.md#search). */
const PLAIN: Record<string, string> = { œ: "oe", æ: "ae", ß: "ss", ł: "l", ø: "o", đ: "d", ı: "i", ς: "σ", ſ: "s" };

/** A name's words as search compares them: "L’été d’Amélie" is lete, damelie. */
function words(text: string): string[] {
  return text
    .replace(/[\uff01-\uff5e]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0))
    .replace(/['\u2019\u02bc]/g, "")
    .normalize("NFD")
    .replace(/([A-Za-z])\p{M}+/gu, "$1")
    .normalize("NFC")
    .toLowerCase()
    .replace(/[œæßłøđıςſ]/g, (c) => PLAIN[c] ?? c)
    .split(/[^\p{L}\p{N}\p{M}]+/u)
    .filter(Boolean);
}

/**
 * Whether a search for `query` finds what is called `name`, as the server's
 * finds a title: with the query in it, or each word of the query starting a
 * word of it, whatever their case, accents and punctuation: "amelie" finds
 * "Amélie" (`catalog::found_by`).
 */
export function foundBy(name: string, query: string): boolean {
  if (caseless(name).includes(caseless(query))) return true;
  const asked = words(query);
  const named = words(name);
  return asked.length > 0 && asked.every((word) => named.some((other) => other.startsWith(word)));
}
