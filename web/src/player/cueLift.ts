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

/** Said on the video when cues are added to its tracks, so they're placed before they show. */
export const CUES_ADDED = "bosh-cues-added";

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

/**
 * Keeps every cue of `video`'s text tracks clear of `controls` while
 * `lifted`: on the cues there now, on each one as it comes to show, and
 * as the window changes size. Returns what undoes it.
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
  if (!aligns) {
    // The text-track box moves up as a whole (player.css): not while a
    // cue its file placed shows, which would go up with it.
    const tracks = video.textTracks;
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
    place();
    const unwatch = watch(place);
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
    listen();
    tracks?.addEventListener?.("addtrack", listen);
    return () => {
      unwatch();
      tracks?.removeEventListener?.("addtrack", listen);
      for (const track of listening) track.removeEventListener("cuechange", place);
      video.style.removeProperty("--p-cue-lift");
    };
  }
  const tracks = video.textTracks;
  if (!tracks) return () => {};
  const place = (cues: TextTrackCueList | null) => {
    if (!cues) return;
    const { by, height } = measure();
    const clear = height > 0 ? by / height : 0;
    for (let i = 0; i < cues.length; i++) {
      const cue = cues[i];
      if (cue && "line" in cue) liftCue(cue as unknown as Liftable, clear);
    }
  };
  const placeAll = () => {
    for (let i = 0; i < tracks.length; i++) place(tracks[i]?.cues ?? null);
  };
  // A cue about to show is placed as it shows: cues come while it plays.
  const onCue = (event: Event) => place((event.target as TextTrack).activeCues);
  const listening = new Set<TextTrack>();
  const listen = () => {
    for (let i = 0; i < tracks.length; i++) {
      const track = tracks[i];
      if (track && !listening.has(track)) {
        track.addEventListener("cuechange", onCue);
        listening.add(track);
      }
    }
  };
  const onTrack = () => {
    listen();
    placeAll();
  };
  listen();
  placeAll();
  tracks.addEventListener?.("addtrack", onTrack);
  video.addEventListener(CUES_ADDED, placeAll);
  const unwatch = watch(placeAll);
  return () => {
    for (const track of listening) track.removeEventListener("cuechange", onCue);
    tracks.removeEventListener?.("addtrack", onTrack);
    video.removeEventListener(CUES_ADDED, placeAll);
    unwatch();
  };
}
