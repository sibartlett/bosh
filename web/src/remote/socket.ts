// Remote control (specs/api.md#remote-control, specs/web.md#casting-and-remote-control):
// one WebSocket per open page, while someone is signed in. Through it this
// browser is a player of the account (it says hello with its name and what
// it can be told to do, reports what plays, and obeys commands) and a
// remote (it's told the account's players, and sends them commands).
//
// Small and free of React and the player's code, so the shell carries it;
// the player reports and obeys through `reportState` and `obey` once it's
// loaded. Where Play and Resume send things (`chooseTarget`) is kept per
// tab: this browser, or one of the players listed.
import { useSyncExternalStore } from "react";
import { deviceId } from "../profile";
import type { components } from "../schema";

export type Target = components["schemas"]["TargetInfo"];
export type Command = components["schemas"]["Command"];
export type TargetState = components["schemas"]["TargetState"];
type Capability = components["schemas"]["Capability"];
type ClientMessage = components["schemas"]["RemoteIn"];
type ServerMessage = components["schemas"]["RemoteOut"];
export type PlayCommand = Extract<Command, { type: "play" }>;
/** A command the player carries out: all but Play, which opens it. */
export type PlayerCommand = Exclude<Command, PlayCommand>;

/** What the web client's player can be told to do. */
export const PLAYER_CAN: Capability[] = ["play", "pause", "seek", "tracks", "stop", "volume"];
/** The close code for a sign-in that ended, or a profile that changed. */
export const SIGNED_OUT = 4401;
/** How long after the socket drops it's opened again, at first, and at most. */
export const reconnectAfter = 1000;
export const reconnectAtMost = 30_000;
/** How long a command waits for its answer. */
export const answerWithin = 10_000;
/** How often a playing player reports its place when nothing else changed. */
export const placeEvery = 5000;
/** How often a player reports at most: changes in between are sent together after. */
export const reportEvery = 250;
/** Where the tab keeps where Play goes. */
const CHOSEN_KEY = "bosh.playsOn";

export interface Remote {
  /** Whether the socket is open. */
  online: boolean;
  /** This browser's own id as a player, once the server took its hello. */
  self: string | null;
  /** The account's players and devices the profile sees, by name, but this browser. */
  targets: Target[];
  /** Where Play and Resume go: a target, or null for this browser. */
  chosen: Chosen | null;
}

/**
 * The target Play and Resume go to, as chosen: by its id, and by its
 * device, so a player that reconnects (with a new id) is the same choice.
 */
export interface Chosen {
  id: string;
  device: string | null;
  name: string;
}

function loadChosen(): Chosen | null {
  try {
    const kept = JSON.parse(sessionStorage.getItem(CHOSEN_KEY) ?? "null") as Partial<Chosen> | null;
    if (!kept || typeof kept.id !== "string" || typeof kept.name !== "string") return null;
    return { id: kept.id, device: typeof kept.device === "string" ? kept.device : null, name: kept.name };
  } catch {
    return null;
  }
}

let remote: Remote = { online: false, self: null, targets: [], chosen: loadChosen() };
/** Every target as the server listed it, this browser's own included. */
let listed: Target[] = [];
const listeners = new Set<() => void>();

function update(patch: Partial<Remote>) {
  remote = { ...remote, ...patch };
  for (const listener of listeners) listener();
}

function byName(a: Target, b: Target): number {
  return a.name.localeCompare(b.name) || a.id.localeCompare(b.id);
}

/** Puts the listing in `remote`, without this browser's own player. */
function relist(next: Target[]) {
  listed = [...next].sort(byName);
  update({ targets: listed.filter((t) => t.id !== remote.self) });
}

/** The tab's socket, and what it's waiting on. */
let socket: WebSocket | null = null;
let wanted = false;
let attempts = 0;
let reconnect: ReturnType<typeof setTimeout> | undefined;
let handlers: { onPlay: (command: PlayCommand) => void; onSignedOut: () => void } | null = null;
let nextId = 1;
const pending = new Map<number, { resolve: () => void; reject: (error: Error) => void; timer: ReturnType<typeof setTimeout> }>();

/** What the player does with a command: false when it can't now. */
type Obeyer = (command: PlayerCommand) => boolean;
let obeyer: Obeyer | null = null;

/** What this browser plays now, as the player last said. */
let state: TargetState = { playing: "idle" };
let sentKey = "";
let sentAt = 0;
/** A report held back until `reportEvery` has passed since the last. */
let held: ReturnType<typeof setTimeout> | undefined;

function send(message: ClientMessage): boolean {
  if (!socket || socket.readyState !== 1) return false;
  socket.send(JSON.stringify(message));
  return true;
}

