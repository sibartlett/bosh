// How a stream plays, in words (specs/web.md#the-player): the player's
// badge and How it plays, and Activity's cards for a session on another
// device, say it alike. A dynamic range's name is format.ts's: a work's
// page, loaded first, says it too.
import { channels, count, decimal, resolution } from "../format";
import { i18n, t } from "../i18n";
import type { components } from "../schema";

type PlayMethod = components["schemas"]["PlayMethod"];
type QualityName = components["schemas"]["QualityName"];
type Output = components["schemas"]["OutputAnswer"];

/** How a stream plays, as the server decided it (a decision, or a session's). */
export type Plays = { method: PlayMethod; output?: Output | null };

/** A codec by the name people know it by (`player:codecs`); one it doesn't name, by FFmpeg's. */
export function codecName(codec: string): string {
  const key = `player:codecs.${codec}`;
  return i18n.exists(key) ? t(key as `player:codecs.${"h264"}`) : codec;
}

/** Kilobits a second as megabits, the number alone: "12", "11.8", "0.1" for a trickle, "0" for nothing. */
export function mbpsOf(kbps: number): string {
  if (!(kbps > 0)) return count(0);
  const tenths = Math.max(0.1, Math.round(kbps / 100) / 10);
  return Number.isInteger(tenths) ? count(tenths) : decimal(tenths, 1);
}

/** Kilobits a second as a quality says them: "12 Mbps", "11.8 Mbps". */
export function mbps(kbps: number): string {
  return t("common:quality.mbps", { mbps: mbpsOf(kbps) });
}

/** A size as the qualities name it, by its lines whichever way it stands: "1080p" for a portrait 1080×1920, "480p" for 854×480. */
function lines(width?: number | null, height?: number | null): string | null {
  if (!width || !height) return resolution(width, height);
  const [long, short] = width >= height ? [width, height] : [height, width];
  const named = resolution(long, short);
  // A wide film is shorter than its class: its lines by its width, as a 16:9 picture's.
  return named === "SD" ? `${Math.max(short, Math.round((long * 9) / 16))}p` : named;
}

/**
 * How it plays, by what the stream sends where the server says it: a
 * copy the transcoder fell back to converting (its keyframes not read
 * yet) converts the video though it was decided to copy it.
 */
export function playsAs(plays: Plays): PlayMethod {
  const { method, output } = plays;
  // Played as it is, or a way of playing this client doesn't name: as it says.
  if (!output || !["remux", "audio", "transcode"].includes(method)) return method;
  if (output.video && !output.video.copied) return "transcode";
  if (output.audio && !output.audio.copied) return "audio";
  return method === "transcode" ? method : "remux";
}

/**
 * The quality playing, called `name`. A step's bitrate is the video's and
 * the sound's together, while Out says the video's own: "4 Mbps 720p, sound
 * included" beside "3.8 Mbps".
 */
export function playingWords(playing: QualityName, name: string, plays: Plays): string {
  const { video, audio } = plays.output ?? {};
  const shared = playing !== "original" && video && !video.copied && audio;
  return shared ? t("player:details.soundIncluded", { quality: name }) : name;
}

/** What a stream's video, audio and container come out as, for the Out column. */
export function outWords(plays: Plays): { video: string; audio: string; container: string } {
  if (plays.method === "direct") {
    return {
      video: t("player:details.asItIs"),
      audio: t("player:details.asItIs"),
      container: t("player:details.byteRanges"),
    };
  }
  const output = plays.output;
  // A stream that doesn't say what it sends (a live channel's): HLS, its streams unsaid.
  if (!output) return { video: "—", audio: "—", container: t("player:details.hlsLive") };
  const { video, audio } = output;
  const videoWords = !video
    ? "—"
    : video.copied
      ? t("player:details.copied")
      : [
          codecName(video.codec),
          lines(video.width, video.height),
          video.kbps ? mbps(video.kbps) : null,
          video.tone_mapped ? t("player:details.toneMapped") : null,
        ]
          .filter(Boolean)
          .join(" · ");
  const audioWords = !audio
    ? "—"
    : audio.copied
      ? t("player:details.copied")
      : [codecName(audio.codec), channels(audio.channels)].filter(Boolean).join(" · ");
  return {
    video: videoWords,
    audio: audioWords,
    container: t("player:details.hls", { segments: output.segments === "fmp4" ? "fMP4" : "TS" }),
  };
}

/**
 * How it plays in a few words, for the player's badge and Activity's: as
 * the file is, streamed with the video copied, or with the video
 * converted; and whether the audio is converted.
 */
export function modeWords(plays: Plays): string {
  const audioConverted = !!plays.output?.audio && !plays.output.audio.copied;
  switch (playsAs(plays)) {
    case "direct":
      return t("player:mode.direct");
    case "remux":
      return t("player:mode.remux");
    case "audio":
      return t("player:mode.audio");
    case "transcode":
      return audioConverted ? t("player:mode.videoAudio") : t("player:mode.video");
    default:
      // A way of playing a newer server has, this client doesn't name.
      return "";
  }
}
