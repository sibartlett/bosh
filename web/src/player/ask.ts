// What the player asks the server to play (`POST /play`, specs/api.md): what
// the page that opened it chose, and each later request (again after a
// failure, another quality or track, a queue's entry).
import { api, Failure, noAnswer } from "../api";
import { tabId } from "../remote/socket";
import { deviceId, deviceProfile } from "../profile";
import type { QualityName } from "../quality";
import type { components } from "../schema";
import { askToPlay } from "./problems";
import { withoutRefused, type Refused } from "./refused";
import type { Receiver } from "./synchronized";
import type { Opened } from "./store";

type Decision = components["schemas"]["Decision"];

/** A play request: from where, replacing which session, at what quality, with which audio and subtitles (null: none), of which copy, and whether to make it ready beside the one playing. */
export interface Ask {
  start_ms?: number;
  replaces?: string;
  quality?: QualityName;
  audio?: number;
  /** The audio is the person's pick here, kept once the server takes it. */
  audioPicked?: boolean;
  subtitles?: number | null;
  copy?: string;
  beside?: boolean;
  /** The queue's entry it plays, autoplayed or not (specs/playback.md#the-queue). */
  entry?: string;
  autoplayed?: boolean;
  /** Played from a playlist, a collection or a show: the queue carries on with it. */
  from?: NonNullable<Opened["from"]>;
  /** The session of another player whose queue it takes, as it moved here. */
  queue_from?: string;
}

/** Whether the page that opened the player chose where to start: else the player asks. */
export function chose(opened: Opened | null): boolean {
  return !!opened && (typeof opened.start_ms === "number" || opened.resume === true);
}

/** The first request: what the page chose, or the resume point. */
export function firstAsk(opened: Opened | null): Ask {
  if (!opened) return {};
  const ask: Ask = {};
  if (typeof opened.start_ms === "number") ask.start_ms = opened.start_ms;
  if (typeof opened.copy === "string") ask.copy = opened.copy;
  if (typeof opened.audio === "number") ask.audio = opened.audio;
  if (typeof opened.subtitles === "number" || opened.subtitles === null) ask.subtitles = opened.subtitles;
  // Taken from the queue: the session it follows, so the queue carries on.
  if (typeof opened.replaces === "string") ask.replaces = opened.replaces;
  if (typeof opened.entry === "string") ask.entry = opened.entry;
  if (opened.autoplayed === true) ask.autoplayed = true;
  if (opened.from && typeof opened.from.id === "string") ask.from = opened.from;
  if (typeof opened.queue_from === "string") ask.queue_from = opened.queue_from;
  return ask;
}

/** Asks to play `work` on this device, its profile without the codecs `refused` here. */
export async function play(work: string, ask: Ask, refused: Refused, receiver?: Receiver): Promise<Decision> {
  const body = {
    work,
    device: receiver?.device ?? deviceId(),
    tab: tabId(),
    ...(receiver && { sync_ticket: receiver.plan.ticket }),
    profile: withoutRefused(deviceProfile(), refused),
    start_ms: receiver ? null : (ask.start_ms ?? null),
    replaces: ask.replaces ?? null,
    keep_previous: !!ask.beside,
    quality: ask.quality ?? null,
    copy: ask.copy ?? null,
    audio: ask.audio ?? null,
    ...(ask.entry ? { entry: ask.entry } : {}),
    ...(ask.autoplayed ? { autoplayed: true } : {}),
    ...(ask.from
      ? {
          from: {
            kind: ask.from.kind,
            id: ask.from.id,
            ...(ask.from.at === undefined ? {} : { at: ask.from.at }),
          },
        }
      : {}),
    ...(ask.queue_from ? { queue_from: ask.queue_from } : {}),
    // Left out, the subtitles chosen before; null, none.
    ...(ask.subtitles === undefined ? {} : { subtitles: ask.subtitles }),
  };
  const request = (replaces = body.replaces) => askToPlay(api.POST("/api/v1/play", { body: { ...body, replaces } }));
  const stream = await request().catch(async (error: unknown) => {
    // A ticket can recover an unplayed stream whose first answer was lost.
    if (!receiver?.active || !noAnswer(error)) throw error;
    try {
      return await request(null);
    } catch (retry) {
      // If the first request never arrived, the original stream is
      // still playing. The server requires its id for a replacement.
      if (!receiver.active || !ask.replaces || !(retry instanceof Failure && retry.status === 404)) throw retry;
      return request();
    }
  });
  receiver?.reservedStream(stream.session);
  return stream;
}
