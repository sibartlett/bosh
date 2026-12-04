// Reading ahead (specs/playback.md#reading-ahead): as a work's page opens,
// and as its Play is pointed at, the server has the start of the file it
// would play read, from where it would start, so Play pressed soon after
// starts sooner (a NAS's disk woken, the file's index read). It starts no
// session: whatever this device plays plays on.
import { api } from "../api";
import { deviceId, deviceProfile } from "../profile";

/** What Play would play: the work, from where (left out: the place), which copy and audio. */
export interface Ahead {
  work: string;
  start_ms?: number;
  copy?: string;
  audio?: number;
  /** Left out, the profile's choice; null, none. */
  subtitles?: number | null;
}

/**
 * The same read isn't asked for again this soon. The server reads it once
 * a minute at most, but not one the transcoder put off (a playback was
 * starting): Play pointed at later asks again. A read refused (too many
 * asked) or not sent may be asked for at once.
 */
const AGAIN_MS = 10_000;
/** Reads asked for lately, by what they read: when. */
const asked = new Map<string, number>();

/** The key a read is known by. */
function keyOf(ahead: Ahead): string {
  const subtitles = ahead.subtitles === undefined ? "chosen" : (ahead.subtitles ?? "off");
  return [ahead.work, ahead.start_ms ?? "place", ahead.copy ?? "", ahead.audio ?? "", subtitles].join(" ");
}

/** Whether a read of `ahead` is asked for now, at `now` ms: not one asked for lately. Counts it. */
export function shouldAsk(ahead: Ahead, now: number): boolean {
  const key = keyOf(ahead);
  const last = asked.get(key);
  if (last !== undefined && now - last < AGAIN_MS) return false;
  for (const [other, at] of asked) if (now - at >= AGAIN_MS) asked.delete(other);
  asked.set(key, now);
  return true;
}

/** Asks the server to read ahead for `ahead`. */
export function readAhead(ahead: Ahead): void {
  if (!shouldAsk(ahead, Date.now())) return;
  const forget = () => asked.delete(keyOf(ahead));
  void api
    .POST("/api/v1/play/ahead", {
      body: {
        work: ahead.work,
        device: deviceId(),
        profile: deviceProfile(),
        start_ms: ahead.start_ms ?? null,
        copy: ahead.copy ?? null,
        audio: ahead.audio ?? null,
        ...(ahead.subtitles === undefined ? {} : { subtitles: ahead.subtitles }),
      },
    })
    .then(({ response }) => response.status === 429 && forget(), forget);
}

/** Forgets the reads asked for: for tests. */
export function forgetReads(): void {
  asked.clear();
}
