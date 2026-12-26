// Why a work doesn't play, from the server's answer to a play request
// (specs/api.md, `POST /play`): its code and details, which the shared
// `call` leaves behind, read into the cards the player shows.
import { call, Failure } from "../api";
import { i18n, t } from "../i18n";
import type { Words } from "../locales/en";
import { whyNoStreams, type NoStreams } from "../profile";

/** A play request refused: the server's code and details beside its words. */
export class Refusal extends Failure {
  constructor(
    status: number,
    message: string,
    code: string | null,
    readonly details: Record<string, unknown>,
  ) {
    super(status, message, {}, undefined, undefined, code ?? undefined);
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
  /** Only a stream would play, and this browser takes none of Bosh's: why, and the reasons it needs one. */
  | { kind: "no-streams"; why: NoStreams; reasons: string[] }
  /** This device can't play the video as it is, and the server converts no video. */
  | { kind: "no-conversion" }
  /** Every copy is in a location that's offline. */
  | { kind: "unavailable" }
  /** It needs converting, and the transcoder isn't answering. */
  | { kind: "no-transcoder" }
  /** A limit on streams or conversions, in the server's words. */
  | { kind: "limit"; message: string }
  /** Nothing the profile sees: a work it can't see, as one that doesn't exist. */
  | { kind: "nothing-here" }
  /** Anything else, in the server's words. */
  | { kind: "other"; message: string };

export function problemOf(error: Error): Problem {
  // Hidden or gone, alike: neither says which.
  if (error instanceof Failure && error.status === 404) return { kind: "nothing-here" };
  if (!(error instanceof Refusal)) return { kind: "other", message: error.message };
  if (error.code === "not_playable") {
    const reasons = Array.isArray(error.details.reasons)
      ? error.details.reasons.filter((r): r is string => typeof r === "string")
      : [];
    const why = reasons.includes("no_streams") && whyNoStreams();
    if (why) return { kind: "no-streams", why, reasons: reasons.filter((r) => r !== "no_streams") };
    return { kind: "not-playable", reasons };
  }
  if (error.code === "limit_reached") {
    return error.details.limit === "no_video_conversion"
      ? { kind: "no-conversion" }
      : { kind: "limit", message: error.message };
  }
  // `details.why` is a stable id (specs/api.md#languages): the two the
  // player has cards of its own for. Any other is in the server's words,
  // which come in the language shown.
  if (error.code === "unavailable") {
    if (error.details.why === "offline") return { kind: "unavailable" };
    if (error.details.why === "transcoder_down") return { kind: "no-transcoder" };
  }
  return { kind: "other", message: error.message };
}

/**
 * A play request the server answered as for nothing there: Nothing here,
 * unless the work is there to see, when it was the copy asked for that's
 * gone, said in the server's words.
 */
export function visible(problem: Problem, workShown: boolean, error: Error): Problem {
  return problem.kind === "nothing-here" && workShown ? { kind: "other", message: error.message } : problem;
}

/** The server's reasons, in words; something general, once, for those a newer server gives. */
export function reasonWords(reasons: string[]): string[] {
  const said = (reason: string) => (i18n.exists(`player:reasons.${reason}`) ? (reason as Reason) : "other");
  return [...new Set(reasons.map(said))].map((reason) => t(`player:reasons.${reason}`));
}

type Reason = keyof Words["player"]["reasons"];
