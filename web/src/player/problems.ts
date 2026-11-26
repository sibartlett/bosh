// Why a work doesn't play, from the server's answer to a play request
// (specs/api.md, `POST /play`): its code and details, which the shared
// `call` leaves behind, read into the cards the player shows.
import { call, Failure } from "../api";

/** A play request refused: the server's code and details beside its words. */
export class Refusal extends Failure {
  constructor(
    status: number,
    message: string,
    readonly code: string | null,
    readonly details: Record<string, unknown>,
  ) {
    super(status, message);
  }
}

/** The answer's data, or a `Refusal` carrying the server's code and details. */
export async function askToPlay<T>(request: Promise<{ data?: T; error?: unknown; response: Response }>): Promise<T> {
  let body: unknown;
  try {
    return await call(
      request.then((answer) => {
        body = answer.error;
        return answer;
      }),
    );
  } catch (failed) {
    if (!(failed instanceof Failure)) throw failed;
    const { code, details } = (body ?? {}) as { code?: unknown; details?: unknown };
    throw new Refusal(
      failed.status,
      failed.message,
      typeof code === "string" ? code : null,
      details && typeof details === "object" ? (details as Record<string, unknown>) : {},
    );
  }
}

/** What stops it playing, as the player's cards tell it. */
export type Problem =
  /** No copy plays on this device; the server's reasons. */
  | { kind: "not-playable"; reasons: string[] }
  /** This device can't play the video as it is, and the server converts no video. */
  | { kind: "no-conversion" }
  /** Every copy is in a location that's offline. */
  | { kind: "unavailable" }
  /** It needs converting, and the transcoder isn't answering. */
  | { kind: "no-transcoder" }
  /** A limit on streams or conversions, in the server's words. */
  | { kind: "limit"; message: string }
  /** Anything else, in the server's words. */
  | { kind: "other"; message: string };

export function problemOf(error: Error): Problem {
  if (!(error instanceof Refusal)) return { kind: "other", message: error.message };
  if (error.code === "not_playable") {
    const reasons = Array.isArray(error.details.reasons) ? error.details.reasons.filter((r): r is string => typeof r === "string") : [];
    return { kind: "not-playable", reasons };
  }
  if (error.code === "limit_reached") {
    return error.details.limit === "no_video_conversion" ? { kind: "no-conversion" } : { kind: "limit", message: error.message };
  }
  if (error.code === "unavailable" && typeof error.details.why === "string") {
    const why = error.details.why;
    if (/offline/.test(why)) return { kind: "unavailable" };
    if (/transcoder|stream/.test(why)) return { kind: "no-transcoder" };
  }
  return { kind: "other", message: error.message };
}

/** The server's reasons, in words. */
export const reasonWords: Record<string, string> = {
  container: "This browser doesn't open the file's format.",
  video_codec: "This browser doesn't play the video's codec.",
  video_profile: "This browser doesn't play the video's profile.",
  video_size: "The video is larger than this browser plays.",
  frame_rate: "The video's frame rate is higher than this browser plays.",
  bit_depth: "This browser doesn't play the video's bit depth.",
  video_level: "This browser doesn't play the video's level.",
  video_bitrate: "The video's bitrate is higher than this browser plays.",
  dynamic_range: "This screen doesn't show the video's HDR, so it's converted to SDR.",
  audio_codec: "This browser doesn't play the audio's codec.",
  audio_track: "The audio chosen isn't the file's first, and this browser doesn't switch tracks.",
  not_probed: "The file hasn't been read yet.",
  several_parts: "It's in several files, joined into one stream.",
  no_streams: "This browser plays no streams the server converts.",
  asked_direct: "Played as it is, as asked.",
  asked_stream: "Streamed, as asked.",
  quality: "A lower quality was chosen.",
  lowered_network: "Lowered for your connection.",
  lowered_device: "Lowered for this device.",
  subtitle_pictures: "The subtitles are pictures and are drawn into the video.",
  subtitle_format: "This browser doesn't show the subtitles' format, so they're drawn into the video.",
  subtitles_left_out: "The subtitles chosen can't be shown here.",
};
