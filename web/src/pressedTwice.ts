// A press takes a row, and its button, from a list, and focus moves on
// (focusNearby.ts and each list's own) or the next row slides under the
// pointer: the same key still held, or a quick second press, was for the
// button that went, not for what's in its place now, which may delete
// without asking (DESIGN.md#focus-and-keyboard, "Pressed twice"). Heard
// before anything on the page, so no list needs to see to it.
import { madeByPad } from "./shell/tv";
import { focusable } from "./ui/focusable";

/**
 * How long after its button went, or focus moved on from it, a press is
 * still for that: nobody sees that it has and presses again sooner. Two
 * quick presses come closer together than this, and someone clearing a list
 * at three a second is slower.
 */
export const SEEN_MS = 200;

/** How far a finger or a mouse strays between two quick presses: half the smallest target. */
const STRAYS_PX = 22;

/** The longest a held key goes without saying so again, before it starts to repeat. */
const HOLDS_MS = 1000;

/** How long after a button went the page may yet move focus on from it. */
const MOVES_MS = 1000;

type Press = {
  /** What was pressed; null once it has gone, so the page it was on can too. */
  el: Element | null;
  /** Where the pointer pressed; null by a key, a remote or a controller. */
  at: { x: number; y: number } | null;
  page: string;
  /** When it went, or focus was last moved on after that. */
  went: number;
  /** Someone has moved focus on from it themselves. */
  left: boolean;
};

let last: Press | null = null;
/** The key that's down, and what it went down on: null once that has gone off, or for a press ignored, as it presses nothing more. */
let held: { key: string; on: Element | null; heard: number; ignored?: boolean } | null = null;
/** Whether keys are heard being let go: some remotes never say. */
let letsGo = false;
/** Whether a key that can move focus is being answered, so it's someone's own doing if it moves. */
let moving = false;

const presses = (key: string) => key === "Enter" || key === " ";
const typedIn = (el: Element) =>
  el.matches("textarea, [contenteditable], input:not([type=checkbox], [type=radio], [type=button], [type=submit])");
const isOff = (el: Element) => el.matches(":disabled, [aria-disabled=true]");

// Watches what holds the button rather than the whole page.
const watch = new MutationObserver(changes);
function changes() {
  if (held?.on && isOff(held.on)) held.on = null;
  if (!last?.el || last.el.isConnected) return;
  if (last.left) return forget();
  last.el = null;
  last.went = performance.now();
  watch.disconnect();
}

function forget() {
  if (last) watch.disconnect();
  last = null;
}

function note(el: Element, at: Press["at"]) {
  moving = false;
  const watched = last?.el === el;
  last = { el, at, page: location.pathname, went: 0, left: false };
  // A key's click follows its going down.
  if (watched) return;
  watch.disconnect();
  for (let part: Element | null = el; part; part = part.parentElement)
    watch.observe(part, { childList: true, attributeFilter: ["disabled", "aria-disabled"] });
}

/** Whether a press now is for what the last one took away. */
function forTheLast(el: Element, at: Press["at"]): boolean {
  // It may have gone this moment, not told of yet.
  changes();
  if (!last || last.el || last.page !== location.pathname || performance.now() - last.went >= SEEN_MS) return false;
  if (!at || !last.at) return !at && !last.at;
  // Pointed at on purpose, unless it's where the last press was, or what's there now.
  const { x, y } = last.at;
  const box = el.getBoundingClientRect();
  const there = x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
  return there || Math.hypot(at.x - x, at.y - y) <= STRAYS_PX;
}

function ignore(event: Event) {
  event.preventDefault();
  event.stopImmediatePropagation();
}

function onKeyDown(event: KeyboardEvent) {
  const { key, target: el } = event;
  if (!(el instanceof Element) || ["Shift", "Control", "Alt", "Meta"].includes(key)) return;
  moving = !presses(key);
  if (moving) {
    setTimeout(() => (moving = false));
    held = null;
    // Tab, an arrow, Back: a press now is of what's chosen. What was pressed may yet have focus as it goes.
    changes();
    if (!last?.el) forget();
    return;
  }
  if (event.ctrlKey || event.altKey || event.metaKey || event.isComposing) return;
  const heard = performance.now();
  // Some remotes send a held key as pressed anew each time.
  if (event.repeat || (letsGo && held?.key === key && heard - held.heard < HOLDS_MS)) {
    if (held) held.heard = heard;
    // One that went down before the page could hear it presses nothing either.
    if (held ? held.on === el : typedIn(el)) return;
    if (held) held.ignored = true;
    return ignore(event);
  }
  if (key === " " && typedIn(el)) return forget();
  if (forTheLast(el, null)) {
    held = { key, on: null, heard, ignored: true };
    ignore(event);
    return;
  }
  // A controller's key is never let go.
  held = madeByPad(event) ? null : { key, on: el, heard };
  note(el, null);
}

function onKeyUp(event: KeyboardEvent) {
  letsGo = true;
  if (!presses(event.key)) return;
  // Firefox presses a button as Space is let go, whatever became of its going down.
  if (held?.ignored) ignore(event);
  held = null;
}

function onClick(event: MouseEvent) {
  const el = event.target instanceof Element ? (event.target.closest(`${focusable}, label`) ?? event.target) : null;
  if (!el) return;
  const { detail, clientX: x, clientY: y } = event;
  // A key's click and a controller's have no count; a link's in Firefox has, but no place.
  const at = detail && (x || y || held?.on !== el) ? { x, y } : null;
  // Nor has the page's own, which isn't a press, or a form's on its button.
  if (!at && (el !== document.activeElement || !(event.isTrusted || madeByPad(event)))) return;
  // A label's on what it names is still where the label was pressed.
  if (!at && last?.at && last.el instanceof HTMLLabelElement && last.el.control === el) return;
  if (forTheLast(el, at)) ignore(event);
  else note(el, at);
}

function onFocus(event: FocusEvent) {
  changes();
  if (last?.el) last.left = moving && event.target !== last.el;
  // Moved on by the page, after what a key pressed went: that's when it can be seen. A pointer moves focus itself.
  else if (last && !last.at) {
    const now = performance.now();
    if (now - last.went < MOVES_MS) last.went = now;
    else forget();
  }
}

/** Off to another window, where a key can be let go unheard: it's all over by the time they're back. */
function onBlur(event: FocusEvent) {
  if (event.target instanceof Node) return;
  held = null;
  forget();
}

const heard = [
  ["keydown", onKeyDown],
  ["keyup", onKeyUp],
  ["click", onClick],
  ["focusin", onFocus],
  ["blur", onBlur],
] as const;

/** Listens for presses, on every page and in every dialog. */
export function startPresses() {
  for (const [type, on] of heard) window.addEventListener(type, on as EventListener, true);
}

/** Stops listening: for tests. */
export function stopPresses() {
  for (const [type, on] of heard) window.removeEventListener(type, on as EventListener, true);
  forget();
  held = null;
  letsGo = moving = false;
}
