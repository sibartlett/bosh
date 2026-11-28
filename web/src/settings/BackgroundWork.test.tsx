import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { components } from "../schema";
import { forgetShellShown } from "../shell/Shell";
import { me, serve, start, type Handler } from "../testing";
import { hourOf } from "./BackgroundWork";

type Kind = components["schemas"]["BackgroundKind"];

const movies = { id: "l1", name: "Movies", kind: "movies" };
const kids = { id: "l2", name: "Kids Movies", kind: "movies" };
const detail = (background: Record<string, unknown> | undefined, library = movies) => ({
  ...library,
  language: "en",
  country: "US",
  language_follows: true,
  country_follows: true,
  locations: [{ id: "f", connection: "c", root: "/media/Movies", reachable: true, files: 10, watched: true, walk_every_hours: 24, last_scanned: null }],
  ...(background ? { background } : {}),
});
const hours = { learned: true, from: 2, to: 6, zone: "America/New_York", now: false };
const kind = (more: Partial<Kind> = {}): Kind => ({
  kind: "previews",
  files: 6378,
  done: 5174,
  to_go: 1204,
  failed: 0,
  bytes: 18_400_000_000,
  done_last_week: 4200,
  nights_left: 2,
  off_for: [],
  state: "waiting",
  making: [],
  waiting: "quiet_hours",
  asked_now: false,
  can_make_now: true,
  ...more,
});

function signedIn(more: Record<string, Handler> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/libraries/order": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail({ previews: true, subtitles: true, strm: false, previews_bytes: 7_200_000_000 }) }),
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

test("Background work's row says why it waits, its counts, nights and space, and the line at the top finds it", async () => {
  signedIn({ "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [kind({ off_for: [kids] })] } }) });
  start("/settings/libraries");
  const section = await screen.findByRole("region", { name: "Background work" });
  const from = hourOf(2);
  expect(within(section).getByText(`Waiting for quiet hours, from ${from}`)).toBeTruthy();
  expect(within(section).getByText("5,174 of 6,378 videos · 1,204 to go, about 2 nights")).toBeTruthy();
  expect(within(section).getByText("18.4 GB")).toBeTruthy();
  expect(within(section).getByText("Off for Kids Movies.")).toBeTruthy();
  expect(within(section).getByRole("progressbar", { name: "Seek previews: 5,174 of 6,378 videos done" })).toBeTruthy();
  expect(within(section).getByText(/Intro and credits markers, chapter pictures and subtitle extraction come in later updates/)).toBeTruthy();
  // The line under the tabs, and its button, which moves focus to the section's heading.
  expect(screen.getByText(`Background work: 1,204 seek previews to go, from ${from}.`)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "See Background work" }));
  expect(document.activeElement).toBe(within(section).getByRole("heading", { name: "Background work" }));
});

test("Make them now asks, and Back to quiet hours takes its place with focus", async () => {
  let asked = false;
  const sent = signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [kind(asked ? { asked_now: true, can_make_now: false, waiting: "queued" } : {})] },
    }),
    "POST /api/v1/libraries/background/previews/now": () => {
      asked = true;
      return { status: 202 };
    },
    "DELETE /api/v1/libraries/background/previews/now": () => {
      asked = false;
      return { status: 204 };
    },
  });
  start("/settings/libraries");
  await userEvent.click(await screen.findByRole("button", { name: "Make them now" }));
  const back = await screen.findByRole("button", { name: "Back to quiet hours" });
  await waitFor(() => expect(document.activeElement).toBe(back));
  expect(screen.getByText("Making them now, as you asked.")).toBeTruthy();
  expect(screen.getByText(/Until all 6,378 are done/)).toBeTruthy();
  await userEvent.click(back);
  const now = await screen.findByRole("button", { name: "Make them now" });
  await waitFor(() => expect(document.activeElement).toBe(now));
  expect(sent.filter((s) => s.route.endsWith("/previews/now")).map((s) => s.route)).toEqual([
    "POST /api/v1/libraries/background/previews/now",
    "DELETE /api/v1/libraries/background/previews/now",
  ]);
});

