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
