// The video that plays, as the controls see it: where it is in the copy's
// timeline (across a copy's parts), whether it plays, waits or is paused,
// and how far it's loaded.
import { useEffect, useState } from "react";

/** The stream playing now, as the controls drive it. */
export interface Handle {
  video: HTMLVideoElement;
  /** Where it is in the copy's timeline, in ms. */
  position: () => number;
  /** Moves to a time in the copy's timeline, in ms. */
  seek: (ms: number) => void;
}

export interface MediaState {
  /** Where it is, in ms. */
  time: number;
  paused: boolean;
  /** Waiting for data while it plays. */
  waiting: boolean;
  /** Its first picture has come. */
  loaded: boolean;
  /** How far it's loaded past where it is, in ms of the timeline; null when the browser can't say. */
  loadedTo: number | null;
  /** How long the video says it is, in ms, for a copy whose length the server doesn't know. */
  length: number | null;
}

const still: MediaState = { time: 0, paused: true, waiting: false, loaded: false, loadedTo: null, length: null };

const EVENTS = [
  "timeupdate",
  "play",
  "pause",
  "playing",
  "waiting",
  "seeking",
  "seeked",
  "loadeddata",
  "canplay",
  "progress",
  "durationchange",
  "ended",
] as const;

function stateOf(handle: Handle, waiting: boolean): MediaState {
  const { video } = handle;
  const time = handle.position();
  let loadedTo: number | null = null;
  const ranges = video.buffered;
  for (let i = 0; i < (ranges?.length ?? 0); i++) {
    if (ranges.start(i) <= video.currentTime + 0.5 && ranges.end(i) >= video.currentTime) {
      loadedTo = time + (ranges.end(i) - video.currentTime) * 1000;
    }
  }
  return {
    time,
    paused: video.paused,
    waiting: waiting && !video.paused,
    loaded: video.readyState >= 2,
    loadedTo,
    length: Number.isFinite(video.duration) && video.duration > 0 ? video.duration * 1000 : null,
  };
}

/** The state of `handle`'s video, kept as its events come. */
export function useMedia(handle: Handle | null): MediaState {
  const [state, setState] = useState<MediaState>(still);
  useEffect(() => {
    if (!handle) {
      setState(still);
      return;
    }
    let waiting = false;
    const update = (event?: Event) => {
      if (event?.type === "waiting") waiting = true;
      else if (event && ["playing", "pause", "seeked", "canplay", "ended"].includes(event.type)) waiting = false;
      setState(stateOf(handle, waiting));
    };
    update();
    for (const name of EVENTS) handle.video.addEventListener(name, update);
    return () => {
      for (const name of EVENTS) handle.video.removeEventListener(name, update);
    };
  }, [handle]);
  return state;
}