test("waiting on playback offers no Make them now; making says for what and why", async () => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [kind({ waiting: "playback", can_make_now: false })] },
    }),
  });
  start("/settings/libraries");
  expect(await screen.findByText(`Waiting while something plays, and for a minute after. Quiet hours start at ${hourOf(2)}.`)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Make them now" })).toBeNull();
  cleanup();
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: {
        quiet_hours: hours,
        kinds: [kind({ state: "making", waiting: undefined, can_make_now: false, making: [{ file: "x", title: "Tenet (2020)", why: "opened", since: "2026-11-28T10:00:00Z" }] })],
      },
    }),
  });
  start("/settings/libraries");
  expect(await screen.findByText("Making them for Tenet (2020)")).toBeTruthy();
  expect(screen.getByText("Someone opened it, so it goes first, whatever the hour")).toBeTruthy();
  expect(screen.getByText("Background work: making seek previews, 1,204 to go.")).toBeTruthy();
});

test("paused in Activity says who and links to Tasks; off in every library says where to turn it on", async () => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [kind({ state: "paused", waiting: undefined, can_make_now: false, paused: { since: new Date().toISOString(), by: "Simon" } })] },
    }),
  });
  start("/settings/libraries");
  expect(await screen.findByText(/^Paused in Activity by Simon today at/)).toBeTruthy();
  expect(screen.getByRole("link", { name: "Resume it in Activity → Tasks" }).getAttribute("href")).toBe("/activity/tasks");
  cleanup();
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [kind({ state: "off", waiting: undefined, can_make_now: false, off_for: [movies] })] },
    }),
  });
  start("/settings/libraries");
  expect(await screen.findByText("Off in every library. Turn it on in a library's Edit page.")).toBeTruthy();
  expect(screen.queryByRole("progressbar", { name: /Seek previews/ })).toBeNull();
  // Nothing to find from the top.
  expect(screen.queryByText(/^Background work:/)).toBeNull();
});

test("failed files fold inside the row, with the reason, the transcoder's words and Try again", async () => {
  let failing = true;
  const file = {
    file: "f1",
    library: movies,
    root: "/media/Movies",
    path: "/media/Movies/Shrek (2001)/Shrek.avi",
    reason: "unreadable",
    said: "Invalid data found when processing input",
    failed: "2026-11-27T03:00:00Z",
  };
  const sent = signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [kind({ state: "done", to_go: 0, done: failing ? 6377 : 6378, failed: failing ? 1 : 0, waiting: undefined, can_make_now: false })] },
    }),
    "GET /api/v1/libraries/background/previews/failed": () => ({ status: 200, body: { items: failing ? [file] : [], total: failing ? 1 : 0 } }),
    "POST /api/v1/libraries/background/previews/failed/f1/retry": () => {
      failing = false;
      return { status: 202 };
    },
  });
  start("/settings/libraries");
  expect(await screen.findByText("Up to date, but for 1 file it couldn't make.")).toBeTruthy();
  // Folded, and not asked for until opened.
  expect(sent.some((s) => s.route.endsWith("/failed"))).toBe(false);
  await userEvent.click(screen.getByText("1 file couldn't be made: see which"));
  expect(await screen.findByText(file.path)).toBeTruthy();
  expect(screen.getByText("The file looks damaged: its video couldn't be read.")).toBeTruthy();
  expect(screen.getByText(`The transcoder said: ${file.said}`)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: `Try again: ${file.path}` }));
  const note = await screen.findByText(/^Tried again\. It's made as soon as nothing plays/);
  // Focus goes from the button, which leaves, to what the row says now.
  await waitFor(() => expect(document.activeElement).toBe(note));
  // Its failure forgotten, there's nothing to try again.
  expect(screen.queryByRole("button", { name: `Try again: ${file.path}` })).toBeNull();
});

test("a try that fails again shows its new reason in the row", async () => {
  let tries = 0;
  const file = { file: "f1", library: movies, root: "/m", path: "/m/Shrek.avi", reason: "refused", said: "No stream", failed: "2026-11-27T03:00:00Z" };
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [kind({ state: "done", to_go: 0, done: 6377, failed: 1, waiting: undefined, can_make_now: false })] } }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { items: [tries ? { ...file, reason: "unreadable", said: "Invalid data", failed: "2026-11-28T03:00:00Z" } : file], total: 1 },
    }),
    "POST /api/v1/libraries/background/previews/failed/f1/retry": () => {
      tries += 1;
      return { status: 202 };
    },
  });
  start("/settings/libraries");
  await userEvent.click(await screen.findByText("1 file couldn't be made: see which"));
  await userEvent.click(await screen.findByRole("button", { name: `Try again: ${file.path}` }));
  expect(await screen.findByText("The transcoder said: Invalid data", {}, { timeout: 8000 })).toBeTruthy();
  expect(screen.getByText("The file looks damaged: its video couldn't be read.")).toBeTruthy();
  expect(screen.getByRole("button", { name: `Try again: ${file.path}` })).toBeTruthy();
}, 12_000);

