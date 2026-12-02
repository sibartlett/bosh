import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetShellShown } from "../shell/Shell";
import { events, me, serve, start, type Handler } from "../testing";
import { comingAt, emptyWords } from "./Tasks";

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
  const dialog = await screen.findByRole("dialog", { name: "Stop Kids's Toy Story 5?" });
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

const queue = {
  running: [
    {
      id: "j1",
      kind: "metadata.artwork",
      class: "upkeep",
      subject: { library: "Shows", path: null },
      holds: ["metadata.artwork"],
    },
  ],
  waiting: [
    { class: "new", kind: "metadata.match", count: 38, why: "turn", resource: "metadata.match", paused: null },
    {
      class: "idle",
      kind: "metadata.refresh",
      count: 212,
      why: "paused",
      paused: { since: "2026-11-24T21:12:00Z", by: "Sam" },
    },
  ],
  retrying: [
    {
      id: "j9",
      kind: "playback.probe",
      class: "new",
      subject: { library: "Movies", path: "/volume2/media/Movies/Fall 2.mkv" },
      queued: "2026-11-24T20:00:00Z",
      attempts: 1,
      error: "The file couldn't be read.",
      next: "2026-11-24T22:46:00Z",
    },
  ],
  retrying_total: 1,
  coming: [
    { kind: "backups.daily", at: "2026-11-25T03:00:00Z", subject: null, check: false },
    { kind: "backups.daily", at: "2026-11-24T15:00:00Z", subject: null, check: true },
  ],
};

test("Tasks says which classes are empty as the mockup does, and a time tomorrow as tomorrow", () => {
  expect(emptyWords(["waiting", "live"])).toBe(
    "Nothing in Waiting or Live: no one is waiting on work, and nothing has a deadline.",
  );
  expect(emptyWords(["idle"])).toBe("Nothing in Idle: it's empty.");
  const now = new Date(2026, 10, 26, 22, 0);
  expect(comingAt(new Date(2026, 10, 26, 23, 30), now)).toMatch(/^11:30\sPM$/);
  expect(comingAt(new Date(2026, 10, 27, 3, 0), now)).toMatch(/^Tomorrow, 3:00\sAM$/);
});

