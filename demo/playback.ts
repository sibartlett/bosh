import type { components } from "../web/src/schema";
import { sampleEpisode, videoHeight, videoFile } from "./media-format";

type Schema = components["schemas"];
export const subtitlesPath = `/api/v1/demo/${sampleEpisode}.vtt`;
export const monoTrack = 2;
export const descriptionTrack = 3;
const introEndMs = 9000;

// Llama Drama has no dialogue. Describe the action on the sample file's timeline.
export const subtitles = `WEBVTT

00:00:02.000 --> 00:00:06.000
A road winds through the mountains.

00:00:09.000 --> 00:00:13.000
A llama bounds up to the roadside.

00:00:16.000 --> 00:00:20.000
He looks both ways.

00:00:27.000 --> 00:00:32.000
One hoof hovers over the white line.

00:00:39.000 --> 00:00:43.000
He waits by the road.

00:00:44.000 --> 00:00:47.000
A small animal scurries past.

00:00:47.000 --> 00:00:49.000
Two cars rush by.

00:00:49.000 --> 00:00:54.000
The llama lies flat on his back.

00:00:55.000 --> 00:01:02.000
He blinks and looks around.

00:01:06.000 --> 00:01:11.000
The llama trots through golden light.

00:01:16.000 --> 00:01:20.000
The credits roll.

00:01:23.000 --> 00:01:26.000
The llama gets back on his feet.
`;

export function playback(body: Schema["PlayBody"], previous?: Schema["QualityName"]) {
  const sample = body.work === sampleEpisode;
  // The player sends a quality on a quality change, but leaves it out on a track change.
  const wanted = body.quality ?? previous;
  const chosen = sample && (wanted === "2m" || wanted === "auto") ? wanted : "original";
  const small = chosen === "2m";
  const mono = sample && body.audio === monoTrack;
  const quality: Schema["QualityAnswer"] = {
    chosen,
    playing: small ? "2m" : "original",
    offered: sample ? [{ id: "2m", kbps: 2000, lines: 480 }] : [],
    server_choice: "original",
  };
  const subtitles: Schema["Decision"]["subtitles"] =
    sample && body.subtitles === descriptionTrack
      ? { track: descriptionTrack, delivery: "beside", url: subtitlesPath }
      : null;
  const markers: Schema["MarkerAnswer"][] = sample ? [{ kind: "intro", start_ms: 0, end_ms: introEndMs }] : [];
  return {
    file: videoFile(body.work, small ? 480 : videoHeight, mono),
    audio: mono ? monoTrack : 1,
    quality,
    original_only: !sample,
    subtitles,
    markers,
    chapters: sample
      ? [
          { start_ms: 0, name: "Opening" },
          { start_ms: introEndMs, name: "At the roadside" },
          { start_ms: 27000, name: "The white line" },
          { start_ms: 48000, name: "On the road" },
          { start_ms: 76000, name: "Credits" },
        ]
      : [],
  };
}
