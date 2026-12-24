// The first letter that stands for a name where there's no room for it, or no
// picture: a library's in the collapsed sidebar, a profile's in its circle.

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

const segmenters = new Map<string, Intl.Segmenter>();

/**
 * A name's first letter as its reader sees it (a grapheme: a flag, a joined
 * emoji, a letter with its accent), in capitals; "" where the name is empty.
 */
export function initialOf(name: string, tag: string): string {
  const text = name.trim();
  let first: string | undefined;
  // Firefox has had Intl.Segmenter only since 125.
  if (typeof Intl.Segmenter === "function") {
    let segmenter = segmenters.get(tag);
    if (!segmenter) segmenters.set(tag, (segmenter = new Intl.Segmenter(tag, { granularity: "grapheme" })));
    first = segmenter.segment(text)[Symbol.iterator]().next().value?.segment;
  } else first = Array.from(text)[0];
  return (first ?? "").toLocaleUpperCase(tag);
}
