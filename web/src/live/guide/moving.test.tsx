// Moving through the guide (DESIGN.md#focus-and-keyboard, "Live TV's keys"):
// the stars, a row still loading, and a cell that goes while it's needed.
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetShellShown } from "../../shell/Shell";
import { setTvMode, startTv, stopTv } from "../../shell/tv";
import { me, serve, start, type Route } from "../../testing";

const channel = (n: number, favorite = false) => ({
  id: `ch${n}`,
  name: `Channel ${n}`,
  number: String(n),
  logo: false,
  offline: false,
  favorite,
  group: "g1",
  quality: "hd",
});

/** `total` channels from 1, each with a program on now and one after it. */
function rows(url: URL, total: number, favorite = false) {
  const from = Number(url.searchParams.get("cursor") ?? "0");
  const limit = Number(url.searchParams.get("limit") ?? "50");
  const now = Date.now() - 10 * 60_000;
  const program = (title: string, start: number) => ({
    title,
    start,
    stop: start + 60 * 60_000,
    categories: [],
    movie: false,
    live: false,
    new: false,
  });
  return {
    rows: Array.from({ length: Math.max(0, Math.min(total - from, limit)) }, (_, i) => ({
      channel: channel(from + i + 1, favorite),
      programs: [program(`Now ${from + i + 1}`, now), program(`Next ${from + i + 1}`, now + 60 * 60_000)],
    })),
    total,
    next: from + limit < total ? String(from + limit) : null,
  };
}

const group = (channels: number, favorites = 0) => ({
  status: 200,
  body: {
    favorites,
    recent: 0,
    items: [{ id: "g1", name: "Everything", channels, pinned: false, region: null, start_here: false }],
  },
});

function signedIn(channels: number, routes: Record<string, Route> = {}) {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/server/settings": () => ({ status: 200, body: { name: "Bosh", country: "GB", language: "en" } }),
    "GET /api/v1/live/groups": () => group(channels),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: [], pinned: false },
    }),
    "GET /api/v1/live/guide": (_, url) => ({ status: 200, body: rows(url, channels) }),
    ...routes,
  });
  start("/live");
}

let stars = true;
// On a TV, what the page puts focus on has to be drawn.
let drawn = false;
beforeEach(() => {
  stars = true;
  drawn = false;
  vi.stubGlobal("scrollTo", vi.fn());
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    return (this.matches(".lv-star") ? stars : drawn) ? new DOMRect(0, 0, 36, 36) : new DOMRect();
  });
});

afterEach(() => {
  setTvMode(false);
  stopTv();
  localStorage.removeItem("bosh-tv");
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  forgetShellShown();
});

const focused = () => document.activeElement?.getAttribute("aria-label")?.replace(/,.*/, "");
const press = (...keys: string[]) =>
  keys.map((key) => {
    fireEvent.keyDown(document.activeElement!, { key });
    return focused();
  });
/** By its name alone: finding by role among 120 rows takes seconds. */
const labeled = (name: string) =>
  waitFor(() => {
    const found = document.querySelector<HTMLElement>(`.lv-guide [aria-label^="${name}"]`);
    if (!found) throw new Error(`${name} isn't drawn`);
    return found;
  });

test("a channel's star is between the channel and its programs, and the stars are a column", async () => {
  signedIn(3);
  (await labeled("Watch 1 Channel 1")).focus();
  expect(press("ArrowRight", "ArrowDown", "ArrowRight", "ArrowLeft", "ArrowLeft")).toEqual([
    "Add Channel 1 to Favorites",
    "Add Channel 2 to Favorites",
    "Now 2",
    "Add Channel 2 to Favorites",
    "Watch 2 Channel 2",
  ]);
  // Still one stop for Tab, wherever the arrows left it.
  press("ArrowRight");
  expect([...document.querySelectorAll(".lv-guide [tabindex='0']")]).toEqual([document.activeElement]);
  // A phone draws no star.
  press("ArrowLeft");
  stars = false;
  expect(press("ArrowRight", "ArrowLeft")).toEqual(["Now 2", "Watch 2 Channel 2"]);
});

