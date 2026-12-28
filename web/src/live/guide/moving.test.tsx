// Moving through the guide (DESIGN.md#focus-and-keyboard, "Live TV's keys"):
// the stars, a row still loading, and a cell that goes while it's needed.
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../../ahead";
import { forgetShellShown } from "../../shell/Shell";
import { setTvMode, startTv, stopTv } from "../../shell/tv";
import { ARABIC, HEBREW, leftToRight, me, serve, start, type Route } from "../../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.live();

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
  vi.useRealTimers();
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

test("on a TV, the line above the times always says what focus is on, or goes to", async () => {
  onTv();
  signedIn(3);
  await labeled("Now 1");
  const line = () => document.querySelector(".lv-focused")!.textContent;
  // Focus is outside the guide: the program it goes to, on its first channel.
  expect(document.activeElement!.closest(".lv-guide")).toBeNull();
  await waitFor(() => expect(line()).toMatch(/^Now 1 .+ – .+/));
  act(() => document.querySelector<HTMLElement>('.lv-guide [aria-label^="Now 2"]')!.focus());
  expect(line()).toMatch(/^Now 2 /);
  // Its star, then its channel.
  press("ArrowLeft");
  expect(line()).toBe("Channel 2 2");
  press("ArrowLeft");
  expect(focused()).toBe("Watch 2 Channel 2");
  expect(line()).toBe("Channel 2 2");
});

test("on a TV, a guide scrolled part way down a row goes to the first whole one, and names its program", async () => {
  onTv();
  signedIn(60);
  await labeled("Now 1");
  const guide = document.querySelector<HTMLElement>(".lv-guide-scroll")!;
  guide.scrollTop = 1000;
  fireEvent.scroll(guide);
  const stop = () => document.querySelector<HTMLElement>('.lv-guide [data-key][tabindex="0"]')!;
  const top = () => parseFloat(stop().closest<HTMLElement>(".lv-item")!.style.top);
  await waitFor(() => expect(top()).toBeGreaterThanOrEqual(1000));
  const title = /^Now \d+/.exec(stop().getAttribute("aria-label")!)![0];
  expect(document.querySelector(".lv-focused")!.textContent).toContain(`${title} `);
});

