import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Dialog } from "../ui/Dialog";
import { DialogSave } from "../ui/DialogFoot";
import { Menu } from "../ui/Menu";
import { commandFor } from "../player/keys";
import { REPEAT_AFTER_MS, REPEAT_MS, startGamepad, stopGamepad } from "./gamepad";
import { useSidebarCollapsed } from "./sidebar";
import { onTv, setTvMode, startTv, stopTv, useTvMode } from "./tv";

// A controller with the standard layout, held as the test says.
interface Pad {
  index: number;
  connected: boolean;
  mapping: string;
  buttons: { pressed: boolean; value: number }[];
  axes: number[];
}
const BUTTON = { a: 0, b: 1, y: 3, lb: 4, rb: 5, lt: 6, rt: 7, start: 9, up: 12, down: 13, left: 14, right: 15 };

let pads = 0;
function makePad(): Pad {
  return {
    index: pads++,
    connected: true,
    mapping: "standard",
    buttons: Array.from({ length: 17 }, () => ({ pressed: false, value: 0 })),
    axes: [0, 0, 0, 0],
  };
}

let connected: Pad[] = [];
let frames: FrameRequestCallback[] = [];
let now = 0;

function hold(pad: Pad, name: keyof typeof BUTTON, on = true) {
  pad.buttons[BUTTON[name]] = { pressed: on, value: on ? 1 : 0 };
}

/** Runs the frames asked for, `ms` after the last. */
function frame(ms = 16) {
  now += ms;
  const due = frames;
  frames = [];
  act(() => due.forEach((run) => run(now)));
}

function plug(pad: Pad) {
  pad.connected = true;
  connected.push(pad);
  const event = Object.assign(new Event("gamepadconnected"), { gamepad: pad });
  act(() => void window.dispatchEvent(event));
}

function unplug(pad: Pad) {
  pad.connected = false;
  connected = connected.filter((p) => p !== pad);
  act(() => void window.dispatchEvent(new Event("gamepaddisconnected")));
}

/** A press and its release, a frame each. */
function press(pad: Pad, name: keyof typeof BUTTON) {
  hold(pad, name);
  frame();
  hold(pad, name, false);
  frame();
}

// Start a test with the first action highlighted by controller input.
function beginNavigation(pad: Pad) {
  plug(pad);
  press(pad, "a");
}

// Buttons in a grid, three across, 100 pixels apart: jsdom lays nothing out.
function Grid({ onPress }: { onPress?: (n: number) => void }) {
  return (
    <main>
      {Array.from({ length: 9 }, (_, n) => (
        <button key={n} type="button" data-n={n} onClick={() => onPress?.(n)}>
          Title {n}
        </button>
      ))}
    </main>
  );
}

beforeEach(() => {
  connected = [];
  frames = [];
  now = 0;
  Object.defineProperty(navigator, "getGamepads", { configurable: true, value: () => [...connected, null] });
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((run) => frames.push(run));
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => (frames = []));
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const n = Number(this.dataset.n ?? -1);
    if (this.matches(".home-feature")) return new DOMRect(0, 200, 280, 80);
    if (n < 0) return new DOMRect(0, 0, 0, 0);
    return new DOMRect((n % 3) * 100, Math.floor(n / 3) * 100, 80, 80);
  });
  startGamepad();
});

afterEach(() => {
  stopGamepad();
  stopTv();
  cleanup();
  sessionStorage.clear();
  localStorage.removeItem("bosh-tv");
  vi.restoreAllMocks();
  // @ts-expect-error -- the fake, gone again.
  delete navigator.getGamepads;
});

const focused = () => (document.activeElement as HTMLElement | null)?.dataset.n;

test("the profile menu remembers both choices across tabs and overrides automatic TV mode", () => {
  setTvMode(true);
  stopTv();
  sessionStorage.clear();
  startTv();
  expect(onTv()).toBe(true);

  setTvMode(false);
  expect(onTv()).toBe(false);
  stopTv();
  sessionStorage.clear();
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("SMART-TV Tizen");
  startTv();
  const pad = makePad();
  plug(pad);
  press(pad, "right");
  expect(onTv()).toBe(false);
});

test("exiting a controller's TV layout clears the tab override and keeps controller navigation", () => {
  render(<Grid />);
  const pad = makePad();
  beginNavigation(pad);
  expect(onTv()).toBe(true);
  act(() => setTvMode(false));
  expect(sessionStorage.getItem("bosh-tv")).toBeNull();
  act(() => screen.getByText("Title 0").focus());
  press(pad, "right");
  expect(focused()).toBe("1");
  expect(onTv()).toBe(false);
});

test("the remote can reach Exit TV mode inside a top bar menu", () => {
  const pad = makePad();
  plug(pad);
  render(
    <header data-tv="bar">
      <Menu label="User menu" open onClose={() => {}} trigger={{ current: null }}>
        <button data-n="0">Account</button>
        <button data-n="3" onClick={() => setTvMode(false)}>
          Exit TV mode
        </button>
      </Menu>
    </header>,
  );
  press(pad, "down");
  expect(focused()).toBe("3");
  press(pad, "a");
  expect(onTv()).toBe(false);
});

test("on TV, a menu comes into sight whole and focus moves within it, the page staying put", () => {
  setTvMode(true);
  const scrolled: [Element, ScrollIntoViewOptions | boolean | undefined][] = [];
  Element.prototype.scrollIntoView = function (this: Element, options?: ScrollIntoViewOptions | boolean) {
    scrolled.push([this, options]);
  };
  const focus = vi.spyOn(HTMLElement.prototype, "focus");
  try {
    render(
      <main>
        <Menu label="How it plays" open onClose={() => {}} trigger={{ current: null }}>
          <fieldset>
            <input type="radio" name="copy" aria-label="Best" defaultChecked data-n="0" />
            <input type="radio" name="copy" aria-label="4K" data-n="3" />
          </fieldset>
        </Menu>
      </main>,
    );
    const menu = screen.getByRole("dialog", { name: "How it plays" });
    // The choice takes focus where it is; the menu, not the choice, is brought into sight.
    expect(focused()).toBe("0");
    expect(focus).toHaveBeenCalledWith({ preventScroll: true });
    const nearest = { block: "nearest", inline: "nearest" };
    expect(scrolled).toEqual([
      [menu, nearest],
      [screen.getByLabelText("Best"), nearest],
    ]);
    scrolled.length = 0;
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(focused()).toBe("3");
    // Nearest, not centred: the menu's choices scroll, and the page under the top bar doesn't.
    expect(scrolled).toEqual([
      [menu, nearest],
      [screen.getByLabelText("4K"), nearest],
    ]);
  } finally {
    // @ts-expect-error -- jsdom has none: the fake, gone again.
    delete Element.prototype.scrollIntoView;
  }
});

test("on TV, an open menu clears a bar that comes down, and a page too short for it is longer until it closes", () => {
  setTvMode(true);
  const watched: Element[] = [];
  let resized = () => {};
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(then: () => void) {
        resized = then;
      }
      observe = (el: Element) => void watched.push(el);
      disconnect = () => {};
    },
  );
  let bar = 60;
  vi.mocked(HTMLElement.prototype.getBoundingClientRect).mockImplementation(function (this: HTMLElement) {
    if (this.matches("[data-tv=bar]")) return new DOMRect(0, 0, 900, bar);
    if (this.matches("[data-menu]")) return new DOMRect(0, 50, 300, 750);
    return new DOMRect(0, 0, 900, 750);
  });
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(750);
  const page = (open: boolean) => (
    <div className="shell">
      <div data-tv="bar" data-testid="bar" />
      <Menu label="More" open={open} onClose={() => {}} trigger={{ current: null }}>
        <button type="button">Mark as watched</button>
      </Menu>
    </div>
  );
  try {
    const { container, rerender } = render(page(true));
    const shell = container.querySelector<HTMLElement>(".shell")!;
    const menu = screen.getByRole("dialog", { name: "More" });
    // To the menu's end. What's kept clear under it is the stylesheet's.
    expect(shell.style.minHeight).toBe("800px");
    expect(menu.style.getPropertyValue("--bars")).toBe("60px");
    expect(watched).toEqual([menu, screen.getByTestId("bar")]);
    resized();
    bar = 120;
    resized();
    expect(menu.style.getPropertyValue("--bars")).toBe("120px");
    rerender(page(false));
    expect(shell.style.minHeight).toBe("");
  } finally {
    vi.unstubAllGlobals();
  }
});

test("a menu opened with the pointer and moved in with the arrows gives the page its own length back", () => {
  vi.mocked(HTMLElement.prototype.getBoundingClientRect).mockImplementation(function (this: HTMLElement) {
    if (this.matches("[data-menu]")) return new DOMRect(0, 50, 300, 750);
    if (this.matches(".shell")) return new DOMRect(0, 0, 900, 600);
    return new DOMRect(0, this.textContent === "One" ? 100 : 200, 100, 40);
  });
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(750);
  startTv();
  const page = (open: boolean) => (
    <div className="shell">
      <main data-browse="">
        <Menu label="More" open={open} onClose={() => {}} trigger={{ current: null }}>
          <button type="button">One</button>
          <button type="button">Two</button>
        </Menu>
      </main>
    </div>
  );
  const { container, rerender } = render(page(true));
  const shell = container.querySelector<HTMLElement>(".shell")!;
  expect(document.activeElement?.textContent).toBe("One");
  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
  expect(document.activeElement?.textContent).toBe("Two");
  expect(shell.style.minHeight).not.toBe("");
  rerender(page(false));
  expect(shell.style.minHeight).toBe("");
});

test("off TV, a menu's choice takes focus as before", () => {
  const focus = vi.spyOn(HTMLElement.prototype, "focus");
  render(
    <Menu label="How it plays" open onClose={() => {}} trigger={{ current: null }}>
      <input type="radio" name="copy" aria-label="Best" defaultChecked data-n="0" />
    </Menu>,
  );
  expect(focused()).toBe("0");
  expect(focus).not.toHaveBeenCalledWith({ preventScroll: true });
});