test("focus put elsewhere while a row loads stays there", async () => {
  const loads: (() => void)[] = [];
  signedIn(200, {
    "GET /api/v1/live/guide": async (_, url) => {
      if (Number(url.searchParams.get("cursor") ?? "0") >= 50) await new Promise<void>((done) => loads.push(done));
      return { status: 200, body: rows(url, 200) };
    },
  });
  (await labeled("Watch 1 Channel 1")).focus();
  // Down to the last row loaded, then past it.
  for (let i = 0; i < 49; i++) press("ArrowDown");
  expect(focused()).toBe("Watch 50 Channel 50");
  press("ArrowDown");
  expect(focused()).toBe("Watch 50 Channel 50");
  const chosen = await labeled("Watch 48 Channel 48");
  act(() => chosen.focus());
  expect(chosen.tabIndex).toBe(0);
  loads.forEach((load) => load());
  await labeled("Watch 51 Channel 51");
  expect(focused()).toBe("Watch 48 Channel 48");
});

test("a program's details close onto its cell, though its row was scrolled away", async () => {
  signedIn(200);
  const opener = await labeled("Now 2,");
  opener.focus();
  fireEvent.click(opener);
  await screen.findByRole("dialog", { name: "Now 2" });
  const scroller = document.querySelector<HTMLElement>(".lv-guide-scroll")!;
  scroller.scrollTop = 6000;
  fireEvent.scroll(scroller);
  await waitFor(() => expect(opener.isConnected).toBe(false));
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  await waitFor(() => expect(focused()).toBe("Now 2"));
  expect(scroller.scrollTop).toBeLessThan(200);
});

test("a list that changes doesn't bring back a cell scrolled away by hand", async () => {
  let total = 200;
  signedIn(200, { "GET /api/v1/live/guide": (_, url) => ({ status: 200, body: rows(url, total) }) });
  const cell = await labeled("Now 2,");
  cell.focus();
  const scroller = document.querySelector<HTMLElement>(".lv-guide-scroll")!;
  scroller.scrollTop = 6000;
  fireEvent.scroll(scroller);
  await waitFor(() => expect(cell.isConnected).toBe(false));
  total = 190;
  scroller.scrollTop = 9000;
  fireEvent.scroll(scroller);
  await labeled("Watch 140 Channel 140");
  expect(scroller.scrollTop).toBe(9000);
});

test("the last favorite's star taken away, focus goes to the one before it", async () => {
  let favorites = 3;
  signedIn(3, {
    "GET /api/v1/live/groups": () => group(3, favorites),
    "GET /api/v1/live/guide": (_, url) => ({ status: 200, body: rows(url, favorites, true) }),
    "DELETE /api/v1/live/channels/ch3/favorite": () => {
      favorites = 2;
      return { status: 204 };
    },
  });
  const star = (await screen.findAllByRole("button", { name: "Remove Channel 3 from Favorites" })).at(-1)!;
  star.focus();
  fireEvent.click(star);
  await waitFor(() => expect(star.isConnected).toBe(false));
  await waitFor(() => expect(focused()).toBe("Remove Channel 2 from Favorites"));
});

/** The TV layout, whose page puts focus on its first control when what had it is gone. */
function onTv() {
  drawn = true;
  startTv();
  setTvMode(true);
}

test("on a TV, a channel's number leads to it though its row is still loading", async () => {
  onTv();
  const loads: (() => void)[] = [];
  signedIn(400, {
    "GET /api/v1/live/channels/place": () => ({ status: 200, body: { place: 299 } }),
    "GET /api/v1/live/guide": async (_, url) => {
      if (Number(url.searchParams.get("cursor") ?? "0") >= 200) await new Promise<void>((done) => loads.push(done));
      return { status: 200, body: rows(url, 400) };
    },
  });
  const cell = await labeled("Now 2,");
  act(() => cell.focus());
  press("3", "0", "0", "Enter");
  await waitFor(() => expect(loads.length).toBeGreaterThan(0));
  await waitFor(() => expect(cell.isConnected).toBe(false));
  loads.forEach((load) => load());
  await waitFor(() => expect(focused()).toBe("Now 300"));
});