test("on a TV, the line above the times names the program focus goes to where one before it runs over", async () => {
  onTv();
  const minutes = (n: number) => Date.now() + n * 60_000;
  signedIn(1, {
    "GET /api/v1/live/guide": (_, url) => {
      const body = rows(url, 1);
      const [first, second] = body.rows[0]!.programs;
      Object.assign(first!, { start: minutes(-90), stop: minutes(-20), title: "Runs over" });
      Object.assign(second!, { start: minutes(-25), stop: minutes(35), title: "On now" });
      return { status: 200, body };
    },
  });
  await labeled("On now");
  await waitFor(() => expect(document.querySelector(".lv-focused")!.textContent).toMatch(/^On now /));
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

// ---- The device changes time zone ----

const HOUR = 60 * 60_000;
/** How far across the guide a time is, on a desktop: 5.2 pixels a minute from the day's midnight. */
const across = (at: number, midnight: number) => ((at - midnight) / 60_000) * 5.2;
const guide = () => document.querySelector<HTMLElement>(".lv-guide-scroll")!;
const dayName = () => document.querySelector(".lv-day-name")!.textContent;

/** The guide with a program each hour of every day, on a device in `zone` at `now`; `asked`, the days it asked for. */
async function guideIn(zone: string, now: number, run: (asked: number[]) => Promise<void>, subtitle?: string) {
  vi.useFakeTimers({ shouldAdvanceTime: true, now });
  vi.stubEnv("TZ", zone);
  try {
    const asked: number[] = [];
    signedIn(3, {
      "GET /api/v1/live/guide": (_, url) => {
        const from = Number(url.searchParams.get("from"));
        const to = Number(url.searchParams.get("to"));
        asked.push(from);
        const body = rows(url, 3);
        const first = Math.floor(from / HOUR) * HOUR;
        for (const [i, row] of body.rows.entries())
          row.programs = Array.from({ length: Math.ceil((to - first) / HOUR) }, (_, h) => ({
            ...row.programs[0]!,
            subtitle,
            title: `At ${new Date(first + h * HOUR).toISOString().slice(8, 13)} on ${i + 1}`,
            start: first + h * HOUR,
            stop: first + (h + 1) * HOUR,
          }));
        return { status: 200, body };
      },
    });
    await run(asked);
  } finally {
    vi.useRealTimers();
    vi.unstubAllEnvs();
  }
}
const moveTo = async (zone: string) => {
  vi.stubEnv("TZ", zone);
  await act(() => vi.advanceTimersByTimeAsync(30_000));
};

// 5 PM on Thursday, December 24 in New York, already 7 AM on Friday in Tokyo.
const NOW = Date.UTC(2026, 11, 24, 22);
const NEW_YORK = Date.UTC(2026, 11, 24, 5);
const TOKYO = Date.UTC(2026, 11, 24, 15);

test("the guide open on today is today where the device moves to, at the same time with focus on the same program", () =>
  guideIn("America/New_York", NOW, async (asked) => {
    (await labeled("At 24T23 on 2")).focus();
    expect(dayName()).toBe("TodayDecember 24");
    expect(guide().scrollLeft).toBeCloseTo(across(NOW - HOUR / 2, NEW_YORK));
    await moveTo("Asia/Tokyo");
    await waitFor(() => expect(dayName()).toBe("TodayDecember 25"));
    expect(asked.at(-1)).toBe(TOKYO);
    expect(guide().scrollLeft).toBeCloseTo(across(NOW - HOUR / 2, TOKYO));
    await waitFor(() => expect(focused()).toBe("At 24T23 on 2"));
  }));

test("today without the time looked at, where the device moves to, keeps its hour, and focus with it", () =>
  guideIn("Asia/Tokyo", NOW, async () => {
    // 8 PM on Friday in Tokyo, 6 AM on Friday in New York, where it's still Thursday.
    await labeled("At 24T22 on 2");
    guide().scrollLeft = across(TOKYO + 20 * HOUR, TOKYO);
    (await labeled("At 25T11 on 2")).focus();
    await moveTo("America/New_York");
    await waitFor(() => expect(dayName()).toBe("TodayDecember 24"));
    expect(guide().scrollLeft).toBeCloseTo(20 * 60 * 5.2);
    // 8 PM on Thursday in New York.
    await waitFor(() => expect(focused()).toBe("At 25T01 on 2"));
  }));

test("a day chosen keeps its date and its hour where the device moves to", () =>
  guideIn("America/New_York", NOW, async (asked) => {
    await labeled("At 24T22 on 2");
    const next = () => fireEvent.click(screen.getByRole("button", { name: "Next day" }));
    next();
    next();
    expect(dayName()).toBe("SaturdayDecember 26");
    guide().scrollLeft = across(NEW_YORK + 20 * HOUR, NEW_YORK);
    // 8 PM on Saturday in New York, then in Tokyo.
    (await labeled("At 27T01 on 2")).focus();
    await moveTo("Asia/Tokyo");
    await waitFor(() => expect(dayName()).toBe("TomorrowDecember 26"));
    expect(asked.at(-1)).toBe(TOKYO + 24 * HOUR);
    expect(guide().scrollLeft).toBeCloseTo(20 * 60 * 5.2);
    await waitFor(() => expect(focused()).toBe("At 26T11 on 2"));
    next();
    expect(dayName()).toBe("SundayDecember 27");
  }));

test("today just past midnight, where the device moves to, starts at its midnight with focus on what's on", () =>
  // 11:10 PM in New York, 12:10 AM the next day in Halifax: the guide's left edge is 10:30 PM, before that midnight.
  guideIn("America/New_York", NEW_YORK + 23 * HOUR + 10 * 60_000, async () => {
    (await labeled("At 25T04 on 2")).focus();
    expect(guide().scrollLeft).toBeCloseTo(22.5 * 60 * 5.2);
    await moveTo("America/Halifax");
    await waitFor(() => expect(dayName()).toBe("TodayDecember 25"));
    expect(guide().scrollLeft).toBe(0);
    await waitFor(() => expect(focused()).toBe("At 25T04 on 2"));
  }));

test("a day chosen that is today where the device moves to keeps its hour too", () =>
  guideIn("America/New_York", NOW, async () => {
    await labeled("At 24T22 on 2");
    fireEvent.click(screen.getByRole("button", { name: "Next day" }));
    guide().scrollLeft = 8 * 60 * 5.2;
    // 8 AM on Friday in New York, then in Tokyo.
    (await labeled("At 25T13 on 2")).focus();
    await moveTo("Asia/Tokyo");
    await waitFor(() => expect(dayName()).toBe("TodayDecember 25"));
    expect(guide().scrollLeft).toBeCloseTo(8 * 60 * 5.2);
    await waitFor(() => expect(focused()).toBe("At 24T23 on 2"));
  }));

test("a day chosen that has begun since keeps its date where the device moves to, a day behind", () =>
  // 11:50 PM on Thursday in New York.
  guideIn("America/New_York", NEW_YORK + 23 * HOUR + 50 * 60_000, async () => {
    await labeled("At 25T04 on 2");
    fireEvent.click(screen.getByRole("button", { name: "Next day" }));
    guide().scrollLeft = 8 * 60 * 5.2;
    // 12:30 AM on Friday there, still Thursday in Chicago.
    vi.setSystemTime(NEW_YORK + 24 * HOUR + 30 * 60_000);
    await moveTo("America/Chicago");
    await waitFor(() => expect(dayName()).toBe("TomorrowDecember 25"));
    expect(guide().scrollLeft).toBeCloseTo(8 * 60 * 5.2);
  }));

test("Next day pressed before the guide has heard of the new time zone goes to the day after the one shown", () =>
  guideIn("America/New_York", NOW, async () => {
    await labeled("At 24T22 on 2");
    vi.stubEnv("TZ", "Asia/Tokyo");
    fireEvent.click(screen.getByRole("button", { name: "Next day" }));
    expect(dayName()).toBe("TodayDecember 25");
  }));

test("a row scrolled away from isn't scrolled back to as the device changes time zone", () =>
  guideIn("America/New_York", NOW, async () => {
    (await labeled("Watch 1 Channel 1")).focus();
    guide().scrollTop = 400;
    fireEvent.scroll(guide());
    await moveTo("Asia/Tokyo");
    await waitFor(() => expect(focused()).toBe("Watch 1 Channel 1"));
    expect(guide().scrollTop).toBe(400);
  }));

test("the clocks changing in the same time zone move nothing", () =>
  // 12:30 AM on the Sunday New York's clocks go back at 2 AM.
  guideIn("America/New_York", Date.UTC(2026, 10, 1, 4, 30), async (asked) => {
    const cell = await labeled("At 01T04 on 2");
    cell.focus();
    guide().scrollLeft = 333;
    const before = asked.length;
    vi.setSystemTime(Date.UTC(2026, 10, 1, 7, 30));
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(guide().scrollLeft).toBe(333);
    expect(document.activeElement).toBe(cell);
    expect(asked.slice(before).every((from) => from === asked[0])).toBe(true);
  }));

test("a day after one whose clocks go forward at midnight starts at its own midnight, and stays where it is", () =>
  // Noon on the Friday Cairo's clocks go from midnight to 1 AM.
  guideIn("Africa/Cairo", Date.UTC(2026, 3, 24, 9), async (asked) => {
    await labeled("At 24T09 on 2");
    fireEvent.click(screen.getByRole("button", { name: "Next day" }));
    await waitFor(() => expect(asked.at(-1)).toBe(Date.UTC(2026, 3, 24, 21)));
    guide().scrollLeft = 333;
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(guide().scrollLeft).toBe(333);
    expect(dayName()).toBe("TomorrowApril 25");
  }));

// ---- Midnight passes ----

/** The clock at `now`, and the guide's next look at it. */
const itBecomes = async (now: number) => {
  vi.setSystemTime(now - 30_000);
  await act(() => vi.advanceTimersByTimeAsync(30_000));
};
const MIDNIGHT = NEW_YORK + 24 * HOUR;

test("today left open past midnight goes by its own day's name, where it was, and the next day is today", () =>
  guideIn("America/New_York", MIDNIGHT - HOUR / 6, async (asked) => {
    const cell = await labeled("At 25T04 on 2");
    cell.focus();
    const left = guide().scrollLeft;
    expect(dayName()).toBe("TodayDecember 24");
    await itBecomes(MIDNIGHT + HOUR / 2);
    expect(dayName()).toBe("ThursdayDecember 24");
    // The same rows at the same place, focus where it was and the line at now, half an hour into the night.
    expect(guide().scrollLeft).toBe(left);
    expect(document.activeElement).toBe(cell);
    expect(new Set(asked)).toEqual(new Set([NEW_YORK]));
    expect(Number(document.querySelector<HTMLElement>(".lv-now-flag")!.dataset.x)).toBeCloseTo(24.5 * 60 * 5.2);
    expect(screen.getByRole("button", { name: "Earlier day" }).getAttribute("aria-disabled")).toBe("true");
    // Its rows end at 2 AM: past that it holds no now, and still doesn't move.
    await itBecomes(MIDNIGHT + 3 * HOUR);
    expect(document.querySelector(".lv-now-flag")).toBeNull();
    expect(guide().scrollLeft).toBe(left);
    expect(document.activeElement).toBe(cell);
    fireEvent.click(screen.getByRole("button", { name: "Next day" }));
    expect(dayName()).toBe("TodayDecember 25");
    await waitFor(() => expect(asked.at(-1)).toBe(MIDNIGHT));
  }));

test("a day chosen is today once midnight passes, where it was", () =>
  guideIn("America/New_York", MIDNIGHT - HOUR / 6, async (asked) => {
    await labeled("At 25T04 on 2");
    fireEvent.click(screen.getByRole("button", { name: "Next day" }));
    expect(dayName()).toBe("TomorrowDecember 25");
    guide().scrollLeft = 8 * 60 * 5.2;
    const cell = await labeled("At 25T13 on 2");
    cell.focus();
    await itBecomes(MIDNIGHT + HOUR / 2);
    expect(dayName()).toBe("TodayDecember 25");
    expect(guide().scrollLeft).toBeCloseTo(8 * 60 * 5.2);
    expect(document.activeElement).toBe(cell);
    expect(asked.at(-1)).toBe(MIDNIGHT);
  }));

test("yesterday's guide, where the device moves to and it's still that day, is today's at the same time", () =>
  guideIn("America/New_York", MIDNIGHT - HOUR / 6, async () => {
    (await labeled("At 25T04 on 2")).focus();
    const left = guide().scrollLeft;
    await itBecomes(MIDNIGHT + HOUR / 2);
    expect(dayName()).toBe("ThursdayDecember 24");
    // 11:30 PM on Thursday in Chicago, an hour behind.
    await moveTo("America/Chicago");
    await waitFor(() => expect(dayName()).toBe("TodayDecember 24"));
    expect(guide().scrollLeft).toBeCloseTo(left - 60 * 5.2);
    await waitFor(() => expect(focused()).toBe("At 25T04 on 2"));
  }));

// ---- Come back to ----

/** The page hidden (another tab, the screen off), until `now`, when it's shown again. */
const awayUntil = async (now: number, meanwhile: () => void = () => {}) => {
  const state = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  const tell = () => act(async () => void document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
  await tell();
  meanwhile();
  // A hidden page's clock may stop: no look at the time but its own as it's shown.
  vi.setSystemTime(now);
  state.mockRestore();
  await tell();
};
const NINE = MIDNIGHT + 9 * HOUR + HOUR / 6;

test("today left open overnight is the new day once the page is come back to, at what's on now, focus with it", () =>
  guideIn("America/New_York", MIDNIGHT - HOUR / 6, async (asked) => {
    (await labeled("At 25T04 on 2")).focus();
    guide().scrollTop = 100;
    await awayUntil(NINE);
    expect(dayName()).toBe("TodayDecember 25");
    expect(asked.at(-1)).toBe(MIDNIGHT);
    expect(guide().scrollLeft).toBeCloseTo(8.5 * 60 * 5.2);
    expect(guide().scrollTop).toBe(100);
    expect(Number(document.querySelector<HTMLElement>(".lv-now-flag")!.dataset.x)).toBeCloseTo((9 * 60 + 10) * 5.2);
    // 9 AM in New York.
    await waitFor(() => expect(focused()).toBe("At 25T14 on 2"));
    expect(guide().scrollLeft).toBeCloseTo(8.5 * 60 * 5.2);
  }));

test("on a TV, focus is on what's on now in its row once the page is come back to the next day", () => {
  onTv();
  return guideIn("America/New_York", MIDNIGHT - HOUR / 6, async () => {
    const cell = await labeled("At 25T04 on 2");
    act(() => cell.focus());
    await awayUntil(NINE);
    expect(dayName()).toBe("TodayDecember 25");
    await waitFor(() => expect(focused()).toBe("At 25T14 on 2"));
  });
});

test("focus outside the guide's rows stays there as the page is come back to the next day", () =>
  guideIn("America/New_York", MIDNIGHT - HOUR / 6, async () => {
    await labeled("At 25T04 on 2");
    const now = screen.getAllByRole("button", { name: "Now" })[0]!;
    now.focus();
    await awayUntil(NINE);
    expect(dayName()).toBe("TodayDecember 25");
    await labeled("At 25T14 on 2");
    expect(document.activeElement).toBe(now);
  }));

test("the page come back to from the browser's history the next day is on the new day too", () =>
  guideIn("America/New_York", MIDNIGHT - HOUR / 6, async () => {
    await labeled("At 25T04 on 2");
    vi.setSystemTime(NINE);
    await act(async () => void window.dispatchEvent(new Event("pageshow")));
    expect(dayName()).toBe("TodayDecember 25");
  }));

test("a day chosen is kept when the page is come back to, where it was, until it's past", () =>
  guideIn("America/New_York", MIDNIGHT - HOUR / 6, async (asked) => {
    await labeled("At 25T04 on 2");
    fireEvent.click(screen.getByRole("button", { name: "Next day" }));
    guide().scrollLeft = 20 * 60 * 5.2;
    // 8 PM on Friday.
    const cell = await labeled("At 26T01 on 2");
    cell.focus();
    await awayUntil(MIDNIGHT - HOUR / 12);
    expect(dayName()).toBe("TomorrowDecember 25");
    await awayUntil(NINE);
    expect(dayName()).toBe("TodayDecember 25");
    expect(guide().scrollLeft).toBeCloseTo(20 * 60 * 5.2);
    expect(document.activeElement).toBe(cell);
    expect(asked.at(-1)).toBe(MIDNIGHT);
    await awayUntil(NINE + 24 * HOUR);
    expect(dayName()).toBe("TodayDecember 26");
  }));

test("a program's details left open overnight stay, and close onto what's on now in its row", () =>
  guideIn("America/New_York", MIDNIGHT - HOUR / 6, async () => {
    const cell = await labeled("At 25T04 on 2");
    cell.focus();
    fireEvent.click(cell);
    await screen.findByRole("dialog", { name: "At 25T04 on 2" });
    await awayUntil(NINE);
    expect(screen.getByRole("dialog", { name: "At 25T04 on 2" })).toBeTruthy();
    expect(dayName()).toBe("TodayDecember 25");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(focused()).toBe("At 25T14 on 2"));
  }));

test("the page come back to in another time zone is on that zone's day: today at now, or the same day where it was", () =>
  guideIn("America/New_York", NEW_YORK + 20 * HOUR, async () => {
    await labeled("At 25T01 on 2");
    // Noon the next day in Tokyo, 10 PM the day before in New York.
    await awayUntil(TOKYO + 12 * HOUR, () => vi.stubEnv("TZ", "Asia/Tokyo"));
    expect(dayName()).toBe("TodayDecember 25");
    expect(guide().scrollLeft).toBeCloseTo(11.5 * 60 * 5.2);
    // Past midnight there, and still that day in New York.
    guide().scrollLeft = 20 * 60 * 5.2;
    await awayUntil(TOKYO + 25 * HOUR, () => vi.stubEnv("TZ", "America/New_York"));
    expect(dayName()).toBe("TodayDecember 25");
  }));

test("the guide opened from the channels past midnight is on the new day", () =>
  guideIn("America/New_York", MIDNIGHT - HOUR / 6, async () => {
    await labeled("At 25T04 on 2");
    fireEvent.click(screen.getAllByRole("link", { name: "Channels" })[0]!);
    await waitFor(() => expect(document.querySelector(".lv-guide")).toBeNull());
    await itBecomes(NINE);
    fireEvent.click(screen.getAllByRole("link", { name: "Guide" })[0]!);
    await labeled("At 25T14 on 2");
    expect(dayName()).toBe("TodayDecember 25");
  }));

test("a program's name has the direction it's written in, and what marks it is within the name", async () => {
  const names = ["Late News", "חדשות הערב 24"];
  const guide = rows(new URL("http://bosh/?limit=2"), 2);
  guide.rows.forEach((row, i) => (row.programs[1]!.title = names[i]!));
  signedIn(2, {
    "GET /api/v1/live/guide": () => ({ status: 200, body: guide }),
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/schedule": () => ({
      status: 200,
      body: {
        items: guide.rows.map(({ channel, programs: [, next] }, i) => ({
          id: `r${i}`,
          profile: me.profile.id,
          channel: channel.id,
          program_start: next!.start,
          start: next!.start,
          stop: next!.stop,
          title: next!.title,
          state: "scheduled",
          conflicts: [],
        })),
      },
    }),
  });
  for (const [i, name] of names.entries()) {
    const cell = await labeled(name);
    const shown = cell.querySelector("strong")!;
    expect(shown.dir).toBe(["ltr", "rtl"][i]);
    // The dot takes its room from the name, so no line can hold it alone.
    await waitFor(() => expect(shown.querySelector(".lv-cell-marked > .lv-cell-marks > .lv-dot")).toBeTruthy());
    expect(shown.querySelector(".lv-cell-marked")!.textContent).toBe(name);
  }
});

