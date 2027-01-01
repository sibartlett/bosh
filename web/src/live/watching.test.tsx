// Live TV's guide and watching (specs/web.md#live-tv): the guide, a channel
// watched and stopped on purpose, "No connection free" and Take over, a
// session the server ends, a lineup of 25,000 and a typed number.
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { settleSaves } from "../askedAs";
import { forgetShellShown } from "../shell/Shell";
import { closeLive } from "../player/store";
import { playHls, playTs } from "./player/stream";
import { byRegion, regionName, regionNames } from "./region";
import { at, DROPPED, events, me, playsStreams, serve, start, twoTabs, type Handler } from "../testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.live(), import("./player/LivePlayer")]);

// The picture itself: jsdom plays nothing, so the readers are stood in for.
vi.mock("./player/stream", async (original) => {
  const real = await original<typeof import("./player/stream")>();
  const stream = () => ({ close: vi.fn(), behind: () => 0, seekBehind: vi.fn() });
  return { ...real, playTs: vi.fn(stream), playHls: vi.fn(stream) };
});

const member = { account: { id: "a", name: "Sam" }, profile: { id: "p", name: "Sam", role: "member" } };

const groupView = (id: string, name: string, channels: number, more: Record<string, unknown> = {}) => ({
  id,
  name,
  channels,
  pinned: false,
  region: null,
  start_here: false,
  ...more,
});

const channel = (n: number, more: Record<string, unknown> = {}) => ({
  id: `ch${n}`,
  name: n === 101 ? "Seven" : n === 102 ? "Nine" : `Channel ${n}`,
  number: String(n),
  logo: false,
  offline: false,
  favorite: false,
  group: "g1",
  quality: "hd",
  ...more,
});

const program = (title: string, from: number, minutes: number) => ({
  title,
  start: from,
  stop: from + minutes * 60_000,
  categories: [],
  movie: false,
  live: false,
  new: false,
});

/** Rows of channels numbered from `first`, for the window asked. */
function rows(url: URL, first: number, total: number) {
  const from = Number(url.searchParams.get("cursor") ?? "0");
  const limit = Number(url.searchParams.get("limit") ?? "50");
  const now = Date.now() - 10 * 60_000;
  const out = [];
  for (let i = from; i < Math.min(total, from + limit); i++)
    out.push({ channel: channel(first + i), programs: [program(`Show ${first + i}`, now, 60)] });
  return { rows: out, total, next: from + limit < total ? String(from + limit) : null };
}

/** Channels from 101, with Nine offline. */
const oneOffline: Handler = (_, url) => {
  const body = rows(url, 101, 3);
  for (const { channel } of body.rows) channel.offline = channel.name === "Nine";
  return { status: 200, body };
};

const sessionState = (more: Record<string, unknown> = {}) => ({
  session: "s1",
  channel: { id: "ch101", name: "Seven", number: "101" },
  delivery: "hls",
  state: "playing",
  behind_ms: 0,
  held_ms: 0,
  failing_over: false,
  connected: true,
  now: null,
  ...more,
});

const watching = {
  session: "s1",
  delivery: "hls",
  stream: "/api/v1/live/sessions/s1/stream.ts",
  hls: "/api/v1/live/sessions/s1/index.m3u8",
  state: sessionState(),
};

/** Signed in to a lineup of one group of three channels, unless `routes` say otherwise. */
function signedIn(routes: Record<string, Handler> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/server/settings": () => ({ status: 200, body: { name: "Bosh", country: "GB", language: "en" } }),
    "GET /api/v1/live/groups": () => ({
      status: 200,
      body: { favorites: 0, recent: 0, items: [groupView("g1", "Entertainment", 3)] },
    }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: [], pinned: false },
    }),
    "GET /api/v1/live/guide": (_, url) => ({ status: 200, body: rows(url, 101, 3) }),
    "GET /api/v1/live/channels": (_, url) => ({
      status: 200,
      body: { items: rows(url, 101, 3).rows.map((r) => r.channel), total: 3 },
    }),
    "GET /api/v1/live/channels/place": () => ({ status: 200, body: { place: 0 } }),
    "POST /api/v1/live/sessions/s1/report": () => ({ status: 200, body: sessionState() }),
    "DELETE /api/v1/live/sessions/s1": () => ({ status: 204 }),
    ...routes,
  });
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
  playsStreams();
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(() => Promise.resolve());
});

afterEach(() => {
  act(() => closeLive());
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  forgetShellShown();
});

test("the guide shows each channel with what's on, and Live TV is in a member's sidebar", async () => {
  signedIn({}, member);
  start("/live");
  expect(await screen.findByRole("link", { name: "Watch 101 Seven" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Watch 102 Nine" })).toBeTruthy();
  expect(screen.getAllByText("Show 101").length).toBeGreaterThan(0);
  expect(screen.getByRole("grid").getAttribute("aria-rowcount")).toBe("3");
  const entry = await within(screen.getByRole("navigation", { name: "Main navigation" })).findByRole("link", {
    name: "Live TV",
  });
  expect(entry.getAttribute("href")).toBe("/live");
});

test("a profile Live TV is off for is told so", async () => {
  signedIn({ "GET /api/v1/live/groups": () => ({ status: 403, body: { code: "forbidden", message: "No." } }) }, member);
  start("/live");
  expect(await screen.findByRole("heading", { name: "Live TV isn't on for Sam" })).toBeTruthy();
});

test("a channel is watched, keeps playing small over the guide, and is stopped on purpose when closed", async () => {
  const stopped: string[] = [];
  const sent = signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "DELETE /api/v1/live/sessions/s1": (_, url) => {
      stopped.push(url.search);
      return { status: 204 };
    },
  });
  start("/live");
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101"));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
  const asked = sent.find((s) => s.route === "POST /api/v1/live/channels/ch101/watch")!.body as Record<string, unknown>;
  expect(asked.take_over ?? null).toBeNull();
  // Open, it's the page: its main landmark and its heading.
  expect(screen.getByRole("main").matches("section.player")).toBe(true);
  expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Show 101");
  await userEvent.keyboard("?");
  expect(screen.getByRole("heading", { level: 2 }).textContent).toBe("Keyboard shortcuts");
  await userEvent.keyboard("{Escape}");
  // Leaving the player keeps it playing, small, over the guide.
  await userEvent.click(await screen.findByRole("button", { name: "Leave the player (it keeps playing)" }));
  await waitFor(() => expect(at.current).toBe("/live"));
  const stop = await screen.findByRole("button", { name: "Stop watching Seven" });
  expect(screen.getByRole("main").localName).toBe("main");
  expect(stopped).toEqual([]);
  await userEvent.click(stop);
  await waitFor(() => expect(stopped).toEqual(["?on_purpose=true"]));
  expect(screen.queryByRole("button", { name: "Stop watching Seven" })).toBeNull();
});

test("a channel opened by its address plays, as \`bun run dev\` runs it too (StrictMode)", async () => {
  const sent = signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  start("/live/watch/ch101", { strict: true });
  expect(await screen.findByRole("button", { name: "Stop watching Seven" })).toBeTruthy();
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/live/channels/ch101/watch").length).toBeGreaterThan(0),
  );
});

