// Game controllers, in any browser (DESIGN.md#focus-and-keyboard, "A game
// controller"; mockups/web/tv.js): read with the Gamepad API's standard
// layout and sent on as the keys a TV's remote and the player already
// take (tv.ts), so focus moves exactly as the arrows move it. A connected
// controller turns TV mode on for the tab, as `?tv` does.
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

// The player's keys (player/keys.ts) the shoulders, triggers and Y stand for.
const PLAYER: Partial<Record<Press, string>> = { lb: "j", rb: "l", lt: "N", rt: "n", y: "s" };

/** How far the stick leans before it counts as a direction. */
export const DEADZONE = 0.5;
/** A held direction repeats after this long, then every `REPEAT_MS`, as a remote's does. */
export const REPEAT_AFTER_MS = 400;
export const REPEAT_MS = 120;

function pads(): Gamepad[] {
  try {
    return [...(navigator.getGamepads?.() ?? [])].filter((pad): pad is Gamepad => !!pad?.connected);
  } catch {
    // Refused (a permissions policy): as if none.
    return [];
  }
}

/** What's held down on any controller now. */
function down(all: Gamepad[]): Set<Press> {
  const now = new Set<Press>();
  for (const pad of all) {
    for (const [i, press] of BUTTONS) {
      const button = pad.buttons[i];
      if (button && (button.pressed || button.value > 0.5)) now.add(press);
    }
    const [x = 0, y = 0] = pad.axes;
    // The way the stick leans most, past the deadzone.
    if (Math.max(Math.abs(x), Math.abs(y)) > DEADZONE) {
      if (Math.abs(x) >= Math.abs(y)) now.add(x < 0 ? "left" : "right");
      else now.add(y < 0 ? "up" : "down");
    }
  }
  return now;
}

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
  if (!(here instanceof HTMLElement) || here.matches("select, input[type=range]")) return;
  if (here.matches("textarea")) return;
  if (here.matches("input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit])")) {
    (here as HTMLInputElement).form?.requestSubmit();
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
  const arrow = ARROWS[press];
  if (arrow) padPress(arrow, repeat);
  else if (press === "a") ok();
  else if (press === "b") padPress("GoBack");
  else if (press === "start") start();
  else {
    const key = PLAYER[press];
    if (key && player()) padPress(key);
  }
}

// When each held press next repeats (directions) or Infinity (the rest).
const held = new Map<Press, number>();
let frame: number | null = null;

function tick(time: number) {
  frame = null;
  const all = document.hidden ? [] : pads();
  if (!all.length) {
    held.clear();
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
  if (frame !== null || document.hidden) return;
  const all = pads();
  if (!all.length) return;
  turnOnTv();
  // What's held as reading starts (the press that connected it) waits to be let go.
  held.clear();
  for (const press of down(all)) held.set(press, Infinity);
  frame = requestAnimationFrame(tick);
}

function sleep() {
  if (frame !== null) cancelAnimationFrame(frame);
  frame = null;
  held.clear();
}

const onVisibility = () => (document.hidden ? sleep() : wake());

let started = false;

/** Listens for controllers, where the browser has them. */
export function startGamepad() {
  if (started || typeof navigator === "undefined" || !("getGamepads" in navigator)) return;
  started = true;
  window.addEventListener("gamepadconnected", wake);
  window.addEventListener("gamepaddisconnected", onDisconnect);
  document.addEventListener("visibilitychange", onVisibility);
  wake();
}

function onDisconnect() {
  if (!pads().length) sleep();
}

/** Stops listening: for tests. */
export function stopGamepad() {
  window.removeEventListener("gamepadconnected", wake);
  window.removeEventListener("gamepaddisconnected", onDisconnect);
  document.removeEventListener("visibilitychange", onVisibility);
  sleep();
  started = false;
}
