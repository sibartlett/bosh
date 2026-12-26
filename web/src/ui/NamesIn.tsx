// A sentence naming things people named themselves (labels, a rule's
// values), where a name can be 255 characters: each long name is cut, never
// the sentence, and one written right to left keeps its place in the line
// (DESIGN.md#long-names). The sentence is whole text, worded here or by the
// server; the names are looked for in it.
import { Fragment, type ReactNode } from "react";
import { lettersIn } from "../initial";
import { cx } from "./cx";

/** The characters a name in a sentence shows, the "…" among them. */
export const NAME_SHOWS = 40;

/** Hebrew, Arabic and the other scripts written right to left, and the unseen mark that says so. */
const RIGHT_TO_LEFT = /[\u200f\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc\u{10800}-\u{10fff}\u{1e800}-\u{1efff}]/u;

const FIRST_LETTER = /[\p{L}\u200e\u200f\u061c]/u;

/** The way a name is written, by its first letter, as `dir="auto"` says it: for where the styles must know too. */
export const directionOf = (name: string) => (RIGHT_TO_LEFT.test(FIRST_LETTER.exec(name)?.[0] ?? "") ? "rtl" : "ltr");

/** What leads to a name from the last dot of a line: " · ", or " · on ". */
const LEAD_IN = / · [^·]*$/;

/** `text` on one line: a guide's names can hold line breaks. */
const onOneLine = (text: string) => text.replace(/[ \t\r\n]+/g, " ");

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

/** `text` in turns, the names in it at the odd places. */
function apart(text: string, names: readonly string[]): string[] {
  // The longest first: one name can begin another. A short one only as a word
  // of its own: it can be part of another word. The server matches labels
  // without regard to case, and may say one as a work has it.
  const found = [...names]
    .sort((a, b) => b.length - a.length)
    .map((name) => {
      const written = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      return shortName(name) === name ? `(?<!${LETTER})${written}(?!${LETTER})` : written;
    })
    .join("|");
  return text.split(new RegExp(`(${found})`, "iu"));
}

/** `text` with each of `names` in it cut where it's long; a screen reader hears them whole. */
export function NamesIn({ text, names }: { text: string; names: readonly string[] }) {
  const marked = names.filter((name) => shortName(name) !== name || RIGHT_TO_LEFT.test(name));
  if (!marked.length) return <>{text}</>;
  return (
    <>
      {apart(text, marked).map((part, i) => {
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

/** The names in what plays, which says an episode's show and place too: "Slow Horses · S5 E4 · Missiles". */
export const namesInTitle = (title: string | null | undefined) => title?.split(" · ") ?? [];

/**
 * A line of times, numbers and `names`, for a place that cuts it where it's long. With a name written right to left in
 * it, the words keep their order and that name is cut at its own end; any other line is left as it is, `lead` and
 * `tail` (what's drawn before the text, and after it) and all. One that `wraps` is never cut: its names only keep their
 * places.
 */
export function NamesLine(props: {
  lead?: ReactNode;
  tail?: ReactNode;
  text: string;
  names: readonly (string | null | undefined)[];
  wraps?: boolean;
}) {
  const names = props.names.filter((name): name is string => !!name && RIGHT_TO_LEFT.test(name)).map(onOneLine);
  const parts = names.length ? apart(onOneLine(props.text), names) : [props.text];
  if (parts.length === 1 || props.wraps)
    return (
      <>
        {props.lead}
        {parts.map((part, i) => (i % 2 ? <bdi key={i}>{part}</bdi> : <Fragment key={i}>{part}</Fragment>))}
        {props.tail}
      </>
    );
  const line = (
    // One line high: a name with no room left for a word of it wraps out of sight with what leads to it, and what's
    // before that stays. Where all have a little room, the words after a name take theirs first.
    <span className="flex h-[1lh] flex-wrap items-baseline overflow-hidden whitespace-pre">
      {props.lead}
      {parts.map((part, i) => {
        if (i % 2 === 0) {
          const words = i + 1 < parts.length ? part.replace(LEAD_IN, "") : part;
          const after = i > 0 && "max-w-max grow-[9999] basis-[3em]";
          return (
            words && (
              <span key={i} className={cx("overflow-hidden text-ellipsis", after)}>
                {words}
              </span>
            )
          );
        }
        const leadIn = LEAD_IN.exec(parts[i - 1]!)?.[0] ?? "";
        return (
          <span
            key={i}
            className="flex max-w-max grow overflow-hidden"
            style={{ flexBasis: `calc(${leadIn.length}ch + 2.5em)` }}
          >
            {leadIn}
            <span dir="auto" className="overflow-hidden text-ellipsis">
              {part}
            </span>
          </span>
        );
      })}
    </span>
  );
  if (!props.tail) return line;
  return (
    <span className="flex whitespace-pre">
      {line}
      {props.tail}
    </span>
  );
}