test("desktop arrows navigate media without changing layout, and the pointer takes over", () => {
  startTv();
  render(
    <main data-browse="">
      <a href="/back" data-n="0">
        Back
      </a>
      <div className="sheet-actions" data-start-row="">
        <button className="action" data-page-start="" data-n="1">
          Play
        </button>
        <button data-n="2">My List</button>
      </div>
    </main>,
  );
  expect(document.activeElement).toBe(document.body);
  expect(fireEvent.keyDown(document.body, { key: "ArrowDown" })).toBe(false);
  expect(focused()).toBe("1");
  fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
  expect(focused()).toBe("2");
  expect(onTv()).toBe(false);
  expect(sessionStorage.getItem("bosh-tv")).toBeNull();
  fireEvent.pointerMove(document.body);
  expect(document.activeElement).toBe(document.body);
  fireEvent.keyDown(document.body, { key: "ArrowLeft" });
  expect(focused()).toBe("2");
  fireEvent.pointerDown(document.body);
  expect(document.activeElement).toBe(document.body);
  fireEvent.keyDown(document.body, { key: "ArrowDown" });
  expect(focused()).toBe("2");
  fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
  expect(focused()).toBe("1");
  expect(fireEvent.keyDown(document.activeElement!, { key: "Tab", shiftKey: true })).toBe(true);
  fireEvent.pointerMove(document.body);
  expect(focused()).toBe("1");
});

test.each(["tv", "desktop", "controller"])("Left from Mine returns to Downloads with %s navigation", (mode) => {
  startTv();
  setTvMode(mode === "tv");
  render(
    <>
      <aside data-tv="rail">
        <a href="/downloads" aria-current="page" data-n="0">
          Downloads
        </a>
      </aside>
      <main data-browse="">
        <div data-nav-segments="">
          <input type="radio" name="whose" value="mine" data-n="1" defaultChecked />
          <input type="radio" name="whose" value="everyone" data-n="2" />
        </div>
      </main>
    </>,
  );
  const pad = makePad();
  if (mode === "controller") plug(pad);
  const mine = screen.getAllByRole("radio")[0] as HTMLInputElement;
  mine.focus();
  if (mode === "desktop") {
    // Tab or pointer focus alone keeps native radio behaviour.
    expect(fireEvent.keyDown(mine, { key: "ArrowLeft" })).toBe(true);
    screen.getByText("Downloads").focus();
    fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
    expect(focused()).toBe("1");
  }
  if (mode === "controller") press(pad, "left");
  else expect(fireEvent.keyDown(mine, { key: "ArrowLeft" })).toBe(false);
  expect(focused()).toBe("0");
  expect(mine.checked).toBe(true);
  if (mode === "controller") press(pad, "right");
  else fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
  expect(focused()).toBe("1");
});

test.each([false, true])("arrows that moved focus are marked until the pointer moves or Tab, on a TV: %s", (tv) => {
  startTv();
  setTvMode(tv);
  render(
    <main data-browse="">
      <button data-n="0">Top</button>
      <button data-n="3">Bottom</button>
      {/* As the guide does: its own arrows, heard before the page's. */}
      <div
        data-tv-arrows=""
        onKeyDown={(e) => {
          if (!e.key.startsWith("Arrow")) return;
          e.preventDefault();
          if (e.key === "ArrowRight") screen.getByText("Next").focus();
        }}
      >
        <button data-n="6">Program</button>
        <button data-n="7">Next</button>
      </div>
    </main>,
  );
  const marked = () => document.documentElement.hasAttribute("data-arrow-focus");
  const top = screen.getByText("Top");
  const point = { clientX: 50, clientY: 70 };
  fireEvent.pointerMove(top, point);
  // Tab alone, with the pointer over a card, isn't the arrows.
  fireEvent.keyDown(document.body, { key: "Tab" });
  top.focus();
  expect(marked()).toBe(false);
  fireEvent.keyDown(top, { key: "ArrowDown" });
  expect([focused(), marked()]).toEqual(["3", true]);
  fireEvent.pointerMove(top, point);
  expect(marked()).toBe(true);
  fireEvent.pointerMove(top, { ...point, clientX: 51 });
  expect(marked()).toBe(false);
  top.focus();
  fireEvent.keyDown(top, { key: "ArrowDown" });
  expect(marked()).toBe(true);
  fireEvent.keyDown(document.activeElement!, { key: "Tab" });
  expect(marked()).toBe(false);
  const program = screen.getByText("Program");
  program.focus();
  // One that moved nothing (a slider's value) leaves the pointer's.
  fireEvent.keyDown(program, { key: "ArrowUp" });
  expect(marked()).toBe(false);
  fireEvent.keyDown(program, { key: "ArrowRight" });
  expect(marked()).toBe(true);
});

test("scrolling beneath a stationary pointer keeps desktop arrow focus on the new row", () => {
  startTv();
  render(
    <main data-browse="">
      <button data-n="0">Top</button>
      <button data-n="3">Bottom</button>
    </main>,
  );
  const top = screen.getByText("Top");
  const bottom = screen.getByText("Bottom");
  const point = { clientX: 50, clientY: 70 };
  fireEvent.pointerMove(top, point);
  fireEvent.keyDown(document.body, { key: "ArrowDown" });
  fireEvent.keyDown(top, { key: "ArrowDown" });
  fireEvent.pointerMove(bottom, point);
  expect(document.activeElement).toBe(bottom);
  fireEvent.keyDown(bottom, { key: "ArrowUp" });
  fireEvent.pointerMove(top, point);
  expect(document.activeElement).toBe(top);
  fireEvent.pointerMove(top, { ...point, clientY: 71 });
  expect(document.activeElement).toBe(document.body);
  fireEvent.keyDown(document.body, { key: "ArrowDown" });
  fireEvent.pointerDown(top, { ...point, clientY: 71 });
  expect(document.activeElement).toBe(document.body);
});

test("desktop arrows forget a hidden stop and leave Tab in control", () => {
  startTv();
  render(
    <main data-browse="">
      <button data-n="0">First</button>
      <button data-n="1">Second</button>
    </main>,
  );
  const first = screen.getByText("First");
  const second = screen.getByText("Second");
  fireEvent.keyDown(document.body, { key: "ArrowRight" });
  fireEvent.keyDown(first, { key: "ArrowRight" });
  expect(document.activeElement).toBe(second);
  fireEvent.pointerMove(document.body);
  second.hidden = true;
  fireEvent.keyDown(document.body, { key: "ArrowLeft" });
  expect(document.activeElement).toBe(first);
  second.hidden = false;
  fireEvent.keyDown(first, { key: "ArrowRight" });
  fireEvent.pointerMove(document.body, { clientX: 10 });
  expect(document.activeElement).toBe(document.body);
  // Tab starts from the stop the pointer hid, in every browser.
  expect(fireEvent.keyDown(document.body, { key: "Tab" })).toBe(true);
  expect(document.activeElement).toBe(second);
  second.blur();
  fireEvent.keyDown(document.body, { key: "ArrowRight" });
  expect(document.activeElement).toBe(first);
});

test("after a click, Tab starts from the click and the next arrow still from the hidden stop", () => {
  startTv();
  render(
    <main data-browse="">
      <button data-n="0">First</button>
      <button data-n="1">Second</button>
      <button data-n="2">Third</button>
    </main>,
  );
  const second = screen.getByText("Second");
  fireEvent.keyDown(document.body, { key: "ArrowRight" });
  fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
  expect(document.activeElement).toBe(second);
  // A click where the pointer already was hides the stop, as a move would.
  fireEvent.pointerDown(document.body);
  expect(document.activeElement).toBe(document.body);
  // The next arrow still starts from the stop.
  fireEvent.keyDown(document.body, { key: "ArrowRight" });
  expect(document.activeElement).toBe(second);
  // Tab is the browser's, from where the click was: not the stop.
  fireEvent.pointerDown(document.body);
  fireEvent.keyDown(document.body, { key: "Tab" });
  expect(document.activeElement).toBe(document.body);
});

test("a controller skips pagination and remembers each row across the carousel", () => {
  render(
    <main>
      <div className="poster-row">
        <button className="resume-card" data-n="0">
          First
        </button>
        <button className="resume-card" data-n="1">
          Second
        </button>
      </div>
      <section className="home-feature" data-nav-vertical="">
        <div className="feature-controls" data-nav-skip="">
          <button data-n="4">Next slide</button>
        </div>
        <a className="detail-link" data-page-start="arrivals" href="/works/film" data-n="6">
          Details
        </a>
      </section>
      <section className="shelf">
        <div className="heading">
          <a href="/movies" data-n="9">
            All movies
          </a>
          <span className="shelf-controls" data-nav-skip="">
            <button data-n="10">Next page</button>
          </span>
        </div>
        <div className="poster-row">
          <a className="entry" href="/works/a" data-n="12">
            A
          </a>
          <a className="entry" href="/works/b" data-n="13">
            B
          </a>
        </div>
      </section>
    </main>,
  );
  const pad = makePad();
  plug(pad);
  frame();
  screen.getByText("Second").focus();
  press(pad, "down");
  expect(focused()).toBe("6");
  press(pad, "down");
  expect(focused()).toBe("12");
  press(pad, "up");
  expect(focused()).toBe("9");
  press(pad, "down");
  expect(focused()).toBe("12");
  press(pad, "right");
  press(pad, "up");
  expect(focused()).toBe("6");
  press(pad, "up");
  expect(focused()).toBe("1");
  press(pad, "down");
  press(pad, "down");
  expect(focused()).toBe("13");
});

test("Down skips carousel controls and the card's context menu shortcut", () => {
  startTv();
  render(
    <main data-browse="">
      <button data-n="0">Resume</button>
      <div className="feature-controls" data-nav-skip="">
        <button data-n="3">Previous title</button>
      </div>
      <button className="card-more" data-nav-skip="" tabIndex={-1} data-n="6">
        More
      </button>
      <a href="/works/film" className="entry" data-n="9">
        Film
      </a>
    </main>,
  );
  const resume = screen.getByText("Resume");
  resume.focus();
  fireEvent.keyDown(resume, { key: "ArrowDown" });
  expect(focused()).toBe("9");
});

test("a button low in a card leaves with Down and returns to its card with Up", () => {
  startTv();
  render(
    <main data-browse="">
      <a href="/works/film" data-n="0">
        Film
      </a>
      <button data-n="1">Remove</button>
      <button data-n="3">Below</button>
    </main>,
  );
  const film = screen.getByText("Film");
  const remove = screen.getByText("Remove");
  // Touch screens put Remove beside the title, inside the card's box.
  film.getBoundingClientRect = () => new DOMRect(0, 0, 80, 90);
  remove.getBoundingClientRect = () => new DOMRect(50, 60, 30, 30);
  film.focus();
  fireEvent.keyDown(film, { key: "ArrowDown" });
  expect(document.activeElement).toBe(remove);
  fireEvent.keyDown(remove, { key: "ArrowDown" });
  expect(focused()).toBe("3");
  remove.focus();
  fireEvent.keyDown(remove, { key: "ArrowUp" });
  expect(document.activeElement).toBe(film);
  // In a card's top corner, Down goes back to the card.
  remove.getBoundingClientRect = () => new DOMRect(50, 5, 30, 30);
  remove.focus();
  fireEvent.keyDown(remove, { key: "ArrowDown" });
  expect(document.activeElement).toBe(film);
});

