import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { ARABIC, events, HEBREW, leftToRight, me, serve, start, type Handler } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.activity();

const priya = {
  id: "s1",
  profile: { id: "p2", name: "Priya", picture: null },
  device: { kind: "jellyfin", name: "Living Room Apple TV", app: "Swiftfin 1.3", user_agent: null, cast_by: null },
  work: {
    id: "w1",
    kind: "episode",
    title: "Tall Tales",
    year: 2025,
    show: "Slow Horses",
    season: 5,
    episode: 3,
    library: "Shows",
    picture: null,
  },
  position_ms: 23 * 60_000,
  duration_ms: 39 * 60_000,
  state: "playing",
  started: "2026-11-24T22:15:00Z",
  home: false,
  address: "100.84.12.7",
  method: "transcode",
  reasons: ["video_codec", "lowered_network"],
  output: {
    segments: "ts",
    video: { codec: "h264", copied: false, width: 1920, height: 1080, kbps: 11_800, tone_mapped: true },
    audio: { codec: "eac3", copied: true, channels: 6 },
  },
  quality: { chosen: "auto", playing: "12m" },
  copy: {
    id: "c1",
    source: {
      container: "matroska",
      kbps: 24_600,
      video: { codec: "hevc", width: 3840, height: 2160, dynamic_range: "dolby_vision", dv_profile: 5 },
      audio: { codec: "eac3", channels: 6, language: "eng" },
    },
  },
  kbps: 11_800,
};
const kids = {
  ...priya,
  id: "s2",
  profile: { id: "p3", name: "Kids", picture: null },
  device: {
    kind: "cast",
    name: "Kitchen TV",
    app: null,
    user_agent: null,
    cast_by: { id: "p", name: "Sam", picture: null },
  },
  work: {
    id: "w2",
    kind: "movie",
    title: "Toy Story 5",
    year: 2026,
    show: null,
    season: null,
    episode: null,
    library: "Kids Movies",
    picture: null,
  },
  state: "paused",
  home: true,
  address: "192.168.1.40",
  method: "remux",
  reasons: ["container"],
  output: {
    segments: "fmp4",
    video: { codec: "h264", copied: true },
    audio: { codec: "aac", copied: true, channels: 6 },
  },
  quality: { chosen: "original", playing: "original" },
  kbps: 0,
};
const totals = { playing: 2, paused: 1, kbps: 11_800, away_kbps: 11_800, transcoder: 2, converting_video: 1 };

function signedIn(more: Record<string, Handler> = {}, who = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/activity/sessions": () => ({ status: 200, body: { items: [priya, kids], totals } }),
    ...more,
  });
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("Now playing shows each session: who, on what, how it plays and what it sends", async () => {
  signedIn();
  start("/activity");
  const card = await screen.findByRole("listitem", { name: "Slow Horses: Priya on Living Room Apple TV" });
  expect(within(card).getByText("Swiftfin 1.3")).toBeTruthy();
  expect(within(card).getByText("S5 E3 · Tall Tales")).toBeTruthy();
  expect(within(card).getByText("Away")).toBeTruthy();
  expect(within(card).getByText("Video Transcoding")).toBeTruthy();
  expect(within(card).getByText(/1080p · Automatic · 11\.8 Mbps now/)).toBeTruthy();
  expect(within(card).getByText("From 4K · Dolby Vision · 24.6 Mbps")).toBeTruthy();
  expect(
    within(card).getByRole("progressbar", { name: "Slow Horses: where Priya is" }).getAttribute("aria-valuetext"),
  ).toMatch(/^23:0\d of 39:00$/);
  // Paused, it sends nothing now, and says so on its picture.
  const paused = screen.getByRole("listitem", { name: "Toy Story 5: Kids on Kitchen TV" });
  expect(within(paused).getByText("Paused")).toBeTruthy();
  expect(within(paused).queryByText(/now$/)).toBeNull();
  // The stat strip, and the count beside the tab.
  const strip = screen.getByRole("list", { name: "Sessions" }).previousElementSibling as HTMLElement;
  expect(within(strip).getByText("1 paused")).toBeTruthy();
  expect(within(strip).getByText("11.8 away from home")).toBeTruthy();
  expect(within(strip).getByText("1 converting video")).toBeTruthy();
  const tab = within(screen.getByRole("navigation", { name: "Activity" })).getByRole("link", { name: /^Now playing/ });
  expect(tab.textContent).toBe("Now playing 2");
  expect(tab.getAttribute("aria-current")).toBe("page");

  // How it plays: why, then In and Out.
  await userEvent.click(within(card).getByRole("button", { name: "How it plays" }));
  expect(within(card).getByText("The player doesn't play the video's codec.")).toBeTruthy();
  const io = within(card).getByRole("table");
  expect(within(io).getByText("HEVC · 3840×2160 · Dolby Vision · DV 5")).toBeTruthy();
  expect(within(io).getByText("H.264 · 1080p · 11.8 Mbps · HDR to SDR")).toBeTruthy();
  expect(within(card).getByText("100.84.12.7")).toBeTruthy();
});

