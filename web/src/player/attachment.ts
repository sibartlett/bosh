// The active element stays mounted across a change of clock owner.
// None of these capabilities survive a reload.
import type { components } from "../schema";
import type { Handle } from "./media";
import { sampleOffset } from "./serverClock";
import type { Receiver } from "./synchronized";
import { followHere } from "./store";

type Plan = components["schemas"]["SyncPlan"];
type Query = Extract<components["schemas"]["RemoteOut"], { type: "sample" }>;
interface Source {
  handle: Handle;
  playback: string;
  copy: string;
  changing: () => boolean;
  lifetime: AbortController;
  changed: number;
  muted: () => void;
  sampled?: number;
  declined?: string;
  offset?: number;
}

let active: Source | undefined;
let interrupted: { source: Source; receiver: Receiver; paused: boolean; acted?: boolean; sought?: boolean } | undefined;

// Only a seek through the controls or a native seek outside our own
// positioning can move peers. A local buffer recovery cannot.
export function localSeek(playback: string) {
  if (interrupted?.source.playback !== playback) return false;
  interrupted.sought = true;
  return true;
}

// The element may already have paused for a hold when the socket
// dropped. A queued event for that same state is not a viewer action.
export function localPause(video: HTMLVideoElement, paused: boolean) {
  if (!interrupted || interrupted.source.handle.video !== video || interrupted.paused === paused) return;
  interrupted.paused = paused;
  interrupted.acted = true;
}

export function playingHere(handle: Handle, playback: string, copy: string, changing = () => false, muted = () => {}) {
  const source: Source = { handle, playback, copy, changing, muted, lifetime: new AbortController(), changed: 0 };
  active = source;
  const changed = (event: Event) => {
    source.changed++;
    if (event.type === "play" || event.type === "pause") localPause(handle.video, handle.video.paused);
  };
  const events = ["pause", "play", "seeking", "waiting", "ended", "error"];
  for (const event of events) handle.video.addEventListener(event, changed);
  return () => {
    for (const event of events) handle.video.removeEventListener(event, changed);
    source.lifetime.abort();
    if (active === source) active = undefined;
    if (interrupted?.source === source) interrupted = undefined;
  };
}

function moving({ video }: Handle) {
  return (
    !video.paused &&
    !video.seeking &&
    !video.ended &&
    !video.error &&
    video.playbackRate === 1 &&
    video.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA
  );
}

export async function sample(query: Query, clock = sampleOffset) {
  const source = active;
  if (
    !source ||
    source.changing() ||
    source.playback !== query.playback ||
    source.copy !== query.copy ||
    !moving(source.handle)
  )
    return;
  const { handle, changed } = source;
  const from = handle.position();
  const start = performance.now();
  const [offset] = await Promise.all([
    clock(source.lifetime.signal),
    new Promise((resolve) => setTimeout(resolve, 150)),
  ]);
  const at = performance.now();
  const position = handle.position();
  if (
    offset === null ||
    active !== source ||
    source.changing() ||
    changed !== source.changed ||
    !moving(handle) ||
    position <= from ||
    Math.abs(position - from - (at - start)) > 100
  )
    return;
  source.sampled = changed;
  source.offset = offset;
  return { ...query, at_ms: Math.round(at + offset), position_ms: Math.round(position) };
}

export function attach(receiver: Receiver) {
  const source = active;
  if (!source || source.playback !== receiver.plan.attached) return false;
  const returning = interrupted?.source === source && interrupted.receiver.plan.ticket === receiver.plan.ticket;
  if (!returning && (source.changing() || source.sampled !== source.changed || !moving(source.handle))) {
    source.declined = receiver.plan.ticket;
    return false;
  }
  if (!followHere(undefined, receiver)) return false;
  const before = returning ? interrupted : undefined;
  const pause =
    !!before && (before.acted || !before.paused) && source.handle.video.paused && receiver.plan.mode !== "pause";
  // The viewer may have watched several more seconds since seeking.
  const seek = before?.sought ? Math.round(source.handle.position()) : undefined;
  interrupted = undefined;
  source.sampled = undefined;
  source.declined = undefined;
  // A returning player already in motion sends a fresh reading first.
  // The clock can then correct only that player if it fell behind.
  const keepPlaying =
    receiver.plan.mode === "play" && (returning ? moving(source.handle) : receiver.plan.revision === 1);
  receiver.attach(source.handle, source.playback, source.muted, keepPlaying || pause || seek !== undefined);
  if (pause || seek !== undefined) {
    // Apply local controls only after recovering this exact ticket.
    void (async () => {
      if (pause) await receiver.control({ action: "pause" });
      if (seek !== undefined && receiver.active) await receiver.control({ action: "seek", position_ms: seek });
    })().catch(() => receiver.retryPlan());
  }
  return true;
}

export function interrupt(receiver: Receiver) {
  const source = active;
  if (!source || receiver.plan.attached !== source.playback) return false;
  if (!followHere(receiver, undefined)) return false;
  interrupted = { source, receiver, paused: source.handle.video.paused };
  receiver.close(true);
  return true;
}

export function reconnect() {
  if (!interrupted || interrupted.source !== active) return;
  return {
    type: "reconnect" as const,
    ticket: interrupted.receiver.plan.ticket,
    playback: interrupted.source.playback,
    work: interrupted.receiver.plan.work,
  };
}

export function expired(ticket: string, playback: string) {
  if (interrupted?.receiver.plan.ticket !== ticket || interrupted.source.playback !== playback) return;
  interrupted.source.handle.video.pause();
  interrupted = undefined;
}

export function release(plan: Plan, receiver?: Receiver) {
  const source = active;
  if (!source || source.playback !== plan.attached) return;
  if (source.declined && source.declined === plan.ticket) {
    source.declined = undefined;
    source.handle.report?.();
    return;
  }
  if (interrupted?.receiver.plan.ticket === plan.ticket && interrupted) {
    const before = interrupted;
    interrupted = undefined;
    if (before.source !== source || before.sought || before.acted || before.paused !== source.handle.video.paused)
      return;
    receiver = before.receiver;
  } else {
    if (!receiver || receiver.plan.ticket !== plan.ticket || !followHere(receiver, undefined)) return;
    receiver.close(true);
  }
  const { video, position, seek } = source.handle;
  video.playbackRate = 1;
  if (!receiver.held() && plan.revision <= receiver.plan.revision + 1) return;
  const playing = plan.mode === "play";
  const elapsed =
    playing && source.offset !== undefined ? Math.max(0, performance.now() + source.offset - plan.at_ms) : 0;
  const target = Math.round(plan.position_ms + elapsed);
  if (Math.abs(position() - target) > 100) seek(target);
  if (playing && video.paused) void video.play()?.catch(() => {});
  if (!playing && !video.paused) video.pause();
}