test("a control chosen while the guide waits to have focus back keeps it", async () => {
  onTv();
  const loads: (() => void)[] = [];
  let slow = false;
  signedIn(200, {
    "GET /api/v1/live/guide": async (_, url) => {
      if (slow) await new Promise<void>((done) => loads.push(done));
      return { status: 200, body: rows(url, 200) };
    },
    "GET /api/v1/live/channels/place": () => ({ status: 200, body: { place: 149 } }),
  });
  const cell = await labeled("Now 2,");
  act(() => cell.focus());
  slow = true;
  press("1", "5", "0", "Enter");
  await waitFor(() => expect(loads.length).toBeGreaterThan(0));
  await waitFor(() => expect(cell.isConnected).toBe(false));
  const find = screen.getByRole("searchbox", { name: /find/i });
  act(() => find.focus());
  loads.splice(0).forEach((load) => load());
  await labeled("Watch 150 Channel 150");
  expect(document.activeElement).toBe(find);
});

test("a guide narrowed to a phone's, which draws no stars, is still entered with Tab", async () => {
  signedIn(3);
  const channel = await labeled("Watch 1 Channel 1");
  act(() => channel.focus());
  press("ArrowRight");
  expect(focused()).toBe("Add Channel 1 to Favorites");
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query.includes("680px"),
    addEventListener() {},
    removeEventListener() {},
  }));
  act(() => void window.dispatchEvent(new Event("resize")));
  await waitFor(() =>
    expect([...document.querySelectorAll(".lv-guide [tabindex='0']")].map((el) => el.className)).toEqual([
      "lv-chan-link",
    ]),
  );
});

/** Favorites, then a group: what a star changes moves the group's rows. */
function favorites(...first: number[]) {
  let list = first;
  const all = [1, 2, 3, 4, 5];
  signedIn(5, {
    "GET /api/v1/live/groups": () => {
      const { status, body } = group(5, list.length);
      const [one] = body.items;
      return { status, body: { ...body, items: [one!, { ...one!, id: "g2", name: "More" }] } };
    },
    "GET /api/v1/live/guide": (_, url) => {
      const body = rows(url, 5);
      const mine = url.searchParams.get("favorites") !== null;
      const kept = (mine ? list : all).map((n) => ({
        ...body.rows[n - 1]!,
        channel: channel(n, list.includes(n)),
      }));
      return { status: 200, body: { rows: kept, total: kept.length, next: null } };
    },
    "PUT /api/v1/live/channels/ch4/favorite": () => {
      list = [...list, 4];
      return { status: 204 };
    },
    "DELETE /api/v1/live/channels/ch2/favorite": () => {
      list = list.filter((n) => n !== 2);
      return { status: 204 };
    },
  });
}

test("a star pressed keeps the guide's place, though its row's number changes", async () => {
  favorites(1);
  const star = await labeled("Add Channel 4 to Favorites");
  act(() => star.focus());
  fireEvent.click(star);
  await waitFor(() => expect(document.querySelectorAll(".lv-guide [aria-label^='Watch 4 ']")).toHaveLength(2));
  // The group's fourth row was the guide's fifth, and is now its sixth.
  await waitFor(() => expect(star.dataset.key).toBe("5:s"));
  expect(focused()).toBe("Remove Channel 4 from Favorites");
  await waitFor(() =>
    expect([...document.querySelectorAll(".lv-guide [tabindex='0']")]).toEqual([document.activeElement]),
  );
});

test.each(["a desktop", "a TV"])("the last favorite taken away leaves focus among the favorites on %s", async (on) => {
  if (on === "a TV") onTv();
  favorites(1, 2);
  const star = await labeled("Remove Channel 2 from Favorites");
  act(() => star.focus());
  fireEvent.click(star);
  await waitFor(() => expect(star.isConnected).toBe(false));
  await waitFor(() => expect(focused()).toBe("Remove Channel 1 from Favorites"));
  expect(document.activeElement).toBe(document.querySelector(".lv-guide .lv-star"));
});
