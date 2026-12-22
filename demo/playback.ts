import type { components } from "../web/src/schema";
import { sampleEpisode, smallHeight, videoHeight, videoFile } from "./media-format";

type Schema = components["schemas"];
export const subtitlesPath = `/api/v1/demo/${sampleEpisode}.vtt`;
const monoTrack = 2;
const descriptionTrack = 3;
const introEndMs = 9000;

// Llama Drama has no dialogue. Describe the action on the sample file's timeline.
export const descriptions = `WEBVTT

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

/** Llama Drama's second soundtrack and its descriptions, beside the soundtrack every title has. */
export function addSampleTracks(copy: Pick<Schema["CopyInfo"], "audio_tracks" | "subtitle_tracks">) {
  const stereo = copy.audio_tracks[0]!;
  stereo.title = "Soundtrack";
  copy.audio_tracks.push({
    ...stereo,
    id: monoTrack,
    channels: 1,
    default: false,
    original: false,
    label_marks: [],
  });
  copy.subtitle_tracks.push({
    id: descriptionTrack,
    language: "eng",
    title: "Scene descriptions",
    codec: "webvtt",
    external: true,
    picture: false,
    default: false,
    forced: false,
    commentary: false,
    hearing_impaired: false,
    label_marks: [],
  });
}

type Playback = { file: string } & Pick<
  Schema["Decision"],
  "audio" | "quality" | "original_only" | "subtitles" | "markers" | "chapters"
>;

/** What plays for a request. `previous` is the quality of the session it replaces. */
export function playback(body: Schema["PlayBody"], previous?: Schema["QualityName"]): Playback {
  if (body.work !== sampleEpisode)
    return {
      file: videoFile(body.work),
      audio: 1,
      quality: { chosen: "original", playing: "original", offered: [], server_choice: "original" },
      original_only: true,
      subtitles: null,
      markers: [],
      chapters: [],
    };
  // The player sends a quality on a quality change, but leaves it out on a track change.
  const wanted = body.quality ?? previous;
  const chosen = wanted === "2m" || wanted === "auto" ? wanted : "original";
  const small = chosen === "2m";
  const mono = body.audio === monoTrack;
  return {
    file: videoFile(body.work, small ? smallHeight : videoHeight, mono),
    audio: mono ? monoTrack : 1,
    quality: {
      chosen,
      playing: small ? "2m" : "original",
      offered: [{ id: "2m", kbps: 2000, lines: smallHeight }],
      server_choice: "original",
    },
    original_only: false,
    subtitles:
      body.subtitles === descriptionTrack ? { track: descriptionTrack, delivery: "beside", url: subtitlesPath } : null,
    markers: [{ kind: "intro", start_ms: 0, end_ms: introEndMs }],
    chapters: [
      { start_ms: 0, name: "Opening" },
      { start_ms: introEndMs, name: "At the roadside" },
      { start_ms: 27000, name: "The white line" },
      { start_ms: 48000, name: "On the road" },
      { start_ms: 76000, name: "Credits" },
    ],
  };
}
