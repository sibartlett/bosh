// A program's picture (DESIGN.md#live-tv): the work's, where the guide
// matched the program to a work in the library (a film's backdrop, an
// episode's still), as wide as it's shown. A program matched to none, or a
// work with no such picture, shows what's drawn in its place: nothing in a
// guide cell, the channel's plate on a card and in the program's detail.
// Unmatched programs' own pictures wait on the guide's (#276).
import { useState, type ReactNode } from "react";

/** The work's pictures to try, best first: a film's backdrop, an episode's still. */
function kindsOf(movie: boolean): string[] {
  return movie ? ["backdrop", "thumb"] : ["thumb", "backdrop"];
}

export function ProgramPicture(props: {
  /** The work the program is, where the guide matched one. */
  work: string | null | undefined;
  movie: boolean;
  /** The most pixels wide it's drawn, so the server sends no more. */
  width: number;
  className?: string;
  /** Drawn when there's no picture. */
  fallback?: ReactNode;
  /** Marks the picture `is-in` once it has come, for the class to fade it in. */
  fades?: boolean;
  /** Drawn beside the picture while it shows (a card's logo badge). */
  beside?: ReactNode;
}) {
  const kinds = kindsOf(props.movie);
  // Which tries failed, for this work: another work starts again.
  const [failed, setFailed] = useState<{ work: string | null | undefined; tries: number }>({ work: null, tries: 0 });
  const tries = failed.work === props.work ? failed.tries : 0;
  const kind = props.work ? kinds[tries] : undefined;
  if (!props.work || !kind) return <>{props.fallback ?? null}</>;
  const pixels = Math.ceil(props.width * (globalThis.devicePixelRatio || 1));
  return (
    <>
      <img
        key={`${props.work}:${kind}`}
        src={`/api/v1/works/${props.work}/artwork/${kind}?width=${pixels}`}
        alt=""
        loading="lazy"
        decoding="async"
        className={props.className}
        onLoad={props.fades ? (event) => event.currentTarget.classList.add("is-in") : undefined}
        onError={() => setFailed({ work: props.work, tries: tries + 1 })}
      />
      {props.beside}
    </>
  );
}
