// Subtitles clear of the controls (DESIGN.md#the-players-controls): the
// browser draws text tracks itself, at the picture's foot, where the seek
// bar and buttons sit while they show. While they show, cues the file
// leaves to the browser to place are raised above them; once the controls
// hide, they go back down. Cues their file places (cuePlace.ts) go where it
// says, as near as the picture's safe area, the controls and the cues they
// show with let them.
//
// The lift is in px, measured from the controls, so it holds whatever a
// cue's length and the subtitles' size. Chrome and Safari have a text-track
// box to move up whole (player.css, `--p-cue-lift`), so cues that show at
// once stay as the browser stacked them. Firefox has none: each cue is
// placed by its own height there, above those it shows with. Left to
// Firefox, a cue placed over another is moved down, under the controls. So it
// is in every browser for a track whose file places any: the box can't move
// some of its cues and not others.

import { AT_ONCE, type Cue } from "../subtitles";
import { drawnScale } from "../ui/focusable";
import {
  across,
  APART_PX,
  boxOf,
  inLineWith,
  leftOf,
  meet,
  upFrom,
  type Across,
  type Box,
  type CuePlace,
} from "./cuePlace";

/** The cue settings this moves: VTTCue's, or a stand-in's in tests. */
export interface Liftable {
  line: number | "auto";
  snapToLines: boolean;
}

/** Room between a raised cue and the controls, in px. */
const ROOM_PX = 8;
/** The part of the picture at each edge that a TV may cut off, where nothing a file places goes. */
const UNSAFE = 0.05;
/** What a browser may keep free at each side inside a cue's box (Safari does), in px: no line breaks for it. */
const INSIDE_PX = 4;
/** How much wider than its lines a placed cue is, so that none breaks for either or a rounding. */
const SPARE_PX = 2 * (APART_PX + INSIDE_PX);
/** The most of the picture a lift takes: a cue stays on it. */
const AT_MOST = 0.9;

/** Said on the video when its tracks' cues are added or move, so they're placed before they show. */
export const CUES_CHANGED = "bosh-cues-changed";

/**
 * Draws the cues showing over `video` again. Safari draws a picture of
 * them for its picture-in-picture window, and a change of style alone
 * leaves it as it was until the next cue.
 */
export function redrawCues(video: HTMLVideoElement) {
  for (const track of Array.from(video.textTracks ?? [])) redraw(track);
}
function redraw(track: TextTrack) {
  if (track.mode !== "showing") return;
  track.mode = "hidden";
  track.mode = "showing";
}

/** Where the file puts each cue it does; and the tracks with any. */
const filePlaces = new WeakMap<object, { place: CuePlace; side: Across }>();
const placedTracks = new WeakSet<object>();

/** `cue` for the browser to show in `track`, `by` seconds later than its file says. Its place is kept, for `keepCuesClear`. */
export function cueFor(track: TextTrack, cue: Cue, by = 0): VTTCue {
  const made = new VTTCue(Math.max(0, cue.start + by), Math.max(0, cue.end + by), cue.text);
  if (cue.place) {
    filePlaces.set(made, { place: cue.place, side: across(cue.place, cue.text) });
    placedTracks.add(track);
  }
  return made;
}

/** Whether the browser placed each cue: those of others' tracks that say where they go are left alone. */
const placedByBrowser = new WeakMap<object, boolean>();

/** Whether cues have to be placed one by one: the browser has no text-track box to move (Firefox). */
export function placesCues(): boolean {
  return (
    typeof VTTCue !== "undefined" &&
    "lineAlign" in VTTCue.prototype &&
    !globalThis.CSS?.supports?.("selector(::-webkit-media-text-track-container)")
  );
}

/** Whether the browser is to place `cue`, rather than the file it's from. */
function browserPlaces<Cue extends object>(cue: Cue): cue is Cue & Liftable {
  let own = placedByBrowser.get(cue);
  if (own === undefined) {
    own = "line" in cue && cue.line === "auto";
    placedByBrowser.set(cue, own);
  }
  return own;
}

