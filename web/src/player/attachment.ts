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
  changed: number;
  sampled?: number;
  offset?: number;
}

let active: Source | undefined;
let interrupted:
  { source: Source; ticket: string; work: string; changed: number; held: boolean; revision: number } | undefined;

export function playingHere(handle: Handle, playback: string, copy: string, changing = () => false) {
  const source: Source = { handle, playback, copy, changing, changed: 0 };
  active = source;
  const changed = () => source.changed++;
  const events = ["pause", "play", "seeking", "waiting", "ended", "error"];
  for (const event of events) handle.video.addEventListener(event, changed);
  return () => {
    for (const event of events) handle.video.removeEventListener(event, changed);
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
    clock(new AbortController().signal),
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
  const returning = interrupted?.source === source && interrupted.ticket === receiver.plan.ticket;
  if (!returning && (source.changing() || source.sampled !== source.changed || !moving(source.handle))) return false;
  if (!followHere(undefined, receiver)) return false;
  interrupted = undefined;
  source.sampled = undefined;
  // A returning player already in motion sends a fresh reading first.
  // The clock can then correct only that player if it fell behind.
  const keepPlaying =
    receiver.plan.mode === "play" && (returning ? moving(source.handle) : receiver.plan.revision === 1);
  receiver.attach(source.handle, source.playback, () => {}, keepPlaying);
  return true;
}

export function interrupt(receiver: Receiver) {
  const source = active;
  if (!source || receiver.plan.attached !== source.playback) return false;
  if (!followHere(receiver, undefined)) return false;
  interrupted = {
    source,
    ticket: receiver.plan.ticket,
    work: receiver.plan.work,
    changed: source.changed,
    held: receiver.held(),
    revision: receiver.plan.revision,
  };
  receiver.close(true);
  return true;
}

export function reconnect() {
  if (!interrupted || interrupted.source !== active) return;
  return {
    type: "reconnect" as const,
    ticket: interrupted.ticket,
    playback: interrupted.source.playback,
    work: interrupted.work,
  };
}

export function expired(ticket: string, playback: string) {
  if (interrupted?.ticket !== ticket || interrupted.source.playback !== playback) return;
  interrupted.source.handle.video.pause();
  interrupted = undefined;
}

export function release(plan: Plan, receiver?: Receiver) {
  const source = active;
  if (!source || source.playback !== plan.attached) return;
  let held: boolean;
  if (interrupted?.ticket === plan.ticket && interrupted) {
    const before = interrupted;
    interrupted = undefined;
    if (before.source !== source || before.changed !== source.changed) return;
    held = before.held || plan.revision > before.revision + 1;
  } else {
    if (!receiver || receiver.plan.ticket !== plan.ticket || !followHere(receiver, undefined)) return;
    held = receiver.held() || plan.revision > receiver.plan.revision + 1;
    receiver.close(true);
  }
  const { video, position, seek } = source.handle;
  video.playbackRate = 1;
  if (!held) return;
  const playing = plan.mode === "play";
  const elapsed =
    playing && source.offset !== undefined ? Math.max(0, performance.now() + source.offset - plan.at_ms) : 0;
  const target = Math.round(plan.position_ms + elapsed);
  if (Math.abs(position() - target) > 100) seek(target);
  if (playing && video.paused) void video.play()?.catch(() => {});
  if (!playing && !video.paused) video.pause();
}
