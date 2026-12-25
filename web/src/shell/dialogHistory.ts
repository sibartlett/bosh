// The browser's Back with a dialog open (specs/web.md#dialogs-that-edit):
// it closes the dialog, asking first where Escape would, and the page
// stays. The app's router can't hold Back, so while a dialog is open one
// more entry for the same page stands on top of it in the tab's history,
// and Back only takes that off:
//
//   … the page before · the page · [the dialog's entry]
//
// - One entry serves every dialog open, whatever opened over what: each
//   Back closes the last opened, and while one is left the entry is
//   stepped forward onto again (not made anew: browsers let Back skip an
//   entry a page adds without a press).
// - Closed any other way, the entry is stepped off, so the next Back goes
//   where it would have. It's left ahead, where Forward finds it: nothing
//   opens, and it's stepped off again. Going anywhere replaces it.
// - A page that asks before it's left (`guardBack`) has the entry too: Back
//   with no dialog open asks it, and Leave then goes where Back would have,
//   or where the page says when the tab has nothing before it.
// - The router never hears of it: `routerWindow` is the window it's given,
//   whose history is the tab's without the entry.
//
// A step through the history takes a moment to land, so what the router
// asks for meanwhile waits until it has.
import { dismissMenu } from "../navigation/menus";
import { newUuid } from "../profile";
import { onModals } from "../ui/modal";

/** Marks the dialog's entry, in its state. */
const MARK = "dialog";

/**
 * Marks the page the tab began at, in its state: nothing is before it. Kept
 * there, as after a reload the history's length no longer says so.
 */
const FIRST = "first";

/** Those Back closes: one with an address of its own is left as any page is. */
const OPEN = "dialog[open]:not([data-addressed])";
const isOpen = () => document.querySelector(OPEN) !== null;

/** Asks before Back leaves the page, given what leaving does; `nowhere` is for when there's nothing to go back to. */
type Ask = (leave: (nowhere: () => void) => void) => void;
/** The page that asks now, if one does. */
let guard: Ask | null = null;
/** Tells the history, once there is one, that a page began (true) or stopped asking. */
let guarded: (began: boolean) => void = () => {};

/** Has `ask` answer the browser's Back while no dialog is open, until what this gives is called. */
export function guardBack(ask: Ask) {
  guard = ask;
  guarded(true);
  return () => {
    if (guard !== ask) return;
    guard = null;
    guarded(false);
  };
}

/** Whether Back is for something on the page, so the entry stands on top of it. */
const isHeld = () => isOpen() || guard !== null;

/** How long a page may take to be drawn before a dialog still open on it is taken as staying. */
const DRAWN_MS = 500;
/** How long a step may take to land before it's taken as lost. */
const LOST_MS = 3000;

type State = Record<string, unknown> | null;
/** An entry as the router made it. */
type Entry = { state: State; url: string };
type Pop = (event: PopStateEvent) => void;

const onTop = () => Boolean((history.state as State)?.[MARK]);

/** The entry shown, without the mark. */
function here(): Entry {
  const state = history.state as State;
  if (!onTop()) return { state, url: location.href };
  const { [MARK]: _, ...rest } = state!;
  return { state: rest, url: location.href };
}

/** The dialog's entry over a page's with `state`. */
const marked = (state: State) => ({ ...state, [MARK]: true });

/** What tells an entry from its neighbors. */
const keyOf = ({ state, url }: Entry) => JSON.stringify([state?.key, state?.idx, url]);
/** Two entries of one page: its number stays when it changes its state or address. */
const samePage = (a: Entry, b: Entry) => a.state?.idx === b.state?.idx;

/** Writes an entry; where the browser refuses (Safari, after a hundred in a while), goes there by loading it, as the router does. */
function write(how: "pushState" | "replaceState", { state, url }: Entry) {
  try {
    history[how](state, "", url);
  } catch {
    if (url !== location.href) location.assign(url);
  }
}