test("Left past a shelf's start skips what another shelf scrolled out of view", () => {
  startTv();
  render(
    <main data-browse="">
      <div className="poster-row" data-n="3">
        <button data-n="3">Remove</button>
      </div>
      <div className="poster-row">
        <a href="/works/film" className="entry" data-n="5">
          Film
        </a>
      </div>
    </main>,
  );
  const film = screen.getByText("Film");
  const remove = screen.getByText("Remove");
  remove.getBoundingClientRect = () => new DOMRect(-60, 130, 30, 30);
  film.focus();
  fireEvent.keyDown(film, { key: "ArrowLeft" });
  expect(document.activeElement).toBe(film);
  remove.getBoundingClientRect = () => new DOMRect(10, 130, 30, 30);
  fireEvent.keyDown(film, { key: "ArrowLeft" });
  expect(document.activeElement).toBe(remove);
});

test("a settings page moves by rows, beside a list of areas that keeps Up and Down", () => {
  setTvMode(true);
  render(
    <>
      <header data-tv="bar">
        <button data-n="2">Menu</button>
      </header>
      <main>
        <nav data-tv="list">
          <a href="/settings/libraries" data-n="3">
            Libraries
          </a>
          <a href="/settings/playback" aria-current="page" data-n="6">
            Playback
          </a>
        </nav>
        <div data-nav-rows="">
          <button data-n="4">Fewer</button>
          <button data-n="5">More</button>
          <input type="checkbox" aria-label="Convert" data-n="8" />
          <input type="radio" name="subtitles" aria-label="Burn in" data-n="10" />
          <input type="radio" name="subtitles" aria-label="Send" data-n="13" />
        </div>
      </main>
    </>,
  );
  const key = (name: string) => fireEvent.keyDown(document.activeElement!, { key: name });
  screen.getByText("Fewer").focus();
  key("ArrowRight");
  expect(focused()).toBe("5");
  // The row's end, never the top bar level with it.
  expect(key("ArrowRight")).toBe(false);
  expect(focused()).toBe("5");
  key("ArrowDown");
  expect(focused()).toBe("8");
  // OK ticks: a remote has no Space.
  key("Enter");
  expect(screen.getByLabelText<HTMLInputElement>("Convert").checked).toBe(true);
  // Up returns where Down came from, not to the row's first control.
  key("ArrowUp");
  expect(focused()).toBe("5");
  key("ArrowLeft");
  // Left from the row's start lands on this area in the list, not the link level with it.
  key("ArrowLeft");
  expect(focused()).toBe("6");
  // The list keeps Down to itself.
  key("ArrowDown");
  expect(focused()).toBe("6");
  key("ArrowUp");
  expect(focused()).toBe("3");
  // Right returns to the control Left came from.
  key("ArrowRight");
  expect(focused()).toBe("4");
  // Down from the top bar lands on the area you're in.
  screen.getByText("Menu").focus();
  key("ArrowDown");
  expect(focused()).toBe("6");
  // Radios one above another are left sideways, and chosen with OK.
  const send = screen.getByLabelText<HTMLInputElement>("Send");
  screen.getByLabelText("Burn in").focus();
  key("ArrowDown");
  expect(document.activeElement).toBe(send);
  expect(send.checked).toBe(false);
  key("Enter");
  expect(send.checked).toBe(true);
  expect(key("ArrowDown")).toBe(false);
  expect(document.activeElement).toBe(send);
  key("ArrowLeft");
  expect(focused()).toBe("6");
});