test("with no connection free, who holds them is shown, and Take over asks again taking over", async () => {
  let tries = 0;
  const sent = signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => {
      tries += 1;
      if (tries > 1) return { status: 201, body: watching };
      return {
        status: 409,
        body: {
          code: "no_connection_free",
          message: "No connection is free.",
          details: {
            connections: [
              {
                connection: "k1",
                provider: "Northwind IPTV",
                channel: { id: "ch9", name: "Sky News", number: "501" },
                recording: false,
                viewers: [{ name: "Kim", device: "Living room TV", small: false, starting: false }],
                people: 1,
                yours: false,
                can_take_over: true,
              },
              {
                connection: "k2",
                provider: "Northwind IPTV",
                channel: { id: "ch8", name: "BBC One", number: "1" },
                recording: true,
                viewers: [],
                people: 0,
                yours: false,
                can_take_over: false,
              },
            ],
          },
        },
      };
    },
  });
  // Opened by its address alone: its row, asked for by id, names it.
  start("/live/watch/ch101");
  const busy = await screen.findByRole("heading", { name: /^No connection free for/ });
  expect(busy.textContent).toBe("No connection free for Seven");
  expect(screen.getByText(/Kim · Living room TV/)).toBeTruthy();
  expect(screen.getByText("A recording is never taken over")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Take over the connection playing 501 Sky News" }));
  await waitFor(() => expect(tries).toBe(2));
  const second = sent.filter((s) => s.route === "POST /api/v1/live/channels/ch101/watch")[1]!.body as Record<
    string,
    unknown
  >;
  expect(second.take_over).toBe("k1");
  await waitFor(() => expect(screen.queryByRole("heading", { name: /^No connection free for/ })).toBeNull());
});

test("a connection playing a channel the person can't see is shown without it", async () => {
  const taken: unknown[] = [];
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": (body) => {
      taken.push((body as { take_over?: string }).take_over);
      if (taken.length > 1) return { status: 201, body: watching };
      const connection = {
        connection: "k1",
        provider: "Northwind IPTV",
        channel: null,
        recording: false,
        viewers: [{ name: null, device: null, small: false, starting: false }],
        people: 1,
        yours: false,
        can_take_over: true,
      };
      return {
        status: 409,
        body: { code: "no_connection_free", message: "No connection is free.", details: { connections: [connection] } },
      };
    },
  });
  start("/live/watch/ch101");
  const held = (await screen.findByText("A channel you can't see")).closest("li")!;
  expect(within(held).getByText("Someone in your home")).toBeTruthy();
  expect(held.querySelector("img")).toBeNull();
  await userEvent.click(
    within(held).getByRole("button", { name: "Take over the connection playing a channel you can't see" }),
  );
  expect(await screen.findByRole("button", { name: "Stop watching Seven" })).toBeTruthy();
  expect(taken[1]).toBe("k1");
});

test("someone whose channel is still starting holds a connection, and taking it over says so", async () => {
  const starting = (viewers: object[], yours = false) => ({
    status: 409,
    body: {
      code: "no_connection_free",
      message: "No connection is free.",
      details: {
        connections: [
          {
            connection: "k1",
            provider: "Northwind IPTV",
            channel: { id: "ch9", name: "Sky News", number: "501" },
            recording: false,
            viewers,
            people: viewers.length,
            yours,
            can_take_over: true,
          },
        ],
      },
    },
  });
  const kim = { name: "Kim", device: "Living room TV", small: false, starting: true };
  const answers = [
    starting([kim]),
    starting([{ name: null, device: null, small: false, starting: true }]),
    starting([kim], true),
  ];
  signedIn({ "POST /api/v1/live/channels/ch101/watch": () => answers.shift()! });
  start("/live/watch/ch101");
  const again = () => userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("Kim · Living room TV, starting the channel")).toBeTruthy();
  expect(screen.getByText("Taking over stops Kim's channel, and tells them why.")).toBeTruthy();
  await again();
  expect(await screen.findByText("Someone in your home, starting the channel")).toBeTruthy();
  expect(screen.getByText("Taking over stops their channel, and tells them why.")).toBeTruthy();
  await again();
  expect(await screen.findByText("Taking over stops your channel there.")).toBeTruthy();
});

test("a channel whose connection is taken over as it starts says who took it", async () => {
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({
      status: 410,
      body: {
        code: "gone",
        message: "Kim took over this connection to watch Sky News.",
        details: { reason: "taken_over", by: "Kim", channel: "Sky News" },
      },
    }),
  });
  start("/live/watch/ch101");
  expect(await screen.findByRole("heading", { name: "Kim took over this connection" })).toBeTruthy();
  expect(screen.getByText("They're watching Sky News, and every connection was in use.")).toBeTruthy();
});

test("a session the server ends says why", async () => {
  const stream = events();
  signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  start("/live");
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await userEvent.click(await screen.findByRole("button", { name: "Leave the player (it keeps playing)" }));
  await waitFor(() => expect(at.current).toBe("/live"));
  await waitFor(() => expect(stream.opened.some((s) => s.readyState === 1)).toBe(true));
  expect(await screen.findByRole("button", { name: "Stop watching Seven" })).toBeTruthy();
  // In the small player, over the guide: the card opens the player to say why.
  stream.send("live_session_ended", { session: "s1", reason: "taken_over", by: "Kim", channel: "Sky News" });
  expect(await screen.findByRole("heading", { name: "Kim took over this connection" })).toBeTruthy();
  expect(screen.getByText("They're watching Sky News, and every connection was in use.")).toBeTruthy();
  expect(at.current).toBe("/live/watch/ch101");
});

test("over changes not saved, a session the server ends waits in the small player until it's opened", async () => {
  const stream = events();
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
  });
  start("/live/watch/ch101");
  await screen.findByRole("button", { name: "Stop watching Seven" });
  act(() => at.navigate("/playlists/new"));
  const name = await screen.findByLabelText<HTMLInputElement>("Name");
  await userEvent.type(name, "Picks");
  await waitFor(() => expect(stream.opened.some((s) => s.readyState === 1)).toBe(true));
  stream.send("live_session_ended", { session: "s1", reason: "taken_over", by: "Kim", channel: "Sky News" });
  // Its sign, said once, and nothing moves: the page, what's typed or focus.
  expect(await screen.findByText("Seven isn't playing. Open the player to see why.")).toBeTruthy();
  const open = screen.getByRole("button", { name: /^Open the player.*Not playing$/ });
  expect(at.current).toBe("/playlists/new");
  expect(name.value).toBe("Picks");
  expect(document.activeElement).toBe(name);
  // Opened, it asks as it does while it plays, then says why.
  await userEvent.click(open);
  await userEvent.click(await screen.findByRole("button", { name: "Leave without saving" }));
  expect(await screen.findByRole("heading", { name: "Kim took over this connection" })).toBeTruthy();
  expect(at.current).toBe("/live/watch/ch101");
});

test("taken over, the card names the provider that ran out and how many it plays at once", async () => {
  const stream = events();
  signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  start("/live/watch/ch101");
  expect(await screen.findByRole("button", { name: "Stop watching Seven" })).toBeTruthy();
  await waitFor(() => expect(stream.opened.some((s) => s.readyState === 1)).toBe(true));
  stream.send("live_session_ended", {
    session: "s1",
    reason: "taken_over",
    by: "Kim",
    channel: "Cinema Classics",
    provider: "Northwind IPTV",
    provider_limit: 2,
  });
  expect(await screen.findByRole("heading", { name: "Kim took over this connection" })).toBeTruthy();
  expect(
    screen.getByText("They're watching Cinema Classics, and Northwind IPTV plays only 2 channels at once."),
  ).toBeTruthy();
});

test("the player's reports say whether it plays small, at once as it shrinks or grows", async () => {
  const sent = signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  start("/live");
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await screen.findByRole("button", { name: "Leave the player (it keeps playing)" });
  const reports = () =>
    sent
      .filter((s) => s.route === "POST /api/v1/live/sessions/s1/report")
      .map((s) => (s.body as { small?: boolean }).small);
  await userEvent.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  await waitFor(() => expect(reports().at(-1)).toBe(true));
  await userEvent.click(await screen.findByRole("button", { name: "Open the player" }));
  await waitFor(() => expect(reports().at(-1)).toBe(false));
});