/** The browser and system this page runs in, for people to tell players apart: "Chrome on Mac". */
export function browserName(agent: string = globalThis.navigator?.userAgent ?? ""): string {
  const browser = /Edg(e|A|iOS)?\//.test(agent)
    ? "Edge"
    : /OPR\/|Opera/.test(agent)
      ? "Opera"
      : /Firefox\/|FxiOS\//.test(agent)
        ? "Firefox"
        : /Chrome\/|CriOS\/|Chromium\//.test(agent)
          ? "Chrome"
          : /Safari\//.test(agent)
            ? "Safari"
            : "A browser";
  const system = /iPhone/.test(agent)
    ? "iPhone"
    : /iPad/.test(agent)
      ? "iPad"
      : /Android/.test(agent)
        ? "Android"
        : /CrOS/.test(agent)
          ? "ChromeOS"
          : /Mac OS X|Macintosh/.test(agent)
            ? "Mac"
            : /Windows/.test(agent)
              ? "Windows"
              : /Linux/.test(agent)
                ? "Linux"
                : null;
  return system ? `${browser} on ${system}` : browser;
}

/** A command the server refused, with its error code (`pairing_needed`, say). */
export class Refused extends Error {
  constructor(
    message: string,
    readonly code: string,
  ) {
    super(message);
  }
}

function settle(id: number, error?: Error) {
  const waiting = pending.get(id);
  if (!waiting) return;
  pending.delete(id);
  clearTimeout(waiting.timer);
  if (error) waiting.reject(error);
  else waiting.resolve();
}

function dropPending(why: string) {
  for (const id of [...pending.keys()]) settle(id, new Error(why));
}

function receive(message: ServerMessage) {
  switch (message.type) {
    case "targets":
      relist(message.targets);
      break;
    case "target":
      relist([...listed.filter((t) => t.id !== message.target.id), message.target]);
      break;
    case "target_gone":
      // The choice stays: a player that comes back on its device is it again.
      relist(listed.filter((t) => t.id !== message.id));
      break;
    case "announced":
      update({ self: message.id });
      relist(listed);
      // What plays already, said again on a new socket.
      sentKey = "";
      reportState(state);
      break;
    case "command": {
      // Answered, so the remote learns whether it was carried out.
      let ok = false;
      let why = "Nothing plays there now.";
      if (message.command.type === "play") {
        ok = !!handlers;
        handlers?.onPlay(message.command);
      } else if (obeyer) {
        ok = obeyer(message.command);
        why = "That player can't do that right now.";
      }
      send({ type: "answer", id: message.id, ok, ...(ok ? {} : { message: why }) });
      break;
    }
    case "done":
      if (typeof message.id === "number") settle(message.id);
      break;
    case "error":
      if (typeof message.id === "number") settle(message.id, new Refused(message.message, message.code));
      break;
  }
}

function open() {
  const Socket = globalThis.WebSocket;
  if (!wanted || socket || typeof Socket !== "function") return;
  const url = new URL("/api/v1/remote", globalThis.location.href);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  const ws = new Socket(url.href);
  socket = ws;
  ws.onopen = () => {
    if (socket !== ws) return;
    attempts = 0;
    update({ online: true });
    send({ type: "hello", device: deviceId(), name: browserName(), can: PLAYER_CAN });
  };
  ws.onmessage = (event: MessageEvent) => {
    if (socket !== ws || typeof event.data !== "string") return;
    try {
      receive(JSON.parse(event.data) as ServerMessage);
    } catch {
      // A message this client can't read is left.
    }
  };
  ws.onclose = (event: CloseEvent) => {
    if (socket !== ws) return;
    socket = null;
    listed = [];
    update({ online: false, self: null, targets: [] });
    dropPending("Lost the connection to the server. Try again.");
    clearTimeout(held);
    held = undefined;
    if (!wanted) return;
    // A sign-in that ended goes to sign-in; a profile that changed
    // connects again as the new one.
    if (event.code === SIGNED_OUT) handlers?.onSignedOut();
    const wait = Math.min(reconnectAtMost, reconnectAfter * 2 ** attempts);
    attempts += 1;
    reconnect = setTimeout(open, wait);
  };
}

/**
 * Opens the socket while someone's signed in, until the function it gives
 * back is called: `onPlay` plays a work here when a remote says so, and
 * `onSignedOut` is told when the server closed it for the sign-in.
 */
