// Moving into a component from outside it: the component says which of its
// controls takes focus, not whichever is nearest.
import type { Direction } from "./direction";
import { guideEntry } from "./guide";
import { shelfEntry } from "./shelf";

export interface Entry {
  from: Element;
  /** The nearest control that way, in the component or anywhere else. */
  found: HTMLElement;
  key: string;
  /** What can take focus that way. */
  among: HTMLElement[];
}
export type EntryHandler = (entry: Entry) => Extract<Direction, HTMLElement> | undefined;

const handlers: EntryHandler[] = [shelfEntry, guideEntry];

/** Where focus lands on its way to `found`: `found` itself, unless its component says another. */
export function enter(entry: Entry): HTMLElement {
  for (const handler of handlers) {
    const stop = handler(entry);
    if (stop) return stop;
  }
  return entry.found;
}