test("a channel that fails as it plays lets its session go, and Try again asks afresh", async () => {
  // The report loop's clock, so its 10 s pass at once.
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  // Only this test's player: earlier tests' calls are forgotten.
  vi.mocked(playHls).mockClear();
  try {
    const stopped: string[] = [];
    let watches = 0;
    const sent = signedIn({
      "POST /api/v1/live/channels/ch101/watch": () => {
        watches += 1;
        return { status: 201, body: watching };
      },
      "DELETE /api/v1/live/sessions/s1": (_, url) => {
        stopped.push(url.search);
        return { status: 204 };
      },
    });
    start("/live/watch/ch101");
    expect(await screen.findByRole("button", { name: "Stop watching Seven" })).toBeTruthy();
    await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalled());
    const events = vi.mocked(playHls).mock.calls.at(-1)![2];
    act(() => events.onFailed("The picture can't be decoded."));
    expect(await screen.findByRole("heading", { name: "Seven can't play here" })).toBeTruthy();
    await waitFor(() => expect(stopped).toEqual(["?on_purpose=true"]));
    // Nothing plays behind the card, so nothing keeps the session alive.
    const reports = () => sent.filter((s) => s.route === "POST /api/v1/live/sessions/s1/report").length;
    const before = reports();
    act(() => vi.advanceTimersByTime(35_000));
    await act(() => Promise.resolve());
    expect(reports()).toBe(before);
    // Try again asks for a new session, without stopping the old one twice.
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(watches).toBe(2));
    expect(await screen.findByRole("button", { name: "Stop watching Seven" })).toBeTruthy();
    expect(stopped).toEqual(["?on_purpose=true"]);
  } finally {
    vi.useRealTimers();
  }
});

/** The raw stream fails, and plays as HLS. */
async function fallsBack() {
  await waitFor(() => expect(playTs).toHaveBeenCalled());
  act(() => vi.mocked(playTs).mock.lastCall![2].onFailed("Stream failed"));
  await waitFor(() => expect(playHls).toHaveBeenCalledTimes(1));
}

/** The HLS fails too, and Try again is pressed. */
async function failsAndTriesAgain() {
  act(() => vi.mocked(playHls).mock.lastCall![2].onFailed("Stream failed"));
  await userEvent.click(await screen.findByRole("button", { name: "Try again" }));
}

test("a raw channel that falls back to HLS starts raw again on Try again", async () => {
  vi.mocked(playTs).mockClear();
  vi.mocked(playHls).mockClear();
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: { ...watching, delivery: "ts" } }),
  });
  start("/live/watch/ch101");
  await waitFor(() => expect(playTs).toHaveBeenCalledTimes(1));
  expect(playHls).not.toHaveBeenCalled();
  await fallsBack();
  expect(vi.mocked(playHls).mock.lastCall![1]).toBe(watching.hls);
  await failsAndTriesAgain();
  await waitFor(() => expect(playTs).toHaveBeenCalledTimes(2));
  expect(vi.mocked(playTs).mock.lastCall![1]).toBe(watching.stream);
  expect(playHls).toHaveBeenCalledTimes(1);
});

/** Seven, raw with 2 min held, then nothing held in the session Try again opens. */
function rawTwice() {
  vi.mocked(playTs).mockClear();
  vi.mocked(playHls).mockClear();
  let watches = 0;
  return signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => {
      watches += 1;
      const session = `s${watches}`;
      const state = sessionState({ session, delivery: "ts", held_ms: watches === 1 ? 120_000 : 0 });
      const stream = `/api/v1/live/sessions/${session}/stream.ts`;
      return { status: 201, body: { ...watching, session, delivery: "ts", stream, state } };
    },
    "POST /api/v1/live/sessions/s2/report": () => ({ status: 200, body: sessionState({ session: "s2" }) }),
    "DELETE /api/v1/live/sessions/s2": () => ({ status: 204 }),
  });
}

const SECOND_STREAM = "/api/v1/live/sessions/s2/stream.ts";

test("a channel that failed behind live starts at live on Try again", async () => {
  const sent = rawTwice();
  start("/live/watch/ch101");
  await waitFor(() => expect(playTs).toHaveBeenCalledTimes(1));
  await userEvent.keyboard("jjjjjj");
  await waitFor(() => expect(vi.mocked(playTs).mock.lastCall![1]).toBe(`${watching.stream}?behind_ms=60000`));
  const bar = screen.getByRole("slider", { name: "Pause buffer" });
  expect(bar.getAttribute("aria-valuetext")).not.toBe("Live");
  await fallsBack();
  await failsAndTriesAgain();
  await waitFor(() => expect(vi.mocked(playTs).mock.lastCall![1]).toBe(SECOND_STREAM));
  // At once, not at the bar's next look.
  expect(bar.getAttribute("aria-valuetext")).toBe("Live");
  // Shrinking it reports now.
  await userEvent.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  const reports = () => sent.filter((s) => s.route === "POST /api/v1/live/sessions/s2/report");
  await waitFor(() => expect(reports().length).toBeGreaterThan(0));
  expect(reports().map((s) => (s.body as { behind_ms: number }).behind_ms)).toEqual([0]);
});

test("a channel that failed while paused plays on Try again", async () => {
  rawTwice();
  start("/live/watch/ch101");
  await fallsBack();
  await userEvent.keyboard("k");
  expect(vi.mocked(playHls).mock.lastCall![4]?.()).toBe(false);
  await failsAndTriesAgain();
  await waitFor(() => expect(vi.mocked(playTs).mock.lastCall![1]).toBe(SECOND_STREAM));
  expect(vi.mocked(playTs).mock.lastCall![3]()).toBe(true);
});

test("what's held since Try again can be rewound before the next report", async () => {
  rawTwice();
  start("/live/watch/ch101");
  await fallsBack();
  await failsAndTriesAgain();
  await waitFor(() => expect(vi.mocked(playTs).mock.lastCall![1]).toBe(SECOND_STREAM));
  const later = performance.now() + 8000;
  vi.spyOn(performance, "now").mockImplementation(() => later);
  await userEvent.keyboard("j");
  await waitFor(() => expect(vi.mocked(playTs).mock.lastCall![1]).toMatch(/s2\/stream\.ts\?behind_ms=\d{4,5}$/));
});

/** The spinner over the picture. */
const spinner = () => document.querySelector(".p-spinner");

test("a channel that plays as HLS has its spinner on Try again until the picture comes, as at first", async () => {
  vi.mocked(playHls).mockClear();
  signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  start("/live/watch/ch101");
  await waitFor(() => expect(playHls).toHaveBeenCalledTimes(1));
  expect(spinner()).not.toBeNull();
  act(() => vi.mocked(playHls).mock.lastCall![2].onWaiting(false));
  expect(spinner()).toBeNull();
  await failsAndTriesAgain();
  await waitFor(() => expect(playHls).toHaveBeenCalledTimes(2));
  expect(spinner()).not.toBeNull();
});

const SWITCHED = "Switched to another feed, at the same place.";

test("a channel that failed while switching feeds doesn't say it switched on Try again", async () => {
  vi.mocked(playHls).mockClear();
  let switching = true;
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "POST /api/v1/live/sessions/s1/report": () => ({ status: 200, body: sessionState({ failing_over: switching }) }),
  });
  start("/live/watch/ch101");
  await waitFor(() => expect(playHls).toHaveBeenCalledTimes(1));
  // A pause reports now.
  await userEvent.keyboard("k");
  expect(await screen.findByText("Switching to another feed…")).toBeTruthy();
  switching = false;
  await failsAndTriesAgain();
  await waitFor(() => expect(playHls).toHaveBeenCalledTimes(2));
  expect(screen.queryByText("Switching to another feed…")).toBeNull();
  expect(screen.queryByText(SWITCHED)).toBeNull();
  // The new session says it of its own switch.
  switching = true;
  await userEvent.keyboard("k");
  expect(await screen.findByText("Switching to another feed…")).toBeTruthy();
  switching = false;
  await userEvent.keyboard("k");
  expect(await screen.findByText(SWITCHED)).toBeTruthy();
  // Still up as that one fails, it isn't said of the next.
  await failsAndTriesAgain();
  await waitFor(() => expect(playHls).toHaveBeenCalledTimes(3));
  expect(screen.queryByText(SWITCHED)).toBeNull();
});

