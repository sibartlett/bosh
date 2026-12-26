// Where focus goes when the button that asked a question goes, whether the
// question was answered or closed by itself (DESIGN.md#focus-and-keyboard,
// "Recovering focus"). A second quick press, or a key still held, isn't one
// of what it goes to: pressedTwice.ts.
import { useLayoutEffect, type RefObject } from "react";
import { putThere } from "./shell/tv";
import { focusable, inSight } from "./ui/focusable";
import { passOpener } from "./ui/modal";

/** What's near the one `at` in a list, for when that goes: those after it, then those before, nearest first. */
export const nearby = <T>(list: readonly T[], at: number): T[] => [
  ...list.slice(at + 1),
  ...list.slice(0, Math.max(at, 0)).reverse(),
];

/** Whether nobody chose where focus is: nowhere, or where a TV's page put it when what had it went. */
export function lost(): boolean {
  const at = document.activeElement;
  return !at || at === document.body || putThere(at);
}

/** The same, where a page or a dialog closing put it on its start, or a click on what takes none did (Safari's buttons). */
export const unchosen = () => lost() || !!document.activeElement?.matches("main, h1");

/**
 * Hands `to` the focus in `from`, which is about to go, unless someone has
 * moved on: also what a question open over it gives back once it closes.
 * Someone who has scrolled away from it isn't brought back.
 */
export function handOn(from: Element, to: HTMLElement) {
  if (from.contains(document.activeElement) || unchosen()) to.focus({ preventScroll: !inSight(from) });
  passOpener(from, to);
}

/**
 * While `asking` a question, remembers what's around the button that asked
 * it: `from`, for one opened from a menu that has closed, else what has
 * focus. Once the question closes, focus is that button's again. If it goes,
 * then or later (what it asked about went, here or on another screen), focus
 * goes to the control that was nearest it (its row's, then its section's,
 * then the page's) rather than nowhere, unless it was moved on meanwhile.
 */
export function useFocusNearby(asking: boolean, from?: RefObject<HTMLElement | null>) {
  useLayoutEffect(() => {
    if (!asking) return;
    // A new page puts focus where it starts itself.
    const page = location.pathname;
    // The dialog, opened after this, takes focus from it.
    const opener = from?.current ?? document.activeElement;
    const main = opener?.closest("main");
    if (!(opener instanceof HTMLElement) || !main) return;
    const controls = [...main.querySelectorAll<HTMLElement>(focusable)];
    const nearest = nearby(controls, controls.indexOf(opener));
    const around: Element[] = [];
    for (let el = opener.parentElement; el && main.contains(el); el = el.parentElement) around.push(el);
    const moveOn = (preventScroll: boolean) => {
      const left = around
        .filter((part) => part.isConnected)
        // What's there now last, for a page drawn anew.
        .flatMap((part) => [
          ...nearest.filter((el) => part.contains(el)),
          ...part.querySelectorAll<HTMLElement>(focusable),
        ]);
      for (const el of left) {
        el.focus({ preventScroll });
        if (document.activeElement === el) return;
      }
    };
    return () => {
      requestAnimationFrame(() => {
        // The browser gave it back, unless the button was in a menu.
        if (opener.isConnected && lost()) opener.focus();
        if (opener.isConnected && document.activeElement !== opener) return;
        // What it asked about may go only once the page has been read again.
        const watching = new AbortController();
        let scrolled = false;
        const gone = () => {
          if (opener.isConnected) return;
          stop();
          if (lost() && location.pathname === page) moveOn(scrolled);
        };
        const moved = () => {
          if (opener.isConnected && document.activeElement !== opener) stop();
        };
        const watch = new MutationObserver(gone);
        const stop = () => {
          watch.disconnect();
          watching.abort();
        };
        // It goes with any of what holds it.
        for (let el = opener.parentElement; el; el = el.parentElement) watch.observe(el, { childList: true });
        document.addEventListener("focusin", moved, { signal: watching.signal });
        // Someone reading on elsewhere, whatever they scroll with, isn't brought back to it.
        const scrolls = (event: Event) => {
          if (!(event instanceof KeyboardEvent) || /^(Page|Arrow|Home|End| )/.test(event.key)) scrolled = true;
        };
        for (const by of ["wheel", "touchmove", "pointerdown", "keydown"])
          document.addEventListener(by, scrolls, { signal: watching.signal, passive: true });
        gone();
      });
    };
  }, [asking, from]);
}
