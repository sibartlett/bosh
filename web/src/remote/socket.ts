// Remote control (specs/api.md#remote-control, specs/web.md#casting-and-remote-control):
// one WebSocket per open page, while someone is signed in. Through it this
// browser is a player of the account (it says hello with its tab, its
// browser and system as codes, and what it can be told to do, reports what
// plays, and obeys commands) and a remote (it's told the account's players,
// and sends them commands). Names and reasons go as codes, worded where
// they're shown, in that reader's language.
//
// Small and free of React and the player's code, so the shell carries it;
// the player reports and obeys through `reportState` and `obey` once it's
// loaded. Where Play and Resume send things (`chooseTarget`) is kept per
// tab: this browser, or one of the players listed.
//
// The server lists a browser's tabs as one player, by the browser's id,
// and sends its commands to its tab that plays, else the one focused or
// shown last: each tab says when it's focused or shown (`focus`), which
// is when the browser was last used, kept in its record on the server.
import { supportsLiveSync } from "../profile";
import { useSyncExternalStore } from "react";
import { hearWhoItIs, noteIfMovedOn, profileNow, SWITCHED } from "../askedAs";
import { locale, t } from "../i18n";
import { deviceId, newUuid } from "../profile";
import type { Selection } from "./groups";
import type { components } from "../schema";

export type Target = components["schemas"]["TargetInfo"];
export type Command = components["schemas"]["Command"];
export type TargetState = components["schemas"]["TargetState"];
type Capability = components["schemas"]["Capability"];
type ClientMessage = components["schemas"]["RemoteIn"];
type ServerMessage = components["schemas"]["RemoteOut"];
type Browser = components["schemas"]["Browser"];
type System = components["schemas"]["System"];
/** Why this player didn't carry a command out, as a code the remote words. */
type Reason = components["schemas"]["Reason"];
export type PlayCommand = Extract<Command, { type: "play" }>;
/** A command the player carries out: all but Play, which opens it. */
export type PlayerCommand = Exclude<Command, PlayCommand>;

/** What the web client's player can be told to do. */
export const PLAYER_CAN: Capability[] = ["play", "pause", "seek", "tracks", "stop", "volume"];
/** The close code for a sign-in that ended. */
export const SIGNED_OUT = 4401;
/** The close code for a socket another of the same tab took the place of: a duplicated tab's. */
export const REPLACED = 4409;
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
/** Where the tab keeps its own id, so its player keeps its id as it reconnects. */
const TAB_KEY = "bosh.tab";
/** Whether this tab is in front: shown, and its window focused (`focus`), or either. */
function inFront(focus = false): boolean {
  const doc = globalThis.document;
  return doc?.visibilityState === "visible" && (!focus || (doc.hasFocus?.() ?? true));
}

let tab: string | null = null;

/** The tab's own id: kept while it's open, made afresh with `fresh` (a duplicated tab's copy). */
export function tabId(fresh = false): string {
  if (tab && !fresh) return tab;
  try {
    const kept = fresh ? null : sessionStorage.getItem(TAB_KEY);
    tab = kept && /^[0-9a-f-]{36}$/i.test(kept) ? kept : newUuid();
    sessionStorage.setItem(TAB_KEY, tab);
  } catch {
    tab ??= newUuid();
  }
  return tab;
}

export interface Remote {
  /** Whether the socket is open. */
  online: boolean;
  /** Whether the server listed the account's players on it yet: until then, `targets` isn't known. */
  listed: boolean;
  /** This browser's own id as a player, once the server took its hello. */
  self: string | null;
  /** The account's players and devices the profile sees, by name, but this browser. */
  targets: Target[];
  /** This browser as listed while another of its tabs plays and this one doesn't: its controls reach that tab. */
  elsewhere: Target | null;
  /** Where Play goes: a target, or null for this browser. */
  chosen: Chosen | null;
  /** Confirmed for on-demand video only. Never restored from storage. */
  group?: Selection;
  /** Only an explicit choice moves a playing title. Saving an edit never does. */
  groupPick?: number;
  /** Starts can supersede one another without changing the destination.
   * Retain the latest token after settlement so older answers stay inert. */
  groupLaunch?: symbol;
  /** This browser's player, including the queue version other remotes see. */
  own?: Target;
}