test("a pause right after Try again, before the first picture, doesn't show the failed session's last one", async () => {
  // jsdom draws nothing: the still is as wide as the picture drawn on it, and empty at 0.
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  const picture = vi.spyOn(HTMLVideoElement.prototype, "videoWidth", "get").mockReturnValue(1280);
  rawTwice();
  start("/live/watch/ch101");
  await waitFor(() => expect(playTs).toHaveBeenCalledTimes(1));
  // Paused, its last picture is kept; then it plays on, and fails.
  await userEvent.keyboard("k");
  const still = document.querySelector<HTMLCanvasElement>(".lv-still")!;
  expect(still.hidden).toBe(false);
  expect(still.width).toBe(1280);
  await userEvent.keyboard("k");
  await fallsBack();
  await failsAndTriesAgain();
  await waitFor(() => expect(vi.mocked(playTs).mock.lastCall![1]).toBe(SECOND_STREAM));
  picture.mockReturnValue(0);
  await userEvent.keyboard("k");
  expect(still.hidden).toBe(false);
  expect(still.width).toBe(0);
});

test("a picture the browser can't decode is asked for smaller once, on the same session, and played again", async () => {
  vi.mocked(playHls).mockClear();
  let asked = 0;
  const sent = signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "POST /api/v1/live/sessions/s1/smaller": () => {
      asked += 1;
      return { status: 200, body: { smaller: true } };
    },
  });
  start("/live/watch/ch101");
  expect(await screen.findByRole("button", { name: "Stop watching Seven" })).toBeTruthy();
  await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalledTimes(1));
  const first = vi.mocked(playHls).mock.calls[0]!;
  act(() => first[2].onUndecodable("bufferAppendError"));
  // The same playlist read again, from live, with no word of it on screen.
  await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalledTimes(2));
  const second = vi.mocked(playHls).mock.calls[1]!;
  expect(second[1]).toBe(first[1]);
  expect(second[3]).toBe(0);
  // It plays only while the person wants it playing (a pause meanwhile holds).
  expect(second[4]?.()).toBe(true);
  expect(screen.queryByRole("heading", { name: "Seven can't play here" })).toBeNull();
  expect(sent.filter((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toHaveLength(1);
  // Refused at 1080p too: it says so, and asks no more.
  act(() => second[2].onUndecodable("bufferAppendError"));
  expect(await screen.findByRole("heading", { name: "Seven can't play here" })).toBeTruthy();
  expect(asked).toBe(1);
});

test("a picture that can't be decoded and has nothing smaller says so", async () => {
  vi.mocked(playHls).mockClear();
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "POST /api/v1/live/sessions/s1/smaller": () => ({ status: 200, body: { smaller: false } }),
  });
  start("/live/watch/ch101");
  await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalledTimes(1));
  act(() => vi.mocked(playHls).mock.calls[0]![2].onUndecodable("bufferAppendError"));
  expect(await screen.findByRole("heading", { name: "Seven can't play here" })).toBeTruthy();
  expect(vi.mocked(playHls)).toHaveBeenCalledTimes(1);
});

test("a session that ended as it asked for a smaller picture says why", async () => {
  vi.mocked(playHls).mockClear();
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "POST /api/v1/live/sessions/s1/smaller": () => ({
      status: 410,
      body: { code: "gone", message: "Ended.", details: { reason: "taken_over", by: "Kim", channel: "Sky News" } },
    }),
  });
  start("/live/watch/ch101");
  await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalledTimes(1));
  act(() => vi.mocked(playHls).mock.calls[0]![2].onUndecodable("bufferAppendError"));
  expect(await screen.findByRole("heading", { name: "Kim took over this connection" })).toBeTruthy();
  expect(vi.mocked(playHls)).toHaveBeenCalledTimes(1);
});

test("many groups: the picker chooses every channel, and 25,000 draw only what's on screen", async () => {
  const groups = Array.from({ length: 20 }, (_, i) =>
    groupView(`g${i}`, `Group ${i}`, 1250, { region: i < 10 ? "UK" : "US" }),
  );
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: ["g0"], pinned: false },
    }),
    "GET /api/v1/live/guide": (_, url) => {
      asked.push(url.search);
      const total = url.searchParams.get("group") ? 1250 : 25_000;
      return { status: 200, body: rows(url, 1, total) };
    },
  });
  start("/live");
  // Opens on Your channels: the administrator's pick.
  const section = await screen.findByRole("rowheader", { name: /Group 0/ });
  expect(within(section).getByRole("heading", { level: 2, name: /Group 0/ })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: /Groups/ }));
  const picker = await screen.findByRole("dialog", { name: "Groups" });
  expect(within(picker).getByText("United Kingdom")).toBeTruthy();
  await userEvent.click(within(picker).getByRole("button", { name: /Every channel/ }));
  await waitFor(() => expect(screen.getByRole("grid").getAttribute("aria-rowcount")).toBe("25000"));
  const drawn = screen.getAllByRole("link", { name: /^Watch / }).length;
  expect(drawn).toBeGreaterThan(0);
  expect(drawn).toBeLessThan(120);
  // Only the first window was asked for, never the whole lineup.
  expect(asked.every((q) => !q.includes("cursor=") || Number(new URLSearchParams(q).get("cursor")) < 25_000)).toBe(
    true,
  );
  expect(asked.every((q) => Number(new URLSearchParams(q).get("limit")) <= 100)).toBe(true);
});

test("the channel grid: each channel once, a dozen a group with See all, then 60 at a time", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 500));
  const now = Date.now() - 10 * 60_000;
  // Group g0's channels are numbered from 1, g1's from 1001; channel 1 is a favorite.
  const row = (n: number, group: string) => ({
    channel: channel(n, { group, favorite: n === 1 }),
    programs: [program(`Show ${n}`, now, 60), program(`Next ${n}`, now + 60 * 60_000, 30)],
  });
  signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 1, recent: 0, items: groups } }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: true, recent: false, groups: ["g0", "g1"], pinned: true },
    }),
    "GET /api/v1/live/guide": (_, url) => {
      if (url.searchParams.get("favorites")) return { status: 200, body: { rows: [row(1, "g0")], total: 1 } };
      const group = url.searchParams.get("group") ?? "g0";
      const base = group === "g0" ? 1 : 1001;
      const from = Number(url.searchParams.get("cursor") ?? "0");
      const limit = Number(url.searchParams.get("limit") ?? "50");
      const out = [];
      for (let i = from; i < Math.min(500, from + limit); i++) out.push(row(base + i, group));
      return { status: 200, body: { rows: out, total: 500 } };
    },
  });
  start("/live/channels");
  expect((await screen.findByRole("link", { name: "Channels" })).getAttribute("aria-current")).toBe("page");
  expect(screen.getByText(/^On now, /)).toBeTruthy();
  const favorites = await screen.findByRole("region", { name: "Favorites" });
  expect(
    within(favorites).getByRole("link", { name: /^Watch 1 Channel 1 Show 1 50 min left .+ Next 1$/ }),
  ).toBeTruthy();
  expect(within(favorites).getByText("Next 1")).toBeTruthy();
  expect(within(favorites).getByRole("button", { name: "Remove Channel 1 from Favorites" })).toBeTruthy();
  // Group 0 leaves out the favorite: a dozen of its other 499.
  const first = await screen.findByRole("region", { name: /Group 0/ });
  await waitFor(() => expect(within(first).getAllByRole("link", { name: /^Watch / })).toHaveLength(12));
  expect(within(first).queryByRole("link", { name: /^Watch 1 Channel 1 / })).toBeNull();
  expect(within(first).getByRole("link", { name: /^Watch 2 Channel 2 / })).toBeTruthy();
  await userEvent.click(within(first).getByRole("button", { name: "See all 499 in Group 0" }));
  // Group 0 alone: 60 at a time, and focus on the first of the next 60.
  const alone = await screen.findByRole("region", { name: /Group 0/ });
  await waitFor(() => expect(within(alone).getAllByRole("link", { name: /^Watch / })).toHaveLength(60));
  expect(within(alone).getByText("Showing 60 of 500")).toBeTruthy();
  await userEvent.click(within(alone).getByRole("button", { name: "Show 60 more" }));
  await waitFor(() => expect(within(alone).getAllByRole("link", { name: /^Watch / })).toHaveLength(120));
  await waitFor(() => expect(document.activeElement?.textContent).toMatch(/^Watch 61 Channel 61 /));
});