test("quiet hours: Change opens the choice, and These hours saves from and to on the server's clock", async () => {
  let set = hours;
  const sent = signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: set, kinds: [kind()] } }),
    "PUT /api/v1/libraries/background/hours": (body) => {
      const b = body as { learned: boolean; from?: number; to?: number };
      set = b.learned ? hours : { ...hours, learned: false, from: b.from!, to: b.to! };
      return { status: 204 };
    },
  });
  start("/settings/libraries");
  const change = await screen.findByRole("button", { name: "Change" });
  expect(change.getAttribute("aria-expanded")).toBe("false");
  await userEvent.click(change);
  expect(screen.getByRole("button", { name: "Done" }).getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByText("On the server's clock, America/New_York")).toBeTruthy();
  await userEvent.click(screen.getByRole("radio", { name: /These hours/ }));
  const fromBox = await screen.findByRole("combobox", { name: "From" });
  await userEvent.selectOptions(fromBox, String(1));
  await waitFor(() => expect(sent.filter((s) => s.route === "PUT /api/v1/libraries/background/hours").map((s) => s.body)).toEqual([
    { learned: false, from: 2, to: 6 },
    { learned: false, from: 1, to: 6 },
  ]));
});

test("the server without background work says so", async () => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 503, body: { code: "unavailable", message: "The server makes no background work." } }),
  });
  start("/settings/libraries");
  expect(await screen.findByText(/This server makes no background work/)).toBeTruthy();
});

test("a library's Edit page turns seek previews off, keeps what was made, and removes it after asking", async () => {
  let background = { previews: true, subtitles: true, strm: false, previews_bytes: 7_200_000_000 };
  const sent = signedIn({
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(background) }),
    "PATCH /api/v1/libraries/l1": (body) => {
      background = { ...background, ...(body as { background: { previews: boolean } }).background };
      return { status: 200, body: detail(background) };
    },
    "DELETE /api/v1/libraries/l1/background/previews": () => {
      background = { ...background, previews_bytes: 0 };
      return { status: 200, body: { bytes: 7_200_000_000 } };
    },
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [kind()] } }),
  });
  start("/settings/libraries/l1");
  const section = await screen.findByRole("region", { name: "Background work" });
  const toggle = within(section).getByRole("switch", { name: "Seek previews" });
  expect(toggle.getAttribute("aria-checked")).toBe("true");
  expect(within(section).getByText("On. The seek bar shows a picture of where it would go.")).toBeTruthy();
  expect(within(section).getByRole("link", { name: "See how it's going" }).getAttribute("href")).toBe("/settings/libraries");
  await userEvent.click(toggle);
  expect(await within(section).findByText("Off. The 7.2 GB already made is kept, so it's back at once if you turn it on.")).toBeTruthy();
  expect(sent.find((s) => s.route === "PATCH /api/v1/libraries/l1")?.body).toEqual({ background: { previews: false } });
  await userEvent.click(within(section).getByRole("button", { name: /^Remove 7.2.GB of seek previews…$/ }));
  const dialog = await screen.findByRole("dialog", { name: "Remove the seek previews made for Movies?" });
  expect(within(dialog).getByText("Frees 7.2 GB in Bosh's data folder. Nothing in your media folders is touched.")).toBeTruthy();
  // Cancel has focus, and nothing's removed until confirmed.
  expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(sent.some((s) => s.route.startsWith("DELETE"))).toBe(false);
  await userEvent.click(within(dialog).getByRole("button", { name: /^Remove 7.2.GB$/ }));
  expect(await within(section).findByText("Off. Nothing is kept for Movies.")).toBeTruthy();
  expect(within(section).queryByRole("button", { name: /Remove .* of seek previews/ })).toBeNull();
});