test("How it plays says a step counts the sound, and why in words for a reason of any server", async () => {
  const quality = { chosen: "8m", playing: "8m" };
  const reasons = ["audio_channels", "something_new"];
  signedIn({
    "GET /api/v1/activity/sessions": () => ({
      status: 200,
      body: { items: [{ ...priya, quality, reasons }], totals: { ...totals, playing: 1 } },
    }),
  });
  start("/activity");
  const card = await screen.findByRole("listitem", { name: "Slow Horses: Priya on Living Room Apple TV" });
  await userEvent.click(within(card).getByRole("button", { name: "How it plays" }));
  expect(within(card).getByText("Playing").nextElementSibling?.textContent).toMatch(/^8 Mbps \w+, sound included$/);
  expect(within(card).getByText("The audio has more channels than the player plays.")).toBeTruthy();
  expect(
    within(card).getByText("The server gave a reason this page doesn't know yet. Reloading it may help."),
  ).toBeTruthy();
});

test("nothing playing is an empty state", async () => {
  signedIn({
    "GET /api/v1/activity/sessions": () => ({
      status: 200,
      body: { items: [], totals: { playing: 0, paused: 0, kbps: 0, away_kbps: 0, transcoder: 0, converting_video: 0 } },
    }),
  });
  start("/activity");
  expect(await screen.findByRole("heading", { name: "Nothing's playing" })).toBeTruthy();
});

test("Stop… asks first, sends the message chosen, and says what stopped", async () => {
  let items = [priya, kids];
  const sent = signedIn({
    "GET /api/v1/activity/sessions": () => ({ status: 200, body: { items, totals } }),
    "POST /api/v1/activity/sessions/s1/stop": () => {
      items = [kids];
      return { status: 204 };
    },
  });
  start("/activity");
  const card = await screen.findByRole("listitem", { name: "Slow Horses: Priya on Living Room Apple TV" });
  await userEvent.click(within(card).getByRole("button", { name: "Stop…" }));
  const dialog = await screen.findByRole("dialog", { name: "Stop Priya's Slow Horses?" });
  expect(within(dialog).getByText("Swiftfin shows it where it can; it stops either way.")).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("radio", { name: "Your own words" }));
  await userEvent.type(within(dialog).getByRole("textbox", { name: "Message" }), "Bedtime, love.");
  await userEvent.click(within(dialog).getByRole("button", { name: "Stop Slow Horses" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/activity/sessions/s1/stop").map((s) => s.body)).toEqual([
      { message: "Bedtime, love." },
    ]),
  );
  // Shown in a done notice, and said in the page's live region.
  const done = "Stopped Slow Horses on Living Room Apple TV. Priya sees “Bedtime, love.”";
  expect(await screen.findByText(done, { selector: "strong" })).toBeTruthy();
  await waitFor(() => expect(screen.queryByRole("listitem", { name: /Slow Horses/ })).toBeNull());
});

test("a cast stops without a message, and a failure stays in the dialog with Try again", async () => {
  const sent = signedIn({
    "POST /api/v1/activity/sessions/s2/stop": () => ({
      status: 502,
      body: { code: "unavailable", message: "Kitchen TV didn't answer." },
    }),
  });
  start("/activity");
  const card = await screen.findByRole("listitem", { name: "Toy Story 5: Kids on Kitchen TV" });
  await userEvent.click(within(card).getByRole("button", { name: "Stop…" }));
  const dialog = await screen.findByRole("dialog", { name: "Stop Kids' Toy Story 5?" });
  expect(within(dialog).queryByRole("radio")).toBeNull();
  expect(within(dialog).getByText("Kitchen TV can't show a message: it stops without one.")).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Stop Toy Story 5" }));
  expect(await within(dialog).findByText("Kitchen TV didn't answer.")).toBeTruthy();
  expect(within(dialog).getByRole("button", { name: "Try again" })).toBeTruthy();
  expect(sent.filter((s) => s.route === "POST /api/v1/activity/sessions/s2/stop").map((s) => s.body)).toEqual([{}]);
});