test("a first look lists what the home watched most this week beside it", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 3));
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: ["g0"], pinned: false },
    }),
    "GET /api/v1/live/guide": (_, url) => {
      if (url.searchParams.get("watched_most")) asked.push(url.searchParams.get("limit") ?? "");
      return { status: 200, body: rows(url, 101, url.searchParams.get("watched_most") ? 2 : 3) };
    },
  });
  start("/live");
  const panel = await screen.findByRole("region", { name: /Here's a start/ });
  expect(await within(panel).findByRole("heading", { name: "Watched most in your home this week" })).toBeTruthy();
  const seven = within(panel).getByRole("link", { name: /101 Seven/ });
  expect(seven.getAttribute("href")).toBe("/live/watch/ch101");
  expect(within(panel).getByText("Show 101")).toBeTruthy();
  expect(within(panel).getByRole("link", { name: /102 Nine/ })).toBeTruthy();
  expect(asked).toContain("4");
  // A number is typed on the guide.
  expect(within(panel).getByText(/Know its number\? Type it\.$/)).toBeTruthy();
});

test("what the home watched most says which channels are offline, by name", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 3));
  signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: ["g0"], pinned: false },
    }),
    "GET /api/v1/live/guide": oneOffline,
  });
  start("/live");
  const panel = await screen.findByRole("region", { name: /Here's a start/ });
  await within(panel).findByRole("link", { name: "102 Nine Offline Show 102" });
  within(panel).getByRole("link", { name: "101 Seven Show 101" });
});

test("the channel grid's first look doesn't say a number can be typed: it can't be there yet", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 3));
  signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: ["g0"], pinned: false },
    }),
    "GET /api/v1/live/guide": (_, url) => ({ status: 200, body: rows(url, 101, 3) }),
  });
  start("/live/channels");
  const panel = await screen.findByRole("region", { name: /Here's a start/ });
  expect(within(panel).getByText(/Pin a group you come back to\.$/)).toBeTruthy();
  expect(within(panel).queryByText(/Type it/)).toBeNull();
});

test("a run of short programs is named by what its cell shows, then by what it holds", async () => {
  const now = Date.now() - 60_000;
  const shorts = [0, 1, 2].map((i) => program(`Short ${i}`, now + i * 5 * 60_000, 5));
  signedIn({
    "GET /api/v1/live/guide": () => ({
      status: 200,
      body: { rows: [{ channel: channel(101), programs: shorts }], total: 1 },
    }),
  });
  start("/live");
  const run = await screen.findByRole("gridcell", { name: /short programs/ });
  expect(run.textContent).toMatch(/^\+3 /);
  expect(run.getAttribute("aria-label")).toMatch(/^\+3 .*, 3 short programs, .*: Short 0, Short 1, Short 2/);
  expect(run.getAttribute("aria-label")!.startsWith(run.textContent!)).toBe(true);
});

test("a program matched to a work shows its picture: in a wide guide cell, on a card, else the channel's plate", async () => {
  const now = Date.now() - 10 * 60_000;
  signedIn({
    "GET /api/v1/live/guide": () => ({
      status: 200,
      body: {
        rows: [
          { channel: channel(101), programs: [{ ...program("A Film", now, 120), movie: true, work: "w-film" }] },
          { channel: channel(102), programs: [program("The News", now, 60)] },
        ],
        total: 2,
      },
    }),
  });
  start("/live");
  const cell = await screen.findByRole("gridcell", { name: /^A Film/ });
  expect(cell.querySelector("img")?.getAttribute("src")).toMatch(
    /^\/api\/v1\/works\/w-film\/artwork\/backdrop\?width=/,
  );
  expect(screen.getByRole("gridcell", { name: /^The News/ }).querySelector("img")).toBeNull();
  await userEvent.click(screen.getAllByRole("link", { name: "Channels" })[0]!);
  const film = await screen.findByRole("link", { name: /^Watch 101 Seven A Film/ });
  expect(film.querySelector(".lv-card-pic")?.getAttribute("src")).toMatch(/w-film\/artwork\/backdrop/);
  expect(film.querySelector(".lv-logo.is-badge")).toBeTruthy();
  // A backdrop that won't load: the still, then the plate.
  fireEvent.error(film.querySelector(".lv-card-pic")!);
  expect(film.querySelector(".lv-card-pic")?.getAttribute("src")).toMatch(/w-film\/artwork\/thumb/);
  fireEvent.error(film.querySelector(".lv-card-pic")!);
  expect(film.querySelector(".lv-card-pic")).toBeNull();
  expect(film.querySelector(".lv-logo.is-plate")).toBeTruthy();
  const news = screen.getByRole("link", { name: /^Watch 102 Nine The News/ });
  expect(news.querySelector(".lv-logo.is-plate")).toBeTruthy();
});

test("a number typed goes to its channel when typing stops", async () => {
  const placed: string[] = [];
  signedIn({
    "GET /api/v1/live/channels/place": (_, url) => {
      placed.push(url.searchParams.get("number") ?? "");
      return { status: 200, body: { place: 1 } };
    },
  });
  start("/live");
  await screen.findByRole("link", { name: "Watch 101 Seven" });
  fireEvent.keyDown(document, { key: "1" });
  fireEvent.keyDown(document, { key: "0" });
  fireEvent.keyDown(document, { key: "2" });
  expect(await screen.findByText("Channel 102")).toBeTruthy();
  expect(placed).toEqual([]);
  await waitFor(() => expect(placed).toEqual(["102"]), { timeout: 3000 });
  // Its row, at what's on now.
  await waitFor(
    () =>
      expect(document.activeElement?.closest("[role=row]")?.querySelector("a")?.getAttribute("aria-label")).toBe(
        "Watch 102 Nine",
      ),
    { timeout: 3000 },
  );
});

