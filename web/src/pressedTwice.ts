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
  el: Element;
  /** Where the pointer pressed; null by a key, a remote or a controller. */
  at: { x: number; y: number } | null;
  page: string;
  /** When what was pressed went, or focus was last moved on after that. */
  went: number | null;
};

/** The last press, unless someone has moved on themselves since. */
let last: Press | null = null;
/** What the key that's down went down on; null once that has gone off or the press was ignored: it presses nothing more. */
let held: { on: Element | null } | null = null;
/** An ignored press's key, till it's let go. */
let ignored: string | null = null;

const presses = (key: string) => key === "Enter" || key === " ";
const typedIn = (el: Element) =>
  el.matches(
    "textarea, select, [contenteditable], input:not([type=checkbox], [type=radio], [type=button], [type=submit])",
  );
const isOff = (el: Element) => el.matches(":disabled, [aria-disabled=true]");

// Watches what holds the button rather than the whole page.
const changes = () => {
  if (last && last.went === null && !last.el.isConnected) last.went = performance.now();
  if (held?.on && isOff(held.on)) held.on = null;
};
let watch: MutationObserver | undefined;

function note(el: Element, at: Press["at"]) {
  const again = last?.el === el && last.went === null;
  last = { el, at, page: location.pathname, went: null };
  // Watched already: a key's click follows its going down.
  if (again) return;
  watch?.disconnect();
  for (let part: Element | null = el; part; part = part.parentElement)
    watch?.observe(part, { childList: true, attributeFilter: ["disabled", "aria-disabled"] });
}

/** Whether a press of `el` was for what the last one took away. */
function forTheLast(el: Element, at: Press["at"]): boolean {
  if (!last || el === last.el || !at !== !last.at || last.page !== location.pathname) return false;
  // It may have gone this moment, not told of yet.
  changes();
  if (last.went === null || performance.now() - last.went >= SEEN_MS) return false;
  if (!last.at) return el === document.activeElement;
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
    last = held = null;
    return;
  }
  if (event.ctrlKey || event.altKey || event.metaKey || event.isComposing) return;
  if (event.repeat) {
    if (held && held.on !== el) ignore(event);
    return;
  }
  const typing = typedIn(el);
  if (!typing && forTheLast(el, null)) {
    held = { on: null };
    ignored = key;
    ignore(event);
    return;
  }
  held = { on: el };
  if (typing && key === " ") last = null;
  else note(el, null);
}

function onKeyUp(event: KeyboardEvent) {
  if (!presses(event.key)) return;
  held = null;
  // Firefox presses a button as Space is let go, whatever became of its going down.
  if (ignored === event.key) ignore(event);
  ignored = null;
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

/** A pointer taken up after a key: where it goes is chosen. */
function onPointerDown() {
  if (last && !last.at) last = null;
}

/** Focus moved on by the page, after what was pressed went: that's when it can be seen. */
function onFocus() {
  if (last && !last.at && !last.el.isConnected) last.went = performance.now();
}

const heard = [
  ["keydown", onKeyDown],
  ["keyup", onKeyUp],
  ["click", onClick],
  ["pointerdown", onPointerDown],
  ["focusin", onFocus],
] as const;

/** Listens for presses, on every page and in every dialog. */
export function startPresses() {
  stopPresses();
  watch = new MutationObserver(changes);
  for (const [type, on] of heard) window.addEventListener(type, on as EventListener, true);
}

/** Stops listening: for tests. */
export function stopPresses() {
  for (const [type, on] of heard) window.removeEventListener(type, on as EventListener, true);
  watch?.disconnect();
  last = held = ignored = null;
}
