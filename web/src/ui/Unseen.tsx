import type { ReactNode } from "react";

/**
 * What a card's own words leave out of its name: what its picture's badges
 * say, or, `first`, what pressing it does. The words shown name the rest, so
 * it can be asked for by what's read on it (WCAG 2.5.3). The card is
 * positioned, or this could make the page longer.
 */
export function Unseen({ first = false, children }: { first?: boolean; children?: ReactNode }) {
  if (!children) return null;
  // The space is outside: words in an element of their own lose theirs.
  return (
    <>
      {!first && " "}
      <span className="sr-only">{children}</span>
      {first && " "}
    </>
  );
}