test("channel up opens the next channel at its own address, the last stopped on purpose", async () => {
  vi.mocked(playHls).mockClear();
  const stopped: string[] = [];
  const sent = signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "POST /api/v1/live/channels/ch102/watch": () => ({
      status: 201,
      body: {
        ...watching,
        session: "s2",
        stream: "/api/v1/live/sessions/s2/index.m3u8",
        state: sessionState({ session: "s2", channel: { id: "ch102", name: "Nine", number: "102" } }),
      },
    }),
    "DELETE /api/v1/live/sessions/s1": (_, url) => {
      stopped.push(url.search);
      return { status: 204 };
    },
    "DELETE /api/v1/live/sessions/s2": () => ({ status: 204 }),
  });
  start("/live");
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  const up = await screen.findByRole("button", { name: "Channel up: 102 Nine" });
  await waitFor(() => expect(playHls).toHaveBeenCalledTimes(1));
  await userEvent.click(up);
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102"));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch102/watch")).toBe(true));
  await waitFor(() => expect(playHls).toHaveBeenCalledTimes(2));
  expect(vi.mocked(playHls).mock.lastCall![1]).toBe("/api/v1/live/sessions/s2/index.m3u8");
  expect(stopped).toEqual(["?on_purpose=true"]);
  // Still the whole player, on the new channel.
  expect(await screen.findByRole("button", { name: "Stop watching Nine" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Leave the player (it keeps playing)" })).toBeTruthy();
});

test("a channel off air says so; another 503 says what the server said", async () => {
  let offline = true;
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () =>
      offline
        ? { status: 503, body: { code: "unavailable", message: "Off air.", details: { reason: "offline" } } }
        : { status: 503, body: { code: "unavailable", message: "The server is stopping." } },
  });
  start("/live");
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  expect(await screen.findByRole("heading", { name: "Seven isn't on air right now" })).toBeTruthy();
  offline = false;
  await userEvent.click(screen.getByRole("button", { name: "Back to the guide" }));
  await waitFor(() => expect(at.current).toBe("/live"));
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  expect(await screen.findByRole("heading", { name: "Seven can't play here" })).toBeTruthy();
  expect(screen.getByText(/The server is stopping\./)).toBeTruthy();
});

test("a browser that plays none of Bosh's streams says why, and takes no connection", async () => {
  const sent = signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  vi.stubGlobal("MediaSource", undefined);
  start("/live/watch/ch101");
  expect(await screen.findByRole("heading", { name: "Seven can't play here" })).toBeTruthy();
  expect(screen.getByText(/^This browser's Media Source Extensions, .* are turned off or missing\./)).toBeTruthy();
  // Another that has them, but not the formats.
  vi.stubGlobal("MediaSource", { isTypeSupported: () => false });
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText(/^This browser takes none of the formats Bosh streams in\./)).toBeTruthy();
  expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(false);
});

test("leaving while a channel tunes keeps it, small", async () => {
  let answer: (value: unknown) => void = () => {};
  const tuned = new Promise((resolve) => (answer = resolve));
  serveLater(tuned);
  start("/live");
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await userEvent.click(await screen.findByRole("button", { name: "Leave the player (it keeps playing)" }));
  await waitFor(() => expect(at.current).toBe("/live"));
  answer(null);
  expect(await screen.findByRole("button", { name: "Stop watching Seven" })).toBeTruthy();
});

test("while a channel tunes, its card is the only title in the middle", async () => {
  let answer: (value: unknown) => void = () => {};
  serveLater(new Promise((resolve) => (answer = resolve)));
  start("/live");
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  const tuning = await screen.findByRole("heading", { name: "Tuning 101 Seven…" });
  const player = tuning.closest<HTMLElement>(".lv-player")!;
  // The program's title is the top bar's, once: no plate drawn under the card.
  expect(within(player).getAllByText("Show 101")).toHaveLength(1);
  expect(player.querySelector(".p-frame .lv-plate")).toBeNull();
  // Nor play under its spinner (jsdom draws nothing: the class is what hides it).
  expect(player.classList).toContain("is-tuning");
  // The guide band hides the card: the plate is back, so the picture isn't left blank.
  await userEvent.click(within(player).getByRole("button", { name: "Guide", expanded: false }));
  await waitFor(() => expect(player.querySelector(".p-frame .lv-plate")).not.toBeNull());
  expect(player.classList).not.toContain("is-tuning");
  answer(null);
  await waitFor(() => expect(player.querySelector(".p-frame .lv-plate")).toBeNull());
});

test("the player's guide says which channels are offline, by name", async () => {
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "GET /api/v1/live/guide": oneOffline,
  });
  start("/live/watch/ch101");
  await userEvent.click(await screen.findByRole("button", { name: "Guide", expanded: false }));
  const guide = await screen.findByRole("complementary", { name: "Guide" });
  await within(guide).findByRole("button", { name: /Nine Offline ?Show 102(?!.*offline)/i });
  within(guide).getByRole("button", { name: /Seven ?Show 101(?!.*offline)/i });
});

test("the player's guide tells a channel from its twin by region, in words too", async () => {
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "GET /api/v1/live/guide": (_, url) => {
      const body = rows(url, 101, 3);
      for (const { channel } of body.rows)
        Object.assign(channel, { region: channel.name === "Seven" ? "US" : "UK", twin: channel.name === "Nine" });
      return { status: 200, body };
    },
  });
  start("/live/watch/ch101");
  await userEvent.click(await screen.findByRole("button", { name: "Guide", expanded: false }));
  const guide = await screen.findByRole("complementary", { name: "Guide" });
  const nine = await within(guide).findByRole("button", { name: /Nine, United Kingdom ?Show 102/ });
  expect(within(nine).getByText("UK").title).toBe("United Kingdom");
  // A channel with no twin has no tag, though it's from a region.
  within(guide).getByRole("button", { name: /Seven ?Show 101/ });
  expect(within(guide).queryByText("US")).toBeNull();
});

/** Signed in, the watch answered only once `tuned` settles. */
function serveLater(tuned: Promise<unknown>) {
  const sent = signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  const fetched = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (request.method === "POST" && new URL(request.url).pathname.endsWith("/watch")) await tuned;
    return fetched(request);
  });
  return sent;
}

test("two groups pinned quickly both stay pinned", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 10));
  let pinned: string[] = [];
  const sent = signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: pinned.length ? pinned : ["g0"], pinned: pinned.length > 0 },
    }),
    "PUT /api/v1/live/pins": (body) => {
      pinned = (body as { groups: string[] }).groups;
      return { status: 204 };
    },
  });
  start("/live");
  await userEvent.click(await screen.findByRole("button", { name: /Groups/ }));
  const picker = await screen.findByRole("dialog", { name: "Groups" });
  await userEvent.click(within(picker).getByRole("button", { name: "Pin Group 3" }));
  await userEvent.click(within(picker).getByRole("button", { name: "Pin Group 5" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/pins").map((s) => s.body)).toEqual([
      { groups: ["g3"] },
      { groups: ["g3", "g5"] },
    ]),
  );
  expect(pinned).toEqual(["g3", "g5"]);
});

test("pins still to send are sent after the guide goes", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 10));
  const sent = signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "PUT /api/v1/live/pins": () => ({ status: 204 }),
  });
  // Each pin answered only when the test says.
  const waiting: (() => void)[] = [];
  const answer = () => waiting.shift()?.();
  const fetched = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (request.method === "PUT" && new URL(request.url).pathname === "/api/v1/live/pins")
      await new Promise<void>((done) => waiting.push(done));
    return fetched(request);
  });
  start("/live");
  await userEvent.click(await screen.findByRole("button", { name: /Groups/ }));
  const picker = await screen.findByRole("dialog", { name: "Groups" });
  await userEvent.click(within(picker).getByRole("button", { name: "Pin Group 3" }));
  await userEvent.click(within(picker).getByRole("button", { name: "Pin Group 5" }));
  // The first still unanswered, the guide goes (Home), and then it's answered.
  await waitFor(() => expect(waiting).toHaveLength(1));
  act(() => at.navigate("/"));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Groups" })).toBeNull());
  act(() => answer());
  await waitFor(() => expect(waiting).toHaveLength(1));
  act(() => answer());
  await waitFor(() => expect(sent.filter((s) => s.route === "PUT /api/v1/live/pins")).toHaveLength(2));
  expect(sent.filter((s) => s.route === "PUT /api/v1/live/pins").map((s) => s.body)).toEqual([
    { groups: ["g3"] },
    { groups: ["g3", "g5"] },
  ]);
});

