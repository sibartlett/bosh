// Subtitles clear of the controls (DESIGN.md#the-players-controls): the
// browser draws text tracks itself, at the picture's foot, where the seek
// bar and buttons sit while they show. While they show, cues the file
// leaves to the browser to place are raised above them; once the controls
// hide, they go back down. Cues their file places itself stay where it
// put them.
//
// The lift is in px, measured from the controls, so it holds whatever a
// cue's length and the subtitles' size. A browser with `lineAlign` (Firefox,
// Safari) anchors each cue's bottom there; one without (Chrome) moves its
// text-track box up instead (player.css, `--p-cue-lift`).

/** The cue settings this moves: VTTCue's, or a stand-in's in tests. */
export interface Liftable {
  line: number | "auto";
  snapToLines: boolean;
  lineAlign: "start" | "center" | "end";
}

/** Room between a raised cue and the controls, in px. */
const ROOM_PX = 8;
/** The most of the picture a lift takes: a cue stays on it. */
const AT_MOST = 0.9;

/** Said on the video when its tracks' cues are added or move, so they're placed before they show. */
export const CUES_CHANGED = "bosh-cues-changed";

/** Whether the browser placed each cue: those a file placed are left alone. */
const placedByBrowser = new WeakMap<Liftable, boolean>();

/** Whether the browser anchors a cue by its bottom (`lineAlign`); Chrome doesn't. */
export function alignsCues(): boolean {
  return typeof VTTCue !== "undefined" && "lineAlign" in VTTCue.prototype;
}

/**
 * Places `cue` with its bottom `clear` of the way up the picture (0–1),
 * or, at 0, where the browser puts it. Settings are written only where
 * they change, so a cue showing isn't drawn again for nothing.
 */
export function liftCue(cue: Liftable, clear: number) {
  let own = placedByBrowser.get(cue);
  if (own === undefined) {
    own = cue.line === "auto";
    placedByBrowser.set(cue, own);
  }
  if (!own) return;
  if (clear > 0) {
    const line = Math.round((1 - Math.min(clear, AT_MOST)) * 1000) / 10;
    if (cue.snapToLines) cue.snapToLines = false;
    if (cue.lineAlign !== "end") cue.lineAlign = "end";
    if (cue.line !== line) cue.line = line;
  } else {
    if (cue.line !== "auto") cue.line = "auto";
    if (!cue.snapToLines) cue.snapToLines = true;
    if (cue.lineAlign !== "start") cue.lineAlign = "start";
  }
}

/** How long before a cue shows it's placed, in seconds: several times what passes between two looks, at any speed. */
const AHEAD_S = 10;
/** How long ago a cue that still shows may have started; one longer is placed as the browser says it shows. */
const BEHIND_S = 30;

/** The cues of a track, which the browser keeps by when they start, that show at `now` (s) or soon will. */
function cuesNear(cues: TextTrackCueList, now: number): TextTrackCue[] {
  let from = 0;
  let to = cues.length;
  while (from < to) {
    const middle = (from + to) >> 1;
    if (cues[middle]!.startTime < now - BEHIND_S) from = middle + 1;
    else to = middle;
  }
  const near: TextTrackCue[] = [];
  for (let i = from; i < cues.length && cues[i]!.startTime <= now + AHEAD_S; i++) near.push(cues[i]!);
  return near;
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
  aligns = alignsCues(),
): () => void {
  /** How far up, in px, and the picture's height. */
  const measure = () => {
    const height = video.getBoundingClientRect().height;
    if (!lifted || !controls || height <= 0) return { by: 0, height };
    // The controls' top, measured from the video's bottom, and a little room.
    const from = video.getBoundingClientRect().bottom - controls.getBoundingClientRect().top;
    return { by: from > 0 ? Math.min(from + ROOM_PX, height * AT_MOST) : 0, height };
  };
  // The video's box or the controls' height can change without the window's.
  const watch = (again: () => void) => {
    const observer = typeof ResizeObserver === "function" ? new ResizeObserver(again) : null;
    observer?.observe(video);
    if (controls) observer?.observe(controls);
    globalThis.addEventListener("resize", again);
    return () => {
      observer?.disconnect();
      globalThis.removeEventListener("resize", again);
    };
  };
  const tracks = video.textTracks;
  // Places cues now, by `place` as they show and at `events` of the video,
  // and by `measured` as the picture or the controls change size.
  const follow = (place: () => void, measured: () => void, events: string[]) => {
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
    const unwatch = watch(measured);
    return () => {
      unwatch();
      for (const name of events) video.removeEventListener(name, place);
      tracks?.removeEventListener?.("addtrack", added);
      for (const track of listening) track.removeEventListener("cuechange", place);
    };
  };
  if (!aligns) {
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
    const place = () => video.style.setProperty("--p-cue-lift", `${filePlaced() ? 0 : measure().by}px`);
    const stop = follow(place, place, []);
    return () => {
      stop();
      video.style.removeProperty("--p-cue-lift");
    };
  }
  let clear = 0;
  // A film has some 1,500 cues: only those showing or about to are placed,
  // the rest as it gets to them.
  const placeNear = () => {
    for (let i = 0; i < (tracks?.length ?? 0); i++) {
      const track = tracks![i];
      if (!track?.cues) continue;
      const near = [...cuesNear(track.cues, video.currentTime), ...Array.from(track.activeCues ?? [])];
      for (const cue of near) if ("line" in cue) liftCue(cue as unknown as Liftable, clear);
    }
  };
  const measured = () => {
    const { by, height } = measure();
    clear = height > 0 ? by / height : 0;
    placeNear();
  };
  // As it plays, and at once on a seek: before the cues there show.
  return follow(placeNear, measured, ["timeupdate", "seeking", CUES_CHANGED]);
}
