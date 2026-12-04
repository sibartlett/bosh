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
}

/** The same read isn't asked for again this soon: the server reads it once a minute at most. */
const AGAIN_MS = 60_000;
/** Reads asked for lately, by what they read: when. */
const asked = new Map<string, number>();

/** The key a read is known by. */
function keyOf(ahead: Ahead): string {
  return [ahead.work, ahead.start_ms ?? "place", ahead.copy ?? "", ahead.audio ?? ""].join(" ");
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

/** Asks the server to read ahead for `ahead`; nothing comes of a failure. */
export function readAhead(ahead: Ahead): void {
  if (!shouldAsk(ahead, Date.now())) return;
  void api
    .POST("/api/v1/play/ahead", {
      body: {
        work: ahead.work,
        device: deviceId(),
        profile: deviceProfile(),
        start_ms: ahead.start_ms ?? null,
        copy: ahead.copy ?? null,
        audio: ahead.audio ?? null,
      },
    })
    .catch(() => undefined);
}

/** Forgets the reads asked for: for tests. */
export function forgetReads(): void {
  asked.clear();
}
