// Subtitles beside the stream (specs/playback.md#subtitles): fetched, and
// shown as a text track of the video's.
import { useEffect, useRef } from "react";
import { t } from "../i18n";
import { cuesOfPart, type Part } from "../parts";
import { AGAIN_EVERY_MS, addCues, fetchSubtitles, parseCues, type Shown } from "../subtitles";
import { cueFor, CUES_CHANGED } from "./cueLift";

/** Subtitles that fail to come are asked for this many times more. */
const SUBTITLE_RETRIES = 3;

/**
 * Subtitles beside the stream, as cues of one text track of `video`'s:
 * fetched again while the server is still reading them, the cues read
 * since added as they come, moved by the person's timing (`offset`, in
 * seconds). Not before `ready`: hls.js clears the video's text tracks as
 * it attaches.
 */
export function useBesideSubtitles(
  video: { current: HTMLVideoElement | null },
  url: string | null,
  ready: boolean,
  part: Part | null,
  offset: number,
) {
  // A part of several, played as it is: its own cues, at its own times.
  const partStart = part?.start_ms ?? null;
  const partLength = part?.duration_ms ?? null;
  const offsetNow = useRef(offset);
  offsetNow.current = offset;
  // The cues shown, by their times in the file, to move when the timing does.
  const showing = useRef<Shown<VTTCue> | null>(null);
  useEffect(() => {
    const media = video.current;
    if (!url || !ready || !media || typeof media.addTextTrack !== "function" || typeof VTTCue === "undefined") return;
    const track = media.addTextTrack("subtitles", t("player:panels.subtitles"));
    track.mode = "showing";
    const shown: Shown<VTTCue> = new Map();
    showing.current = shown;
    const abort = new AbortController();
    let failures = 0;
    let again: ReturnType<typeof setTimeout> | undefined;
    const load = () => {
      fetchSubtitles(url, abort.signal).then(
        ({ text, complete }) => {
          if (abort.signal.aborted) return;
          failures = 0;
          const cues = parseCues(text);
          const own = partStart === null ? cues : cuesOfPart(cues, { start_ms: partStart, duration_ms: partLength });
          addCues(track, shown, own, (cue) => cueFor(track, cue, offsetNow.current));
          // Placed clear of the controls before they show, not as they do.
          media.dispatchEvent(new Event(CUES_CHANGED));
          if (!complete) again = setTimeout(load, AGAIN_EVERY_MS);
        },
        () => {
          if (abort.signal.aborted) return;
          failures += 1;
          if (failures <= SUBTITLE_RETRIES) again = setTimeout(load, AGAIN_EVERY_MS);
        },
      );
    };
    load();
    return () => {
      abort.abort();
      clearTimeout(again);
      showing.current = null;
      track.mode = "disabled";
    };
  }, [video, url, ready, partStart, partLength]);
  // The timing moved: every cue shown moves with it, from its time in the file.
  useEffect(() => {
    for (const [key, together] of showing.current ?? []) {
      const [start = 0, end = 0] = key.split(" ").map(Number);
      for (const { cue } of together) {
        cue.startTime = Math.max(0, start + offset);
        cue.endTime = Math.max(0, end + offset);
      }
    }
    video.current?.dispatchEvent(new Event(CUES_CHANGED));
  }, [video, offset]);
}
