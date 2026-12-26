// A press takes a row, and its button, from a list, and focus moves on
// (focusNearby.ts and each list's own) or the next row slides under the
// pointer: the same key still held, or a quick second press, was for the
// button that went, not for what's in its place now, which may delete
// without asking (DESIGN.md#focus-and-keyboard, "Pressed twice"). Heard
// before anything on the page, so no list needs to see to it.
import { focusable } from "./ui/focusable";

/**
 * How long after its button went, or focus moved on from it, a press is
 * still for that: nobody sees that it has and presses again sooner. Two
 * quick presses come closer together than this, and someone clearing a list
 * at three a second is slower.
 */
export const SEEN_MS = 200;

type Press = {
  /** What was pressed; null once it has gone, so the page it was on can too. */
  el: Element | null;
  /** Where the pointer pressed; null by a key, a remote or a controller. */
  at: { x: number; y: number } | null;
  page: string;
  /** When it went, or focus was last moved on after that. */
  went: number;
};

/** The last press, unless someone has moved on themselves since. */
let last: Press | null = null;
/** The key that's down, and what it went down on: null once that has gone off, or for a press ignored, as it presses nothing more. */
let held: { on: Element | null; ignored?: boolean } | null = null;

const presses = (key: string) => key === "Enter" || key === " ";
const typedIn = (el: Element) =>
  el.matches(
    "textarea, select, [contenteditable], input:not([type=checkbox], [type=radio], [type=button], [type=submit])",
  );
const isOff = (el: Element) => el.matches(":disabled, [aria-disabled=true]");

// Watches what holds the button rather than the whole page.
const watch = new MutationObserver(changes);
function changes() {
  if (held?.on && isOff(held.on)) held.on = null;
  if (!last?.el || last.el.isConnected) return;
  last.el = null;
  last.went = performance.now();
  watch.disconnect();
}

function forget() {
  if (last) watch.disconnect();
  last = null;
}

function note(el: Element, at: Press["at"]) {
  const watched = last?.el === el;
  last = { el, at, page: location.pathname, went: 0 };
  // A key's click follows its going down.
  if (watched) return;
  watch.disconnect();
  for (let part: Element | null = el; part; part = part.parentElement)
    watch.observe(part, { childList: true, attributeFilter: ["disabled", "aria-disabled"] });
}

/** Whether a press of `el` was for what the last one took away. */
function forTheLast(el: Element, at: Press["at"]): boolean {
  // It may have gone this moment, not told of yet.
  changes();
  if (!last || last.el || !at !== !last.at || last.page !== location.pathname) return false;
  if (performance.now() - last.went >= SEEN_MS) return false;
  if (!last.at) return true;
  // Pointed at on purpose, unless it's where the last press was.
  const { x, y } = last.at;
  const box = el.getBoundingClientRect();
  return x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
}

function ignore(event: Event) {
  event.preventDefault();
  event.stopImmediatePropagation();
}

function onKeyDown(event: KeyboardEvent) {
  const { key, target: el } = event;
  if (!(el instanceof Element) || ["Shift", "Control", "Alt", "Meta"].includes(key)) return;
  if (!presses(key)) {
    // Moved on by choice: Tab, an arrow, Back.
    held = null;
    forget();
    return;
  }
  if (event.ctrlKey || event.altKey || event.metaKey || event.isComposing) return;
  if (event.repeat) {
    if (held && held.on !== el) ignore(event);
    return;
  }
  const typing = typedIn(el);
  if (!typing && forTheLast(el, null)) {
    held = { on: null, ignored: true };
    ignore(event);
    return;
  }
  held = { on: el };
  if (typing && key === " ") forget();
  else note(el, null);
}

function onKeyUp(event: KeyboardEvent) {
  if (!presses(event.key)) return;
  // Firefox presses a button as Space is let go, whatever became of its going down.
  if (held?.ignored) ignore(event);
  held = null;
}

function onClick(event: MouseEvent) {
  const el = event.target instanceof Element ? (event.target.closest(`${focusable}, label`) ?? event.target) : null;
  if (!el) return;
  // A key's click and a controller's have no count; the page's own, on something without focus, isn't a press.
  const at = event.detail ? { x: event.clientX, y: event.clientY } : null;
  if (!at && el !== document.activeElement) return;
  if (forTheLast(el, at)) ignore(event);
  else note(el, at);
}

/** Focus moved on by the page, after what a key pressed went: that's when it can be seen. A pointer moves focus itself. */
function onFocus() {
  changes();
  if (last && !last.el && !last.at) last.went = performance.now();
}

const heard = [
  ["keydown", onKeyDown],
  ["keyup", onKeyUp],
  ["click", onClick],
  ["focusin", onFocus],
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
}