export function startRemote(given: { onPlay: (command: PlayCommand) => void; onSignedOut: () => void }): () => void {
  handlers = given;
  wanted = true;
  attempts = 0;
  open();
  return () => {
    wanted = false;
    handlers = null;
    clearTimeout(reconnect);
    const ws = socket;
    socket = null;
    ws?.close(1000);
    listed = [];
    dropPending("Lost the connection to the server. Try again.");
    update({ online: false, self: null, targets: [] });
  };
}

/** Sends `command` to `target`: settles once the server says it reached it, or why not. */
export function sendCommand(target: string, command: Command): Promise<void> {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    if (!send({ type: "command", id, target, command })) {
      reject(new Error("Can't reach the server. Check that it's running, then try again."));
      return;
    }
    const timer = setTimeout(() => settle(id, new Error("The player didn't answer. Try again.")), answerWithin);
    pending.set(id, { resolve, reject, timer });
  });
}

/**
 * The player says what plays: sent when it changes, and while it plays
 * every few seconds for its place.
 */
export function reportState(next: TargetState) {
  state = next;
  if (!remote.self) return;
  // While it plays the place moves by itself: it's sent every few seconds.
  // Paused, a place that moved is a seek, sent soon.
  const playing = next.playing === "playing" || next.playing === "buffering";
  const key = JSON.stringify({ ...next, position_ms: playing ? undefined : next.position_ms });
  const now = Date.now();
  if (key === sentKey && !(playing && now - sentAt >= placeEvery)) return;
  // Not more often than every `reportEvery`: a burst (a held arrow key)
  // is sent as its last state once it's due.
  if (held !== undefined) return;
  const wait = sentAt + reportEvery - now;
  if (wait > 0) {
    held = setTimeout(() => {
      held = undefined;
      reportState(state);
    }, wait);
    return;
  }
  if (send({ type: "state", state: next })) {
    sentKey = key;
    sentAt = now;
  }
}

/** The player obeys commands with `run` until the function it gives back is called. */
export function obey(run: Obeyer): () => void {
  obeyer = run;
  return () => {
    if (obeyer === run) obeyer = null;
  };
}

/** Where Play and Resume go from now on: a target, or null for this browser. */
export function chooseTarget(target: Target | null) {
  const chosen = target ? { id: target.id, device: target.device ?? null, name: target.name } : null;
  try {
    if (chosen) sessionStorage.setItem(CHOSEN_KEY, JSON.stringify(chosen));
    else sessionStorage.removeItem(CHOSEN_KEY);
  } catch {
    // Kept for this page only.
  }
  update({ chosen });
}

/**
 * The target Play and Resume go to now, while it's listed and reachable:
 * the one chosen, or the player on its device since it reconnected. Null
 * for this browser, or while the one chosen isn't there (`away`).
 */
export function playsOn(of: Remote = remote): Target | null {
  const target = listedChosen(of);
  return target?.reachable ? target : null;
}

/** The target chosen as listed now, by its id or its device, reachable or not. */
function listedChosen(of: Remote): Target | undefined {
  const chosen = of.chosen;
  if (!chosen) return undefined;
  const byId = of.targets.find((t) => t.id === chosen.id);
  if (byId || !chosen.device) return byId;
  // Reconnected with a new id: its device's player, one on this profile
  // first (the device may have a tab on another too).
  const onDevice = of.targets.filter((t) => t.kind === "player" && t.device === chosen.device);
  return onDevice.find((t) => t.reachable) ?? onDevice[0];
}

/**
 * Why Play can't go to the target chosen, said by its name, while it isn't
 * there (closed, or reconnecting) or is on another profile; else null.
 */
export function away(of: Remote = remote): string | null {
  const chosen = of.chosen;
  if (!chosen || playsOn(of)) return null;
  return listedChosen(of)
    ? `${chosen.name} is on another profile. Switch it to this profile to play there, or choose This browser.`
    : `${chosen.name} isn't open right now. Open Bosh there, or choose This browser.`;
}

/** The name of the target chosen, while Play can't go there; else null. */
export function awayName(of: Remote = remote): string | null {
  return of.chosen && !playsOn(of) ? of.chosen.name : null;
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

export function useRemote(): Remote {
  return useSyncExternalStore(
    subscribe,
    () => remote,
    () => remote,
  );
}

/** Starts afresh, as a newly loaded page would: for tests. */
export function forgetRemote() {
  wanted = false;
  handlers = null;
  clearTimeout(reconnect);
  socket = null;
  obeyer = null;
  listed = [];
  state = { playing: "idle" };
  sentKey = "";
  sentAt = 0;
  clearTimeout(held);
  held = undefined;
  dropPending("Forgotten.");
  try {
    sessionStorage.removeItem(CHOSEN_KEY);
  } catch {
    // Nothing kept.
  }
  remote = { online: false, self: null, targets: [], chosen: null };
}