/**
 * Places `cue` with its top `top` of the way down the picture (0–1), or,
 * for null, where the browser puts it. Settings are written only where
 * they change, so a cue showing isn't drawn again for nothing.
 */
export function liftCue(cue: Liftable, top: number | null) {
  if (!browserPlaces(cue)) return;
  if (top !== null) {
    const line = Math.round(Math.max(top, 0) * 10_000) / 100;
    if (cue.snapToLines) cue.snapToLines = false;
    if (cue.line !== line) cue.line = line;
  } else {
    if (cue.line !== "auto") cue.line = "auto";
    if (!cue.snapToLines) cue.snapToLines = true;
  }
}

/** How long before a cue shows it's placed, in seconds: several times what passes between two looks, at any speed. */
const AHEAD_S = 10;
/** How long ago a cue that still shows may have started; one longer is placed as the browser says it shows. */
const BEHIND_S = 30;

/** The cues of a track, which the browser keeps in the order it stacks them, that show at `now` (s) or soon will. */
function cuesNear({ cues, activeCues }: TextTrack, now: number): TextTrackCue[] {
  if (!cues) return [];
  let from = 0;
  let to = cues.length;
  while (from < to) {
    const middle = (from + to) >> 1;
    if (cues[middle]!.startTime < now - BEHIND_S) from = middle + 1;
    else to = middle;
  }
  const near: TextTrackCue[] = [];
  for (let i = from; i < cues.length && cues[i]!.startTime <= now + AHEAD_S; i++)
    if (cues[i]!.endTime > now) near.push(cues[i]!);
  // Those that started long before come first, as the browser has them.
  const those = new Set(near);
  return [...Array.from(activeCues ?? []).filter((cue) => !those.has(cue)), ...near];
}

/** Measures how tall cues are drawn over `video`, in px, in the subtitles' own style (player.css). */
function cueRuler(video: HTMLVideoElement) {
  const element = document.createElement("div");
  element.className = "p-cue-look p-cue-ruler";
  element.setAttribute("aria-hidden", "true");
  video.parentElement?.append(element);
  let sizes = new WeakMap<object, { width: number; height: number }>();
  let size = "";
  let line = 0;
  // A TV's zoom makes what's set here larger than it was measured.
  let zoom = 1;
  const measured = (cue: object, drawnIn = () => element) => {
    let size = sizes.get(cue);
    if (!size) {
      const drawn = drawnIn();
      drawn.replaceChildren((cue as Partial<VTTCue>).getCueAsHTML?.() ?? "");
      const { width, height } = drawn.getBoundingClientRect();
      element.replaceChildren();
      sizes.set(cue, (size = { width, height }));
    }
    return size;
  };
  return {
    /** Empty, a line high: it changes size as the picture and the style do. */
    element,
    /** Of a cue across the whole frame. */
    natural: (cue: object) => measured(cue),
    /** Of a cue its file places, its lines at most `within` px wide, or a word where that's longer, and `most` at that. */
    size: (cue: object, within: number, most: number) =>
      measured(cue, () => {
        const box = document.createElement("div");
        const lines = document.createElement("div");
        box.style.width = `${within / zoom}px`;
        lines.style.width = "fit-content";
        lines.style.maxWidth = `${most / zoom}px`;
        box.append(lines);
        element.append(box);
        return lines;
      }),
    /** A line's height. */
    line: () => line,
    /** Measures again if the frame, the picture in it (`picture` px wide) or the style changed size since. */
    check(picture: number) {
      const { width, height } = element.getBoundingClientRect();
      const now = `${width} ${height} ${picture}`;
      line = height;
      zoom = drawnScale(video.parentElement ?? video);
      if (now !== size) sizes = new WeakMap();
      size = now;
    },
  };
}