test("a settings page opens on its area, enters its tabs on the current one, and follows a page that scrolls itself", () => {
  setTvMode(true);
  render(
    <main>
      <nav data-tv="list">
        <a href="/settings/live" aria-current="page" data-n="6">
          Live TV
        </a>
      </nav>
      <div data-nav-rows="">
        <nav>
          <a href="/settings/live" data-n="1">
            Providers
          </a>
          <a href="/settings/live/channels" aria-current="page" data-n="2">
            Channels
          </a>
        </nav>
      </div>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  expect(focused()).toBe("6");
  // The page scrolls to a section of its own accord: the link is out of sight, so focus goes to what shows.
  const height = window.innerHeight;
  try {
    window.innerHeight = 150;
    fireEvent.scroll(window);
    expect(focused()).toBe("1");
  } finally {
    window.innerHeight = height;
  }
  act(() => screen.getByText("Live TV").focus());
  press(pad, "right");
  expect(focused()).toBe("2");
});

test("Right from the sidebar returns to the page's current tab, not the tab focus left from", () => {
  setTvMode(true);
  render(
    <>
      <nav data-tv="rail">
        <a href="/activity" aria-current="page" data-n="3">
          Activity
        </a>
      </nav>
      <main>
        <nav>
          <a href="/activity" data-n="4">
            Now playing
          </a>
          <a href="/activity/tasks" aria-current="page" data-n="5">
            Tasks
          </a>
        </nav>
      </main>
    </>,
  );
  const key = (name: string) => fireEvent.keyDown(document.activeElement!, { key: name });
  screen.getByText("Now playing").focus();
  key("ArrowLeft");
  expect(focused()).toBe("3");
  key("ArrowRight");
  expect(focused()).toBe("5");
});

test("the server's bar under the top bar is reached from the top bar, the list and a form's top row, and kept to sideways", () => {
  setTvMode(true);
  render(
    <>
      <header data-tv="bar">
        <input aria-label="Search" data-n="0" />
        <button data-n="1">Menu</button>
      </header>
      <div role="status" data-tv="bar">
        <button data-n="4">Reload</button>
      </div>
      <main>
        <nav data-tv="list">
          <a href="/settings/server" aria-current="page" data-n="6">
            Server
          </a>
        </nav>
        <div data-nav-rows="">
          <button data-n="7">Rename</button>
        </div>
      </main>
    </>,
  );
  const key = (name: string) => fireEvent.keyDown(document.activeElement!, { key: name });
  screen.getByText("Menu").focus();
  key("ArrowDown");
  expect(focused()).toBe("4");
  // Sideways along its own strip, never up into the top bar.
  key("ArrowLeft");
  expect(focused()).toBe("4");
  key("ArrowDown");
  expect(focused()).toBe("6");
  key("ArrowUp");
  expect(focused()).toBe("4");
  screen.getByText("Rename").focus();
  key("ArrowUp");
  expect(focused()).toBe("4");
});

test("a page's heading in a form finds the page's start sideways, as anywhere", () => {
  setTvMode(true);
  render(
    <main>
      <div data-nav-rows="">
        <h1 tabIndex={-1} data-n="0">
          Sessions
        </h1>
        <button data-n="3">Sign out everywhere</button>
      </div>
    </main>,
  );
  const heading = screen.getByRole("heading");
  heading.focus();
  fireEvent.keyDown(heading, { key: "ArrowRight" });
  expect(focused()).toBe("3");
});

test("a question over a dialog moves among its own buttons, not the dialog's rows", () => {
  setTvMode(true);
  render(
    <dialog open data-nav-rows="">
      <button data-n="0">Name</button>
      <button data-n="4">Cancel</button>
      <dialog open>
        <button data-n="3">Keep editing</button>
        <button data-n="5">Discard</button>
      </dialog>
    </dialog>,
  );
  const keep = screen.getByText("Keep editing");
  keep.focus();
  fireEvent.keyDown(keep, { key: "ArrowRight" });
  expect(focused()).toBe("5");
});

test("into one of a fieldset's sets of choices, focus lands on that set's own choice", () => {
  setTvMode(true);
  render(
    <main>
      <div data-nav-rows="">
        <fieldset>
          <input type="radio" name="a" aria-label="A1" defaultChecked data-n="0" />
          <input type="radio" name="a" aria-label="A2" data-n="1" />
          <input type="radio" name="b" aria-label="B1" data-n="3" />
          <input type="radio" name="b" aria-label="B2" defaultChecked data-n="4" />
        </fieldset>
        <button data-n="6">Save</button>
      </div>
    </main>,
  );
  const save = screen.getByText("Save");
  save.focus();
  fireEvent.keyDown(save, { key: "ArrowUp" });
  expect(focused()).toBe("4");
});

test("a control scrolled out of a list isn't a target from outside it", () => {
  setTvMode(true);
  render(
    <main>
      <button data-n="1">Find</button>
      <div style={{ overflowY: "auto" }} data-n="4">
        <button data-n="4">Line in view</button>
        <button data-n="7">Line below the list</button>
      </div>
      <button data-n="10">Newer</button>
    </main>,
  );
  const find = screen.getByText("Find");
  find.focus();
  fireEvent.keyDown(find, { key: "ArrowDown" });
  expect(focused()).toBe("4");
  screen.getByText("Line in view").remove();
  find.focus();
  fireEvent.keyDown(find, { key: "ArrowDown" });
  expect(focused()).toBe("10");
});

test("desktop arrows leave a text field only at the matching caret boundary", () => {
  startTv();
  render(
    <main data-browse="">
      <button data-n="0">Before</button>
      <input data-n="1" defaultValue="film" />
      <button data-n="2">After</button>
      <button data-n="4">Below</button>
    </main>,
  );
  const before = screen.getByText("Before");
  const after = screen.getByText("After");
  const field = screen.getByRole<HTMLInputElement>("textbox");
  before.focus();
  fireEvent.keyDown(before, { key: "ArrowRight" });
  expect(document.activeElement).toBe(field);
  field.setSelectionRange(0, 4);
  for (const key of ["ArrowLeft", "ArrowRight", "ArrowDown"]) expect(fireEvent.keyDown(field, { key })).toBe(true);
  field.setSelectionRange(0, 0);
  expect(fireEvent.keyDown(field, { key: "ArrowRight" })).toBe(true);
  fireEvent.keyDown(field, { key: "ArrowLeft" });
  expect(document.activeElement).toBe(before);
  fireEvent.keyDown(before, { key: "ArrowRight" });
  field.setSelectionRange(4, 4);
  expect(fireEvent.keyDown(field, { key: "ArrowLeft" })).toBe(true);
  fireEvent.keyDown(field, { key: "ArrowRight" });
  expect(document.activeElement).toBe(after);
  fireEvent.keyDown(after, { key: "ArrowLeft" });
  fireEvent.change(field, { target: { value: "" } });
  fireEvent.keyDown(field, { key: "ArrowDown" });
  expect(focused()).toBe("4");
});

test("a keyboard can leave Search entered with a controller in desktop layout", () => {
  startTv();
  setTvMode(false);
  render(
    <main data-browse="">
      <input type="search" data-n="0" />
      <button data-n="3">Movie</button>
    </main>,
  );
  const pad = makePad();
  plug(pad);
  screen.getByText("Movie").focus();
  press(pad, "up");
  expect(focused()).toBe("0");
  fireEvent.keyDown(screen.getByRole("searchbox"), { key: "ArrowDown" });
  expect(focused()).toBe("3");
  expect(onTv()).toBe(false);
});

test("Down from arrow-entered Search skips filters while editing and other entry methods keep native keys", () => {
  startTv();
  render(
    <>
      <form role="search" data-tv="bar">
        <input type="search" data-n="0" />
      </form>
      <main data-browse="">
        <button data-n="3">Filter</button>
        <section className="search-kind">
          <a href="/film" data-n="6">
            Film
          </a>
        </section>
      </main>
    </>,
  );
  const filter = screen.getByText("Filter");
  const field = screen.getByRole("searchbox");
  filter.focus();
  const enter = () => {
    fireEvent.keyDown(filter, { key: "ArrowUp" });
    expect(document.activeElement).toBe(field);
  };
  enter();
  for (const options of [{ shiftKey: true }, { ctrlKey: true }, { isComposing: true }]) {
    expect(fireEvent.keyDown(field, { key: "ArrowDown", ...options })).toBe(true);
  }
  field.setAttribute("aria-expanded", "true");
  expect(fireEvent.keyDown(field, { key: "ArrowDown" })).toBe(true);
  field.removeAttribute("aria-expanded");
  // Moving the mouse while typing must not strand focus in Search.
  fireEvent.pointerMove(document.body, { clientX: 120, clientY: 30 });
  fireEvent.keyDown(field, { key: "ArrowDown" });
  expect(focused()).toBe("6");
  field.focus();
  expect(fireEvent.keyDown(field, { key: "ArrowDown" })).toBe(true);
  filter.focus();
  enter();
  fireEvent.pointerDown(field);
  expect(fireEvent.keyDown(field, { key: "ArrowDown" })).toBe(true);
  filter.focus();
  enter();
  fireEvent.keyDown(field, { key: "Tab" });
  expect(fireEvent.keyDown(field, { key: "ArrowDown" })).toBe(true);
});

test("Down remembers the result until the search query or filter changes", () => {
  startTv();
  render(
    <>
      <form role="search" data-tv="bar">
        <input type="search" data-n="0" />
      </form>
      <main data-browse="">
        <div className="search">
          <button data-n="3">Filter</button>
          <section className="search-kind">
            <a href="/first" data-n="6">
              First
            </a>
            <a href="/second" data-n="7">
              Second
            </a>
          </section>
        </div>
      </main>
    </>,
  );
  const arrow = (key: string) => fireEvent.keyDown(document.activeElement!, { key });
  const backToField = () => {
    screen.getByText("Second").focus();
    arrow("ArrowUp");
    arrow("ArrowUp");
    expect(focused()).toBe("0");
  };
  const original = location.href;
  try {
    history.replaceState(null, "", "/search?q=a");
    backToField();
    arrow("ArrowDown");
    expect(focused()).toBe("7");
    for (const path of ["/search?q=a&kind=titles", "/search?q=b&kind=titles"]) {
      backToField();
      history.replaceState(null, "", path);
      arrow("ArrowDown");
      expect(focused()).toBe("6");
    }
    backToField();
    screen.getByText("Second").hidden = true;
    arrow("ArrowDown");
    expect(focused()).toBe("6");
  } finally {
    history.replaceState(null, "", original);
  }
});

test("desktop arrows leave fields, widgets, scroll regions, guide and player controls alone", () => {
  startTv();
  render(
    <main data-browse="">
      <input type="search" />
      <input type="range" />
      <select>
        <option>English</option>
      </select>
      <div tabIndex={0}>Read</div>
      <div role="slider" tabIndex={0} />
      <div className="lv-guide" data-lv-guide="">
        <button>Channel</button>
      </div>
      <div className="player">
        <button>Pause</button>
      </div>
      <form>
        <button>Save</button>
      </form>
      <button data-n="1">Next</button>
    </main>,
  );
  for (const el of document.querySelectorAll<HTMLElement>("main :is(input,select,button,[tabindex]):not([data-n])")) {
    el.dataset.n = "0";
    el.focus();
    expect(fireEvent.keyDown(el, { key: "ArrowRight" })).toBe(true);
    expect(document.activeElement).toBe(el);
  }
  const next = screen.getByText("Next");
  next.focus();
  expect(fireEvent.keyDown(next, { key: "ArrowLeft", altKey: true })).toBe(true);
  expect(document.activeElement).toBe(next);
});

test("reads nothing while no controller is connected", () => {
  render(<Grid />);
  expect(frames).toHaveLength(0);
  expect(document.documentElement.classList.contains("tv")).toBe(false);
});

test("an idle controller leaves desktop alone until the first deliberate stick movement", () => {
  render(<Grid />);
  const pad = makePad();
  plug(pad);
  pad.axes = [0.3, 0.2];
  frame();
  frame(1000);
  expect(onTv()).toBe(false);
  expect(sessionStorage.getItem("bosh-tv")).toBeNull();
  expect(document.documentElement.hasAttribute("data-pad-focus")).toBe(false);
  expect(document.activeElement).toBe(document.body);

  pad.axes = [0.9, 0];
  frame();
  expect(onTv()).toBe(true);
  expect(sessionStorage.getItem("bosh-tv")).toBe("1");
  frame();
  expect(focused()).toBe("0");
  expect(frames).toHaveLength(1);
});

test("a controller already connected at startup waits for new input", () => {
  stopGamepad();
  const pad = makePad();
  connected = [pad];
  render(<Grid />);
  const current = screen.getByText("Title 3");
  current.focus();
  startGamepad();
  frame();
  expect(onTv()).toBe(false);
  expect(document.activeElement).toBe(current);
  expect(sessionStorage.getItem("bosh-tv")).toBeNull();
  press(pad, "right");
  expect(onTv()).toBe(true);
  expect(focused()).toBe("4");
});

test("in a short sidebar, Down goes through its whole list before its foot, though that's drawn over it", () => {
  // The list has scrolled: Movies and Shows are drawn where the foot is, or below it.
  const tops: Record<string, number> = { Home: 0, Movies: 210, Shows: 260, Settings: 200 };
  vi.mocked(HTMLElement.prototype.getBoundingClientRect).mockImplementation(function (this: HTMLElement) {
    const top = tops[this.textContent!.trim()];
    return top === undefined ? new DOMRect(0, 0, 0, 0) : new DOMRect(0, top, 80, 40);
  });
  render(
    <aside data-tv="rail">
      <nav className="rail-nav">
        <a href="/">Home</a>
        <a href="/libraries/1">Movies</a>
        <a href="/libraries/2">Shows</a>
      </nav>
      <a href="/settings">Settings</a>
    </aside>,
  );
  const pad = makePad();
  beginNavigation(pad);
  act(() => screen.getByText("Home").focus());
  const seen = ["down", "down", "down", "up", "up", "up"].map((way) => {
    press(pad, way as "down" | "up");
    return document.activeElement?.textContent;
  });
  expect(seen).toEqual(["Movies", "Shows", "Settings", "Shows", "Movies", "Home"]);
});

test("a dialog owns first focus even when the page underneath is empty", () => {
  render(
    <>
      <aside data-tv="rail">
        <a href="/" aria-current="page" data-n="0">
          Home
        </a>
      </aside>
      <main />
      <div role="dialog">
        <button data-n="1">Cancel</button>
      </div>
    </>,
  );
  beginNavigation(makePad());
  expect(focused()).toBe("1");
});

test("an empty page skips the hidden rail and unavailable actions", () => {
  render(
    <>
      <aside data-tv="rail" hidden>
        <a href="/" aria-current="page" data-n="0">
          Home
        </a>
      </aside>
      <header data-tv="bar">
        <input data-n="1" />
      </header>
      <main>
        <button aria-disabled="true" data-n="2">
          Unavailable
        </button>
      </main>
    </>,
  );
  beginNavigation(makePad());
  expect(focused()).toBe("1");
});

test("pending focus survives a slow load and respects a move to the sidebar", async () => {
  vi.useFakeTimers();
  try {
    const page = (busy: boolean) => (
      <>
        <aside data-tv="rail">
          <a href="/" aria-current="page" data-n="0">
            Home
          </a>
        </aside>
        <main>{busy ? <div aria-busy="true" /> : <button data-n="1">Play</button>}</main>
      </>
    );
    const { rerender } = render(page(true));
    const pad = makePad();
    beginNavigation(pad);
    await vi.advanceTimersByTimeAsync(4000);
    expect(focused()).toBeUndefined();
    rerender(page(false));
    await Promise.resolve();
    expect(focused()).toBe("1");
    rerender(page(true));
    press(pad, "left");
    expect(focused()).toBe("0");
    rerender(page(false));
    await Promise.resolve();
    expect(focused()).toBe("0");
  } finally {
    vi.useRealTimers();
  }
});

test.each([true, false])(
  "TV starts on Details only during first scan when Continue Watching is present (scan: %s)",
  async (scanning) => {
    render(
      <main>
        <div className="home-continue">
          <button className="resume-card" data-page-start="" data-n="0">
            Resume
          </button>
        </div>
        <section className="home-feature" data-nav-vertical="">
          <div className="hero-copy">
            <a className="detail-link" data-page-start="arrivals" data-n="3" href="/works/film">
              Details
            </a>
          </div>
        </section>
        {scanning && (
          <section className="getting-ready" data-start-at="arrivals" data-nav-vertical="" data-n="11">
            <a href="/settings/libraries" data-n="11">
              See the scan
            </a>
          </section>
        )}
      </main>,
    );
    const pad = makePad();
    beginNavigation(pad);
    if (!scanning) {
      await vi.waitFor(() => expect(focused()).toBe("0"));
      return;
    }
    await vi.waitFor(() => expect(focused()).toBe("3"));
    press(pad, "down");
    expect(focused()).toBe("11");
    press(pad, "up");
    expect(focused()).toBe("3");
  },
);

test("Home's start waits to hear of a first scan, but not once a key asks to move", async () => {
  const home = (scan: React.ReactNode) => (
    <main>
      <div className="home-continue">
        <button className="resume-card" data-page-start="" data-n="0">
          Resume
        </button>
      </div>
      <section className="home-feature">
        <div className="hero-copy">
          <a className="detail-link" data-page-start="arrivals" href="/works/w1" data-n="3">
            Details
          </a>
        </div>
      </section>
      {scan}
    </main>
  );
  const { rerender } = render(home(<span hidden data-start-wait />));
  const pad = makePad();
  beginNavigation(pad);
  expect(document.activeElement).toBe(document.body);
  rerender(home(<section className="getting-ready" data-start-at="arrivals" />));
  await vi.waitFor(() => expect(focused()).toBe("3"));
  (document.activeElement as HTMLElement).blur();
  rerender(home(<span hidden data-start-wait />));
  press(pad, "down");
  await vi.waitFor(() => expect(focused()).toBe("0"));
});

test("an arrow pressed before a page has anything still moves once it does", async () => {
  const signIn = (form: boolean) => (
    <main>
      {form ? <span key="start" hidden data-start-wait /> : <span key="nav" hidden data-nav-wait />}
      {form && <input data-n="0" />}
      <a href="/invite" data-n="1">
        Use an invitation
      </a>
    </main>
  );
  const { rerender } = render(signIn(false));
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "down");
  rerender(signIn(true));
  await vi.waitFor(() => expect(focused()).toBe("0"));
});

