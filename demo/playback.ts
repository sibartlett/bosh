import type { components } from "../web/src/schema";
import { sampleEpisode, smallHeight, videoHeight, videoFile } from "./media-format";
import type { State } from "./state";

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
Traffic roars past and sends him flying.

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

/**
 * What a profile chose for Llama Drama, kept for its next play as the server keeps it: not the audio, which only
 * lasts while the player names it. A part left out was never chosen, and null subtitles are Off.
 */
export interface Choices {
  subtitles?: number | null;
  quality?: Schema["QualityName"];
}

/** The choices once a request is made: it changes what it names, and what it leaves out stays as chosen before. */
export const chosenBy = (body: Schema["PlayBody"], before: Choices = {}): Choices => ({
  subtitles: body.subtitles === undefined ? before.subtitles : body.subtitles,
  quality: body.quality ?? before.quality,
});

/**
 * What Llama Drama plays with: what the profile chose for it, else its subtitle settings, whose language is the
 * profile's own where none is chosen.
 */
export function sampleChoicesOf({ details, sampleChoices = {} }: State): Choices {
  const [language] = (details?.subtitle_language ?? details?.language ?? "en").split("-");
  const english = language === "en" || language === "eng";
  const usual = details?.subtitles === "always" && english ? descriptionTrack : null;
  const { subtitles = usual, quality } = sampleChoices;
  return { subtitles, quality };
}

const subtitlesOf = ({ subtitles }: Choices) => (subtitles === descriptionTrack ? descriptionTrack : null);

/** Adds Llama Drama's second soundtrack and its descriptions to its copy, with the subtitles `choices` show. */
export function addSampleTracks(copy: Schema["CopyInfo"], choices: Choices = {}) {
  copy.subtitles = subtitlesOf(choices);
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
  "audio" | "reasons" | "quality" | "original_only" | "subtitles" | "markers" | "chapters"
>;

/** What plays for a request. The choices are Llama Drama's: the others have one file each. */
export function playback({ work, audio }: Schema["PlayBody"], choices: Choices = {}): Playback {
  if (work !== sampleEpisode)
    return {
      file: videoFile(work),
      audio: 1,
      reasons: [],
      quality: { chosen: "original", playing: "original", offered: [], server_choice: "original" },
      original_only: true,
      subtitles: null,
      markers: [],
      chapters: [],
    };
  const { quality } = choices;
  const chosen = quality === "2m" || quality === "auto" ? quality : "original";
  const small = chosen === "2m";
  const mono = audio === monoTrack;
  const track = subtitlesOf(choices);
  return {
    file: videoFile(work, small ? smallHeight : videoHeight, mono),
    audio: mono ? monoTrack : 1,
    reasons: small ? ["quality"] : [],
    quality: {
      chosen,
      playing: small ? "2m" : "original",
      offered: [{ id: "2m", kbps: 2000, lines: smallHeight }],
      server_choice: "original",
    },
    original_only: false,
    subtitles: track && { track, delivery: "beside", url: subtitlesPath },
    markers: [{ kind: "intro", start_ms: 0, end_ms: introEndMs }],
    chapters: [
      { start_ms: 0, name: "Opening" },
      { start_ms: introEndMs, name: "At the roadside" },
      { start_ms: 27000, name: "The white line" },
      { start_ms: 47000, name: "On the road" },
      { start_ms: 76000, name: "Credits" },
    ],
  };
}
