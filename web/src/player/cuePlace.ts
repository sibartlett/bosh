// Where a subtitle file puts a cue (specs/playback.md#subtitles, "Placed by
// the file"): its WebVTT settings, read here rather than left to the browser,
// which knows nothing of the picture's safe area, the controls or how large the
// person has subtitles. cueLift.ts keeps each clear of the others.

/** A cue's place as its file says it, in WebVTT's terms. */
export interface CuePlace {
  /**
   * How far down: `percent` of the picture, or lines, from its top or, below
   * 0, its foot. Null where the file says only where across: at the foot,
   * among the cues it places nowhere.
   */
  line: number | null;
  percent: boolean;
  /** Which of the cue's edges `line` is, where it's a percentage. */
  lineAlign: "start" | "center" | "end";
  /** How far across, in percent; null where `align` says. */
  position: number | null;
  positionAlign: Side | null;
  /** How wide its lines may be, in percent; null for as wide as they need. */
  size: number | null;
  align: Side | "start" | "end";
}
type Side = "left" | "center" | "right";

const NUMBER = String.raw`(\d+(?:\.\d+)?)`;
const LINE = new RegExp(`^(-?)${NUMBER}(%?)(?:,(start|center|end))?$`);
const POSITION = new RegExp(`^${NUMBER}%(?:,(line-left|center|line-right))?$`);
const SIZE = new RegExp(`^${NUMBER}%$`);
const percents = (value: string | undefined) => {
  const percent = Number(value);
  return value !== undefined && percent <= 100 ? percent : null;
};

/**
 * The place `settings` (what follows a cue's times) gives it; undefined
 * where that's the foot's middle, where cues go by themselves. A setting
 * that isn't one is passed over, as browsers do. Vertical text, and a cue
 * in a region (lines that roll up in a box of their own), aren't drawn as
 * such: they go at the foot, as a file without places has them.
 */
export function readPlace(settings: string): CuePlace | undefined {
  const place: CuePlace = {
    line: null,
    percent: false,
    lineAlign: "start",
    position: null,
    positionAlign: null,
    size: null,
    align: "center",
  };
  for (const setting of settings.split(/\s+/)) {
    const colon = setting.indexOf(":");
    const value = setting.slice(colon + 1);
    switch (setting.slice(0, Math.max(colon, 0))) {
      case "vertical":
      case "region":
        return undefined;
      case "line": {
        const [, minus, number, percent, align] = LINE.exec(value) ?? [];
        if (number === undefined || (percent && (minus || Number(number) > 100))) break;
        place.line = minus ? -Number(number) : Number(number);
        place.percent = !!percent;
        place.lineAlign = (align as CuePlace["lineAlign"] | undefined) ?? "start";
        break;
      }
      case "position": {
        const [, number, align] = POSITION.exec(value) ?? [];
        const position = percents(number);
        if (position === null) break;
        place.position = position;
        place.positionAlign = align ? (align.replace("line-", "") as Side) : null;
        break;
      }
      case "size":
        // Nothing is as wide as nothing: a player that said so meant no limit.
        place.size = percents(SIZE.exec(value)?.[1]) || place.size;
        break;
      case "align":
        // `middle`, as files made to an earlier draft say it.
        if (/^(start|center|middle|end|left|right)$/.test(value))
          place.align = value === "middle" ? "center" : (value as CuePlace["align"]);
    }
  }
  const { line, position, positionAlign, size, align } = place;
  const middle = align === "center" && (position ?? 50) === 50 && (positionAlign ?? "center") === "center";
  const byItself = line === null && middle && (size ?? 100) === 100;
  return byItself ? undefined : place;
}

/** What a cue says, without its tags (`<i>`). */
export const withoutTags = (text: string) => text.replace(/<[^<>]*>/g, "");

/** Text that starts right to left, whose `start` is at the right. */
const RIGHT_TO_LEFT = /^[^\p{L}]*[\p{Script=Arabic}\p{Script=Hebrew}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Nko}]/u;

/**
 * Where across a cue goes, in percent: its lines' `align`, and the `anchor`
 * that side of them is at (their middle, for the center).
 */