test("TV focus waits for the playable card instead of trying to focus its skeleton", async () => {
  const { rerender } = render(
    <main>
      <div aria-busy="true" className="home-continue">
        <span className="resume-card" data-n="0" />
      </div>
    </main>,
  );
  beginNavigation(makePad());
  rerender(
    <main>
      <div className="home-continue">
        <button className="resume-card" data-page-start="" data-n="1">
          Resume
        </button>
      </div>
    </main>,
  );
  await vi.waitFor(() => expect(focused()).toBe("1"));
});

test("Right leaves the sidebar on the card that opened it", () => {
  render(
    <>
      <aside data-tv="rail">
        <a href="/" aria-current="page" data-n="0">
          Home
        </a>
        <a href="/settings" data-n="3">
          Settings
        </a>
      </aside>
      <main>
        <button data-n="1">Resume</button>
        <button data-n="4">Details</button>
      </main>
    </>,
  );
  const pad = makePad();
  beginNavigation(pad);
  expect(focused()).toBe("1");
  press(pad, "left");
  expect(focused()).toBe("0");
  press(pad, "down");
  expect(focused()).toBe("3");
  press(pad, "right");
  expect(focused()).toBe("1");
});

test("Up reaches the top bar past the keyboard skip link", () => {
  render(
    <>
      <a href="#content" data-n="3">
        Skip to content
      </a>
      <header data-tv="bar">
        <input type="search" data-n="0" />
      </header>
      <main id="content">
        <button data-n="6">Resume</button>
      </main>
    </>,
  );
  const pad = makePad();
  beginNavigation(pad);
  expect(focused()).toBe("6");
  press(pad, "up");
  expect(focused()).toBe("0");
  press(pad, "down");
  expect(focused()).toBe("6");
});

test("Down skips closed setup help and reaches Restore", () => {
  render(
    <main>
      <details>
        <summary data-n="0">Help</summary>
        <button data-n="3">Copy</button>
      </details>
      <a href="/restore" data-n="6">
        Restore
      </a>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  expect(focused()).toBe("0");
  press(pad, "down");
  expect(focused()).toBe("6");
  press(pad, "up");
  press(pad, "a");
  press(pad, "down");
  expect(focused()).toBe("3");
});

test("the D-pad and the left stick move focus as the arrows do", () => {
  render(<Grid />);
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "right");
  expect(focused()).toBe("1");
  press(pad, "down");
  expect(focused()).toBe("4");
  // The stick, past its deadzone; a lean within it does nothing.
  pad.axes = [0.3, 0.2];
  frame();
  expect(focused()).toBe("4");
  pad.axes = [0.9, 0.2];
  frame();
  expect(focused()).toBe("5");
  pad.axes = [0, 0];
  frame();
  pad.axes = [-0.1, -0.8];
  frame();
  expect(focused()).toBe("2");
});

test("a held direction repeats after a pause, then steadily", () => {
  render(
    <main>
      {Array.from({ length: 9 }, (_, n) => (
        <button key={n} type="button" data-n={n * 3}>
          {n}
        </button>
      ))}
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  hold(pad, "down");
  frame();
  expect(focused()).toBe("3");
  // Held, nothing more until the pause is over.
  frame(REPEAT_AFTER_MS - 50);
  expect(focused()).toBe("3");
  frame(50);
  expect(focused()).toBe("6");
  frame(REPEAT_MS);
  expect(focused()).toBe("9");
  frame(REPEAT_MS / 2);
  expect(focused()).toBe("9");
  frame(REPEAT_MS / 2);
  expect(focused()).toBe("12");
  // Let go and pressed again: at once.
  hold(pad, "down", false);
  frame();
  hold(pad, "down");
  frame();
  expect(focused()).toBe("15");
});

test("A presses what has focus; B goes back", () => {
  const pressed = vi.fn();
  render(<Grid onPress={pressed} />);
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "right");
  press(pad, "a");
  expect(pressed).toHaveBeenCalledWith(1);
  // A held doesn't press again.
  hold(pad, "a");
  frame();
  frame(1000);
  expect(pressed).toHaveBeenCalledTimes(2);
  hold(pad, "a", false);
  frame();
  const back = vi.spyOn(history, "back").mockImplementation(() => {});
  press(pad, "b");
  expect(back).toHaveBeenCalledOnce();
});

test("the press that connects a controller isn't acted on", () => {
  const pressed = vi.fn();
  render(<Grid onPress={pressed} />);
  const pad = makePad();
  hold(pad, "a");
  plug(pad);
  frame();
  frame();
  expect(pressed).not.toHaveBeenCalled();
  expect(onTv()).toBe(false);
  hold(pad, "a", false);
  frame();
  press(pad, "a");
  expect(onTv()).toBe(true);
  expect(focused()).toBe("0");
  expect(pressed).not.toHaveBeenCalled();
  press(pad, "a");
  expect(pressed).toHaveBeenCalledOnce();
});

test("B closes a dialog before going back", () => {
  render(
    <main>
      <button type="button" data-n={0}>
        Open
      </button>
      <div role="dialog">
        <button type="button" data-n={1}>
          Inside
        </button>
      </div>
    </main>,
  );
  const escapes = vi.fn();
  const listener = (e: KeyboardEvent) => e.key === "Escape" && escapes();
  document.addEventListener("keydown", listener);
  try {
    const back = vi.spyOn(history, "back").mockImplementation(() => {});
    const pad = makePad();
    plug(pad);
    press(pad, "b");
    expect(escapes).toHaveBeenCalledOnce();
    expect(back).not.toHaveBeenCalled();
  } finally {
    document.removeEventListener("keydown", listener);
  }
});

