// A sentence naming things people named themselves (labels, a rule's
// values), where a name can be 255 characters: each long name is cut, never
// the sentence, and one written right to left keeps its place in the line
// (DESIGN.md#long-names). The sentence is whole text, worded here or by the
// server; the names are looked for in it.
import { Fragment } from "react";
import { lettersIn } from "../initial";

/** The characters a name in a sentence shows, the "…" among them. */
export const NAME_SHOWS = 40;

/** Hebrew, Arabic and the other scripts written right to left, and the unseen mark that says so. */
const RIGHT_TO_LEFT = /[\u200f\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc\u{10800}-\u{10fff}\u{1e800}-\u{1efff}]/u;

const FIRST_LETTER = /[\p{L}\u200e\u200f\u061c]/u;

/** The way a name is written, by its first letter, as `dir="auto"` says it: for where the styles must know too. */
export const directionOf = (name: string) => (RIGHT_TO_LEFT.test(FIRST_LETTER.exec(name)?.[0] ?? "") ? "rtl" : "ltr");

/** What a word is made of, in a pattern. */
const LETTER = "[\\p{L}\\p{M}\\p{N}]";

/** `name`, its end cut where it's long: "Family films for the holidays, seen and…". */
export function shortName(name: string): string {
  if (name.length <= NAME_SHOWS) return name;
  const all = lettersIn(name);
  if (all.length <= NAME_SHOWS) return name;
  return `${all
    .slice(0, NAME_SHOWS - 1)
    .join("")
    .trimEnd()}…`;
}

/** `text` with each of `names` in it cut where it's long; a screen reader hears them whole. */
export function NamesIn({ text, names }: { text: string; names: readonly string[] }) {
  const marked = names.filter((name) => shortName(name) !== name || RIGHT_TO_LEFT.test(name));
  if (!marked.length) return <>{text}</>;
  // The longest first: one name can begin another. A short one only as a word
  // of its own: it can be part of another word. The server matches labels
  // without regard to case, and may say one as a work has it.
  const found = [...marked]
    .sort((a, b) => b.length - a.length)
    .map((name) => {
      const written = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      return shortName(name) === name ? `(?<!${LETTER})${written}(?!${LETTER})` : written;
    })
    .join("|");
  return (
    <>
      {text.split(new RegExp(`(${found})`, "iu")).map((part, i) => {
        if (i % 2 === 0) return <Fragment key={i}>{part}</Fragment>;
        const short = shortName(part);
        if (short === part) return <bdi key={i}>{part}</bdi>;
        return (
          <bdi key={i}>
            <span aria-hidden="true">{short}</span>
            <span className="sr-only">{part}</span>
          </bdi>
        );
      })}
    </>
  );
}