/**
 * The target Play goes to, as chosen: by its id, and by its
 * device, so a browser is the same choice whichever of its tabs is open.
 */
export interface Chosen {
  id: string;
  device: string | null;
  name: string;
  /** Chosen as a channel moved there: a title that plays here stays. */
  channel?: boolean;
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

const disconnected = {
  online: false,
  listed: false,
  self: null,
  targets: [],
  elsewhere: null,
  own: undefined,
  group: undefined,
};
let remote: Remote = { ...disconnected, chosen: loadChosen() };
/** Every target as the server listed it, this browser's own included. */
let listed: Target[] = [];
const listeners = new Set<() => void>();

function update(patch: Partial<Remote>) {
  remote = { ...remote, ...patch };
  for (const listener of listeners) listener();
}

function byName(a: Target, b: Target): number {
  return a.name.localeCompare(b.name, locale()) || a.id.localeCompare(b.id);
}

/** Puts the listing in `remote`, without this browser's own player. */
function relist(next: Target[]) {
  listed = next.map(worded).sort(byName);
  const own = listed.find((t) => t.id === remote.self);
  update({
    listed: true,
    targets: listed.filter((t) => t.id !== remote.self),
    elsewhere: own && own.state.playing !== "idle" && state.playing === "idle" ? own : null,
    own,
  });
}

let localCommand: ((target: string, command: Command) => Promise<void>) | undefined;

/** Supplies devices and a command handler for a client running without a remote socket. */
export function setLocalTargets(targets: Target[], command: (target: string, command: Command) => Promise<void>) {
  localCommand = command;
  update({ online: true });
  relist(targets);
}

/** The tab's socket, and what it's waiting on. */
let socket: WebSocket | null = null;
let wanted = false;
let attempts = 0;
let reconnect: ReturnType<typeof setTimeout> | undefined;
let handlers: Handlers | null = null;

interface Handlers {
  /** The account signed in: the socket is its, and starts again for another. */
  account: string;
  /** Plays a work here, as a remote said. */
  onPlay: (command: PlayCommand) => void;
  onSynchronized?: (work: string, ordinary?: boolean, channel?: boolean) => void;
  /** The server closed the socket for the sign-in. */
  onSignedOut: () => void;
  /**
   * The session switched profile, in another tab or this one: the socket
   * stays, as the new profile. Settles once taken up, true when it was
   * another profile than the one shown (what played here stopped).
   */
  onProfile: () => Promise<boolean>;
}

/**
 * How far ahead of this page's clock the socket's recent messages' `at_ms`
 * were, by when each came (a player is sent the clock every 30 seconds): the
 * most, of those of the last `aheadKept`, is its quickest, so a command that came later than that by its `within_ms`
 * came too late to carry out. Only recent ones count, so the two clocks
 * drifting apart (a server that slept) never makes every command late.
 */
let aheads: { ahead: number; at: number }[] = [];
const aheadKept = 2 * 60_000;
/** How far behind the quickest a `clock` may come before the clocks start afresh. */
const clockJump = 10_000;

/** Notes a message `ahead` of this page's clock, and gives the quickest recent one's. */
function quickest(ahead: number, at: number): number {
  aheads = [...aheads.filter((a) => at - a.at < aheadKept).slice(-63), { ahead, at }];
  return Math.max(...aheads.map((a) => a.ahead));
}
let nextId = 1;
const pending = new Map<
  number,
  {
    resolve: () => void;
    reject: (error: Error) => void;
    timer: ReturnType<typeof setTimeout>;
    /** Whose command it is. */
    profile: string | null;
  }
>();

/** What the player does with a command: false when it can't now. */
type Obeyer = (command: PlayerCommand) => boolean;
let obeyer: Obeyer | null = null;

/** What this browser plays now, as the player last said. */
let state: TargetState = { playing: "idle" };
/** Switches of profile not yet taken up here: what plays is said to be idle meanwhile. */
let hushes = 0;
/** How many times the page started afresh (`forgetRemote`): a switch taken up after it is forgotten. */
let generation = 0;
let sentKey = "";
let sentAt = 0;
/** A report held back until `reportEvery` has passed since the last. */
let held: ReturnType<typeof setTimeout> | undefined;

function send(message: ClientMessage): boolean {
  if (!socket || socket.readyState !== 1) return false;
  socket.send(JSON.stringify(message));
  return true;
}

/** The browser and system this page runs in, as codes, for people to tell players apart. */
export function browserCodes(agent: string = globalThis.navigator?.userAgent ?? ""): {
  browser?: Browser;
  system?: System;
} {
  const browser: Browser | undefined = /Edg(e|A|iOS)?\//.test(agent)
    ? "edge"
    : /OPR\/|Opera/.test(agent)
      ? "opera"
      : /Firefox\/|FxiOS\//.test(agent)
        ? "firefox"
        : /Chrome\/|CriOS\/|Chromium\//.test(agent)
          ? "chrome"
          : /Safari\//.test(agent)
            ? "safari"
            : undefined;
  const system: System | undefined = /iPhone/.test(agent)
    ? "iphone"
    : /iPad/.test(agent)
      ? "ipad"
      : /Android/.test(agent)
        ? "android"
        : /CrOS/.test(agent)
          ? "chromeos"
          : /Mac OS X|Macintosh/.test(agent)
            ? "mac"
            : /Windows/.test(agent)
              ? "windows"
              : /Linux/.test(agent)
                ? "linux"
                : undefined;
  return { ...(browser ? { browser } : {}), ...(system ? { system } : {}) };
}

/** A player's name from its codes, in this page's language: "Chrome on Mac". */
export function wordedName(codes: { browser?: Browser | null; system?: System | null }): string {
  const browser = codes.browser ? t(`remote:browser.${codes.browser}`) : t("remote:aBrowser");
  return codes.system ? t("remote:browserOn", { browser, system: t(`remote:system.${codes.system}`) }) : browser;
}

/** A target as this page shows it: a player named by its codes is named in this page's language. */
function worded(target: Target): Target {
  return target.browser || target.system ? { ...target, name: wordedName(target) } : target;
}

/** A command the server refused, with its error code (`pairing_needed`, say) and, where it gives one, the reason. */
export class Refused extends Error {
  constructor(
    message: string,
    readonly code: string,
    readonly reason?: string,
  ) {
    super(message);
  }
}

/** Whether a Play or a cast failed only as this profile stopped it before it played. */
export function stoppedFirst(failed: unknown): boolean {
  const { code, reason } = Object(failed) as Partial<Refused>;
  return code === "cast_failed" && reason === "stopped";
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

/** Older media elements can expose a read-only rate or playhead. */
export function canSynchronize() {
  try {
    const video = document.createElement("video");
    video.playbackRate = 1.05;
    video.currentTime = 1;
    return video.playbackRate === 1.05 && video.currentTime === 1 && typeof performance.now === "function";
  } catch {
    return false;
  }
}

let link: ReturnType<typeof import("./synchronized").connectPlayer> | undefined;
let connection = 0;
let announcedDevice: string | undefined;
let socketProfile: string | null = null;
let checkingProfile: ReturnType<typeof setTimeout> | undefined;
let nextPlan: Extract<ServerMessage, { type: "sync" }> | undefined;
function disconnectPlayer(transportLoss = false) {
  connection++;
  clearTimeout(checkingProfile);
  nextPlan = undefined;
  link?.close(transportLoss);
  link = undefined;
}

function deliverPlan() {
  if (hushes || !nextPlan || profileNow() !== socketProfile) return;
  const plan = nextPlan;
  nextPlan = undefined;
  receive(plan);
}

function receive(message: ServerMessage) {
  switch (message.type) {
    case "sample": {
      const at = connection;
      if (!hushes && socketProfile === profileNow() && announcedDevice)
        void import("../player/attachment").then(async ({ sample }) => {
          const reading = await sample(message);
          if (at === connection && !hushes && socketProfile === profileNow()) send(reading ?? message);
        });
      break;
    }
    case "detached":
      void import("../player/attachment").then(({ expired }) => expired(message.ticket, message.playback));
      break;
    case "sync": {
      const show = handlers?.onSynchronized;
      const device = announcedDevice;
      if (!show || !device) return;
      if (hushes || socketProfile !== profileNow()) {
        nextPlan = message;
        return;
      }
      const at = connection;
      if (link) link.receive(message.plan);
      else
        void import("./synchronized")
          .then(({ connectPlayer }) => {
            if (at !== connection || socketProfile !== profileNow()) return;
            link ??= connectPlayer(
              device,
              (reading) => {
                if (at === connection) send({ type: "sync", reading });
              },
              show,
              (session, ticket, playback) => {
                if (at === connection) send({ type: "decline", session, ticket, playback });
              },
            );
            link.receive(message.plan);
          })
          .catch(() => {
            if (at === connection) socket?.close();
          });
      break;
    }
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
    case "clock": {
      if (!Number.isFinite(message.at_ms)) break;
      const ahead = message.at_ms - performance.now();
      // Far behind the quickest (the server slept, its clock with it): the
      // clocks start afresh rather than every command coming late.
      if (aheads.length && Math.max(...aheads.map((a) => a.ahead)) - ahead > clockJump) aheads = [];
      quickest(ahead, performance.now());
      break;
    }
    case "profile": {
      update({ group: undefined, own: undefined, targets: [], elsewhere: null });
      disconnectPlayer();
      socketProfile = message.profile;
      // The new profile's targets follow. Until it's known whether this
      // page took the switch up already (one made here) or not (another
      // tab's), this player says it's idle, never telling the new
      // profile's remotes the title the one before plays. Another profile:
      // what played here stopped, and idle it stays.
      hushes += 1;
      sentKey = "";
      reportState(state);
      const of = generation;
      const settled = (other: boolean) => {
        // Settled after the page started afresh (tests): nothing of it is left to settle.
        if (of !== generation) return;
        hushes -= 1;
        deliverPlan();
        if (other) state = { playing: "idle" };
        sentKey = "";
        reportState(state);
      };
      if (handlers) handlers.onProfile().then(settled, () => settled(false));
      else settled(false);
      break;
    }
    case "announced":
      if (announcedDevice) {
        const at = connection;
        void import("../player/attachment").then(({ reconnect }) => {
          const request = reconnect();
          if (request && at === connection && socketProfile === profileNow()) send(request);
        });
      }
      if (Number.isFinite(message.at_ms)) quickest(message.at_ms - performance.now(), performance.now());
      update({ self: message.id });
      relist(listed);
      // Connecting again, a window only shown doesn't take the browser's commands.
      if (inFront(true)) focused();
      // What plays already, said again on a new socket.
      sentKey = "";
      reportState(state);
      break;
    case "command": {
      // Answered, so the remote learns whether it was carried out; one that
      // came after its sender stopped waiting isn't.
      const now = performance.now();
      const ahead = message.at_ms - now;
      const late = Number.isFinite(ahead) && Number.isFinite(message.within_ms) ? quickest(ahead, now) - ahead : 0;
      let ok = false;
      let reason: Reason = "nothing_plays";
      if (late >= message.within_ms) {
        reason = "too_late";
      } else if (message.command.type === "play") {
        ok = !!handlers;
        handlers?.onPlay(message.command);
      } else if (obeyer) {
        ok = obeyer(message.command);
        reason = "cant_now";
      }
      send({ type: "answer", id: message.id, ok, ...(ok ? {} : { reason }) });
      break;
    }
    case "done":
      if (typeof message.id === "number") settle(message.id);
      break;
    case "error":
      // This page hasn't heard of a switch yet, or couldn't ask who's signed in when it did.
      if (message.code === SWITCHED) {
        const { id } = message;
        const whose = typeof id === "number" ? pending.get(id)?.profile : undefined;
        void hearWhoItIs().then(() => {
          noteIfMovedOn(whose);
          if (typeof id === "number") settle(id, new Refused(t("server.switched"), SWITCHED));
        });
        break;
      }
      if (typeof message.id === "number")
        settle(message.id, new Refused(message.message, message.code, message.reason ?? undefined));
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
  aheads = [];
  ws.onopen = () => {
    if (socket !== ws) return;
    attempts = 0;
    update({ online: true });
    const device = deviceId();
    socketProfile = profileNow();
    announcedDevice = handlers?.onSynchronized && canSynchronize() ? device : undefined;
    send({
      type: "hello",
      device,
      tab: tabId(),
      ...browserCodes(),
      can: PLAYER_CAN,
      synchronized: !!announcedDevice,
      attachment: !!announcedDevice,
      live_sync: !!announcedDevice && supportsLiveSync(),
      screen_height: Math.round((globalThis.screen?.height ?? 0) * (globalThis.devicePixelRatio || 1)) || undefined,
    });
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
    disconnectPlayer(event.code !== SIGNED_OUT && event.code !== REPLACED);
    socket = null;
    listed = [];
    update({ ...disconnected, group: event.code === SIGNED_OUT ? undefined : remote.group });
    dropPending(t("remote:lostConnection"));
    clearTimeout(held);
    held = undefined;
    if (!wanted) return;
    // A sign-in that ended goes to sign-in. A duplicated tab's copy, whose
    // first socket took its place, connects again as a tab of its own.
    if (event.code === SIGNED_OUT) handlers?.onSignedOut();
    if (event.code === REPLACED) tabId(true);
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
export function startRemote(given: Handlers): () => void {
  handlers = given;
  wanted = true;
  attempts = 0;
  open();
  // This tab in front: of the browser's tabs, the one its commands go to while none plays.
  const onFront = () => {
    if (inFront()) focused();
  };
  globalThis.addEventListener?.("focus", onFront);
  globalThis.document?.addEventListener?.("visibilitychange", onFront);
  return () => {
    globalThis.removeEventListener?.("focus", onFront);
    globalThis.document?.removeEventListener?.("visibilitychange", onFront);
    wanted = false;
    handlers = null;
    clearTimeout(reconnect);
    const ws = socket;
    disconnectPlayer();
    socket = null;
    ws?.close(1000);
    listed = [];
    dropPending(t("remote:lostConnection"));
    update(disconnected);
  };
}

/** When this tab last told the server it came to the front, by `Date.now()`. */
let focusSaid = 0;

/** This tab came to the front: the browser is used now, and the server told (once for a focus and a show together). */
function focused() {
  const now = Date.now();
  if (now - focusSaid < 500) return;
  if (send({ type: "focus" })) focusSaid = now;
}

/**
 * This page switched profile: the server switches its socket in place once
 * it checks the sign-in, which this asks it to do now.
 */
export function profileSwitched() {
  if (remote.group) update({ group: undefined });
  // A switch we learned through the socket already cleared the old
  // player. Keep plans sent for its new profile during the /me refresh.
  if (socketProfile === profileNow()) {
    deliverPlan();
    send({ type: "check" });
    return;
  }
  disconnectPlayer();
  if (!send({ type: "check" })) return;
  // The socket normally confirms the switch in place. A reconnect
  // ahead of /me may already be on the new profile, in which case
  // there is no confirmation. Start fresh rather than guessing.
  const ws = socket;
  checkingProfile = setTimeout(() => {
    if (ws === socket && socketProfile !== profileNow()) ws?.close();
  }, answerWithin);
}

/** How many times this page asked a target to play something. */
const plays = new Map<string, number>();

/** Notes that this page asks `target` to play something: which time it is, for a Stop of that one alone. */
export function notePlay(target: string): number {
  const turn = (plays.get(target) ?? 0) + 1;
  plays.set(target, turn);
  return turn;
}

/** Which time `target` was last asked. */
export function lastPlay(target: string): number {
  return plays.get(target) ?? 0;
}

/** Sends `command` to `target`: settles once the server says it reached it, or why not. */
export function sendCommand(target: string, command: Command): Promise<void> {
  if (command.type === "play") notePlay(target);
  if (localCommand) return localCommand(target, command);
  const id = nextId++;
  const profile = profileNow();
  return new Promise((resolve, reject) => {
    if (!send({ type: "command", id, target, command, profile: profile ?? undefined })) {
      reject(new Error(t("server.unreachable")));
      return;
    }
    const timer = setTimeout(() => settle(id, new Error(t("remote:noAnswer"))), answerWithin);
    pending.set(id, { resolve, reject, timer, profile });
  });
}

/**
 * The player says what plays: sent when it changes, and while it plays
 * every few seconds for its place.
 */
export function reportState(given: TargetState) {
  const was = state.playing;
  state = given;
  // Started or stopped here: this browser's row is this tab's until the
  // server lists it again, so nothing is said to play elsewhere meanwhile.
  if ((was === "idle") !== (given.playing === "idle")) update({ elsewhere: null });
  if (!remote.self) return;
  // A switch of profile not yet taken up: idle, as said there.
  const next: TargetState = hushes > 0 ? { playing: "idle" } : given;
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

/** Where Play goes from now on: a target, or null for this browser. `channel`: a channel's remote moved it there. */
export function chooseTarget(target: Target | null, channel = false) {
  const chosen = target
    ? { id: target.id, device: target.device ?? null, name: target.name, ...(channel ? { channel } : {}) }
    : null;
  try {
    if (chosen) sessionStorage.setItem(CHOSEN_KEY, JSON.stringify(chosen));
    else sessionStorage.removeItem(CHOSEN_KEY);
  } catch {
    // Kept for this page only.
  }
  update({ chosen, group: undefined });
}

export function chooseGroup(group?: Selection) {
  if (group && remote.chosen) chooseTarget(null);
  update({ group, groupPick: (remote.groupPick ?? 0) + 1 });
}

export function beginLaunch(choice: Selection) {
  const token = Symbol();
  const pick = remote.groupPick;
  const bound = remote.group === choice;
  if (bound) update({ groupLaunch: token, group: { ...choice, starting: token } });
  const latest = () => !bound || remote.groupPick !== pick || remote.groupLaunch === token;
  const owns = () => bound && latest() && remote.group?.starting === token;
  return {
    latest,
    selected: () => !bound || owns(),
    bind: (session: string) => {
      if (owns()) refreshChoice({ ...choice, starting: token, session });
    },
    finish: () => {
      if (owns()) refreshChoice({ ...remote.group!, starting: undefined });
    },
  };
}

export function refreshChoice(group: Selection) {
  update({ group });
}

/**
 * The target Play goes to now, while it's listed and reachable:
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
    ? t("remote:awayOnAnotherProfile", { name: chosen.name })
    : t("remote:awayClosed", { name: chosen.name });
}

/** The name of the target chosen, while Play can't go there; else null. */
export function awayName(of: Remote = remote): string | null {
  return of.chosen && !playsOn(of) ? of.chosen.name : null;
}

/** Calls `listener` at each change of the remote, until the returned stop. */
export function onRemote(listener: () => void): () => void {
  return subscribe(listener);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** The remote as it is now, outside React: where a Watch goes, as it's opened. */
export function currentRemote(): Remote {
  return remote;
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
  disconnectPlayer();
  wanted = false;
  handlers = null;
  clearTimeout(reconnect);
  socket = null;
  obeyer = null;
  listed = [];
  state = { playing: "idle" };
  hushes = 0;
  generation += 1;
  sentKey = "";
  sentAt = 0;
  clearTimeout(held);
  held = undefined;
  aheads = [];
  tab = null;
  focusSaid = 0;
  dropPending(t("remote:forgotten"));
  try {
    sessionStorage.removeItem(CHOSEN_KEY);
    sessionStorage.removeItem(TAB_KEY);
  } catch {
    // Nothing kept.
  }
  remote = { ...disconnected, chosen: null };
}