test("a profile that isn't an administrator reads who Activity is for", async () => {
  signedIn({}, { ...me, profile: { ...me.profile, role: "member" } });
  start("/activity");
  expect(await screen.findByRole("heading", { level: 1, name: "Activity" })).toBeTruthy();
  expect(screen.getByText(/for the server's administrators/)).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to Home" })).toBeTruthy();
});

test("a session's queue says what's next, and an administrator clears it", async () => {
  const entry = (id: string, title: string) => ({ id, work: `w-${id}`, kind: "film", title });
  let next = [entry("e1", "The Thing"), entry("e2", "Alien")];
  const queue = () => ({
    session: "s1",
    version: next.length ? 1 : 2,
    kind: "video",
    next,
    held_by: "server",
    autoplay: true,
  });
  const sent = signedIn({
    "GET /api/v1/playback/s1/queue": () => ({ status: 200, body: queue() }),
    "DELETE /api/v1/playback/s1/queue": () => {
      next = [];
      return { status: 200, body: queue() };
    },
  });
  const user = userEvent.setup();
  start("/activity");
  const card = await screen.findByRole("listitem", { name: "Slow Horses: Priya on Living Room Apple TV" });
  expect((await within(card).findByText(/^Next: The Thing/)).textContent).toBe("Next: The Thing · 1 more");
  // A session whose queue can't be read shows none.
  const other = screen.getByRole("listitem", { name: /Toy Story 5/ });
  expect(within(other).queryByRole("button", { name: /Clear the queue/ })).toBeNull();

  await user.click(within(card).getByRole("button", { name: "Clear the queue for Priya" }));
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/playback/s1/queue")).toBe(true));
  await waitFor(() => expect(within(card).queryByText(/^Next:/)).toBeNull());
  expect(within(card).queryByRole("button", { name: /Clear the queue/ })).toBeNull();
  expect(await screen.findByText("Cleared the queue for Priya.")).toBeTruthy();
});

test("Live says a page left for another address was without its stream, and is live again once it opens", async () => {
  const stream = events();
  signedIn();
  start("/activity");
  await screen.findByRole("listitem", { name: "Slow Horses: Priya on Living Room Apple TV" });
  act(() => void stream.opened[0]!.dispatchEvent(new Event("open")));
  expect(screen.getByText("Live")).toBeTruthy();
  act(() => void globalThis.dispatchEvent(new Event("pagehide")));
  expect(await screen.findByText("Live updates stopped.")).toBeTruthy();
  expect(screen.getByText(/^Updated at /)).toBeTruthy();
  act(() => void globalThis.dispatchEvent(new Event("pageshow")));
  act(() => void stream.opened[1]!.dispatchEvent(new Event("open")));
  await waitFor(() => expect(screen.queryByText("Live updates stopped.")).toBeNull());
  expect(screen.getByText("Live")).toBeTruthy();
});

test("a session away names its country on the card, with the list's credit under the sessions", async () => {
  const dbip = { text: "IP Geolocation by DB-IP", link: "https://db-ip.com" };
  signedIn({
    "GET /api/v1/activity/sessions": () => ({
      status: 200,
      body: {
        items: [
          { ...priya, address: "203.0.113.42", place: { kind: "country", country: "PT", places_by: dbip } },
          kids,
        ],
        totals,
      },
    }),
  });
  start("/activity");
  const card = await screen.findByRole("listitem", { name: "Slow Horses: Priya on Living Room Apple TV" });
  expect(within(card).getByText("Portugal")).toBeTruthy();
  expect(card.querySelector(".where")?.textContent).toBe("Away, Portugal");
  expect(screen.getByRole("link", { name: "IP Geolocation by DB-IP" }).getAttribute("href")).toBe("https://db-ip.com");
  await userEvent.click(within(card).getByRole("button", { name: "How it plays" }));
  expect(within(card).getByText("203.0.113.42").closest("dd")?.textContent).toMatch(/, Portugal · 203\.0\.113\.42$/);
});

test("no country shown means no credit", async () => {
  signedIn();
  start("/activity");
  await screen.findByRole("listitem", { name: "Slow Horses: Priya on Living Room Apple TV" });
  expect(screen.queryByText(/^Places:/)).toBeNull();
});

test("on a session's card, each name written right to left has its own direction, and the line keeps its order", async () => {
  const session = {
    ...priya,
    profile: { ...priya.profile, name: HEBREW },
    device: { ...priya.device, name: ARABIC },
    work: { ...priya.work, show: ARABIC, title: HEBREW },
    next: { count: 3, first: { id: "e1", work: "w3", kind: "film", title: ARABIC } },
  };
  signedIn({ "GET /api/v1/activity/sessions": () => ({ status: 200, body: { items: [session], totals } }) });
  start("/activity");
  const card = await screen.findByRole("listitem", { name: new RegExp(`^${ARABIC}: ${HEBREW} on`) });
  expect(card.textContent).toContain(`S5 E3 · ${HEBREW}`);
  expect(card.textContent).toContain(`${ARABIC} · Swiftfin 1.3`);
  expect(leftToRight(card)).toEqual([]);
});
