// The shell looks for an anchor on every page. Keep the registry separate
// so it can do that without loading the virtualizer.

/** A place in a list: an item, and how far below the window's top it starts. */
export interface ListAnchor {
  place: string;
  key: string;
  offset: number;
}

interface Handle {
  anchor: () => ListAnchor | null;
  scrollFor: (key: string, offset: number) => number | null;
}

/** The lists shown, by place. */
const handles = new Map<string, Handle>();

export function registerList(place: string, handle: Handle) {
  handles.set(place, handle);
  return () => {
    if (handles.get(place) === handle) handles.delete(place);
  };
}

/**
 * Where the page is in the lists shown: the item with focus if it's in
 * sight, else the first in sight, in the list that has one.
 */
export function listAnchor(): ListAnchor | null {
  for (const handle of handles.values()) {
    const anchor = handle.anchor();
    if (anchor) return anchor;
  }
  return null;
}

/**
 * Where the page scrolls to for an anchor's item to be where it was: in
 * its list, else another shown with it (the list sorted otherwise); null
 * while it isn't there.
 */
export function scrollForAnchor({ place, key, offset }: ListAnchor): number | null {
  const own = handles.get(place)?.scrollFor(key, offset);
  if (own != null) return own;
  for (const [other, handle] of handles) {
    const y = other === place ? null : handle.scrollFor(key, offset);
    if (y != null) return y;
  }
  return null;
}
