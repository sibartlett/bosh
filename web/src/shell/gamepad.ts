// Game controllers, in any browser (DESIGN.md#focus-and-keyboard, "A game
// controller"; mockups/web/tv.js): read with the Gamepad API's standard
// layout and sent on as the keys a TV's remote and the player already
// take (tv.ts), so focus moves exactly as the arrows move it. The first
// controller input turns TV mode on for the tab, as `?tv` does.
import { focusIsNowhere, focusPageStart, padPress, turnOnTv } from "./tv";

type Press = "up" | "down" | "left" | "right" | "a" | "b" | "y" | "lb" | "rb" | "lt" | "rt" | "start";

// The standard layout's buttons; the left stick is axes 0 and 1.
const BUTTONS: [number, Press][] = [
  [12, "up"],
  [13, "down"],
  [14, "left"],
  [15, "right"],
  [0, "a"],
  [1, "b"],
  [3, "y"],
  [4, "lb"],
  [5, "rb"],
  [6, "lt"],
  [7, "rt"],
  [9, "start"],
];

const ARROWS: Partial<Record<Press, string>> = {
  up: "ArrowUp",
  down: "ArrowDown",
  left: "ArrowLeft",
  right: "ArrowRight",
};

// The player's keys (player/keys.ts) the shoulders, triggers and Y stand
// for; in the live player, the triggers change channel (live/player).
const PLAYER: Partial<Record<Press, string>> = { lb: "j", rb: "l", lt: "N", rt: "n", y: "s" };
const LIVE: Partial<Record<Press, string>> = { lb: "j", rb: "l", lt: "ChannelDown", rt: "ChannelUp" };

/** How far the stick leans before it counts as a direction. */
export const DEADZONE = 0.5;
/** How far back it comes before that direction is let go, so a wavering stick doesn't press again. */
export const LET_GO = 0.35;
/** A held direction repeats after this long, then every `REPEAT_MS`, as a remote's does. */
export const REPEAT_AFTER_MS = 400;
export const REPEAT_MS = 120;

// Another layout (a wheel's, a flight stick's) numbers its buttons otherwise.
const standard = (pad: Gamepad | null): pad is Gamepad => !!pad?.connected && pad.mapping === "standard";

function pads(): Gamepad[] {
  try {
    return [...(navigator.getGamepads?.() ?? [])].filter(standard);
  } catch {
    // Refused (a permissions policy): as if none.
    return [];
  }
}

// When each held press next repeats (directions) or Infinity (the rest).
const held = new Map<Press, number>();
let frame: number | null = null;

// Each controller's stick, the way it leaned last frame.
const sticks = new Map<number, Press | null>();

/**
 * The way a stick leans: the way it leaned last stays so until it comes
 * back past LET_GO (or the other axis takes over); else the way it leans
 * most, past the deadzone.
 */
function stick(x: number, y: number, was: Press | null | undefined): Press | null {
  if (was) {
    const along = was === "left" ? -x : was === "right" ? x : was === "up" ? -y : y;
    const other = was === "left" || was === "right" ? Math.abs(y) : Math.abs(x);
    // The other axis takes over only clearly past this one, so a stick
    // held at a diagonal doesn't flip between them.
    if (along > LET_GO && !(other > DEADZONE && other > along + (DEADZONE - LET_GO))) return was;
  }
  if (Math.max(Math.abs(x), Math.abs(y)) <= DEADZONE) return null;
  if (Math.abs(x) >= Math.abs(y)) return x < 0 ? "left" : "right";
  return y < 0 ? "up" : "down";
}

/** What's held down on any controller now. */
function down(all: Gamepad[]): Set<Press> {
  const now = new Set<Press>();
  for (const pad of all) {
    for (const [i, press] of BUTTONS) {
      const button = pad.buttons[i];
      if (button && (button.pressed || button.value > 0.5)) now.add(press);
    }
    const way = stick(pad.axes[0] ?? 0, pad.axes[1] ?? 0, sticks.get(pad.index));
    if (way) now.add(way);
    sticks.set(pad.index, way);
  }
  return now;
}

// Fields Enter submits.
const TYPED = new Set([
  "text",
  "search",
  "email",
  "url",
  "tel",
  "password",
  "number",
  "date",
  "time",
  "month",
  "week",
  "datetime-local",
]);

const player = () => document.querySelector<HTMLElement>("section.player:not(.mini)");