test("OK opens a dropdown, Back cancels and OK commits a single choice", () => {
  const changed = vi.fn();
  render(
    <main>
      <label>
        Genre
        <select data-n="0" defaultValue="a" onChange={(event) => changed(event.target.value)}>
          <option value="a">Any</option>
          <option value="b" disabled>
            Unavailable
          </option>
          <option value="c" hidden>
            Hidden
          </option>
          <optgroup label="Hidden group" hidden>
            <option value="hidden">Hidden too</option>
          </optgroup>
          <option value="d">Drama</option>
        </select>
      </label>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  const select = screen.getByRole("combobox");
  expect(fireEvent.keyDown(select, { key: "ArrowDown" })).toBe(false);
  expect(fireEvent.keyDown(select, { key: "Enter" })).toBe(false);
  const menu = screen.getByRole("dialog", { name: "Genre" });
  expect(menu.querySelectorAll("button")).toHaveLength(2);
  expect(document.activeElement?.textContent).toBe("Any");
  press(pad, "b");
  expect(menu.isConnected).toBe(false);
  expect(document.activeElement).toBe(select);
  expect(changed).not.toHaveBeenCalled();
  press(pad, "a");
  // The menu follows option order independently of layout and scroll.
  press(pad, "up");
  expect(document.activeElement?.textContent).toBe("Any");
  press(pad, "down");
  expect(document.activeElement?.textContent).toBe("Drama");
  expect(changed).not.toHaveBeenCalled();
  press(pad, "a");
  expect(changed).toHaveBeenCalledExactlyOnceWith("d");
  expect(document.activeElement).toBe(select);
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("Left and Right pass over a dropdown without changing it", () => {
  const changed = vi.fn();
  render(
    <main>
      <button type="button" data-n={0}>
        Before
      </button>
      <select data-n={1} defaultValue="b" onChange={(e) => changed(e.target.value)}>
        <option value="a">A</option>
        <option value="b">B</option>
        <option value="c">C</option>
      </select>
      <button type="button" data-n={2}>
        Next
      </button>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "right");
  expect(focused()).toBe("1");
  press(pad, "right");
  expect(focused()).toBe("2");
  press(pad, "left");
  press(pad, "left");
  expect(focused()).toBe("0");
  expect(changed).not.toHaveBeenCalled();
});

// The player, as far as its keys go: it listens on the document, as
// Player.tsx does, and plays the keys through player/keys.ts.
function Player({ heard }: { heard: (command: unknown) => void }) {
  return (
    <section className="player">
      <button type="button" className="p-play" data-n={0}>
        Play
      </button>
      <button type="button" data-n={1} onClick={() => heard("clicked")}>
        Subtitles
      </button>
      <div className="p-bar" role="slider" tabIndex={0} data-n={3} aria-valuenow={0} />
    </section>
  );
}

function playerHears() {
  const heard = vi.fn();
  const listener = (e: KeyboardEvent) => {
    const command = commandFor(e.key, { inField: false, onButton: false, inPanel: false });
    if (command !== null) heard(command);
  };
  document.addEventListener("keydown", listener);
  render(<Player heard={heard} />);
  return { heard, done: () => document.removeEventListener("keydown", listener) };
}

test("in the player: A plays and pauses with nothing focused, the shoulders seek, the triggers skip, Y skips the intro", () => {
  const { heard, done } = playerHears();
  try {
    const pad = makePad();
    plug(pad);
    // Focus stays out of the player as it starts (the player gives it to Play itself).
    expect(document.activeElement).toBe(document.body);
    press(pad, "a");
    expect(heard).toHaveBeenLastCalledWith("toggle");
    press(pad, "lb");
    expect(heard).toHaveBeenLastCalledWith("back10");
    press(pad, "rb");
    expect(heard).toHaveBeenLastCalledWith("forward10");
    press(pad, "lt");
    expect(heard).toHaveBeenLastCalledWith("previous");
    press(pad, "rt");
    expect(heard).toHaveBeenLastCalledWith("next");
    press(pad, "y");
    expect(heard).toHaveBeenLastCalledWith("skipIntro");
    // On a button, A presses it.
    act(() => (document.querySelector("[data-n='1']") as HTMLElement).focus());
    press(pad, "a");
    expect(heard).toHaveBeenLastCalledWith("clicked");
    // On the seek bar, A plays and pauses.
    act(() => (document.querySelector(".p-bar") as HTMLElement).focus());
    press(pad, "a");
    expect(heard).toHaveBeenLastCalledWith("toggle");
  } finally {
    done();
  }
});

test("a dialog open over the player has the arrows, A and Back, not the player", () => {
  const { heard, done } = playerHears();
  const pressed = vi.fn();
  const closed = vi.fn((e: Event) => e.preventDefault());
  render(
    <dialog open ref={(el) => el?.addEventListener("cancel", closed)}>
      <button data-n="0">Keep</button>
      <button data-n="3" onClick={() => pressed()}>
        Save
      </button>
    </dialog>,
  );
  try {
    const pad = makePad();
    beginNavigation(pad);
    act(() => screen.getByText("Keep").focus());
    press(pad, "down");
    expect(document.activeElement).toBe(screen.getByText("Save"));
    press(pad, "a");
    expect(pressed).toHaveBeenCalledTimes(1);
    press(pad, "b");
    expect(closed).toHaveBeenCalledTimes(1);
    // The arrows a player hears too, and leaves (`modalOpen`); it isn't sent what the shoulders stand for.
    heard.mockClear();
    press(pad, "rb");
    expect(heard).not.toHaveBeenCalled();
  } finally {
    done();
  }
});

test("in the player, Start shows the controls with focus on Play", () => {
  const { done } = playerHears();
  try {
    const shown = vi.fn();
    document.querySelector(".player")?.addEventListener("pointermove", shown);
    const pad = makePad();
    plug(pad);
    press(pad, "start");
    expect(shown).toHaveBeenCalledOnce();
    expect(document.activeElement?.className).toBe("p-play");
    // From Play, the D-pad moves between the player's buttons.
    press(pad, "right");
    expect(focused()).toBe("1");
  } finally {
    done();
  }
});

test("outside the player, its buttons do nothing", () => {
  const heard = vi.fn();
  document.addEventListener("keydown", heard);
  try {
    render(<Grid />);
    const pad = makePad();
    plug(pad);
    for (const name of ["lb", "rb", "lt", "rt", "y", "start"] as const) press(pad, name);
    expect(heard).not.toHaveBeenCalled();
  } finally {
    document.removeEventListener("keydown", heard);
  }
});

test("reading stops when the last controller goes, and while the tab is hidden", () => {
  render(<Grid />);
  const one = makePad();
  const two = makePad();
  plug(one);
  plug(two);
  frame();
  expect(frames).toHaveLength(1);
  unplug(one);
  frame();
  expect(frames).toHaveLength(1);
  unplug(two);
  expect(frames).toHaveLength(0);
  frame();
  expect(frames).toHaveLength(0);

  plug(one);
  expect(frames).toHaveLength(1);
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  expect(frames).toHaveLength(0);
  hidden.mockReturnValue(false);
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  expect(frames).toHaveLength(1);
  expect(onTv()).toBe(false);
  press(one, "right");
  expect(focused()).toBe("0");
  press(one, "right");
  expect(focused()).toBe("1");
});

test("a controller of another layout is left alone", () => {
  render(<Grid />);
  plug({ ...makePad(), mapping: "" });
  expect(frames).toHaveLength(0);
  expect(document.documentElement.classList.contains("tv")).toBe(false);
});

test("after ?tv=0, a controller moves focus but leaves the layout off", () => {
  window.history.replaceState(null, "", "/?tv=0");
  try {
    render(<Grid />);
    const pad = makePad();
    plug(pad);
    expect(document.documentElement.classList.contains("tv")).toBe(false);
    act(() => (document.querySelector("[data-n='0']") as HTMLElement).focus());
    press(pad, "right");
    expect(focused()).toBe("1");
    expect(document.documentElement.hasAttribute("data-pad-focus")).toBe(true);
    // A keyboard's arrows stay the page's.
    act(
      () =>
        void document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true })),
    );
    expect(focused()).toBe("1");
    fireEvent.pointerMove(document.body);
    expect(document.documentElement.hasAttribute("data-pad-focus")).toBe(false);
    expect(document.activeElement).toBe(document.body);
  } finally {
    window.history.replaceState(null, "", "/");
  }
});

test("the press that connects a second controller isn't acted on", () => {
  const pressed = vi.fn();
  render(<Grid onPress={pressed} />);
  plug(makePad());
  frame();
  const two = makePad();
  hold(two, "a");
  plug(two);
  frame();
  expect(pressed).not.toHaveBeenCalled();
});

test("a stick wavering at the deadzone presses once", () => {
  render(<Grid />);
  const pad = makePad();
  beginNavigation(pad);
  for (const x of [0.51, 0.45, 0.52, 0.4, 0.55]) {
    pad.axes = [x, 0];
    frame();
  }
  expect(focused()).toBe("1");
  pad.axes = [0.2, 0];
  frame();
  pad.axes = [0.6, 0];
  frame();
  expect(focused()).toBe("2");
});

test("a control of our own takes a controller's Left and Right once", () => {
  const stepped = vi.fn();
  render(
    <main>
      <div
        role="slider"
        tabIndex={0}
        data-n={0}
        aria-valuenow={0}
        onKeyDown={(e) => {
          stepped(e.key);
          e.preventDefault();
        }}
      />
      <button type="button" data-n={1}>
        Next
      </button>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "right");
  expect(stepped.mock.calls).toEqual([["ArrowRight"]]);
  expect(focused()).toBe("0");
});

test("A on a text field gives it Enter, then submits its form", () => {
  const entered = vi.fn();
  const submitted = vi.fn((e: { preventDefault(): void }) => e.preventDefault());
  render(
    <main>
      <form onSubmit={submitted}>
        <input data-n={0} aria-label="Name" onKeyDown={(e) => entered(e.key)} />
      </form>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "a");
  expect(entered).toHaveBeenCalledWith("Enter");
  expect(submitted).toHaveBeenCalledOnce();
});

test("in the live player, the triggers change channel", () => {
  const keys: string[] = [];
  const listener = (e: KeyboardEvent) => void keys.push(e.key);
  document.addEventListener("keydown", listener);
  try {
    render(<section className="player lv-player" />);
    const pad = makePad();
    plug(pad);
    press(pad, "lt");
    press(pad, "rt");
    press(pad, "y");
    expect(keys).toEqual(["ChannelDown", "ChannelUp"]);
  } finally {
    document.removeEventListener("keydown", listener);
  }
});

test("the first controller input redraws an existing desktop page in TV mode", () => {
  localStorage.setItem("bosh-sidebar", "collapsed");
  function Page() {
    const [, setN] = useState(0);
    useTvMode();
    const collapsed = useSidebarCollapsed();
    return (
      <main>
        <button type="button" data-n={0} onClick={() => setN((n) => n + 1)}>
          {document.documentElement.classList.contains("tv") ? "TV" : "Desk"} {collapsed ? "collapsed" : "open"}
        </button>
      </main>
    );
  }
  try {
    render(<Page />);
    expect(screen.getByRole("button").textContent).toBe("Desk collapsed");
    const pad = makePad();
    plug(pad);
    frame();
    expect(screen.getByRole("button").textContent).toBe("Desk collapsed");
    press(pad, "right");
    expect(screen.getByRole("button").textContent).toBe("TV open");
  } finally {
    localStorage.clear();
  }
});

test("a slider at its end lets a controller leave it", () => {
  render(
    <main>
      <div
        role="slider"
        tabIndex={0}
        data-n={0}
        aria-valuemin={0}
        aria-valuemax={10}
        aria-valuenow={10}
        onKeyDown={(e) => e.preventDefault()}
      />
      <button type="button" data-n={1}>
        Next
      </button>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "right");
  expect(focused()).toBe("1");
});

test("a widget that moves its own focus still hears a controller's arrows", () => {
  const heard = vi.fn();
  render(
    <main>
      <div role="grid" onKeyDown={(e) => heard(e.key)}>
        <button type="button" data-n={0}>
          Now
        </button>
      </div>
      <button type="button" data-n={1}>
        Outside
      </button>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "right");
  expect(heard).toHaveBeenCalledWith("ArrowRight");
});

test("a direction let go on the D-pad isn't kept by a stick resting short of the deadzone", () => {
  render(<Grid />);
  const pad = makePad();
  beginNavigation(pad);
  pad.axes = [0.4, 0];
  hold(pad, "right");
  frame();
  expect(focused()).toBe("1");
  hold(pad, "right", false);
  frame();
  frame(1000);
  expect(focused()).toBe("1");
});

test("a stick rolled from one way to another turns", () => {
  render(<Grid />);
  const pad = makePad();
  plug(pad);
  frame();
  act(() => (document.querySelector("[data-n='3']") as HTMLElement).focus());
  pad.axes = [0.9, 0];
  frame();
  expect(focused()).toBe("4");
  pad.axes = [0.4, -0.95];
  frame();
  expect(focused()).toBe("1");
});

test("a stick held at a diagonal keeps its way", () => {
  render(<Grid />);
  const pad = makePad();
  beginNavigation(pad);
  pad.axes = [0.7, 0.6];
  frame();
  expect(focused()).toBe("1");
  for (const axes of [
    [0.6, 0.62],
    [0.62, 0.6],
    [0.59, 0.63],
  ]) {
    pad.axes = axes;
    frame();
  }
  expect(focused()).toBe("1");
});

test("each controller's stick lets go on its own", () => {
  render(<Grid />);
  const one = makePad();
  const two = makePad();
  plug(one);
  plug(two);
  press(one, "a");
  one.axes = [0.9, 0];
  frame();
  expect(focused()).toBe("1");
  // Short of the deadzone but past letting go: still held, so no second press.
  one.axes = [0.4, 0];
  frame();
  one.axes = [0.9, 0];
  frame();
  expect(focused()).toBe("1");
});