/** The part of `video`'s frame its picture is in: all of it where it fills it, or isn't known yet. */
function pictureIn(video: HTMLVideoElement, width: number, height: number): Box {
  const { videoWidth, videoHeight } = video;
  const fills = !videoWidth || !videoHeight || getComputedStyle(video).objectFit === "cover";
  const scale = fills ? 0 : Math.min(width / videoWidth, height / videoHeight);
  const [across, down] = fills ? [0, 0] : [(width - videoWidth * scale) / 2, (height - videoHeight * scale) / 2];
  return { top: down, bottom: height - down, left: across, right: width - across };
}

/**
 * Keeps every cue of `video`'s text tracks clear of `controls` while
 * `lifted`, and those its file places where it says: those showing now or
 * soon, each other one before it comes to show, and again as the window
 * changes size. `pip` is the picture-in-picture window's height while it
 * plays in one, which no control is over. Returns what undoes it.
 */
export function keepCuesClear(
  video: HTMLVideoElement,
  controls: HTMLElement | null,
  lifted: boolean,
  pip: number | null = null,
  oneByOne = placesCues(),
): () => void {
  // The video fills its frame, which is zoomed on a TV as the controls are, though the video isn't (player.css). A
  // TV's older browser measures each in px of its own zoom, so all but the lift set on the video is in the frame's.
  const frame = video.parentElement ?? video;
  const player = video.closest(".player");
  const title = player?.querySelector(".p-top");
  const corner = player?.querySelector(".p-cornered");
  /** How far up, in px, and the picture's height. */
  const measure = () => {
    const { bottom, height } = frame.getBoundingClientRect();
    if (!lifted || !controls || height <= 0) return { by: 0, height };
    // The controls' top, measured from the picture's bottom, and a little room.
    const from = bottom - controls.getBoundingClientRect().top;
    return { by: from > 0 ? Math.min(from + ROOM_PX, height * AT_MOST) : 0, height };
  };
  /** Where a file's places are counted, and the room there is for them, in px from the frame's top and left. */
  const measureRoom = (clear: number) => {
    const { top, left, width: across, height: down } = frame.getBoundingClientRect();
    const [width, height] = pip ? [(pip * video.videoWidth) / (video.videoHeight || 1) || pip, pip] : [across, down];
    const picture = pictureIn(video, width, height);
    const [x, y] = [(picture.right - picture.left) * UNSAFE, (picture.bottom - picture.top) * UNSAFE];
    const safe = {
      top: picture.top + y,
      bottom: picture.bottom - y,
      left: picture.left + x,
      right: picture.right - x,
    };
    const boxesOf = (parts: string) =>
      Array.from((!pip && player?.querySelectorAll(parts)) || [], (part) => {
        const box = part.getBoundingClientRect();
        return { top: box.top - top, bottom: box.bottom - top, left: box.left - left, right: box.right - left };
      }).filter((box) => box.right > box.left);
    // The title and Close, at the top, show with the controls; so do the buttons in the middle on a phone, and the big
    // Play elsewhere while it's paused. What's at the bottom right (Skip intro, a notice) comes and goes by itself.
    const above = lifted && !pip ? title : null;
    const middle = lifted ? boxesOf(".p-center > *") : [];
    const over = [...(middle.length > 1 || video.paused ? middle : []), ...boxesOf(".p-cornered > *")];
    const under = above ? above.getBoundingClientRect().bottom - top + ROOM_PX : 0;
    const room = { ...safe, top: Math.max(safe.top, under), bottom: Math.min(safe.bottom, height - clear) };
    return { width, picture, safe, room, over };
  };
  const tracks = video.textTracks;
  const placed = () => Array.from(tracks ?? []).some((track) => track.mode === "showing" && placedTracks.has(track));
  // As wide as the picture, and empty: it changes size as the picture and the style do.
  let ruler: ReturnType<typeof cueRuler> | null = null;
  let clear = 0;
  let height = 0;
  let room: ReturnType<typeof measureRoom> | null = null;
  // Where each cue is, in px from the frame's top and left. One showing stays there as others come and end.
  let places = new Map<object, Box>();
  // The text-track box moves up as a whole (player.css): not while a
  // cue another's track placed shows, which would go up with it.
  const othersPlaced = () => {
    for (let i = 0; i < (tracks?.length ?? 0); i++) {
      const track = tracks![i];
      if (track?.mode !== "showing") continue;
      const active = track.activeCues;
      for (let j = 0; j < (active?.length ?? 0); j++) {
        const cue = active![j] as unknown as Partial<Liftable> | undefined;
        if (cue && "line" in cue && cue.line !== "auto") return true;
      }
    }
    return false;
  };
  const liftBox = () => {
    const { by, height } = measure();
    const lift = by && !othersPlaced() ? (by / height) * video.getBoundingClientRect().height : 0;
    video.style.setProperty("--p-cue-lift", `${lift}px`);
  };
  /** Where `cue` goes, clear of those `taken`: its place set in it, but for how far down. */
  const placeOf = (cue: object, taken: Box[]): Box => {
    const atFoot = (tall: number, left: number, right: number, these = taken) => {
      const top = upFrom(height - clear, tall, inLineWith(left, right, these));
      return { top, bottom: top + tall, left, right };
    };
    const said = filePlaces.get(cue);
    if (!said || !room) {
      const { height: tall } = room ? ruler!.size(cue, room.width, room.width) : ruler!.natural(cue);
      // As wide as the picture: no other goes beside it.
      return atFoot(tall, 0, Infinity);
    }
    const { place, side } = said;
    const { picture, safe, over } = room;
    const most = safe.right - safe.left - SPARE_PX;
    const wide = ((place.size ?? 100) / 100) * (picture.right - picture.left);
    const measured = ruler!.size(cue, Math.min(most, wide), most);
    const width = measured.width + SPARE_PX;
    const { line } = place;
    const lines = { width, height: measured.height, line: ruler!.line() };
    const left = leftOf(side, width, picture, room.room);
    const clearOf = (these: Box[]) =>
      line === null
        ? atFoot(lines.height, left, left + width, these)
        : boxOf({ ...place, line }, side, lines, picture, safe, room!.room, these);
    let box = clearOf([...over, ...taken]);
    // No room clear of both: over the buttons, which soon hide, rather than over another cue or off the picture.
    if (box.top < room.room.top || taken.some((other) => meet(box, other))) box = clearOf(taken);
    setAcross(cue as VTTCue, side.align, box.left, width, room.width);
    return box;
  };
  // A film has some 1,500 cues: only those showing or about to are placed,
  // the rest as it gets to them.
  const placeNear = (event?: Event) => {
    const now = video.currentTime;
    const before = event?.type === "seeking" ? new Map<object, Box>() : places;
    places = new Map();
    for (let i = 0; i < (tracks?.length ?? 0); i++) {
      const near = tracks![i] ? cuesNear(tracks![i]!, now).filter(browserPlaces).slice(0, AT_ONCE) : [];
      for (const cue of near) {
        const place = before.get(cue);
        if (place && cue.startTime <= now && cue.endTime > now) places.set(cue, place);
      }
      const showing = near.filter((cue) => cue.startTime <= now && cue.endTime > now) as unknown as VTTCue[];
      const drawnAt = () => showing.map((c) => [c.line, c.position, c.size, c.align].join(" ")).join();
      const wereAt = drawnAt();
      for (const cue of near) {
        const put = filePlaces.get(cue)?.place;
        // Nothing raised and nothing its file places: nothing to measure.
        if (!ruler || (clear <= 0 && !room)) {
          liftCue(cue, null);
          continue;
        }
        let place = places.get(cue);
        if (!place) {
          // Clear of those placed already that show with it, now or as it comes.
          const at = Math.max(now, cue.startTime);
          const taken = near
            .filter((other) => other.startTime <= at && other.endTime > at)
            .flatMap((other) => places.get(other) ?? []);
          place = placeOf(cue, taken);
          places.set(cue, place);
        }
        // Down at the foot, the browser stacks those left to it.
        const byItself = clear <= 0 && (put?.line ?? null) === null && !(put && room?.over.length);
        liftCue(cue, byItself ? null : place.top / height);
      }
      // Chrome leaves one showing where it was drawn, for a change of its line alone.
      if (!oneByOne && drawnAt() !== wereAt) redraw(tracks![i]!);
    }
  };
  const place = (event?: Event) => {
    const byFile = placed();
    // The first cues its file places: there's a picture to measure now.
    if (byFile && !room) return measured();
    if (oneByOne || byFile) return placeNear(event);
    room = null;
    if (event?.type !== "timeupdate" && event?.type !== "seeking") liftBox();
  };
  // The video's box or the controls' height can change without the window's.
  const sized = typeof ResizeObserver === "function" ? new ResizeObserver(() => measured()) : null;
  const measured = () => {
    const byFile = placed();
    if (!oneByOne && !byFile) {
      room = null;
      return liftBox();
    }
    // One by one now, where the box moved before.
    if (!oneByOne) video.style.setProperty("--p-cue-lift", "0px");
    if (!ruler && (lifted || byFile)) {
      ruler = cueRuler(video);
      sized?.observe(ruler.element);
    }
    ({ by: clear, height } = measure());
    if (pip) [clear, height] = [0, pip];
    room = byFile && height > 0 ? measureRoom(clear) : null;
    ruler?.check(room ? room.picture.right - room.picture.left : 0);
    places = new Map();
    placeNear();
  };
  // Places cues now, as they show, at these events of the video, and as the picture or the controls change size.
  const listening = new Set<TextTrack>();
  const listen = () => {
    for (const track of Array.from(tracks ?? [])) {
      if (listening.has(track)) continue;
      track.addEventListener("cuechange", place);
      listening.add(track);
    }
  };
  const added = () => {
    listen();
    place();
  };
  // The big Play, or something at the bottom right, comes over what the file places, or goes: what's read stays
  // where it is, unless that's under one now.
  const around = () => {
    if (!room) return;
    room = measureRoom(clear);
    for (const [cue, box] of places)
      if (filePlaces.has(cue) && room.over.some((button) => meet(box, button))) places.delete(cue);
    placeNear();
  };
  const cornered = corner && typeof ResizeObserver === "function" ? new ResizeObserver(around) : null;
  const heard: [string, (event?: Event) => void][] = [
    // As it plays, and at once on a seek: before the cues there show.
    ["timeupdate", place],
    ["seeking", place],
    [CUES_CHANGED, place],
    // Its picture's shape is known, or another's.
    ["loadedmetadata", measured],
    ["resize", measured],
    ["play", around],
    ["pause", around],
  ];
  listen();
  measured();
  tracks?.addEventListener?.("addtrack", added);
  for (const [name, hears] of heard) video.addEventListener(name, hears);
  sized?.observe(video);
  if (controls) sized?.observe(controls);
  if (title) sized?.observe(title);
  if (corner) cornered?.observe(corner);
  globalThis.addEventListener("resize", measured);
  return () => {
    sized?.disconnect();
    cornered?.disconnect();
    globalThis.removeEventListener("resize", measured);
    for (const [name, hears] of heard) video.removeEventListener(name, hears);
    tracks?.removeEventListener?.("addtrack", added);
    for (const track of listening) track.removeEventListener("cuechange", place);
    ruler?.element.remove();
    video.style.removeProperty("--p-cue-lift");
  };
}

/** Sets where across `cue` goes in a frame `frame` px wide: its lines at their `align`, in a box from `left` that is `width` px wide. */
function setAcross(cue: VTTCue, align: Across["align"], left: number, width: number, frame: number) {
  const percent = (px: number) => Math.round(Math.min(100, Math.max(0, (px / frame) * 100)) * 100) / 100;
  const position = percent(left + { left: 0, center: width / 2, right: width }[align]);
  const size = percent(width);
  if (cue.align !== align) cue.align = align;
  if (cue.position !== position) cue.position = position;
  if (cue.size !== size) cue.size = size;
}