test("an episode's name written right to left follows the time, cut to what's seen of its cell once scrolling rests", async () => {
  // A program on air shows the time left instead of its start time.
  vi.setSystemTime(new Date(2026, 11, 24, 11));
  const [plain, episode] = ["The Third Hour", "השעה השלישית של הערב"];
  const body = rows(new URL("http://bosh/?limit=2"), 2);
  const start = new Date().setHours(12, 0, 0, 0);
  for (const [i, row] of body.rows.entries())
    row.programs = [{ ...row.programs[0]!, start, stop: start + HOUR, ...{ subtitle: [plain, episode][i] } }];
  signedIn(2, { "GET /api/v1/live/guide": () => ({ status: 200, body }) });
  const [other, cell] = [await labeled("Now 1"), await labeled("Now 2")];
  const under = (e: HTMLElement) => e.querySelector("small")!;
  expect(under(other).children).toHaveLength(0);
  const line = under(cell).querySelector<HTMLElement>(":scope > span")!;
  expect(line.textContent).toMatch(new RegExp(`^12:00\\sPM · ${episode}$`));
  expect([...line.querySelectorAll("[dir=auto]")].map((e) => e.textContent)).toEqual([episode]);
  const [x, w] = [Number(cell.dataset.x), Number(cell.dataset.w)];
  // Less than a step on from where the row was last marked.
  for (const past of [w / 2, w / 2 + 40]) {
    guide().scrollLeft = x + past;
    fireEvent.scroll(guide());
    await waitFor(() => expect(parseFloat(line.style.getPropertyValue("--seen"))).toBeCloseTo(w - past, 0));
  }
  guide().scrollLeft = x - 50;
  fireEvent.scroll(guide());
  await waitFor(() => expect(line.style.getPropertyValue("--seen")).toBe(""));
});

