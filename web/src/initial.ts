// The first letter that stands for a name where there's no room for it, or no
// picture: a profile's in its circle, a library's in the collapsed sidebar,
// where as many letters follow it as tell the libraries apart.

// Drawn as a picture by itself (Emoji_Presentation), or because U+FE0F asks for that. A digit or a symbol is neither,
// and nor is one U+FE0E keeps as text. Made here, as a browser without these properties refuses to read a file that
// holds the expression itself.
let picture: RegExp | undefined;
try {
  picture = new RegExp("\\p{Emoji}\\uFE0F|\\p{Emoji_Presentation}(?!\\uFE0E)", "u");
} catch {
  // Every initial is then drawn as a letter.
}

/** Whether an initial is a flag or an emoji, which is drawn upright where letters are italic. */
export const isEmoji = (initial: string) => picture?.test(initial) ?? false;

const segmenters = new Map<string | undefined, Intl.Segmenter>();

/** `text`'s letters as its reader sees them (graphemes: a flag, a joined emoji, a letter with its accent). */
export function lettersIn(text: string, tag?: string): string[] {
  // Firefox has had Intl.Segmenter only since 125.
  if (typeof Intl.Segmenter !== "function") return [...text];
  let segmenter = segmenters.get(tag);
  if (!segmenter) segmenters.set(tag, (segmenter = new Intl.Segmenter(tag, { granularity: "grapheme" })));
  return Array.from(segmenter.segment(text), (found) => found.segment);
}

/** A name's first letter, in capitals; "" where the name is empty. */
export function initialOf(name: string, tag: string): string {
  const [first = ""] = lettersIn(name.trim(), tag);
  return first.toLocaleUpperCase(tag);
}

/** Whether a letter counts when names are told apart: not a space, a dash or an ampersand between their words. */
const counts = (letter: string) => /[\p{L}\p{N}]/u.test(letter) || isEmoji(letter);

/**
 * Initials that tell `names` apart, in their order. Each is the first letter,
 * then the letter at the last place where another name goes on differently, in
 * capitals where it starts a word: "M" and "M4" for Movies and Movies 4K,
 * "Mo" and "Mu" for Movies and Musicals. Where two would still be alike, they
 * have the letter at each such place. Names that read the same but for their
 * capitals and spaces are numbered from the second.
 */
export function initialsOf(names: readonly string[], tag: string): string[] {
  const fold = (letters: string) => letters.toLocaleLowerCase(tag);
  const spelled = names.map((name) => {
    let starts = true;
    const letters: string[] = [];
    const all = lettersIn(name.normalize("NFC").trim(), tag);
    for (const letter of all) {
      // A symbol only as the name's first: a heart before "Films".
      if (counts(letter) || (letters.length === 0 && /\p{S}/u.test(letter)))
        letters.push(starts ? letter.toLocaleUpperCase(tag) : fold(letter));
      starts = !counts(letter) && !/['\u2019]/.test(letter);
    }
    // A name of nothing but marks has its first.
    if (letters.length === 0) letters.push(...all.slice(0, 1));
    return letters;
  });
  const parted = spelled.map((letters) => {
    let alike = spelled;
    return letters.filter((letter, at) => {
      const were = alike;
      alike = were.filter((other) => fold(other[at] ?? "") === fold(letter));
      return at === 0 || alike.length < were.length;
    });
  });
  const short = parted.map((letters) => (letters.length > 2 ? letters[0]! + letters.at(-1)! : letters.join("")));
  const folded = short.map(fold);
  const told = parted.map((letters, at) =>
    folded.indexOf(folded[at]!) === folded.lastIndexOf(folded[at]!) ? short[at]! : letters.join(""),
  );
  const first = told.map(fold);
  const used = new Set(first);
  return told.map((initials, at) => {
    if (first.indexOf(first[at]!) === at) return initials;
    let number = 2;
    while (used.has(`${first[at]}${number}`)) number++;
    used.add(`${first[at]}${number}`);
    return `${initials}${number}`;
  });
}
