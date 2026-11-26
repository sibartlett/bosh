// Subtitles clear of the controls (DESIGN.md#the-players-controls): the
// browser draws text tracks itself, at the picture's foot, where the seek
// bar and buttons sit while they show. While they show, cues the file
// leaves to the browser to place are raised above them; once the controls
// hide, they go back down. Cues their file places itself stay where it
// put them.

/** The cue settings this moves: VTTCue's, or a stand-in's in tests. */
export interface Liftable {
  line: number | "auto";
  snapToLines: boolean;
  lineAlign: "start" | "center" | "end";
}

/** Room between a raised cue and the controls, in px. */
const ROOM_PX = 8;

/** Whether the browser placed each cue: those a file placed are left alone. */
const placedByBrowser = new WeakMap<Liftable, boolean>();

/**
 * Places `cue`: its bottom `clear` of the way up the picture (0–1), or,
 * at 0, where the browser puts it. Settings are written only where they
 * change, so a cue showing isn't drawn again for nothing.
 */
export function liftCue(cue: Liftable, clear: number) {
  let own = placedByBrowser.get(cue);
  if (own === undefined) {
    own = cue.line === "auto";
    placedByBrowser.set(cue, own);
  }
  if (!own) return;
  if (clear > 0) {
    const line = Math.round((1 - Math.min(clear, 0.9)) * 1000) / 10;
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
 * `lifted`: on the cues there now, and on each one as it comes to show.
 * Returns what undoes the listening.
 */
export function keepCuesClear(video: HTMLVideoElement, controls: HTMLElement | null, lifted: boolean): () => void {
  const clear = () => {
    if (!lifted || !controls) return 0;
    const height = video.getBoundingClientRect().height;
    if (height <= 0) return 0;
    // The controls' top, measured from the video's bottom, and a little room.
    const from = video.getBoundingClientRect().bottom - controls.getBoundingClientRect().top;
    return from > 0 ? (from + ROOM_PX) / height : 0;
  };
  const place = (cues: TextTrackCueList | null) => {
    if (!cues) return;
    const by = clear();
    for (let i = 0; i < cues.length; i++) {
      const cue = cues[i];
      if (cue && "line" in cue) liftCue(cue as unknown as Liftable, by);
    }
  };
  const tracks = video.textTracks;
  if (!tracks) return () => {};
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
  globalThis.addEventListener("resize", placeAll);
  return () => {
    for (const track of listening) track.removeEventListener("cuechange", onCue);
    tracks.removeEventListener?.("addtrack", onTrack);
    globalThis.removeEventListener("resize", placeAll);
  };
}
