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
}

/** Room between a raised cue and the controls, in px. */
const ROOM_PX = 8;

/** Whether the browser placed each cue: those a file placed are left alone. */
const placedByBrowser = new WeakMap<Liftable, boolean>();

/**
 * Places `cue` `lines` lines of subtitles up from where the browser puts
 * it, or, at 0, where the browser puts it. Lines, not a share of the
 * picture: a cue's bottom stays on a line whatever its length, in every
 * browser (Chrome has no `lineAlign`). Settings are written only where
 * they change, so a cue showing isn't drawn again for nothing.
 */
export function liftCue(cue: Liftable, lines: number) {
  let own = placedByBrowser.get(cue);
  if (own === undefined) {
    own = cue.line === "auto";
    placedByBrowser.set(cue, own);
  }
  if (!own) return;
  // -1 is the bottom line; each line up is one less.
  const line = lines > 0 ? -1 - lines : "auto";
  if (!cue.snapToLines) cue.snapToLines = true;
  if (cue.line !== line) cue.line = line;
}

/**
 * Keeps every cue of `video`'s text tracks clear of `controls` while
 * `lifted`: on the cues there now, and on each one as it comes to show.
 * Returns what undoes the listening.
 */
export function keepCuesClear(video: HTMLVideoElement, controls: HTMLElement | null, lifted: boolean): () => void {
  // A line of subtitles' height, in the person's size: measured, as the
  // browser draws cues in it (player.css's `.p-cue-probe`).
  const probe = document.createElement("span");
  probe.className = "p-cue-probe";
  probe.setAttribute("aria-hidden", "true");
  probe.textContent = "M";
  video.parentElement?.append(probe);
  const clear = () => {
    if (!lifted || !controls) return 0;
    // The controls' top, measured from the video's bottom, and a little room.
    const from = video.getBoundingClientRect().bottom - controls.getBoundingClientRect().top;
    const line = probe.getBoundingClientRect().height;
    return from > 0 && line > 0 ? Math.ceil((from + ROOM_PX) / line) : 0;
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
  if (!tracks) {
    probe.remove();
    return () => {};
  }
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
    probe.remove();
    for (const track of listening) track.removeEventListener("cuechange", onCue);
    tracks.removeEventListener?.("addtrack", onTrack);
    globalThis.removeEventListener("resize", placeAll);
  };
}
