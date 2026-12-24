// The first letter that stands for a name where there's no room for it, or no
// picture: a library's in the collapsed sidebar, a profile's in its circle.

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