/** A is OK: it presses what has focus, or plays and pauses in the player with nothing focused. */
function ok() {
  const here = document.activeElement;
  const open = player();
  // The seek bar, too: a click there would seek to where no pointer is.
  if (open && (focusIsNowhere() || here === open || !open.contains(here) || here?.matches(".p-bar"))) {
    padPress("k");
    return;
  }
  if (!here || focusIsNowhere()) {
    focusPageStart();
    return;
  }
  if (here instanceof HTMLSelectElement) {
    padPress("Enter");
    return;
  }
  if (!(here instanceof HTMLElement) || here.matches("input[type=range], textarea")) return;
  // A field's own Enter first (adding a tag, saving a name), then its form,
  // as a keyboard's Enter would.
  if (here instanceof HTMLInputElement && TYPED.has(here.type)) {
    if (!padPress("Enter").defaultPrevented && here.isConnected) here.form?.requestSubmit();
    return;
  }
  // A control of our own (the seek bar, a row's cell) takes OK as Enter.
  if (!here.matches("a[href], button, summary, input, label") && padPress("Enter").defaultPrevented) return;
  here.click();
}

/** Start shows the player's controls, with focus on Play if it was nowhere. */
function start() {
  const open = player();
  if (!open) return;
  open.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
  if (focusIsNowhere() || document.activeElement === open)
    open.querySelector<HTMLElement>(".p-play")?.focus({ preventScroll: true });
}

function act(press: Press, repeat: boolean) {
  if (!document.documentElement.hasAttribute("data-pad-focus")) {
    turnOnTv();
    document.documentElement.toggleAttribute("data-pad-focus", true);
    // With nothing selected, show the starting point before acting on it.
    if (press !== "b" && focusIsNowhere() && !player()) {
      focusPageStart();
      return;
    }
  }
  const arrow = ARROWS[press];
  if (arrow) padPress(arrow, repeat);
  else if (press === "a") ok();
  else if (press === "b") padPress("GoBack");
  else if (press === "start") start();
  else {
    const open = player();
    const key = open && (open.classList.contains("lv-player") ? LIVE : PLAYER)[press];
    if (key) padPress(key);
  }
}

function tick(time: number) {
  frame = null;
  const all = document.hidden ? [] : pads();
  if (!all.length) {
    held.clear();
    sticks.clear();
    return;
  }
  const now = down(all);
  for (const press of now) {
    const due = held.get(press);
    if (due === undefined) {
      held.set(press, ARROWS[press] ? time + REPEAT_AFTER_MS : Infinity);
      act(press, false);
    } else if (time >= due) {
      held.set(press, time + REPEAT_MS);
      act(press, true);
    }
  }
  for (const press of [...held.keys()]) if (!now.has(press)) held.delete(press);
  frame = requestAnimationFrame(tick);
}

/** Reads the controllers each frame, while one is connected and the tab shows. */
function wake() {
  if (document.hidden) return;
  const all = pads();
  if (!all.length) return;
  if (frame !== null) return;
  // What's held as reading starts waits to be let go.
  held.clear();
  sticks.clear();
  for (const press of down(all)) held.set(press, Infinity);
  frame = requestAnimationFrame(tick);
}

/** A controller connecting: the press that connected it waits to be let go, too. */
function onConnect(event: Event) {
  const pad = (event as GamepadEvent).gamepad;
  if (frame !== null && pad && standard(pad))
    for (const press of down([pad])) if (!held.has(press)) held.set(press, Infinity);
  wake();
}

function sleep() {
  if (frame !== null) cancelAnimationFrame(frame);
  frame = null;
  held.clear();
  sticks.clear();
}

const onVisibility = () => (document.hidden ? sleep() : wake());

let started = false;

/** Listens for controllers, where the browser has them. */
export function startGamepad() {
  if (started || typeof navigator === "undefined" || !("getGamepads" in navigator)) return;
  started = true;
  window.addEventListener("gamepadconnected", onConnect);
  window.addEventListener("gamepaddisconnected", onDisconnect);
  document.addEventListener("visibilitychange", onVisibility);
  wake();
}

function onDisconnect() {
  if (!pads().length) sleep();
}

/** Stops listening: for tests. */
export function stopGamepad() {
  window.removeEventListener("gamepadconnected", onConnect);
  window.removeEventListener("gamepaddisconnected", onDisconnect);
  document.removeEventListener("visibilitychange", onVisibility);
  sleep();
  started = false;
}
