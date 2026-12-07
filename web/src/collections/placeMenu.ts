/** A rectangle on the screen, as getBoundingClientRect gives it. */
export interface Edges {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** Where a card's menu sits: under the ⋯, beside the card, or above its caption. */
export type Side = "below" | "right" | "left" | "above";

/** A menu's place: its side, its left edge, its top (or bottom, above) and the height it may take. */
export interface Placement {
  side: Side;
  left: number;
  top?: number;
  bottom?: number;
  max: number;
}

/** The room a menu keeps from the window's edges, the gap beside a card, and the drop below the ⋯. */
const MARGIN = 12;
const GAP = 8;
const DROP = 4;

/** The least height a menu scrolls within, though the ⋯ is near the window's edge. */
const LEAST = 160;

/**
 * Where a menu opened from a card sits (DESIGN.md#adding-to-a-playlist ›
 * From a card), given the ⋯, its card, the menu's size, the page's column
 * beside the sidebar and the window. Under the ⋯, its end at the ⋯'s end,
 * when the whole menu fits there; else beside the card (not a playlist's
 * row), on the right (the left first in a right-to-left page, or where the
 * other side has no room), its
 * top level with the caption line and slid up only as far as it must be to
 * fit, covering the neighboring cards but never its own; else above the
 * caption line. It scrolls within the room it has only when it fits
 * nowhere. `was` is the side it took before: beside the card, it's kept,
 * re-fitted up and down, so a second level doesn't jump sideways. Under or
 * over the ⋯, it's kept while the whole menu fits there, and otherwise
 * chosen again, so a taller second level moves beside the card rather
 * than hide its items; but once a level has settled (`hold`), it's kept
 * there too, scrolling if a note makes it taller, rather than move from
 * under the pointer.
 */
export function placeMenu({
  more,
  card,
  width,
  height,
  column,
  view,
  caption = more.top,
  row = false,
  was,
  hold = false,
  rtl = false,
}: {
  more: Edges;
  card: Edges;
  /** Where its caption line starts: the ⋯'s top on a card, the row's top on a playlist's row. */
  caption?: number;
  /** A playlist's row, spanning the list: its menu opens under or over it, never beside. */
  row?: boolean;
  width: number;
  height: number;
  column: { left: number; right: number };
  view: { width: number; height: number };
  was?: Side;
  hold?: boolean;
  rtl?: boolean;
}): Placement {
  const start = Math.max(column.left, 0) + MARGIN;
  const end = Math.min(column.right, view.width) - MARGIN;
  // The ⋯ hangs a little past its card's edge: a menu beside the card clears both.
  const inner = Math.min(card.left, more.left);
  const outer = Math.max(card.right, more.right);
  // Below the ⋯ and its card (a playlist's row reaches below its ⋯).
  const foot = Math.max(more.bottom, card.bottom);
  const tallest = view.height - 2 * MARGIN;
  // A side has room when the menu fits between the card and the column's
  // edge, the card itself inside the column (a shelf scrolled sideways can
  // take it behind the sidebar).
  const room: Record<Side, number> = {
    below: view.height - MARGIN - foot - DROP,
    above: caption - DROP - MARGIN,
    right: !row && outer + GAP >= start && end - outer - GAP >= width ? tallest : 0,
    left: !row && inner - GAP <= end && inner - GAP - start >= width ? tallest : 0,
  };
  const at = (side: Side, room: number): Placement => {
    // Kept inside the window with room to scroll, however near its edge the ⋯ is.
    const max = Math.max(room, Math.min(LEAST, tallest));
    const left =
      side === "right"
        ? outer + GAP
        : side === "left"
          ? inner - GAP - width
          : Math.max(start, Math.min(more.right - width, end - width));
    const inside = (y: number) => Math.max(MARGIN, Math.min(y, view.height - MARGIN - max));
    if (side === "below") return { side, left, top: inside(foot + DROP), max };
    if (side === "above") return { side, left, bottom: inside(view.height - caption + DROP), max };
    return { side, left, top: Math.max(MARGIN, Math.min(caption, view.height - MARGIN - Math.min(height, max))), max };
  };
  const beside = (side: Side) => side === "right" || side === "left";
  if (was && (beside(was) ? room[was] > 0 : hold || room[was] >= height)) return at(was, room[was]);
  const order: Side[] = rtl ? ["below", "left", "right", "above"] : ["below", "right", "left", "above"];
  const fits = order.find((side) => room[side] >= height);
  if (fits) return at(fits, room[fits]);
  // It fits nowhere whole: beside the card, as tall as the window lets it,
  // or else on whichever of below and above has more room.
  const next = order.find((side) => beside(side) && room[side] > 0);
  if (next) return at(next, room[next]);
  const side = room.below >= room.above ? "below" : "above";
  return at(side, room[side]);
}