test("the guide opened again cuts such a name to what's seen from where it opens", () =>
  guideIn(
    "America/New_York",
    NOW,
    async () => {
      // From 4 PM to 5 PM; the guide opens at 4:30.
      const seen = async () => (await labeled("At 24T21 on 2")).querySelector<HTMLElement>("small > span")!;
      const half = (HOUR / 2 / 60_000) * 5.2;
      const cut = (line: HTMLElement) => parseFloat(line.style.getPropertyValue("--seen"));
      expect(cut(await seen())).toBeGreaterThan(half - 5);
      expect(cut(await seen())).toBeLessThanOrEqual(half);
      fireEvent.click(screen.getAllByRole("link", { name: "Channels" })[0]!);
      await waitFor(() => expect(document.querySelector(".lv-guide")).toBeNull());
      fireEvent.click(screen.getAllByRole("link", { name: "Guide" })[0]!);
      expect(cut(await seen())).toBeLessThanOrEqual(half);
    },
    "השעה השלישית של הערב",
  ));

test("a group's name and a run's titles, written right to left, keep their own directions and the line's order", async () => {
  const at = Date.now() - 60_000;
  const guide = rows(new URL("http://bosh/?limit=1"), 1);
  const [first] = guide.rows;
  first!.channel.name = ARABIC;
  first!.programs = [HEBREW, "Late News", ARABIC].map((title, i) => ({
    ...first!.programs[0]!,
    title,
    start: at + i * 5 * 60_000,
    stop: at + (i + 1) * 5 * 60_000,
  }));
  const groups = group(1);
  groups.body.items[0]!.name = HEBREW;
  drawn = true;
  onTv();
  signedIn(1, {
    "GET /api/v1/live/groups": () => groups,
    "GET /api/v1/live/guide": () => ({ status: 200, body: guide }),
  });
  const run = await screen.findByRole("gridcell", { name: /short programs/ });
  const heading = screen.getByRole("heading", { level: 2, name: new RegExp(`^${HEBREW}`) });
  expect(leftToRight(heading)).toEqual([]);
  expect(heading.className).toBe("min-w-0");
  act(() => run.focus());
  const line = document.querySelector(".lv-focused")!;
  await waitFor(() => expect(line.textContent).toMatch(new RegExp(`^${HEBREW} · Late News · ${ARABIC} `)));
  // The titles go left to right, each in its own direction: the first's isn't the line's.
  expect([...line.querySelectorAll("bdi bdi")].map((e) => e.textContent)).toEqual([HEBREW, ARABIC]);
  expect(line.querySelector("bdi")!.dir).toBe("ltr");
  await userEvent.click(run);
  const menu = await screen.findByRole("dialog");
  expect(menu.textContent).toContain(`on ${ARABIC}`);
  expect(leftToRight(menu)).toEqual([]);
});