test("Tasks shows the queue by class, pauses and resumes a kind, and lists a kind's jobs", async () => {
  let waiting: Record<string, unknown>[] = queue.waiting;
  const sent = signedIn({
    "GET /api/v1/jobs": (_, url) => ({
      status: 200,
      body: {
        ...queue,
        waiting,
        kind:
          url.searchParams.get("kind") === "metadata.match"
            ? {
                kind: "metadata.match",
                class: "new",
                total: 38,
                items: [
                  {
                    ...queue.retrying[0],
                    id: "j2",
                    kind: "metadata.match",
                    subject: { library: "Movies", path: "The Beast (2026)" },
                    attempts: 0,
                    error: null,
                    next: null,
                  },
                ],
              }
            : null,
      },
    }),
    "POST /api/v1/jobs/kinds/metadata.match/pause": () => {
      waiting = waiting.map((k) =>
        k.kind === "metadata.match"
          ? { ...k, why: "paused", paused: { since: new Date().toISOString(), by: "Sam" } }
          : k,
      );
      return { status: 204 };
    },
    "POST /api/v1/jobs/kinds/metadata.refresh/resume": () => ({ status: 204 }),
    "POST /api/v1/jobs/j2/run-now": () => ({ status: 204 }),
  });
  start("/activity/tasks");
  expect(await screen.findByRole("heading", { name: /Running now/ })).toBeTruthy();
  expect(screen.getByText("Fetching artwork")).toBeTruthy();
  expect(screen.getByRole("heading", { name: /In line 250 jobs/ })).toBeTruthy();
  expect(screen.getByText("Nothing in Waiting, Live or Upkeep: they're empty.")).toBeTruthy();
  expect(screen.getByText(/^Paused by Sam/)).toBeTruthy();
  expect(screen.getByText(/The file couldn't be read\. Try 2 at/)).toBeTruthy();
  expect(screen.getByText("The daily backup")).toBeTruthy();

  const identify = screen.getByText("Identifying works").closest("li") as HTMLElement;
  await userEvent.click(within(identify).getByRole("button", { name: "Jobs" }));
  const run = await within(identify).findByRole("button", { name: "Run now: Movies, The Beast (2026)" });
  expect(within(identify).getByText("And 37 more jobs, in the order they'll run.")).toBeTruthy();
  await userEvent.click(run);
  expect(await within(identify).findByText("Runs next")).toBeTruthy();
  await userEvent.click(within(identify).getByRole("button", { name: "Pause" }));
  await waitFor(() => expect(within(identify).getByRole("button", { name: "Resume" })).toBeTruthy());
  expect(within(identify).getByText("Paused")).toBeTruthy();
  const refresh = screen.getByText("Refreshing metadata").closest("li") as HTMLElement;
  await userEvent.click(within(refresh).getByRole("button", { name: "Resume" }));
  await waitFor(() =>
    expect(sent.some((s) => s.route === "POST /api/v1/jobs/kinds/metadata.refresh/resume")).toBe(true),
  );

  // Paused, its jobs can't run now: Run now goes.
  await waitFor(() => expect(within(identify).queryByRole("button", { name: /^Run now/ })).toBeNull());
});

test("a kind waiting in two classes lists only the jobs of the row opened", async () => {
  const job = (id: string, cls: string, path: string) => ({
    ...queue.retrying[0],
    id,
    kind: "metadata.match",
    class: cls,
    subject: { library: "Movies", path },
    attempts: 0,
    error: null,
    next: null,
  });
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/jobs": (_, url) => {
      asked.push(url.search);
      const cls = url.searchParams.get("class");
      return {
        status: 200,
        body: {
          ...queue,
          waiting: [
            { class: "waiting", kind: "metadata.match", count: 1, why: "ready", paused: null },
            { class: "new", kind: "metadata.match", count: 38, why: "turn", resource: "metadata.match", paused: null },
          ],
          kind:
            url.searchParams.get("kind") === "metadata.match"
              ? {
                  kind: "metadata.match",
                  class: cls,
                  total: cls === "waiting" ? 1 : 38,
                  items: [
                    cls === "waiting"
                      ? job("jw", "waiting", "Asked For (2026)")
                      : job("jn", "new", "Just Arrived (2026)"),
                  ],
                }
              : null,
        },
      };
    },
  });
  start("/activity/tasks");
  const waitingClass = (await screen.findByRole("heading", { level: 3, name: /^Waiting/ })).closest(
    ".cls",
  ) as HTMLElement;
  const row = within(waitingClass).getByText("Identifying works").closest("li") as HTMLElement;
  await userEvent.click(within(row).getByRole("button", { name: "Jobs" }));
  expect(await within(row).findByRole("button", { name: "Run now: Movies, Asked For (2026)" })).toBeTruthy();
  expect(screen.queryByText(/Just Arrived/)).toBeNull();
  expect(asked).toContain("?kind=metadata.match&class=waiting");
});

test("cancelling a running job asks once more", async () => {
  const sent = signedIn({
    "GET /api/v1/jobs": () => ({ status: 200, body: queue }),
    "DELETE /api/v1/jobs/j1": () => ({ status: 204 }),
  });
  start("/activity/tasks");
  const cancel = await screen.findByRole("button", { name: "Cancel Fetching artwork: Shows" });
  await userEvent.click(cancel);
  expect(sent.some((s) => s.route === "DELETE /api/v1/jobs/j1")).toBe(false);
  await userEvent.click(screen.getByRole("button", { name: "Yes, cancel" }));
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/jobs/j1")).toBe(true));
});

test("nothing waiting says Bosh is caught up and keeps Coming up", async () => {
  signedIn({
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: { ...queue, running: [], waiting: [], retrying: [], retrying_total: 0 },
    }),
  });
  start("/activity/tasks");
  expect(await screen.findByRole("heading", { name: "Nothing waiting" })).toBeTruthy();
  expect(screen.getByRole("heading", { name: "Coming up" })).toBeTruthy();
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
