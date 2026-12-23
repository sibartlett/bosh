// Moving into a component from outside it: the component says which of its
// controls takes focus, not whichever is nearest.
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
export type EntryHandler = (entry: Entry) => HTMLElement | undefined;

/** Where focus lands on its way to `found`, when its component says another control. */
export const enter: EntryHandler = (entry) => shelfEntry(entry) ?? guideEntry(entry);
