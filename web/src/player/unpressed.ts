import { asksFirst, leaveThen } from "../collections/leaving";
import { lost } from "../focusNearby";
import { dialogUnsaved } from "../ui/backOut";
import { openPlayer, type Opened } from "./store";

/**
 * Does the system's Next, `go`, once a page with changes not saved has asked.
 * A dialog with changes stays instead, and nothing asks over it: what's next
 * plays under it (`playUnpressed`).
 */
export const skipThen = (go: () => void) => (dialogUnsaved() ? go() : leaveThen(go));

/**
 * Plays `work`, which nobody here pressed anything for: Autoplay's next
 * title, or Play from another device. It opens over the window as `whole`
 * does; over a page, or a dialog, with changes not saved, which there's
 * nobody to ask about, it plays in the small player, and the page stays as
 * it is.
 */
export function playUnpressed(work: string, opened: Opened, whole: () => void) {
  if (!dialogUnsaved() && !asksFirst()) return whole();
  const inside = document.activeElement?.closest(".player.mini");
  openPlayer(work, opened);
  if (inside) giveFocus(inside);
}

/** How many frames the next small player may take to be drawn: a film's code loads as the first one plays. */
const FRAMES = 300;

/** The small player `was`, which had focus, gives it to the one taking its place, once that's drawn. */
function giveFocus(was: Element, frames = FRAMES) {
  requestAnimationFrame(() => {
    const next = was.isConnected ? null : document.querySelector<HTMLElement>(".player.mini .p-mini-open");
    if (!was.isConnected && !lost()) return;
    if (next) next.focus({ preventScroll: true });
    else if (frames > 0) giveFocus(was, frames - 1);
  });
}
