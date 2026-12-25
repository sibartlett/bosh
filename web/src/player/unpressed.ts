import { asksFirst } from "../collections/leaving";
import { lost } from "../focusNearby";
import { openPlayer, type Opened } from "./store";

/**
 * Plays `work`, which nobody here pressed anything for: Autoplay's next
 * title, or Play from another device. It opens over the window as `whole`
 * does; over a page with changes not saved, which there's nobody to ask
 * about, it plays in the small player, and the page stays as it is.
 */
export function playUnpressed(work: string, opened: Opened, whole: () => void) {
  if (!asksFirst()) return whole();
  const inside = document.activeElement?.closest(".player.mini");
  openPlayer(work, opened);
  // The small player it takes the place of had focus: this one has it.
  if (inside)
    requestAnimationFrame(() => {
      if (!inside.isConnected && lost())
        document.querySelector<HTMLElement>(".player.mini .p-mini-open")?.focus({ preventScroll: true });
    });
}