test("a library that can't have seek previews has no Background work on its Edit page", async () => {
  const music = { id: "l1", name: "Music", kind: "music" };
  signedIn({ "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail({ previews: false, subtitles: true, strm: false, previews_bytes: 0 }, music) }) });
  start("/settings/libraries/l1");
  expect(await screen.findByRole("heading", { name: "Music" })).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Background work" })).toBeNull();
});

test("a file tried again isn't said to be made: gone from the list, it's still tried, and listed", async () => {
  let failing = true;
  const file = { file: "f1", library: movies, root: "/m", path: "/m/Shrek.avi", reason: "refused", said: "No stream", failed: "2026-11-27T03:00:00Z" };
  signedIn({
    // The server forgets the failure as it takes the try; the file waits while something plays.
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [kind({ state: "waiting", waiting: "playback", to_go: 1, done: 6377, failed: failing ? 1 : 0, can_make_now: false })] },
    }),
    "GET /api/v1/libraries/background/previews/failed": () => ({ status: 200, body: { items: failing ? [file] : [], total: failing ? 1 : 0 } }),
    "POST /api/v1/libraries/background/previews/failed/f1/retry": () => {
      failing = false;
      return { status: 202 };
    },
  });
  start("/settings/libraries");
  await userEvent.click(await screen.findByText("1 file couldn't be made: see which"));
  await userEvent.click(await screen.findByRole("button", { name: `Try again: ${file.path}` }));
  // Its count falls to none, and the list stays, the row saying it's being tried.
  await new Promise((r) => setTimeout(r, 6000));
  expect(screen.getByText(file.path)).toBeTruthy();
  expect(screen.getByText(/^Tried again\. It's made as soon as nothing plays/)).toBeTruthy();
}, 12_000);

test("Back to quiet hours while something plays leaves focus on the row's heading, with no button to take it", async () => {
  let asked = true;
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [kind(asked ? { asked_now: true, can_make_now: false } : { waiting: "playback", can_make_now: false })] },
    }),
    "DELETE /api/v1/libraries/background/previews/now": () => {
      asked = false;
      return { status: 204 };
    },
  });
  start("/settings/libraries");
  await userEvent.click(await screen.findByRole("button", { name: "Back to quiet hours" }));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Seek previews" })));
  expect(screen.queryByRole("button", { name: "Make them now" })).toBeNull();
});

test("with no libraries, Background work isn't offered from the top", async () => {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/order": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [kind({ state: "done", files: 0, done: 0, to_go: 0 })] } }),
  });
  start("/settings/libraries");
  expect(await screen.findByText(/No libraries yet|libraries/i, { selector: "h2, h3, p" })).toBeTruthy();
  await new Promise((r) => setTimeout(r, 300));
  expect(screen.queryByRole("button", { name: "See Background work" })).toBeNull();
});

test("turning off Make collections from TMDB asks first, says the box sets go, and turning it on says they're back", async () => {
  let tmdb = true;
  const sent = signedIn({
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: { ...detail(undefined), make_collections_from_tmdb: tmdb } }),
    "PATCH /api/v1/libraries/l1": (body) => {
      tmdb = (body as { make_collections_from_tmdb: boolean }).make_collections_from_tmdb;
      return { status: 200, body: { ...detail(undefined), make_collections_from_tmdb: tmdb } };
    },
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [kind()] } }),
  });
  start("/settings/libraries/l1");
  const section = await screen.findByRole("region", { name: "Collections" });
  await userEvent.click(within(section).getByRole("switch", { name: "Make collections from TMDB" }));
  const dialog = await screen.findByRole("dialog", { name: "Stop making box sets in Movies?" });
  expect(within(dialog).getByText("The box sets already made are removed. They come back if you turn it on again.")).toBeTruthy();
  expect(sent.some((s) => s.route === "PATCH /api/v1/libraries/l1")).toBe(false);
  await userEvent.click(within(dialog).getByRole("button", { name: "Stop making box sets" }));
  expect(await screen.findByText("Box sets removed.")).toBeTruthy();
  expect(sent.find((s) => s.route === "PATCH /api/v1/libraries/l1")?.body).toEqual({ make_collections_from_tmdb: false });
  const toggle = within(section).getByRole("switch", { name: "Make collections from TMDB" });
  await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("false"));
  await userEvent.click(toggle);
  expect(await screen.findByText("Box sets made.")).toBeTruthy();
  expect(sent.filter((s) => s.route === "PATCH /api/v1/libraries/l1").at(-1)?.body).toEqual({ make_collections_from_tmdb: true });
});
