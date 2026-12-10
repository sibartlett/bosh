// The window's title (specs/web.md#shape): the page's own
// name, then Bosh, as "Zoolander · Bosh"; "Bosh" alone where a page has
// none. One way of setting it for every page: React's `<title>` would take
// over the page's own and leave it gone, or changed, once its page closed.
import { useEffect, useState } from "react";

const BRAND = "Bosh";

type Shown = { order: number; title: string | null };

/** The pages shown that title the window. */
const shown = new Set<Shown>();
/** Counts up as pages first draw: a page drawn inside another, or after it, titles the window over it. */
let drawn = 0;

/** A page's name, its parts joined (the empty left out): "Slow Horses · S5 E4 · Missiles". */
type Name = string | null | undefined | readonly (string | null | undefined)[];

/** The window's title for a page named `name`: "Zoolander · Bosh", or "Bosh" with none. */
export function windowTitle(name?: Name): string {
  const parts = (typeof name === "string" || name == null ? [name] : name).map((part) => part?.trim()).filter(Boolean);
  return [...parts, BRAND].join(" · ");
}

function apply() {
  let top: Shown | undefined;
  for (const page of shown) if (page.title !== null && (!top || page.order > top.order)) top = page;
  const title = top?.title ?? BRAND;
  if (document.title !== title) document.title = title;
}

/**
 * Titles the window `title`, word for word, while the page is shown, and
 * gives the title back on leaving: to the page beneath (the shell's page,
 * once the player over it closes) or "Bosh". What a page draws inside it
 * (a "Nothing here", say) titles the window over it. `null` leaves the
 * title to the pages (the player, small in a corner).
 */
export function useWindowTitle(title: string | null) {
  const [page] = useState<Shown>(() => ({ order: ++drawn, title }));
  useEffect(() => {
    shown.add(page);
    apply();
    return () => {
      shown.delete(page);
      apply();
    };
  }, [page]);
  useEffect(() => {
    page.title = title;
    apply();
  }, [page, title]);
}

/**
 * Titles the window after the page, with its heading's words: "Zoolander
 * · Bosh", or its parts joined. `undefined` while the name loads ("Bosh"), so a page never
 * keeps the last one's. Not `active`: the title is left to the pages.
 */
export function usePageTitle(name: Name, active = true) {
  useWindowTitle(active ? windowTitle(name) : null);
}

/** `useWindowTitle` where a page draws its title among its parts: a door page that may send the person elsewhere first. */
export function WindowTitle({ title }: { title: string }) {
  useWindowTitle(title);
  return null;
}
