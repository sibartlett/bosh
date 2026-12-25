// The arrows a remote has, over whole pages: each part's own way through it
// (the modules beside this one), as shell/tv.ts asks them.
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState, type ReactNode } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { padPress, setTvMode, startTv, stopTv } from "../shell/tv";
import { serve } from "../testing";
import { FolderPicker } from "../ui/FolderPicker";
import { showModal } from "../ui/modal";
import { outOfSight } from "./scroll";

// What a test lays out: data-at="x y width height". jsdom lays nothing out.
beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const [x = 0, y = 0, w = 0, h = 0] = (this.dataset.at ?? (this.matches("[data-nav-dismiss]") ? "0 0 100 100" : ""))
      .split(" ")
      .map(Number);
    // The bars at the top stay there as the page scrolls, and so does a list of areas, which scrolls what's in it.
    const list = this.closest("[data-tv=list]");
    const by = list ? (this === list ? 0 : list.scrollTop) : this.closest("[data-tv=bar]") ? 0 : scrolled;
    return new DOMRect(x, y - by, w, h);
  });
  vi.spyOn(window, "scrollBy").mockImplementation(((to: ScrollToOptions) => (scrolled += to.top!)) as never);
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => scrolled);
  vi.spyOn(document.documentElement, "scrollHeight", "get").mockImplementation(() => pageHeight);
  startTv();
  setTvMode(true);
});