/** The tab's history as the router is to see it. One for the page's life. */
function overHistory() {
  // The tab's first page: marked, so it's still known as that after a reload.
  if (history.length === 1)
    write("replaceState", { state: { ...(history.state as State), [FIRST]: true }, url: location.href });
  // Opened by a link or a bookmark, it has no key, and the router's word for that is one word for
  // all of them: given its own, it's told from the others (player/whose.ts).
  if (!(history.state as State)?.key)
    write("replaceState", {
      state: { ...(history.state as State), key: newUuid() },
      url: location.href,
    });
  /** The page as the router has it, then any it went on to that the history doesn't have yet. */
  let pages: Entry[] = [here()];
  const now = () => pages.at(-1)!;
  /** The page changed its state or address where the entry under the dialog's doesn't have it. */
  let stale = onTop();
  /** The dialog's entry is in use: on top of the page, or just ahead. */
  let used = onTop();
  /** The page's entry under it, by `keyOf`; not known after a reload. */
  let under: string | null = null;
  /** A step on its way: off the dialog's entry, on towards it, or one the router asked for and is to hear of. */
  let moving: "off" | "on" | "through" | null = null;
  /** A step the router asked for that waits. */
  let onward = 0;
  const listeners = new Set<Pop>();

  let timer: ReturnType<typeof setTimeout> | undefined;
  let lost: ReturnType<typeof setTimeout> | undefined;
  const settleSoon = (ms = 0) => {
    clearTimeout(timer);
    timer = setTimeout(settle, ms);
  };
  function step(way: "off" | "on" | "through", delta: number) {
    moving = way;
    history.go(delta);
    clearTimeout(lost);
    lost = setTimeout(() => {
      moving = null;
      if (way !== "through") {
        // Never landed: the entry shown is the page's from here on.
        stale = true;
        arrive();
      }
      // A dialog still open is covered again.
      settleSoon();
    }, LOST_MS);
  }

  /** The dialog's entry done with: what the router did meanwhile is done now, from the entry shown. */
  function arrive() {
    const [page, ...further] = pages;
    if (stale) write("replaceState", page!);
    further.forEach((next) => write("pushState", next));
    pages = pages.slice(-1);
    stale = used = false;
    if (onward === 0) return;
    const by = onward;
    onward = 0;
    step("through", by);
  }

  /** Puts the history as what's open wants it: on the dialog's entry, or on the page's own. */
  function settle() {
    clearTimeout(timer);
    if (moving !== null) return;
    const held = isHeld();
    if (onTop()) {
      used = true;
      if (pages.length > 1 && !stale) {
        // Gone on from the page: in the dialog's entry's place.
        pages.shift();
        stale = true;
        arrive();
        if (held) settleSoon(DRAWN_MS);
      } else if (!held || pages.length > 1 || onward !== 0) step("off", -1);
    } else if (!used) {
      if (held) cover();
    } else if ((under !== null && keyOf(here()) !== under) || (held && pages.length === 1 && onward === 0)) {
      // A Back that skipped the page, or two quick ones: a step at a time, as how many isn't known.
      step("on", 1);
    } else arrive();
  }

  /** Puts the dialog's entry on top of the page's. */
  function cover() {
    const page = here();
    try {
      history.pushState(marked(page.state), "", page.url);
    } catch {
      // Refused: Back leaves the page, as it did.
      return;
    }
    pages = [page];
    under = keyOf(page);
    used = true;
    stale = false;
  }

  /** A move that's the router's to hear of. */
  function heard(event: PopStateEvent) {
    pages = [here()];
    stale = used = false;
    onward = 0;
    listeners.forEach((listener) => listener(event));
    settleSoon(DRAWN_MS);
  }

  /** A step as the router asks for one: from its own page, whatever stands on top. */
  function go(delta: number) {
    if (!used) return history.go(delta);
    onward = delta;
    settle();
  }

  /** Leaves the page that asked, as far as the Back that asked went. */
  function leave(by: number, otherwise: () => void) {
    if (now().state?.[FIRST]) otherwise();
    else go(by);
  }

  window.addEventListener("popstate", (event) => {
    clearTimeout(lost);
    const ours = moving;
    moving = null;
    if (ours === "through") heard(event);
    else if (ours === null && onTop() && !samePage(here(), pages[0]!)) {
      // Onto the entry of a dialog long closed, from another page: the page under it is where this goes.
      step("through", -1);
    } else if (ours === "on" || onTop()) {
      // On its way back to a dialog, or onto the entry of one long closed.
      settle();
    } else if (ours === "off") {
      // A Back pressed meanwhile went further.
      if (under === null ? !samePage(here(), pages[0]!) : keyOf(here()) !== under) return heard(event);
      arrive();
      settleSoon();
    } else if (used && isHeld()) {
      if (isOpen())
        dismissMenu(() =>
          (document.activeElement ?? document.body).dispatchEvent(
            new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
          ),
        );
      else {
        // One page, or as many as were chosen from the browser's list.
        const by = Math.min(-1, Number(here().state?.idx) - Number(now().state?.idx) || 0);
        guard?.((otherwise) => leave(by, otherwise));
      }
      settleSoon();
    } else heard(event);
  });

  // Opened (or the page changed), at once, while the press or key that did
  // it still counts as the person's. Closed, in a moment: another may open, or the page be left,
  // in the same breath.
  guarded = (began) => (began ? settle() : settleSoon());
  onModals(guarded);
  // Loaded again with a dialog open, or come back to: none is now. The
  // app may start after the page has shown.
  window.addEventListener("pageshow", () => settleSoon());
  if (document.readyState === "complete") settleSoon();

  /** An entry as the router writes it, its address in full. A state the history can't keep throws here, to whoever asked. */
  const entry = (state: State, url?: string | URL | null): Entry => ({
    state: structuredClone(state),
    url: url == null ? now().url : new URL(url, now().url).href,
  });
  return {
    history: {
      get state() {
        return now().state;
      },
      pushState(state: State, _: string, url?: string | URL | null) {
        const next = entry(state, url);
        if (!used) {
          write("pushState", next);
          pages = [next];
          if (isHeld()) settleSoon(DRAWN_MS);
        } else {
          pages.push(next);
          settle();
        }
      },
      replaceState(state: State, _: string, url?: string | URL | null) {
        const next = entry(state, url);
        // The same entry of the tab's, which began there if it did.
        if (now().state?.[FIRST]) next.state = { ...next.state, [FIRST]: true };
        pages[pages.length - 1] = next;
        if (!used) return write("replaceState", next);
        if (pages.length > 1) return;
        stale = true;
        if (onTop() && moving === null) write("replaceState", { ...next, state: marked(next.state) });
      },
      go,
    },
    get location() {
      return !used ? location : new URL(now().url);
    },
    addEventListener: (_: "popstate", listener: Pop) => void listeners.add(listener),
    removeEventListener: (_: "popstate", listener: Pop) => void listeners.delete(listener),
  };
}

let made: Window | undefined;

/** The window for the app's router: the tab's history without the dialogs' entry, which is kept from here on. */
export function routerWindow(): Window {
  return (made ??= overHistory() as unknown as Window);
}
