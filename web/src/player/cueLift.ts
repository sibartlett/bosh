// Subtitles clear of the controls (DESIGN.md#the-players-controls): the
// browser draws text tracks itself, at the picture's foot, where the seek
// bar and buttons sit while they show. While they show, cues the file
// leaves to the browser to place are raised above them; once the controls
// hide, they go back down. Cues their file places itself stay where it
// put them.
//
// The lift is in px, measured from the controls, so it holds whatever a
// cue's length and the subtitles' size. Chrome and Safari have a text-track
// box to move up whole (player.css, `--p-cue-lift`), so cues that show at
// once stay as the browser stacked them. Firefox has none: each cue is
// placed by its own height there, above those it shows with. Left to
// Firefox, a cue placed over another is moved down, under the controls.

import { AT_ONCE } from "../subtitles";

/** The cue settings this moves: VTTCue's, or a stand-in's in tests. */
export interface Liftable {
  line: number | "auto";
  snapToLines: boolean;
}

/** Room between a raised cue and the controls, in px. */
const ROOM_PX = 8;
/** Room between cues placed one above another, in px: any overlap, by a rounding too, and the browser moves one. */
const APART_PX = 1;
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
  for (const track of Array.from(video.textTracks ?? [])) {
    if (track.mode !== "showing") continue;
    track.mode = "hidden";
    track.mode = "showing";
  }
}

/** Whether the browser placed each cue: those a file placed are left alone. */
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
  return [...Array.from(activeCues ?? []).filter((cue) => !near.includes(cue)), ...near];
}

/** Where a cue's foot and top are, in px up from the picture's foot. */
interface Place {
  foot: number;
  top: number;
}

/** The lowest place from `foot` up for a cue `height` px tall, clear of those `taken`. */
function lowestGap(foot: number, height: number, taken: Place[]): Place {
  for (const other of taken.sort((a, b) => a.foot - b.foot)) {
    if (foot + height + APART_PX <= other.foot) break;
    foot = Math.max(foot, other.top + APART_PX);
  }
  return { foot, top: foot + height };
}

/** Measures how tall cues are drawn over `video`, in px, in the subtitles' own style (player.css). */
function cueRuler(video: HTMLVideoElement) {
  const element = document.createElement("div");
  element.className = "p-cue-look p-cue-ruler";
  element.setAttribute("aria-hidden", "true");
  video.parentElement?.append(element);
  let heights = new WeakMap<object, number>();
  let size = "";
  return {
    /** Empty, a line high: it changes size as the picture and the style do. */
    element,
    height(cue: object): number {
      let height = heights.get(cue);
      if (height === undefined) {
        element.replaceChildren((cue as Partial<VTTCue>).getCueAsHTML?.() ?? "");
        height = element.getBoundingClientRect().height;
        element.replaceChildren();
        heights.set(cue, height);
      }
      return height;
    },
    /** Measures again if the picture or the style changed size since. */
    check() {
      const { width, height } = element.getBoundingClientRect();
      const now = `${width} ${height}`;
      if (now !== size) heights = new WeakMap();
      size = now;
    },
  };
}

/**
 * Keeps every cue of `video`'s text tracks clear of `controls` while
 * `lifted`: those showing now or soon, each other one before it comes to
 * show, and again as the window changes size. Returns what undoes it.
 */
export function keepCuesClear(
  video: HTMLVideoElement,
  controls: HTMLElement | null,
  lifted: boolean,
  oneByOne = placesCues(),
): () => void {
  // The video fills its frame, which is zoomed on a TV as the controls are, though the video isn't (player.css). A
  // TV's older browser measures each in px of its own zoom, so all but the lift set on the video is in the frame's.
  const frame = video.parentElement ?? video;
  /** How far up, in px, and the picture's height. */
  const measure = () => {
    const { bottom, height } = frame.getBoundingClientRect();
    if (!lifted || !controls || height <= 0) return { by: 0, height };
    // The controls' top, measured from the picture's bottom, and a little room.
    const from = bottom - controls.getBoundingClientRect().top;
    return { by: from > 0 ? Math.min(from + ROOM_PX, height * AT_MOST) : 0, height };
  };
  // The video's box or the controls' height can change without the window's.
  const watch = (again: () => void, also?: HTMLElement) => {
    const observer = typeof ResizeObserver === "function" ? new ResizeObserver(again) : null;
    observer?.observe(video);
    if (controls) observer?.observe(controls);
    if (also) observer?.observe(also);
    globalThis.addEventListener("resize", again);
    return () => {
      observer?.disconnect();
      globalThis.removeEventListener("resize", again);
    };
  };
  const tracks = video.textTracks;
  // Places cues now, by `place` as they show and at `events` of the video,
  // and by `measured` as the picture, the controls or `also` change size.
  const follow = (place: (event?: Event) => void, measured: () => void, events: string[], also?: HTMLElement) => {
    const listening = new Set<TextTrack>();
    const listen = () => {
      for (let i = 0; i < (tracks?.length ?? 0); i++) {
        const track = tracks![i];
        if (track && !listening.has(track)) {
          track.addEventListener("cuechange", place);
          listening.add(track);
        }
      }
    };
    const added = () => {
      listen();
      place();
    };
    listen();
    measured();
    tracks?.addEventListener?.("addtrack", added);
    for (const name of events) video.addEventListener(name, place);
    const unwatch = watch(measured, also);
    return () => {
      unwatch();
      for (const name of events) video.removeEventListener(name, place);
      tracks?.removeEventListener?.("addtrack", added);
      for (const track of listening) track.removeEventListener("cuechange", place);
    };
  };
  if (!oneByOne) {
    // The text-track box moves up as a whole (player.css): not while a
    // cue its file placed shows, which would go up with it.
    const filePlaced = () => {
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
    const place = () => {
      const { by, height } = measure();
      const lift = by && !filePlaced() ? (by / height) * video.getBoundingClientRect().height : 0;
      video.style.setProperty("--p-cue-lift", `${lift}px`);
    };
    const stop = follow(place, place, []);
    return () => {
      stop();
      video.style.removeProperty("--p-cue-lift");
    };
  }
  // Nothing raised, nothing to measure.
  const ruler = lifted ? cueRuler(video) : null;
  let clear = 0;
  let height = 0;
  // Where each cue is, in px up the picture. One showing stays there as others come and end.
  let places = new Map<object, Place>();
  // A film has some 1,500 cues: only those showing or about to are placed,
  // the rest as it gets to them.
  const placeNear = (event?: Event) => {
    const now = video.currentTime;
    const before = event?.type === "seeking" ? new Map<object, Place>() : places;
    places = new Map();
    for (let i = 0; i < (tracks?.length ?? 0); i++) {
      const near = tracks![i] ? cuesNear(tracks![i]!, now).filter(browserPlaces).slice(0, AT_ONCE) : [];
      for (const cue of near) {
        const place = before.get(cue);
        if (place && cue.startTime <= now && cue.endTime > now) places.set(cue, place);
      }
      for (const cue of near) {
        if (!ruler || clear <= 0) {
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
          place = lowestGap(clear, ruler.height(cue), taken);
          places.set(cue, place);
        }
        liftCue(cue, 1 - place.top / height);
      }
    }
  };
  const measured = () => {
    ({ by: clear, height } = measure());
    ruler?.check();
    places = new Map();
    placeNear();
  };
  // As it plays, and at once on a seek: before the cues there show.
  const stop = follow(placeNear, measured, ["timeupdate", "seeking", CUES_CHANGED], ruler?.element);
  return () => {
    stop();
    ruler?.element.remove();
  };
}