test("a switch of profile waits for every pin still to send", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 10));
  const sent = signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "PUT /api/v1/live/pins": () => ({ status: 204 }),
  });
  // Each pin answered only when the test says.
  const waiting: (() => void)[] = [];
  const answer = () => waiting.shift()?.();
  const fetched = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (request.method === "PUT" && new URL(request.url).pathname === "/api/v1/live/pins")
      await new Promise<void>((done) => waiting.push(done));
    return fetched(request);
  });
  start("/live");
  await userEvent.click(await screen.findByRole("button", { name: /Groups/ }));
  const picker = await screen.findByRole("dialog", { name: "Groups" });
  await userEvent.click(within(picker).getByRole("button", { name: "Pin Group 3" }));
  await userEvent.click(within(picker).getByRole("button", { name: "Pin Group 5" }));
  await waitFor(() => expect(waiting).toHaveLength(1));
  let settled = false;
  const settling = settleSaves().then(() => (settled = true));
  act(() => answer());
  await waitFor(() => expect(waiting).toHaveLength(1));
  expect(settled).toBe(false);
  act(() => answer());
  await settling;
  expect(sent.filter((s) => s.route === "PUT /api/v1/live/pins")).toHaveLength(2);
});

test("a guide opened again while a pin is still sent pins after it", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 10));
  const sent = signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "PUT /api/v1/live/pins": () => ({ status: 204 }),
  });
  const waiting: (() => void)[] = [];
  const fetched = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (request.method === "PUT" && new URL(request.url).pathname === "/api/v1/live/pins")
      await new Promise<void>((done) => waiting.push(done));
    return fetched(request);
  });
  start("/live");
  await userEvent.click(await screen.findByRole("button", { name: /Groups/ }));
  await userEvent.click(
    within(await screen.findByRole("dialog", { name: "Groups" })).getByRole("button", { name: "Pin Group 3" }),
  );
  await waitFor(() => expect(waiting).toHaveLength(1));
  // Away and back, Group 3 still being sent: Group 5 is pinned after it, beside it.
  act(() => at.navigate("/"));
  act(() => at.navigate("/live"));
  await userEvent.click(await screen.findByRole("button", { name: /Groups/ }));
  await userEvent.click(
    within(await screen.findByRole("dialog", { name: "Groups" })).getByRole("button", { name: "Pin Group 5" }),
  );
  act(() => waiting.shift()?.());
  await waitFor(() => expect(waiting).toHaveLength(1));
  act(() => waiting.shift()?.());
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/pins").map((s) => s.body)).toEqual([
      { groups: ["g3"] },
      { groups: ["g3", "g5"] },
    ]),
  );
});

test("the grid says why a view of one section is empty", async () => {
  signedIn({
    "GET /api/v1/live/guide": (_, url) =>
      url.searchParams.get("q")
        ? { status: 200, body: { rows: [], total: 0 } }
        : { status: 200, body: rows(url, 101, 3) },
  });
  start("/live/channels");
  await screen.findByRole("link", { name: /^Watch 101 Seven/ });
  await userEvent.type(screen.getByRole("searchbox", { name: "Find a channel by name or number" }), "zzz");
  expect(await screen.findByText("No channel matches.")).toBeTruthy();
});

test("a pin the server refuses isn't sent again by the next, and is drawn unpinned", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 10));
  let pinned: string[] = [];
  let refuse = true;
  const sent = signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: pinned.length ? pinned : ["g0"], pinned: pinned.length > 0 },
    }),
    "PUT /api/v1/live/pins": (body) => {
      if (refuse) {
        refuse = false;
        return { status: 422, body: { code: "invalid", message: "That group is gone." } };
      }
      pinned = (body as { groups: string[] }).groups;
      return { status: 204 };
    },
  });
  start("/live");
  await userEvent.click(await screen.findByRole("button", { name: /Groups/ }));
  const picker = await screen.findByRole("dialog", { name: "Groups" });
  await userEvent.click(within(picker).getByRole("button", { name: "Pin Group 3" }));
  await userEvent.click(within(picker).getByRole("button", { name: "Pin Group 5" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/pins").map((s) => s.body)).toEqual([
      { groups: ["g3"] },
      { groups: ["g5"] },
    ]),
  );
  expect(pinned).toEqual(["g5"]);
  await waitFor(() => expect(within(picker).getByRole("button", { name: "Pin Group 3" })).toBeTruthy());
});

