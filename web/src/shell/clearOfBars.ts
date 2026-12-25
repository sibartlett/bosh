// Bars lie over the page: the top bar and the server's under it, a phone's bottom bar, the small player, and what a
// page holds there itself (Logs' filters, Save for a collection). What has focus stays clear of them
// (DESIGN.md#focus-and-keyboard). The bars are found as they're drawn, so a new one needs nothing here.
import { matches, PHONE } from "../ui";
import { remote, topOfPage } from "../ui/focusable";
import { isRestoring } from "./scrollPlace";
import { directional, onTv, ringOf } from "./tv";

/** Frames a page's own scrolling holds still for before it counts as over. */
const STILL = 6;

/** Keys that scroll the page, where they move no focus. */
const SCROLLS = /^(Arrow|Page|Home$|End$| $)/;

/** Keeps what focus goes to, by a key or as a dialog gives it back, clear of the bars. Returns how to stop. */
export function keepClearOfBars(): () => void {
  let frame = 0;
  /** What the person did last. */
  let last: "press" | "tab" | "arrow" | null = null;
  let pressed: EventTarget | null = null;
  let left: Element | null = null;
  const stop = () => cancelAnimationFrame(frame);
  const onPress = (event: Event) => {
    stop();
    last = "press";
    pressed = event.target;
  };
  // The page is where the pointer put it, as after a press of nothing.
  const onWheel = () => {
    stop();
    last = "press";
    pressed = null;
  };
  const onKey = (event: KeyboardEvent) => {
    // A browser filling in a field sends one without a key.
    const key = event.key ?? "";
    if (SCROLLS.test(key)) stop();
    last = key === "Tab" ? "tab" : key.startsWith("Arrow") ? "arrow" : null;
    // What gets focus later, such as from a dialog that had to save first, wasn't moved by the arrow.
    if (last === "arrow") setTimeout(() => last === "arrow" && (last = null));
  };
  const onLeave = () => (left = document.activeElement);
  const onFocus = (event: FocusEvent) => {
    stop();
    const now = last === "tab";
    if (now) last = null;
    // The window has focus again, which nothing on the page moved.
    const back = event.target === left;
    left = null;
    // A TV keeps focus in sight its own way (tv.ts).
    // Back returns to where the page was scrolled, wherever that leaves what had focus.
    if (back || onTv() || isRestoring()) return;
    const arrowed = last === "arrow";
    const el = drawnOf(event.target as HTMLElement);
    // What was pressed stays under the pointer, and in a wider window a click moves nothing. On a phone, a field that
    // a tap elsewhere opened comes clear. A controller used since has no press of its own.
    const under = (at: Element) => pressed instanceof Node && at.contains(pressed);
    if (last === "press" && !remote() && (!matches(PHONE) || [el, ...labelsOf(event.target)].some(under))) return;
    // Nothing in a bar or a dialog scrolls with the page.
    if (!el.closest("main") || el.closest(OVER_PAGE)) return;
    let top = NaN;
    let still = 0;
    let done = 0;
    const step = () => {
      // Arrows that move focus bring what they reach into sight themselves, which tv.ts says once the first has.
      if (arrowed && directional()) return;
      const at = el.getBoundingClientRect().top;
      still = at === top ? still + 1 : 0;
      top = at;
      // What a page puts focus on it may be scrolling to, smoothly: that goes first. Cleared twice, as Safari scrolls
      // to what Tab reaches a moment later, and scrolling can bring a bar of its own (Logs' Jump to newest).
      if (now || still >= STILL) {
        clear(el);
        if (++done === 2) return;
      }
      frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
  };
  const off = new AbortController();
  const how = { capture: true, passive: true, signal: off.signal };
  document.addEventListener("pointerdown", onPress, how);
  // Heard before tv.ts, which moves focus as it hears an arrow.
  window.addEventListener("keydown", onKey, how);
  document.addEventListener("wheel", onWheel, how);
  document.addEventListener("focusin", onFocus, how);
  window.addEventListener("blur", onLeave, how);
  return () => {
    stop();
    off.abort();
  };
}

const labelsOf = (el: EventTarget | null) => [...((el as HTMLInputElement | null)?.labels ?? [])];

/** What shows that it has focus: a choice's label, where the radio button or checkbox itself may not be drawn. */
const drawnOf = (el: HTMLElement) =>
  (el.matches("[type=radio], [type=checkbox]") && el.closest<HTMLElement>("label")) || el;

function clear(el: HTMLElement) {
  const at = document.activeElement;
  // Only where focus is drawn.
  if (!el.contains(at) || !at?.matches("main :is(:focus-visible, [data-pad-focus] *)")) return;
  const ring = ringOf(el);
  let foot = true;
  // Clear of one bar, it can be behind another above it.
  for (let i = 0; i < 4; i++) {
    const box = el.getBoundingClientRect();
    // Out of sight, it's yet to be scrolled to.
    if (box.bottom <= 0 || box.top >= innerHeight) return;
    const [top, bottom] = [box.top - ring, box.bottom + ring];
    const bars = barsOver(el, top, bottom);
    const head = Math.max(...bars.filter((bar) => !atFoot(bar)).map((bar) => bar.bottom));
    let by = Math.floor(top - head);
    // With no room between them, its top shows.
    if (by < 0) foot = false;
    else if (foot) {
      const low = Math.min(...bars.filter(atFoot).map((bar) => bar.top));
      by = Math.max(0, Math.min(Math.ceil(bottom - low), Math.floor(top - topOfPage())));
    } else by = 0;
    if (!by) return;
    const from = scrollY;
    window.scrollBy({ top: by, behavior: "instant" });
    // It's in a bar itself, so the page moved for nothing.
    if (scrollY !== from && el.getBoundingClientRect().top === box.top) {
      window.scrollTo({ top: from, behavior: "instant" });
      return;
    }
  }
}

const atFoot = (bar: DOMRect) => bar.top + bar.bottom > innerHeight;

const OVER_PAGE = "dialog, [role=dialog]";

/** Closer than any bar is tall. */
const STEP = 24;

/**
 * The bars drawn over the middle of `el`, from `top` to `bottom`: of what's within the page, as a card part-way out of
 * its shelf is under the sidebar too.
 */
function barsOver(el: HTMLElement, top: number, bottom: number): DOMRect[] {
  const { left, right } = el.getBoundingClientRect();
  const page = el.closest("main")!.getBoundingClientRect();
  const [start, end] = [Math.max(left, page.left), Math.min(right, page.right)];
  if (start >= end) return [];
  const x = (start + end) / 2;
  const [from, to] = [Math.max(top, 0), Math.min(bottom, innerHeight - 1)];
  const bars = new Set<Element>();
  for (let y = from; y < to + STEP; y += STEP)
    for (const hit of document.elementsFromPoint(x, Math.min(y, to))) {
      if (el.contains(hit)) break;
      if (hit.closest(OVER_PAGE)) continue;
      for (let at: Element | null = hit; at && !at.contains(el); at = at.parentElement) if (staysPut(at)) bars.add(at);
    }
  return [...bars].map((bar) => bar.getBoundingClientRect());
}

/** Whether it stays where it is as the page scrolls. What sticks in a list that scrolls, such as the guide's times, doesn't. */
function staysPut(el: Element): boolean {
  const { position } = getComputedStyle(el);
  if (position !== "sticky") return position === "fixed";
  for (let at = el.parentElement; at && at !== document.body; at = at.parentElement)
    if (/auto|scroll/.test(getComputedStyle(at).overflowY)) return false;
  return true;
}