test("a segmented control exits at the first enabled choice without changing selection", () => {
  startTv();
  setTvMode(true);
  render(
    <>
      <aside data-tv="rail">
        <a href="/" aria-current="page" data-n="0">
          Home
        </a>
      </aside>
      <main>
        <fieldset data-nav-segments="">
          <input name="period" type="radio" disabled data-n="3" />
          <input name="period" type="radio" defaultChecked data-n="4" />
          <input name="period" type="radio" data-n="5" />
        </fieldset>
      </main>
    </>,
  );
  const [, first, last] = screen.getAllByRole("radio") as HTMLInputElement[];
  last!.focus();
  fireEvent.keyDown(last!, { key: "ArrowLeft" });
  expect(document.activeElement).toBe(first);
  fireEvent.keyDown(first!, { key: "ArrowLeft" });
  expect(focused()).toBe("0");
  expect(first!.checked).toBe(true);
});

test("a short shelf reaches All from its last card and stops at the right edge", () => {
  startTv();
  setTvMode(true);
  render(
    <main>
      <section className="shelf">
        <div className="heading">
          <a href="/all" data-n="2">
            All
          </a>
        </div>
        <div className="poster-row">
          <a className="entry" href="/a" data-n="3">
            Film
          </a>
          <button className="entry" disabled data-n="4">
            Missing
          </button>
        </div>
        <button data-n="5">Outside</button>
      </section>
    </main>,
  );
  const film = screen.getByText("Film");
  film.focus();
  expect(fireEvent.keyDown(film, { key: "ArrowRight" })).toBe(false);
  expect(focused()).toBe("3");
  fireEvent.keyDown(film, { key: "ArrowUp" });
  expect(focused()).toBe("2");
});

test("library sections move across links and return to the last playable shelf card", () => {
  startTv();
  setTvMode(true);
  render(
    <main>
      <nav className="library-sections">
        <a href="/a" aria-current="page" data-n="0">
          A
        </a>
        <a href="/b" data-n="1">
          B
        </a>
      </nav>
      <div className="poster-row">
        <button className="resume-card" hidden data-n="3">
          Hidden
        </button>
        <button className="resume-card" data-n="4">
          One
        </button>
        <button className="resume-card" data-n="5">
          Two
        </button>
      </div>
    </main>,
  );
  screen.getByText("A").focus();
  for (const [key, to] of [
    ["Right", "1"],
    ["Down", "4"],
    ["Right", "5"],
    ["Up", "0"],
    ["Down", "5"],
  ]) {
    fireEvent.keyDown(document.activeElement!, { key: "Arrow" + key });
    expect(focused()).toBe(to);
  }
});

test("a controller collapses selected text before leaving the field", () => {
  render(
    <main>
      <button data-n="0">Before</button>
      <input data-n="1" defaultValue="Test" />
      <button data-n="2">After</button>
    </main>,
  );
  const pad = makePad();
  plug(pad);
  const field = screen.getByRole<HTMLInputElement>("textbox");
  field.focus();
  field.select();
  press(pad, "right");
  expect(focused()).toBe("1");
  expect(field.selectionStart).toBe(4);
  press(pad, "right");
  expect(focused()).toBe("2");
});

test("poster grids keep horizontal moves on the row and reach a short last row before Show more", () => {
  startTv();
  setTvMode(true);
  render(
    <main>
      <div className="poster-grid">
        {[0, 1, 2, 3].map((n) => (
          <a key={n} data-n={n} className="entry" href={"/" + n}>
            Film {n}
          </a>
        ))}
      </div>
      <button data-n="8" data-load-more="">
        Show more
      </button>
    </main>,
  );
  screen.getByText("Film 2").focus();
  for (const [key, to] of [
    ["Right", "2"],
    ["Down", "3"],
    ["Right", "3"],
    ["Down", "8"],
    ["Up", "3"],
  ]) {
    fireEvent.keyDown(document.activeElement!, { key: "Arrow" + key });
    expect(focused()).toBe(to);
  }
});

test("in a grid of titles that aren't here, each card's Request is a stop below its poster", () => {
  startTv();
  setTvMode(true);
  // Posters on the first line (0–2), their Requests on the next (3–5), then the next posters (6–8).
  render(
    <main>
      <ul className="poster-grid">
        {[0, 1, 2, 6, 7, 8].map((n) => (
          <li key={n} className="rq-card">
            <a data-n={n} className="entry" href={"/" + n}>
              Title {n}
            </a>
            {n < 3 && (
              <div className="rq-control">
                <button type="button" data-n={n + 3}>
                  Request {n}
                </button>
              </div>
            )}
          </li>
        ))}
      </ul>
    </main>,
  );
  screen.getByText("Title 1").focus();
  for (const [key, to] of [
    ["Down", "4"],
    ["Right", "5"],
    ["Down", "8"],
    ["Up", "5"],
    ["Up", "2"],
  ]) {
    fireEvent.keyDown(document.activeElement!, { key: "Arrow" + key });
    expect(focused()).toBe(to);
  }
});

test("in a grid of titles that aren't here, up and down from a card with no Request skip its neighbors'", () => {
  startTv();
  setTvMode(true);
  // Card 1 is requested: its Request (4) is gone, while 0 and 2 keep theirs (3, 5).
  render(
    <main>
      <ul className="poster-grid">
        {[0, 1, 2, 6, 7, 8].map((n) => (
          <li key={n} className="rq-card">
            <a data-n={n} className="entry" href={"/" + n}>
              Title {n}
            </a>
            {(n === 0 || n === 2) && (
              <div className="rq-control">
                <button type="button" data-n={n + 3}>
                  Request {n}
                </button>
              </div>
            )}
          </li>
        ))}
      </ul>
    </main>,
  );
  screen.getByText("Title 1").focus();
  for (const [key, to] of [
    ["Down", "7"],
    ["Up", "1"],
    ["Left", "0"],
    ["Down", "3"],
  ]) {
    fireEvent.keyDown(document.activeElement!, { key: "Arrow" + key });
    expect(focused()).toBe(to);
  }
});

test("a controller adjusts a native range once then exits at the end", () => {
  const change = vi.fn();
  render(
    <main>
      <input type="range" data-n="0" min="0" max="2" defaultValue="1" onInput={change} />
      <button data-n="1">Next</button>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "right");
  expect(change).toHaveBeenCalledOnce();
  expect(focused()).toBe("0");
  press(pad, "right");
  expect(change).toHaveBeenCalledOnce();
  expect(focused()).toBe("1");
});

test("a rating receives the original controller direction once even without cancelling", () => {
  const rate = vi.fn();
  render(
    <main>
      <div
        role="slider"
        data-n="0"
        tabIndex={0}
        aria-valuemin={0}
        aria-valuemax={10}
        aria-valuenow={5}
        onKeyDown={rate}
      />
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "right");
  expect(rate).toHaveBeenCalledOnce();
});

test("Down enters the selected guide cell and only Up from the first channel exits", () => {
  const move = vi.fn();
  render(
    <main>
      <button data-n="0">Guide filters</button>
      <div data-lv-guide="" onKeyDown={move}>
        <div role="row" aria-rowindex={1}>
          <button data-key="channel" data-n="3" tabIndex={-1}>
            Channel
          </button>
          <button data-key="now" data-n="4" tabIndex={0}>
            Now
          </button>
        </div>
      </div>
    </main>,
  );
  const pad = makePad();
  beginNavigation(pad);
  press(pad, "down");
  expect(focused()).toBe("4");
  press(pad, "left");
  expect(move).toHaveBeenCalledOnce();
  expect(focused()).toBe("4");
  press(pad, "up");
  expect(focused()).toBe("0");
});

test("the queue keeps controller focus inside and receives Back as Escape once", () => {
  const escape = vi.fn();
  render(
    <section
      className="player"
      onKeyDown={(event) => {
        if (event.key === "Escape") escape();
      }}
    >
      <button data-n="0">Background</button>
      <aside className="p-queue">
        <button data-n="1">Queue one</button>
        <button data-n="4">Queue two</button>
      </aside>
    </section>,
  );
  const pad = makePad();
  plug(pad);
  screen.getByText("Queue one").focus();
  press(pad, "left");
  expect(focused()).toBe("1");
  press(pad, "down");
  expect(focused()).toBe("4");
  press(pad, "b");
  expect(escape).toHaveBeenCalledOnce();
});

test("OK in a player dropdown commits the choice without toggling playback", () => {
  const change = vi.fn();
  render(
    <section className="player">
      <select data-n="0" onChange={change}>
        <option>English</option>
        <option>French</option>
      </select>
    </section>,
  );
  const pad = makePad();
  plug(pad);
  screen.getByRole("combobox").focus();
  press(pad, "a");
  press(pad, "down");
  press(pad, "a");
  expect(change).toHaveBeenCalledOnce();
  expect(screen.getByRole<HTMLSelectElement>("combobox").value).toBe("French");
});

test.each([false, true])("shelf moves reveal each new card immediately (repeat %s)", (repeat) => {
  startTv();
  render(
    <main data-browse="">
      <div className="poster-row">
        <button className="entry" data-n="0">
          One
        </button>
        <button className="entry" data-n="1">
          Two
        </button>
      </div>
    </main>,
  );
  const first = screen.getByText("One");
  const next = screen.getByText("Two");
  const scroll = vi.fn();
  next.scrollIntoView = scroll;
  first.focus();
  fireEvent.keyDown(first, { key: "ArrowRight", repeat });
  expect(document.activeElement).toBe(next);
  expect(scroll).toHaveBeenCalledWith(expect.objectContaining({ behavior: "instant" }));
});

test("desktop arrows leave the first channel and stay inside program details", () => {
  startTv();
  const { rerender } = render(
    <main data-browse="">
      <button data-n="0">Filters</button>
      <div data-lv-guide="">
        <div role="row" aria-rowindex={1}>
          <button data-key="now" data-n="3">
            Now
          </button>
        </div>
      </div>
    </main>,
  );
  const arrow = (key: string) => fireEvent.keyDown(document.activeElement!, { key });
  screen.getByText("Filters").focus();
  arrow("ArrowDown");
  expect(focused()).toBe("3");
  arrow("ArrowUp");
  expect(focused()).toBe("0");
  rerender(
    <main data-browse="">
      <button data-n="1">Background</button>
      <dialog open data-tv="panel">
        <h2 tabIndex={-1} data-n="0">
          Program
        </h2>
        <button data-n="3">Watch</button>
        <button data-n="4">Record</button>
      </dialog>
    </main>,
  );
  screen.getByText("Program").focus();
  arrow("ArrowDown");
  expect(focused()).toBe("3");
  arrow("ArrowRight");
  expect(focused()).toBe("4");
  arrow("ArrowUp");
  expect(focused()).toBe("4");
});