afterEach(() => {
  stopTv();
  cleanup();
  scrolled = 0;
  pageHeight = 2000;
  document.documentElement.removeAttribute("dir");
  sessionStorage.clear();
  localStorage.removeItem("bosh-tv");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

let scrolled = 0;
let pageHeight = 2000;
const named = (name: string) => screen.getByText(name, { selector: "a, button, summary" });
const focused = () => document.activeElement?.getAttribute("aria-label") ?? document.activeElement?.textContent;
/** Presses each key in turn from what has focus, and says where each led. */
const press = (...keys: string[]) =>
  keys.map((key) => {
    fireEvent.keyDown(document.activeElement!, { key });
    return focused();
  });

const rail = (at: string) => (
  <nav data-tv="rail">
    <a href="/" aria-current="page" data-at={at}>
      Home
    </a>
  </nav>
);

test("right to left, a shelf ends at the left and the sidebar is past its first card", () => {
  document.documentElement.dir = "rtl";
  render(
    <>
      {rail("900 0 100 40")}
      <main>
        <div className="poster-row">
          {["One", "Two", "Three"].map((name, i) => (
            <a key={name} href={`/${name}`} className="entry" data-at={`${700 - i * 100} 0 80 80`}>
              {name}
            </a>
          ))}
        </div>
      </main>
    </>,
  );
  named("One").focus();
  expect(press("ArrowLeft", "ArrowLeft", "ArrowLeft")).toEqual(["Two", "Three", "Three"]);
  expect(press("ArrowRight", "ArrowRight", "ArrowRight")).toEqual(["Two", "One", "Home"]);
});

test("right to left, a row's controls and a short shelf's link are met as they're drawn", () => {
  document.documentElement.dir = "rtl";
  render(
    <>
      {rail("900 0 100 40")}
      <main>
        <div data-nav-rows="">
          <button data-at="100 0 80 40">Left</button>
          <button data-at="300 0 80 40">Middle</button>
          <button data-at="500 0 80 40">Right</button>
        </div>
        <section className="shelf">
          <div className="heading">
            <a href="/all" data-at="100 100 80 40">
              All
            </a>
          </div>
          <div className="poster-row">
            <a href="/one" className="entry" data-at="700 150 80 80">
              One
            </a>
            <a href="/two" className="entry" data-at="600 150 80 80">
              Two
            </a>
          </div>
        </section>
      </main>
    </>,
  );
  named("Middle").focus();
  expect(press("ArrowLeft", "ArrowRight", "ArrowRight", "ArrowRight")).toEqual(["Left", "Middle", "Right", "Home"]);
  named("Two").focus();
  expect(press("ArrowUp")).toEqual(["All"]);
});

test("an unavailable Continue Watching card is a stop, so its Remove can be reached", () => {
  render(
    <main>
      <div className="poster-row">
        {["One", "Two", "Three"].map((name, i) => (
          <div key={name} className="resume-item">
            <button className="resume-card" aria-disabled={name === "Two" || undefined} data-at={`${i * 100} 50 80 80`}>
              {name}
            </button>
            <button data-at={`${i * 100 + 50} 0 30 30`}>Remove {name}</button>
          </div>
        ))}
      </div>
    </main>,
  );
  named("One").focus();
  expect(press("ArrowRight", "ArrowUp")).toEqual(["Two", "Remove Two"]);
});

test("a library's Collections: Down from the tabs reaches Sort, and its tools move sideways", () => {
  render(
    <>
      {rail("0 0 80 40")}
      <main className="library">
        <nav className="library-sections">
          <a href="/recommended" data-at="100 0 100 40">
            Recommended
          </a>
          <a href="/library" data-at="500 0 100 40">
            Library
          </a>
          <a href="/collections" aria-current="page" data-at="700 0 100 40">
            Collections
          </a>
        </nav>
        <div data-nav-toolbar="">
          <select aria-label="Sort" data-at="100 60 100 40">
            <option>A to Z</option>
          </select>
          <a href="/new" data-at="800 60 100 40">
            New collection
          </a>
        </div>
        <a href="/c/1" className="entry" data-at="300 120 100 100">
          Film night
        </a>
      </main>
    </>,
  );
  named("Collections").focus();
  expect(press("ArrowDown")).toEqual(["Sort"]);
  expect(press("ArrowRight", "ArrowRight", "ArrowLeft", "ArrowLeft")).toEqual([
    "New collection",
    "New collection",
    "Sort",
    "Home",
  ]);
});

test("on a desktop, Down from a library's tabs passes a Sort that's its only tool", () => {
  setTvMode(false);
  render(
    <main className="library" data-browse="">
      <nav className="library-sections">
        <a href="/collections" aria-current="page" data-at="100 0 100 40">
          Collections
        </a>
      </nav>
      <div data-nav-toolbar="">
        <select aria-label="Sort" data-at="100 60 100 40" />
      </div>
      <a href="/c/1" className="entry" data-at="100 120 100 100">
        Film night
      </a>
    </main>,
  );
  named("Collections").focus();
  expect(press("ArrowDown")).toEqual(["Film night"]);
});

test("Up comes back to a poster read on from, before the row above it", () => {
  render(
    <main data-at="0 0 900 1400">
      <ul className="poster-grid">
        {["One", "Two"].map((name, i) => (
          <li key={name}>
            <a href={`/${name}`} className="entry" data-at={`0 ${50 + i * 110} 100 100`}>
              {name}
            </a>
          </li>
        ))}
      </ul>
      <p data-at="0 1200 900 100">What this library leaves out</p>
    </main>,
  );
  named("Two").focus();
  press("ArrowDown", "ArrowDown", "ArrowDown");
  expect(scrolled).toBe(360);
  // From 160, it's in sight again below the top after two.
  expect(press("ArrowUp", "ArrowUp", "ArrowUp")).toEqual(["Two", "Two", "One"]);
});

test("a library's tools move sideways past what's nearer above and below them", () => {
  render(
    <main className="library">
      <div data-nav-toolbar="">
        <button data-at="300 60 100 40">Filters</button>
        <button data-at="1600 60 100 40">Scan now</button>
      </div>
      <a href="#H" data-at="500 110 20 40">
        H
      </a>
    </main>,
  );
  named("Filters").focus();
  expect(press("ArrowRight", "ArrowLeft")).toEqual(["Scan now", "Filters"]);
});

test("a text box keeps Up and Down between its lines, and gives them up at its ends", async () => {
  render(
    <main>
      <button data-at="0 0 100 40">Above</button>
      <textarea aria-label="Message" defaultValue={"one\ntwo"} data-at="0 50 100 40" />
      <button data-at="0 100 100 40">Below</button>
    </main>,
  );
  const box = screen.getByLabelText<HTMLTextAreaElement>("Message");
  box.focus();
  box.setSelectionRange(7, 7);
  expect(press("ArrowDown")).toEqual(["Below"]);
  box.focus();
  box.setSelectionRange(0, 0);
  expect(press("ArrowUp")).toEqual(["Above"]);
  // In the middle the key is the browser's, which here moves the caret a line.
  box.focus();
  box.setSelectionRange(1, 1);
  expect(fireEvent.keyDown(box, { key: "ArrowDown" })).toBe(true);
  box.setSelectionRange(5, 5);
  await new Promise((done) => setTimeout(done));
  expect(focused()).toBe("Message");
  // On the last line it moves nothing, and the arrow leaves.
  expect(fireEvent.keyDown(box, { key: "ArrowDown" })).toBe(true);
  await waitFor(() => expect(focused()).toBe("Below"));
});

test("selecting text to a field's end stays in the field, and asks nothing more of it", async () => {
  render(
    <main>
      <button data-at="0 0 100 40">Above</button>
      <textarea aria-label="Message" defaultValue={"one\ntwo"} data-at="0 50 100 40" />
      <button data-at="0 100 100 40">Below</button>
    </main>,
  );
  const box = screen.getByLabelText<HTMLTextAreaElement>("Message");
  box.focus();
  const timers = vi.spyOn(window, "setTimeout");
  for (const [key, from, to] of [
    ["ArrowDown", 4, 7],
    ["ArrowDown", 7, 7],
    ["ArrowLeft", 0, 3],
  ] as const) {
    box.setSelectionRange(from, to);
    expect(fireEvent.keyDown(box, { key, shiftKey: true })).toBe(true);
  }
  // Without Shift as well, Left and Right are the caret's while there's a selection to leave.
  expect(fireEvent.keyDown(box, { key: "ArrowLeft" })).toBe(true);
  expect(timers).not.toHaveBeenCalled();
  expect(focused()).toBe("Message");
});

test("Down past the last control scrolls only to what's still unread, never from the sidebar or a list", () => {
  render(
    <>
      {rail("0 0 80 40")}
      <main data-at="100 0 900 2000">
        <nav data-tv="list">
          <a href="/logs" data-at="100 0 100 40">
            Logs
          </a>
        </nav>
        <button data-at="300 0 100 40">Save</button>
        <p data-at="300 900 100 100">What saving does.</p>
      </main>
    </>,
  );
  for (const name of ["Home", "Logs"]) {
    named(name).focus();
    // Not the browser's either, which would scroll the page a line.
    expect(fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" })).toBe(false);
    expect(scrolled).toBe(0);
  }
  named("Save").focus();
  press("ArrowDown", "ArrowDown");
  expect(scrolled).toBe(240);
  press("ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown");
  const end = scrolled;
  // The last line, at 1000, is in sight in a window of 768. Not the empty rest of the page.
  expect(end).toBeGreaterThanOrEqual(1000 - innerHeight);
  expect(end).toBeLessThan(1000 - innerHeight + 120);
  expect(focused()).toBe("Save");
  // Up comes back to the control before it moves on.
  press("ArrowUp", "ArrowUp");
  expect(scrolled).toBe(end - 240);
});

test("a list with keys of its own doesn't pass an opened line as Down scrolls through it", () => {
  const moved = vi.fn();
  render(
    <main data-at="0 0 900 1400">
      <div data-tv-arrows="" onKeyDown={moved}>
        <button aria-expanded="true" aria-controls="line" data-at="0 600 200 40">
          A line
        </button>
        <p id="line" data-at="0 640 900 300">
          What it says
        </p>
      </div>
    </main>,
  );
  named("A line").focus();
  press("ArrowDown", "ArrowDown");
  expect([scrolled, moved.mock.calls.length]).toEqual([240, 0]);
  press("ArrowDown");
  expect([scrolled, moved.mock.calls.length]).toEqual([240, 1]);
});

test("a page with nothing to focus is read from the bar above it", () => {
  render(
    <>
      <header data-tv="bar">
        <button data-at="0 0 100 40">Menu</button>
      </header>
      <main data-at="0 40 900 1400">
        <h1 data-at="0 50 900 60">A long page</h1>
        <p data-at="0 900 900 100">The end of a long page</p>
      </main>
    </>,
  );
  named("Menu").focus();
  press("ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown");
  expect(scrolled).toBeGreaterThanOrEqual(1000 - innerHeight);
  press("ArrowUp", "ArrowUp", "ArrowUp");
  expect(scrolled).toBeLessThan(120);
});

test("a page that can't scroll keeps no arrow for what's cut off below it", () => {
  pageHeight = innerHeight;
  render(
    <main data-at="0 0 900 760">
      <details open data-at="0 100 900 600">
        <summary data-at="0 100 200 40">Show as a table</summary>
        <p data-at="0 700 900 300">Ten rows, clipped</p>
        <select aria-label="Saving" disabled data-at="0 150 100 40" />
      </details>
      <button data-at="0 720 100 40">Next</button>
    </main>,
  );
  named("Show as a table").focus();
  expect(press("ArrowDown")).toEqual(["Next"]);
});

test("Down from an open disclosure reads what it opened before passing it", () => {
  const page = (inside: ReactNode) => (
    <main data-at="0 0 900 1400">
      <details open data-at="0 600 900 500">
        <summary data-at="0 600 200 40">Show as a table</summary>
        {inside}
      </details>
      <button data-at="0 1200 100 40">Next</button>
    </main>
  );
  const { rerender } = render(page(<p>Ten rows</p>));
  named("Show as a table").focus();
  // It ends at 1100, in a window of 768: three steps of 120.
  expect(press("ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown")).toEqual([
    "Show as a table",
    "Show as a table",
    "Show as a table",
    "Next",
  ]);
  expect(scrolled).toBeGreaterThanOrEqual(1100 - innerHeight);
  scrolled = 0;
  rerender(
    page(
      <button data-at="700 700 100 40" type="button">
        Inside
      </button>,
    ),
  );
  named("Show as a table").focus();
  expect(press("ArrowDown")).toEqual(["Inside"]);
});

test("in a dialog drawn in a page that fits the screen, the dialog scrolls to what has focus, not the page", () => {
  const scrolledTo: Element[] = [];
  HTMLElement.prototype.scrollIntoView = function () {
    scrolledTo.push(this);
  };
  vi.stubGlobal("scrollTo", vi.fn());
  render(
    <main>
      <div data-nav-fits="">
        <dialog>
          <button data-at="0 100 200 40">First</button>
          <button data-at="0 900 200 40">Last</button>
        </dialog>
      </div>
    </main>,
  );
  showModal(document.querySelector("dialog")!);
  named("First").focus();
  expect(press("ArrowDown")).toEqual(["Last"]);
  expect(scrolledTo).toEqual([named("Last")]);
  expect(window.scrollTo).not.toHaveBeenCalled();
  // @ts-expect-error -- jsdom has none: the fake, gone again.
  delete HTMLElement.prototype.scrollIntoView;
});

test("the arrows and Back are for the dialog opened last, wherever it is in the page", () => {
  render(
    <main>
      <dialog aria-label="Second">
        <button data-at="0 0 100 40">Two</button>
        <button data-at="0 50 100 40">Two more</button>
      </dialog>
      <dialog aria-label="First">
        <button data-at="0 0 100 40">One</button>
        <button data-at="0 50 100 40">One more</button>
      </dialog>
    </main>,
  );
  const dialog = (name: string) => document.querySelector<HTMLDialogElement>(`[aria-label=${name}]`)!;
  showModal(dialog("First"));
  showModal(dialog("Second"));
  named("Two").focus();
  expect(press("ArrowDown")).toEqual(["Two more"]);
  press("GoBack");
  expect([dialog("First").hasAttribute("open"), dialog("Second").hasAttribute("open")]).toEqual([true, false]);
});

test("Back closes an open folder picker, not the page", async () => {
  serve({
    "GET /api/v1/folders": () => ({ status: 200, body: { path: "/", parent: null, items: [], folders: [] } }),
  });
  const back = vi.spyOn(history, "back").mockImplementation(() => {});
  function Form() {
    const [name, setName] = useState("");
    return (
      <main>
        <input aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} />
        <FolderPicker onChoose={() => {}} buttonLabel="Add a folder" label="Folders" />
      </main>
    );
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Form />
    </QueryClientProvider>,
  );
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Films" } });
  fireEvent.click(screen.getByText("Add a folder"));
  await screen.findByLabelText("Folders");
  press("GoBack");
  expect(screen.queryByLabelText("Folders")).toBeNull();
  expect(back).not.toHaveBeenCalled();
  await waitFor(() => expect(focused()).toBe("Add a folder"));
  press("GoBack");
  expect(back).toHaveBeenCalledTimes(1);
});

test("a folder opened keeps the page where it is: the list holds its height until the next is read", async () => {
  let answer = () => {};
  const read = new Promise<void>((done) => (answer = done));
  const items = [{ name: "Films", path: "/media/Films" }];
  serve({
    "GET /api/v1/folders": async (_body, url) => {
      const path = url.searchParams.get("path");
      if (path) await read;
      return { status: 200, body: { path: path ?? "/media", parent: path && "/media", items, more: false } };
    },
  });
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(200);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <FolderPicker onChoose={() => {}} buttonLabel="Add a folder" label="Folders" />
    </QueryClientProvider>,
  );
  fireEvent.click(screen.getByText("Add a folder"));
  const picker = await screen.findByLabelText("Folders");
  const focus = vi.spyOn(HTMLElement.prototype, "focus");
  fireEvent.click(await screen.findByRole("button", { name: "Films" }));
  expect(document.activeElement).toBe(picker);
  expect(focus.mock.calls).toEqual([[{ preventScroll: true }]]);
  const list = picker.querySelector("ul")!.parentElement!;
  expect(list.style.minHeight).toBe("200px");
  answer();
  await waitFor(() => expect(list.style.minHeight).toBe(""));
});

const seen = { outlineWidth: "4px", outlineOffset: "4px" };

test("a title's page scrolled down to Play leaves its link back under the top bar whole, if Play stays in sight", () => {
  // As the browser does it: no further than shows the element whole.
  Element.prototype.scrollIntoView = function (this: Element) {
    const { bottom } = this.getBoundingClientRect();
    if (bottom > innerHeight) scrolled += bottom - innerHeight;
  };
  const page = (play: number) => (
    <>
      <header data-tv="bar" data-at="0 0 900 60" />
      <main>
        <a href="/movies" data-at="100 80 80 40">
          Movies
        </a>
        <button className="action" data-page-start="" style={seen} data-at={`100 ${play} 80 40`}>
          Play
        </button>
      </main>
    </>
  );
  try {
    // 40 down brings Play in, with the link at 40 to 80, half under the bar.
    const { unmount } = render(page(innerHeight));
    press("ArrowDown");
    expect([focused(), scrolled]).toEqual(["Play", 60]);
    unmount();
    // Far enough down already with Play's ring in sight, it goes no further.
    scrolled = 0;
    render(page(innerHeight + 40));
    press("ArrowDown");
    expect([focused(), scrolled]).toEqual(["Play", 88]);
  } finally {
    // @ts-expect-error -- jsdom has none: the fake, gone again.
    delete Element.prototype.scrollIntoView;
  }
});

test("a settings page opens at its top on a TV: its list scrolls, not the page", () => {
  const area = (name: string, y: number, current: string) => (
    <li>
      <a href={`/${name}`} aria-current={name === current ? "page" : undefined} data-at={`0 ${y} 200 40`}>
        {name}
      </a>
    </li>
  );
  const list = (current: string) => (
    <nav data-tv="list" data-at="0 68 200 400">
      <p id="media" data-at="0 76 200 20">
        Media
      </p>
      <ul aria-labelledby="media">
        {area("Libraries", 100, current)}
        {area("Playback", 150, current)}
      </ul>
      <p id="upkeep" data-at="0 410 200 20">
        Upkeep
      </p>
      <ul aria-labelledby="upkeep">
        {area("Backups", 440, current)}
        {area("Logs", 490, current)}
      </ul>
    </nav>
  );
  render(
    <>
      <header data-tv="bar" data-at="0 0 900 60" />
      <main>
        {list("Backups")}
        <div data-nav-rows="">
          <button data-at="300 80 100 40">Back up now</button>
        </div>
      </main>
    </>,
  );
  const nav = document.querySelector<HTMLElement>("[data-tv=list]")!;
  Object.defineProperty(nav, "scrollHeight", { value: 470 });
  const sees = (el: Element) => {
    const [box, at] = [nav.getBoundingClientRect(), el.getBoundingClientRect()];
    return at.top >= box.top && at.bottom <= box.bottom;
  };
  press("ArrowDown");
  // As far as shows the link with room for its ring, and no further.
  expect([focused(), nav.scrollTop]).toEqual(["Backups", 24]);
  // From the last link, to the list's own end.
  press("ArrowDown");
  expect([focused(), nav.scrollTop]).toEqual(["Logs", 470]);
  // A group's first link shows the group's name too.
  press("ArrowUp");
  expect([focused(), sees(screen.getByText("Upkeep"))]).toEqual(["Backups", true]);
  press("ArrowUp", "ArrowUp");
  expect([focused(), sees(screen.getByText("Media"))]).toEqual(["Libraries", true]);
  // Into the page and back: the page's own link, scrolled to again.
  expect(press("ArrowRight", "ArrowLeft")).toEqual(["Back up now", "Backups"]);
  expect(sees(named("Backups"))).toBe(true);
  expect(scrolled).toBe(0);
});

test("a page that scrolls itself to a section takes focus from its link, though a TV's list stays in sight", () => {
  render(
    <main>
      <nav data-tv="list" data-at="0 68 200 400">
        <a href="/appearance" aria-current="page" data-at="0 100 200 40">
          Appearance
        </a>
      </nav>
      <h1 data-at="300 80 200 40">Profile</h1>
      <button data-at="300 140 100 40">Rename</button>
      <button data-at="300 700 100 40">Theme</button>
    </main>,
  );
  press("ArrowDown");
  expect(focused()).toBe("Appearance");
  scrolled = 600;
  fireEvent.scroll(window);
  expect(focused()).toBe("Theme");
});

test("with TV mode off, a controller scrolls a settings page no further than shows its link and the link's ring", () => {
  setTvMode(false);
  document.documentElement.setAttribute("data-pad-focus", "");
  render(
    <main>
      <nav data-tv="list">
        <a href="/backups" aria-current="page" style={seen} data-at={`0 ${innerHeight - 20} 100 40`}>
          Backups
        </a>
      </nav>
      <button data-at="300 0 100 40">Back up now</button>
    </main>,
  );
  padPress("ArrowDown");
  expect([focused(), scrolled]).toEqual(["Backups", 28]);
  document.documentElement.removeAttribute("data-pad-focus");
});

test("the player's help and details are read to their end with Up and Down", () => {
  const box = { overflowY: "auto" } as const;
  render(
    <section className="player">
      <button data-at="0 900 80 40">Pause</button>
      <div role="dialog">
        <div style={box}>
          <button data-at="800 0 40 40">Close help</button>
        </div>
      </div>
      <aside data-tv="panel" style={box}>
        <button data-at="800 0 40 40">Close details</button>
      </aside>
    </section>,
  );
  for (const name of ["Close help", "Close details"]) {
    const area = named(name).parentElement!;
    Object.defineProperties(area, { scrollHeight: { value: 500 }, clientHeight: { value: 200 } });
    area.scrollBy = ((to: ScrollToOptions) => (area.scrollTop += to.top!)) as never;
    named(name).focus();
    expect(press("ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown")).toEqual(Array(4).fill(name));
    expect(area.scrollTop).toBeGreaterThanOrEqual(300);
    press("ArrowUp");
    expect(area.scrollTop).toBeLessThan(300);
  }
});

/** A set of choices side by side, 100 apart from `x`, as `Segmented` draws them. */
const choices = (x: number, step = 100, props: object = {}) => (
  <fieldset {...props}>
    {["Day", "Week", "Month"].map((name, i) => (
      <input
        key={name}
        type="radio"
        name="period"
        aria-label={name}
        defaultChecked={name === "Week"}
        data-at={`${x + i * step} 100 80 40`}
      />
    ))}
  </fieldset>
);
/** The choice, once the page has heard the arrow. */
const chosen = async () => {
  await act(() => new Promise<void>((done) => setTimeout(done)));
  return document.querySelector<HTMLInputElement>("input:checked")?.ariaLabel;
};

test.each([
  ["on a page", {}],
  ["that leads to the sidebar", { "data-nav-segments": "" }],
])("a remote chooses along a row of choices %s, and doesn't go round from its ends", async (_, props) => {
  render(
    <>
      {rail("0 0 80 40")}
      <main>
        {choices(100, 100, props)}
        <button data-at="500 100 80 40">Refresh</button>
        <a href="/history" data-at="600 20 80 40">
          History
        </a>
      </main>
    </>,
  );
  screen.getByLabelText("Week").focus();
  expect(press("ArrowRight")).toEqual(["Month"]);
  expect(await chosen()).toBe("Month");
  // Past the last, what's level with it, as along any row. The choice stays.
  expect(press("ArrowRight", "ArrowLeft", "ArrowLeft", "ArrowLeft")).toEqual(["Refresh", "Month", "Week", "Day"]);
  expect(await chosen()).toBe("Day");
  expect(press("ArrowLeft")).toEqual(["Home"]);
  expect(await chosen()).toBe("Day");
});

test("with nothing past them, the last of a row of choices keeps focus and stays chosen", async () => {
  render(
    <main>
      {choices(100)}
      {/* Nearer than nothing, but on another row. */}
      <a href="/history" data-at="420 20 80 40">
        History
      </a>
    </main>,
  );
  screen.getByLabelText("Month").focus();
  fireEvent.click(document.activeElement!);
  // Not the browser's, which would go round to the first.
  expect(fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" })).toBe(false);
  expect([focused(), await chosen()]).toEqual(["Month", "Month"]);
});

test("a desktop's own arrow keys along a row of choices stay the browser's, round from its end", () => {
  setTvMode(false);
  render(
    <>
      {rail("0 0 80 40")}
      <main data-browse="">{choices(100, 100, { "data-nav-segments": "" })}</main>
    </>,
  );
  named("Home").focus();
  expect(press("ArrowRight")).toEqual(["Week"]);
  screen.getByLabelText("Month").focus();
  expect(fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" })).toBe(true);
});

test("right to left, a remote goes along a row of choices as it's drawn", async () => {
  document.documentElement.dir = "rtl";
  render(<main>{choices(500, -100)}</main>);
  screen.getByLabelText("Week").focus();
  expect(press("ArrowLeft", "ArrowLeft", "ArrowRight", "ArrowRight", "ArrowRight")).toEqual([
    "Month",
    "Month",
    "Week",
    "Day",
    "Day",
  ]);
  expect(await chosen()).toBe("Day");
});

test("a controller goes along a row of choices without choosing", async () => {
  render(<main>{choices(100)}</main>);
  screen.getByLabelText("Week").focus();
  act(() => void padPress("ArrowRight"));
  expect([focused(), await chosen()]).toEqual(["Month", "Week"]);
  act(() => void padPress("ArrowRight"));
  expect([focused(), await chosen()]).toEqual(["Month", "Week"]);
});

test("choices one above another are left with Left and Right where a page keeps its own columns", async () => {
  // A profile's Sees: its libraries, beside what it can see.
  render(
    <main data-nav-rows="">
      <div data-nav-rows="off">
        <fieldset>
          <input type="radio" name="all" aria-label="Every library" defaultChecked data-at="100 100 20 20" />
          <input type="radio" name="all" aria-label="Chosen ones" data-at="100 140 20 20" />
        </fieldset>
        <a href="/kids" data-at="500 100 80 20">
          What Kids sees
        </a>
      </div>
    </main>,
  );
  screen.getByLabelText("Every library").focus();
  expect(press("ArrowRight", "ArrowLeft")).toEqual(["What Kids sees", "Every library"]);
  expect(await chosen()).toBe("Every library");
  // OK still chooses.
  expect(press("ArrowDown", "Enter")).toEqual(["Chosen ones", "Chosen ones"]);
  expect(await chosen()).toBe("Chosen ones");
});

test("in the player, a remote leaves a list of choices sideways", () => {
  render(
    <section className="player">
      <div className="p-panel" role="dialog">
        <input type="radio" name="audio" aria-label="English" defaultChecked data-at="100 100 20 20" />
        <input type="radio" name="audio" aria-label="French" data-at="100 140 20 20" />
        <input type="radio" name="subtitles" aria-label="Off" defaultChecked data-at="400 100 20 20" />
      </div>
    </section>,
  );
  screen.getByLabelText("English").focus();
  expect(press("ArrowRight", "ArrowRight", "ArrowLeft")).toEqual(["Off", "Off", "English"]);
  expect(screen.getByLabelText<HTMLInputElement>("English").checked).toBe(true);
});

test("an arrow's choice is made once the page has heard the arrow", async () => {
  // As Appearance knows it by, to save only the theme settled on.
  const heard: string[] = [];
  render(
    <main onKeyDown={() => heard.push("arrow")} onChange={() => heard.push("choice")}>
      {choices(100)}
    </main>,
  );
  screen.getByLabelText("Week").focus();
  press("ArrowRight");
  expect(await chosen()).toBe("Month");
  expect(heard).toEqual(["arrow", "choice"]);
});

test.each([
  ["", {}],
  [" in a form", { "data-nav-rows": "" }],
])("past a row of choices%s, another set is met at its current one", async (_, props) => {
  render(
    <main {...props}>
      {choices(100)}
      <fieldset>
        <input type="radio" name="kind" aria-label="Films" data-at="500 100 80 40" />
        <input type="radio" name="kind" aria-label="Shows" defaultChecked data-at="600 100 80 40" />
      </fieldset>
    </main>,
  );
  screen.getByLabelText("Month").focus();
  expect(press("ArrowRight")).toEqual(["Shows"]);
  expect(await chosen()).toBe("Week");
});

test("past a row of choices, a page with its own columns is left by distance", () => {
  render(
    <main data-nav-rows="">
      <div data-nav-rows="off">
        {choices(100)}
        <a href="/kids" data-at="600 300 80 40">
          What Kids sees
        </a>
      </div>
    </main>,
  );
  screen.getByLabelText("Month").focus();
  expect(press("ArrowRight")).toEqual(["What Kids sees"]);
});

test("a long dialog's title and foot are its first row and its last, wherever it has scrolled", () => {
  // Scrolled: the first poster is above what stays at the top, the last below what stays at the foot.
  render(
    <dialog data-nav-rows="" aria-label="Choose artwork">
      <div className="dialog-head">
        <button data-at="700 20 40 40">Close</button>
      </div>
      <button data-at="100 -10 80 40">First</button>
      <button data-at="100 300 80 40">Second</button>
      <button data-at="100 620 80 40">Third</button>
      <div className="dialog-save">
        <button data-at="600 580 80 40">Save</button>
      </div>
    </dialog>,
  );
  showModal(document.querySelector("dialog")!);
  named("Second").focus();
  expect(press("ArrowDown", "ArrowDown", "ArrowUp", "ArrowUp", "ArrowUp", "ArrowUp")).toEqual([
    "Third",
    "Save",
    "Third",
    "Second",
    "First",
    "Close",
  ]);
});

test("what's under a dialog's title or its foot is out of sight", () => {
  render(
    <dialog open>
      <div className="dialog-head" data-at="0 0 400 100" />
      <input aria-label="Under the title" data-at="0 80 80 40" />
      <input aria-label="Between" data-at="0 200 80 40" />
      <input aria-label="Under the foot" data-at="0 480 80 40" />
      <div className="dialog-save" data-at="0 500 400 100" />
    </dialog>,
  );
  const out = (name: string) => [false, true].map((down) => outOfSight(screen.getByLabelText(name), down));
  expect([out("Under the title"), out("Between"), out("Under the foot")]).toEqual([
    [true, false],
    [false, false],
    [false, true],
  ]);
});
