// Where a remote's focus lands once choosing something changed the page
// under it (DESIGN.md#focus-and-keyboard): on what was chosen, in the list
// beside the page, among the page's tabs or in a set of choices.
import { act, cleanup, render } from "@testing-library/react";
import { MemoryRouter, useNavigate } from "react-router";
import { Fragment, type ReactNode } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { setTvMode, stopTv, useTvFocus } from "./tv";

let go: (to: string) => void;
let show: (page: ReactNode) => void;

/** The shell's part in it: the page's content, replaced as the address changes. */
function Shell({ children }: { children: ReactNode }) {
  useTvFocus();
  const navigate = useNavigate();
  go = (to) => void navigate(to);
  return children;
}

/** Shows `page` as at `/before`. */
function start(page: ReactNode) {
  let shown = 0;
  const at = (content: ReactNode) => (
    <MemoryRouter initialEntries={["/before"]}>
      <Shell>
        <Fragment key={shown++}>{content}</Fragment>
      </Shell>
    </MemoryRouter>
  );
  const { rerender } = render(at(page));
  show = (next) => rerender(at(next));
}

/** Focus on `id`, then the page it chose, at an address of its own: its controls are drawn afresh, so focus must land. */
function choose(id: string, next: ReactNode) {
  act(() => document.getElementById(id)!.focus());
  expect(document.activeElement?.id).toBe(id);
  show(next);
  act(() => go(`/from-${id}`));
}

const focused = () => document.activeElement?.id;

beforeEach(() => {
  setTvMode(true);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(() => new DOMRect(0, 100, 80, 40));
});
afterEach(() => {
  cleanup();
  stopTv();
  sessionStorage.clear();
  localStorage.removeItem("bosh-tv");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const areas = (key: string, current: string) => (
  <nav data-tv="list">
    {["users", "live"].map((area) => (
      <a key={area} id={`${key}-${area}`} href={`/${area}`} aria-current={area === current ? "page" : undefined}>
        {area}
      </a>
    ))}
  </nav>
);
const tabs = (key: string, current: string) => (
  <nav>
    {["one", "two"].map((tab) => (
      <a key={tab} id={`${key}-${tab}`} href={`/${tab}`} aria-current={tab === current ? "page" : undefined}>
        {tab}
      </a>
    ))}
  </nav>
);
const choices = (key: string, name: string, chosen: string) => (
  <fieldset>
    {["day", "week"].map((value) => (
      <input
        key={value}
        id={`${key}-${value}`}
        type="radio"
        name={name}
        value={value}
        checked={value === chosen}
        readOnly
      />
    ))}
  </fieldset>
);
const play = (key: string) => (
  <button id={`${key}-play`} type="button">
    Play
  </button>
);

test("an area chosen from the list keeps focus on the list, on the area now open", () => {
  const page = (key: string, current: string) => (
    <main>
      {areas(key, current)}
      {play(key)}
    </main>
  );
  start(page("a", "users"));
  choose("a-live", page("b", "live"));
  expect(focused()).toBe("b-live");
});

test("from the page itself, focus goes to the page's start, not the list", () => {
  const page = (key: string) => (
    <main>
      {areas(key, "users")}
      {play(key)}
    </main>
  );
  start(page("a"));
  choose("a-play", page("b"));
  expect(focused()).toBe("b-play");
});

test("a tab chosen keeps focus on it; the page Back returns to starts as any does", () => {
  const page = (key: string, current: string) => (
    <main>
      {play(key)}
      {tabs(key, current)}
    </main>
  );
  start(page("a", "one"));
  choose("a-two", page("b", "two"));
  expect(focused()).toBe("b-two");
  // The current tab isn't the one focus was on: this page wasn't its choice.
  choose("b-two", page("c", "one"));
  expect(focused()).toBe("c-play");
});

test("on a TV a tab that keeps focus is measured itself, not the page's heading, and scrolled to", () => {
  const page = (key: string, current: string) => (
    <main>
      <h1>Title</h1>
      {play(key)}
      {tabs(key, current)}
    </main>
  );
  let at = 700;
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    return this.matches("nav a") ? new DOMRect(0, at, 80, 40) : new DOMRect(0, -300, 80, 40);
  });
  vi.stubGlobal("innerHeight", 540);
  const scrollBy = vi.spyOn(window, "scrollBy").mockImplementation(() => {});
  start(page("a", "one"));
  choose("a-two", page("b", "two"));
  expect(focused()).toBe("b-two");
  expect(scrollBy).toHaveBeenCalledWith(expect.objectContaining({ top: 200 }));
  // On a page that's scrolled, its heading out of sight.
  at = 300;
  vi.stubGlobal("scrollY", 400);
  choose("b-one", page("c", "one"));
  expect(focused()).toBe("c-one");
});

test("a choice keeps focus on its own set's current one, among several", () => {
  const page = (key: string, chosen: string) => (
    <main>
      {play(key)}
      {choices(`${key}-other`, "other", "day")}
      {choices(key, "period", chosen)}
    </main>
  );
  start(page("a", "day"));
  choose("a-week", page("b", "week"));
  expect(focused()).toBe("b-week");
});

test("a choice outside the page is found in it, but the list beside the page comes first", () => {
  const page = (key: string, list: boolean) => (
    <>
      {choices(`${key}-bar`, "period", "day")}
      <main>
        {list && areas(key, "users")}
        {play(key)}
        {choices(key, "period", "week")}
      </main>
    </>
  );
  start(page("a", false));
  choose("a-bar-week", page("b", false));
  expect(focused()).toBe("b-week");
  choose("b-bar-week", page("c", true));
  expect(focused()).toBe("c-users");
});

test("focus waiting in the sidebar for a page with nothing yet goes on to the page, unless the person acted", () => {
  const settings = (
    <nav data-tv="rail">
      <a id="settings" href="/settings" aria-current="page">
        Settings
      </a>
    </nav>
  );
  for (const acted of [undefined, "keydown", "click"]) {
    // Outside the page that changes, as the sidebar is.
    render(settings);
    start(<main />);
    expect(focused()).toBe("settings");
    if (acted) window.dispatchEvent(new Event(acted));
    show(<main>{areas("a", "live")}</main>);
    act(() => go("/settings/live"));
    expect(focused()).toBe(acted ? "settings" : "a-live");
    cleanup();
  }
});
