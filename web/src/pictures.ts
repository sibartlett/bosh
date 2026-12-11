// The sizes a picture is asked for at (api.md#media-addresses): the
// server makes a picture no wider than `width` asks, rounded up to one of a
// few widths (crates/metadata/src/resize.rs), so the browser is offered
// those and picks one for the card's size and the screen's density.

/**
 * A card's widths: a poster's or still's copies the server makes as it's
 * fetched (`CARD_WIDTHS`), so they're served from its cache at first paint.
 */
export const cardWidths: readonly number[] = [240, 480];

/** A wide picture's widths (a backdrop across the page), among the server's. */
export const wideWidths: readonly number[] = [720, 1080, 1280, 1920];

/** A resume card's widths (a film's backdrop, an episode's still): wider than a poster's card. */
export const resumeWidths: readonly number[] = [240, 480, 720, 1080];

/**
 * A card's laid-out width: the browser's own for a lazy picture (`auto`),
 * else a grid's or row's column, half a phone's width.
 */
export const cardSizes = "auto, (max-width: 680px) 50vw, 210px";

/**
 * `address` offered at each of `widths` smaller than the picture (`width`
 * wide), and as it is; none when its width isn't known or none is smaller.
 */
export function srcSet(
  address: string,
  width: number | null | undefined,
  widths: readonly number[] = cardWidths,
): string | undefined {
  if (!width) return undefined;
  const smaller = widths.filter((w) => w < width);
  if (smaller.length === 0) return undefined;
  const join = address.includes("?") ? "&" : "?";
  return [...smaller.map((w) => `${address}${join}width=${w} ${w}w`), `${address} ${width}w`].join(", ");
}

/** A picture's `srcSet` and `sizes` attributes, or none. */
export function sized(
  picture: { address: string; width?: number | null },
  sizes: string = cardSizes,
  widths: readonly number[] = cardWidths,
): { srcSet?: string; sizes?: string } {
  const set = srcSet(picture.address, picture.width, widths);
  return set ? { srcSet: set, sizes } : {};
}

/**
 * Fetches `address` as a picture `width` wide offered at `widths` and laid
 * out as `sizes` would be, so it's in the browser's cache when a `Picture`
 * with the same ones is shown. Quietly, behind what's on screen. Undo it
 * with `cancelPreload` if it's no longer wanted.
 */
export function preload(
  address: string,
  width: number | null | undefined,
  widths: readonly number[],
  sizes: string,
): HTMLImageElement {
  const image = new Image();
  image.decoding = "async";
  image.fetchPriority = "low";
  const set = srcSet(address, width, widths);
  if (set) {
    image.sizes = sizes;
    image.srcset = set;
  }
  image.src = address;
  return image;
}

/** Stops a `preload` still under way; one already fetched stays cached. */
export function cancelPreload(image: HTMLImageElement) {
  if (image.complete) return;
  // `src` first: without `srcset`, it alone would be fetched.
  image.removeAttribute("src");
  image.removeAttribute("srcset");
}