export interface Across {
  align: Side;
  anchor: number;
}

/** Where across a cue saying `text` goes. */
export function across(place: CuePlace, text: string): Across {
  const { size } = place;
  const backwards = RIGHT_TO_LEFT.test(withoutTags(text));
  const align =
    place.align === "start" || place.align === "end"
      ? (place.align === "start") === backwards
        ? "right"
        : "left"
      : place.align;
  const share = { left: 0, center: 0.5, right: 1 };
  const position = place.position ?? share[align] * 100;
  const from = place.positionAlign ?? align;
  // Its box, as wide as there's room for from there.
  const room = { left: 100 - position, center: Math.min(position, 100 - position) * 2, right: position }[from];
  const box = Math.min(size ?? 100, room);
  return { align, anchor: position + (share[align] - share[from]) * box };
}

/** Where a cue is: its edges, in px from its frame's top and left. */
export interface Box {
  top: number;
  bottom: number;
  left: number;
  right: number;
}

/** Whether two share any of the picture. */
export const meet = (a: Box, b: Box) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;

/** Room between cues, in px: any overlap, by a rounding too, and a browser may move one. */
export const APART_PX = 1;

/** Those of `taken` that a cue from `left` to `right` could be over, or under. */
export const inLineWith = (left: number, right: number, taken: Box[]) =>
  taken.filter((other) => other.left < right && other.right > left);

/** The top nearest to `top`, going down, for `height` px clear of those `taken`. */
function downFrom(top: number, height: number, taken: Box[]): number {
  for (const other of [...taken].sort((a, b) => a.top - b.top)) {
    if (top + height + APART_PX <= other.top) break;
    top = Math.max(top, other.bottom + APART_PX);
  }
  return top;
}

/** The same going up, for a foot at `bottom`: `downFrom`, upside down. */
export function upFrom(bottom: number, height: number, taken: Box[]): number {
  const upsideDown = taken.map((other) => ({ ...other, top: -other.bottom, bottom: -other.top }));
  return -downFrom(-bottom, height, upsideDown) - height;
}

const within = (at: number, size: number, from: number, to: number) => Math.max(from, Math.min(at, to - size));

/** The left of lines `width` px wide on `picture`, kept in `room`. */
export function leftOf({ align, anchor }: Across, width: number, picture: Box, room: Box): number {
  const at = picture.left + (anchor / 100) * (picture.right - picture.left);
  return within(at - { left: 0, center: width / 2, right: width }[align], width, room.left, room.right);
}

/**
 * The box of a cue `width` by `height` px that its file puts at `place`, on a
 * picture that is `picture`, its lines `line` px tall: in `room`, the part of the
 * picture that's safe and that no control covers, and clear of those `taken`,
 * moved toward the picture's middle for either.
 */
export function boxOf(
  place: CuePlace & { line: number },
  side: Across,
  { width, height, line }: { width: number; height: number; line: number },
  picture: Box,
  safe: Box,
  room: Box,
  taken: Box[],
): Box {
  const left = leftOf(side, width, picture, room);
  // Lines are counted in the safe area, so that those at the edge stay apart in it.
  const wanted = place.percent
    ? picture.top +
      (place.line / 100) * (picture.bottom - picture.top) -
      { start: 0, center: height / 2, end: height }[place.lineAlign]
    : (place.line < 0 ? safe.bottom : safe.top) + place.line * line;
  const top = within(wanted, height, room.top, room.bottom);
  const others = inLineWith(left, left + width, taken);
  const down = downFrom(top, height, others);
  const up = upFrom(top + height, height, others);
  const [fitsDown, fitsUp] = [down + height <= room.bottom, up >= room.top];
  const upper = top + height / 2 < (picture.top + picture.bottom) / 2;
  // With no room anywhere, over another rather than off the picture.
  const nearest = upper ? [fitsDown && down, fitsUp && up] : [fitsUp && up, fitsDown && down];
  const kept = nearest.find((at) => at !== false) ?? top;
  return { top: kept, bottom: kept + height, left, right: left + width };
}