test("controller input resumes the desktop stop after a pointer move without activating it", () => {
  startTv();
  setTvMode(false);
  const click = vi.fn();
  render(
    <main data-browse="">
      <button data-n="0">Start</button>
      <button data-n="1" onClick={click}>
        Second
      </button>
    </main>,
  );
  fireEvent.keyDown(document.body, { key: "ArrowDown" });
  fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
  expect(focused()).toBe("1");
  fireEvent.pointerMove(document.body);
  expect(document.activeElement).toBe(document.body);
  const pad = makePad();
  beginNavigation(pad);
  expect(focused()).toBe("1");
  expect(click).not.toHaveBeenCalled();
  press(pad, "a");
  expect(click).toHaveBeenCalledOnce();
});

test.each(["flat", "card", "resume-item"])(
  "a %s shelf measures only the next card and skips disabled neighbors",
  (kind) => {
    startTv();
    render(
      <main data-browse="">
        <div className="poster-row">
          {["First", "Next", "Missing", "Last"].map((name, index) => {
            const button = (
              <button
                key={name}
                className={kind === "resume-item" ? "resume-card" : "entry"}
                disabled={name === "Missing"}
                data-n={index === 3 ? 2 : index}
              >
                {name}
              </button>
            );
            return kind === "flat" ? (
              button
            ) : (
              <div key={name} className={kind}>
                {button}
                <button>More</button>
              </div>
            );
          })}
        </div>
      </main>,
    );
    const first = screen.getByText("First");
    first.focus();
    const last = screen.getByText("Last");
    const measure = vi.fn(() => new DOMRect(200, 0, 80, 80));
    last.getBoundingClientRect = measure;
    fireEvent.keyDown(first, { key: "ArrowRight" });
    expect(focused()).toBe("1");
    expect(measure).not.toHaveBeenCalled();
    fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
    expect(document.activeElement).toBe(last);
  },
);

test("Left from the guide's channel column returns to the sidebar, on any row", () => {
  startTv();
  setTvMode(true);
  render(
    <>
      <nav data-tv="rail">
        <a href="/live" aria-current="page" data-n="0">
          Live TV
        </a>
      </nav>
      <main>
        <div data-lv-guide="">
          <div role="row" aria-rowindex={5}>
            <button data-key="4:c" data-n="4">
              Channel
            </button>
            <button data-key="4:100" data-n="5">
              Now
            </button>
          </div>
        </div>
      </main>
    </>,
  );
  screen.getByText("Now").focus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
  expect(focused()).toBe("5");
  screen.getByText("Channel").focus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
  expect(focused()).toBe("0");
});

test("Up from a library's first shelf reaches the shelf's own link before the tabs", () => {
  startTv();
  setTvMode(true);
  render(
    <main>
      <nav className="library-sections">
        <a href="/a" aria-current="page" data-n="0">
          A
        </a>
      </nav>
      <section className="shelf">
        <div className="heading">
          <a href="/collection" data-n="5">
            View collection
          </a>
        </div>
        <div className="poster-row">
          <button className="entry" data-n="6">
            One
          </button>
          <button className="entry" data-n="8">
            Two
          </button>
        </div>
      </section>
    </main>,
  );
  screen.getByText("Two").focus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
  expect(focused()).toBe("5");
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
  expect(focused()).toBe("0");
  // A card the link isn't above still returns to the selected tab.
  screen.getByText("One").focus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
  expect(focused()).toBe("0");
});

test("on a TV the arrows leave a date until OK starts editing it, and leave a number", () => {
  startTv();
  setTvMode(true);
  // Edit details saves on an Enter nothing else has taken.
  const enter = vi.fn();
  render(
    <main onKeyDown={(event) => event.key === "Enter" && !event.defaultPrevented && enter()}>
      <button data-n="3">Before</button>
      <input type="date" aria-label="Since" defaultValue="2026-12-01" data-n="4" />
      <button data-n="5">More</button>
      <button data-n="6">First</button>
      <input type="number" aria-label="Streams" defaultValue="12" data-n="7" />
      <button data-n="8">Last</button>
    </main>,
  );
  const since = screen.getByLabelText("Since");
  since.focus();
  fireEvent.keyDown(since, { key: "ArrowRight" });
  expect(focused()).toBe("5");
  since.focus();
  // OK: every arrow is the browser's, for the parts, until OK again. A click goes to another part.
  expect(fireEvent.keyDown(since, { key: "Enter" })).toBe(false);
  fireEvent.pointerDown(since);
  for (const key of ["ArrowRight", "ArrowLeft", "ArrowUp", "ArrowDown"])
    expect(fireEvent.keyDown(since, { key })).toBe(true);
  expect(focused()).toBe("4");
  fireEvent.keyDown(since, { key: "Enter" });
  fireEvent.keyDown(since, { key: "ArrowLeft" });
  expect(focused()).toBe("3");
  expect(enter).not.toHaveBeenCalled();
  // Leaving ends it as well.
  since.focus();
  fireEvent.keyDown(since, { key: "Enter" });
  since.blur();
  since.focus();
  fireEvent.keyDown(since, { key: "ArrowRight" });
  expect(focused()).toBe("5");
  screen.getByLabelText("Streams").focus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
  expect(focused()).toBe("8");
});

test("an unavailable card is a stop in its shelf", () => {
  startTv();
  setTvMode(true);
  render(
    <main>
      <div className="poster-row">
        <a href="/a" className="entry" data-n="0">
          Here
        </a>
        <a href="/b" className="entry unavailable" data-n="1">
          Offline
        </a>
        <a href="/c" className="entry" data-n="2">
          After
        </a>
      </div>
    </main>,
  );
  screen.getByText("Here").focus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
  expect(focused()).toBe("1");
});

test("A in a dialog's field sends its form only once Save is on", () => {
  const sent = vi.fn();
  function Edit() {
    const [name, setName] = useState("Robin");
    return (
      <Dialog open title="Edit" onClose={() => undefined} editor={{ dirty: name !== "Robin" }}>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            sent(name);
          }}
        >
          <input aria-label="Name" value={name} onChange={(event) => setName(event.target.value)} />
          <DialogSave>Save</DialogSave>
        </form>
      </Dialog>
    );
  }
  render(<Edit />);
  const pad = makePad();
  beginNavigation(pad);
  act(() => screen.getByLabelText("Name").focus());
  press(pad, "a");
  expect(sent).not.toHaveBeenCalled();
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Sam" } });
  press(pad, "a");
  expect(sent.mock.calls).toEqual([["Sam"]]);
});

test("with a controller, A starts editing a date and a time, the directions step their parts, and A or leaving ends it", () => {
  startTv();
  setTvMode(true);
  const sent = vi.fn((event: React.FormEvent) => event.preventDefault());
  function Between() {
    const [day, setDay] = useState("2026-01-31");
    const [time, setTime] = useState("23:05");
    return (
      <main>
        <form onSubmit={sent} onKeyDown={(event) => event.key === "Enter" && !event.defaultPrevented && sent(event)}>
          <input type="date" aria-label="Day" value={day} onChange={(e) => setDay(e.target.value)} data-n="0" />
          <input type="time" aria-label="Time" value={time} onChange={(e) => setTime(e.target.value)} data-n="1" />
          <button data-n="2">Show</button>
        </form>
      </main>
    );
  }
  render(<Between />);
  const day = screen.getByLabelText<HTMLInputElement>("Day");
  const time = screen.getByLabelText<HTMLInputElement>("Time");
  const pad = makePad();
  plug(pad);
  act(() => day.focus());
  // Until A, a direction leaves it.
  press(pad, "right");
  expect(focused()).toBe("1");
  press(pad, "left");
  expect(focused()).toBe("0");
  // Month, day, year, as this language writes them.
  press(pad, "a");
  expect(day.dataset.part).toBe("month");
  press(pad, "up");
  // No February 31.
  expect(day.value).toBe("2026-02-28");
  press(pad, "right");
  press(pad, "up");
  expect([day.value, day.dataset.part]).toEqual(["2026-02-01", "day"]);
  press(pad, "right");
  press(pad, "right");
  press(pad, "down");
  expect([day.value, day.dataset.part, focused()]).toEqual(["2025-02-01", "year", "0"]);
  // A remote's go on from the part that's marked, not the browser's own.
  expect(fireEvent.keyDown(day, { key: "ArrowUp" })).toBe(false);
  expect([day.value, day.dataset.part]).toEqual(["2026-02-01", "year"]);
  press(pad, "a");
  expect(day.dataset.part).toBeUndefined();
  press(pad, "right");
  expect(focused()).toBe("1");
  // What's typed goes to the browser's own part, so the mark goes.
  act(() => day.focus());
  press(pad, "a");
  press(pad, "right");
  fireEvent.keyDown(day, { key: "5" });
  expect(day.dataset.part).toBeUndefined();
  press(pad, "right");
  // 11 PM and one more is 12 PM: each part turns by itself, as the browser's do.
  press(pad, "a");
  press(pad, "up");
  expect(time.value).toBe("12:05");
  press(pad, "right");
  // Held, it repeats.
  hold(pad, "down");
  frame();
  frame(REPEAT_AFTER_MS);
  frame(REPEAT_MS);
  hold(pad, "down", false);
  frame();
  expect(time.value).toBe("12:02");
  act(() => time.blur());
  expect(time.dataset.part).toBeUndefined();
  act(() => time.focus());
  press(pad, "right");
  expect(focused()).toBe("2");
  // A is the field's here, never its form's.
  expect(sent).not.toHaveBeenCalled();
});

test("a controller starts an empty date at today", () => {
  startTv();
  setTvMode(true);
  vi.useFakeTimers({ now: new Date(2026, 11, 25, 23, 30), toFake: ["Date"] });
  try {
    render(
      <main>
        <input type="date" aria-label="Released" data-n="0" />
      </main>,
    );
    const released = screen.getByLabelText<HTMLInputElement>("Released");
    const pad = makePad();
    plug(pad);
    act(() => released.focus());
    press(pad, "right");
    press(pad, "a");
    expect(released.value).toBe("");
    press(pad, "up");
    expect(released.value).toBe("2026-12-25");
    press(pad, "up");
    expect(released.value).toBe("2026-01-25");
  } finally {
    vi.useRealTimers();
  }
});