test("twins from two regions show their region beside the name, except under that region's heading", async () => {
  const twin = (n: number, region: string, group: string) =>
    channel(n, { id: `ch${n}`, name: "BBC 1 HD", region, twin: true, group });
  const ae = channel(102, { name: "A&E HD", region: "CA", twin: false });
  const now = Date.now() - 10 * 60_000;
  const rowOf = (c: ReturnType<typeof channel>) => ({ channel: c, programs: [program("News", now, 60)] });
  signedIn(
    {
      "GET /api/v1/live/groups": () => ({
        status: 200,
        body: {
          favorites: 2,
          recent: 0,
          items: [groupView("g1", "ENGLISH", 2, { region: "CA" }), groupView("g2", "GENERAL", 1, { region: "UK" })],
        },
      }),
      "GET /api/v1/live/guide": (_, url) => {
        const out =
          url.searchParams.get("favorites") === "true"
            ? [twin(101, "CA", "g1"), twin(201, "UK", "g2")]
            : url.searchParams.get("group") === "g1"
              ? [twin(101, "CA", "g1"), ae]
              : [twin(201, "UK", "g2")];
        return { status: 200, body: { rows: out.map(rowOf), total: out.length, next: null } };
      },
    },
    member,
  );
  start("/live");
  // In Favorites, under no region, each says its own.
  expect(await screen.findByRole("link", { name: "Watch 101 BBC 1 HD, Canada" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Watch 201 BBC 1 HD, United Kingdom" })).toBeTruthy();
  // Under CA's and UK's headings, it isn't repeated; a name no other region has never says it.
  expect(screen.getByRole("link", { name: "Watch 101 BBC 1 HD" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Watch 201 BBC 1 HD" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Watch 102 A&E HD" })).toBeTruthy();
  const tags = (code: string) => screen.getAllByText(code, { selector: "abbr" }).length;
  expect(tags("CA")).toBe(3); // ENGLISH's pill and heading, and the favorite
  expect(tags("UK")).toBe(3); // GENERAL's pill and heading, and the favorite
});

test("a twin's region is named by its title and read out, however it's written", async () => {
  const twin = channel(101, { name: "World 24", region: "CAN", twin: true });
  signedIn(
    {
      "GET /api/v1/live/guide": () => ({
        status: 200,
        body: { rows: [{ channel: twin, programs: [] }], total: 1, next: null },
      }),
    },
    member,
  );
  start("/live");
  const link = await screen.findByRole("link", { name: "Watch 101 World 24, Canada" });
  expect(within(link).getByText("CAN", { selector: "abbr" }).title).toBe("Canada");
});

test.each([
  ["CAN", "Canada"],
  ["CA", "Canada"],
  ["GBR", "United Kingdom"],
  ["UK", "United Kingdom"],
  ["DEU", "Germany"],
  ["SDN", "Sudan"],
  // Capitals that aren't a country's code, or may be a quality or a word, are the region's name.
  ["SD", "SD"],
  ["TV", "TV"],
  ["ARA", "ARA"],
  ["VIP", "VIP"],
])("the region %s is named %s", (region, name) => {
  expect(regionName(region)).toBe(name);
});

test("regions listed together with the same name are told apart by their tags", () => {
  // Yugoslavia's code is no country's now, but the browser names it Serbia.
  const nameOf = regionNames(["YU", "RS", "CA", ""]);
  expect(["YU", "RS", "CA"].map(nameOf)).toEqual(["Serbia (YU)", "Serbia (RS)", "Canada"]);
});

test("a country written two ways is one region, by the shortest, whichever comes first", () => {
  const listed = ["CAN", null, "GBR", "CA", "UK", "SDN", "SD", "ARA"].map((region, i) => ({ region, id: i }));
  const rows = (groups: typeof listed) =>
    byRegion(groups).map((r) => [r.region, r.groups.map((g) => g.id).sort((a, b) => a - b)]);
  const expected = [
    ["CA", [0, 3]],
    ["UK", [2, 4]],
    ["SDN", [5]],
    // SD may be a quality, so it isn't taken for Sudan's.
    ["SD", [6]],
    ["ARA", [7]],
    ["", [1]],
  ];
  expect(rows(listed)).toEqual(expected);
  expect(rows([...listed].reverse()).sort()).toEqual([...expected].sort());
});

test("the picker has one row for a country written two ways, with both's groups", async () => {
  signedIn(
    {
      "GET /api/v1/live/groups": () => ({
        status: 200,
        body: {
          favorites: 0,
          recent: 0,
          items: Array.from({ length: 14 }, (_, i) =>
            groupView(`g${i}`, `Group ${i}`, 10, { region: i === 0 ? "CAN" : i === 1 ? "CA" : "UK" }),
          ),
        },
      }),
    },
    member,
  );
  start("/live");
  await userEvent.click(await screen.findByRole("button", { name: /^Groups/ }));
  const picker = await screen.findByRole("dialog", { name: "Groups" });
  const canada = within(picker).getByText("Canada").closest("summary")!;
  expect(canada.textContent).toBe("CACanada2 groups · 20 channels");
});

test("a group in a country's row of the picker has its tag where another there has its name", async () => {
  const canada = [
    groupView("g-ca", "Sport", 10, { region: "CA" }),
    groupView("g-can", "SPORT", 20, { region: "CAN" }),
    groupView("g-news", "News", 30, { region: "CAN" }),
  ];
  // Another country's group of that name is in a row of its own.
  const more = Array.from({ length: 12 }, (_, i) =>
    groupView(`g${i}`, i ? `Group ${i}` : "Sport", 10, { region: "UK" }),
  );
  signedIn(
    {
      "GET /api/v1/live/groups": () => ({
        status: 200,
        body: { favorites: 0, recent: 0, items: [...canada, ...more] },
      }),
    },
    member,
  );
  start("/live");
  await userEvent.click(await screen.findByRole("button", { name: /^Groups/ }));
  const picker = await screen.findByRole("dialog", { name: "Groups" });
  const rowsOf = async (region: string) => {
    const row = within(picker).getByText(region).closest("details")!;
    await userEvent.click(row.querySelector("summary")!);
    return (await within(row).findAllByRole("listitem")).map((li) =>
      within(li)
        .getAllByRole("button")
        .map((b) => b.getAttribute("aria-label") ?? b.textContent),
    );
  };
  expect(await rowsOf("Canada")).toEqual([
    ["CASport10 channels", "Pin Sport (CA)"],
    ["CANSPORT20 channels", "Pin SPORT (CAN)"],
    ["News30 channels", "Pin News"],
  ]);
  expect((await rowsOf("United Kingdom"))[0]).toEqual(["Sport10 channels", "Pin Sport"]);
});

test.each([
  ["CAN", "CA", false],
  ["CA", "CAN", false],
  ["GBR", "UK", false],
  ["GB", "UK", false],
  ["CAN", "US", true],
  // A heading's SD may be a quality, so it isn't taken for Sudan's.
  ["SDN", "SD", true],
])("a twin from %s under a heading of %s shows its region: %s", async (region, heading, shown) => {
  const twin = channel(101, { name: "World 24", region, twin: true });
  signedIn(
    {
      "GET /api/v1/live/groups": () => ({
        status: 200,
        body: { favorites: 0, recent: 0, items: [groupView("g1", "News", 1, { region: heading })] },
      }),
      "GET /api/v1/live/guide": () => ({
        status: 200,
        body: { rows: [{ channel: twin, programs: [] }], total: 1, next: null },
      }),
    },
    member,
  );
  start("/live");
  const link = await screen.findByRole("link", { name: /^Watch 101 World 24/ });
  expect(within(link).queryByText(region, { selector: "abbr" }) !== null).toBe(shown);
});

test("a group pinned while the one before is sent says it wasn't, once another tab switched profile", async () => {
  const groups = Array.from({ length: 14 }, (_, i) => groupView(`g${i}`, `Group ${i}`, 10));
  signedIn({
    "GET /api/v1/live/groups": () => ({ status: 200, body: { favorites: 0, recent: 0, items: groups } }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: ["g0"], pinned: false },
    }),
    "PUT /api/v1/live/pins": () => ({ status: 204 }),
  });
  const { done, switchAfter } = twoTabs();
  const { client } = start("/live");
  await userEvent.click(await screen.findByRole("button", { name: /Groups/ }));
  const picker = await screen.findByRole("dialog", { name: "Groups" });
  switchAfter("PUT /api/v1/live/pins", client);
  // Both before anything is answered.
  fireEvent.click(within(picker).getByRole("button", { name: "Pin Group 3" }));
  fireEvent.click(within(picker).getByRole("button", { name: "Pin Group 5" }));
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done).toEqual(["Sam: PUT /api/v1/live/pins"]);
});

test("over the picture, small and in the player's guide, a name written right to left has its own direction", async () => {
  const [name, on, episode, next] = ["ערוץ הסרטים", "חדשות הערב", "الحلقة الأولى", "מהדורה מיוחדת"];
  signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({
      status: 201,
      body: { ...watching, state: sessionState({ channel: { id: "ch101", name, number: "101" } }) },
    }),
    "GET /api/v1/live/guide": (_, url) => {
      const body = rows(url, 101, 3);
      const { channel, programs } = body.rows[0]!;
      channel.name = name;
      Object.assign(programs[0]!, { title: on, subtitle: episode });
      programs.push(program(next, programs[0]!.stop, 60));
      return { status: 200, body };
    },
  });
  start("/live/watch/ch101");
  await screen.findByRole("button", { name: "Guide", expanded: false });
  const player = document.querySelector<HTMLElement>(".lv-player")!;
  /** The text at `selector` is `text`, and in it only `names` have a direction of their own. */
  const reads = (selector: string, text: string | RegExp, names: string[]) => {
    const line = player.querySelector(selector)!;
    expect(line.textContent).toMatch(text);
    const own = line.matches("[dir=auto]") ? [line] : [...line.querySelectorAll("[dir=auto]")];
    expect(own.map((e) => e.textContent)).toEqual(names);
  };
  await waitFor(() => reads(".lv-program-title", on, [on]));
  reads(".lv-ptitles p", new RegExp(`^101 ${name} · ${episode} · \\d.*\\s–\\s`), [name, episode]);
  reads(".lv-next", `Next: ${next}`, [next]);
  await userEvent.click(within(player).getByRole("button", { name: "Guide", expanded: false }));
  await waitFor(() => reads(".lv-pg-name", name, [name]));
  reads(".lv-pg-now strong", on, [on]);
  reads(".lv-pg-next", new RegExp(`^\\d.* ${next}$`), [next]);
  await userEvent.click(within(player).getByRole("button", { name: "Guide", expanded: true }));
  await userEvent.click(within(player).getByRole("button", { name: "Leave the player (it keeps playing)" }));
  await waitFor(() => reads(".p-mini-open strong", on, [on]));
  reads(".lv-mini-ch", `101 ${name}`, [name]);
});
