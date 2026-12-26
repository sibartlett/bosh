import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import type { components } from "../schema";
import { forgetShellShown } from "../shell/Shell";
import { broken, held } from "../forms/testing";
import { me, serve, settled, start, type Route } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

type Kind = components["schemas"]["BackgroundKind"];

const movies = { id: "l1", name: "Movies", kind: "movies" };
const detail = (background: Record<string, unknown> | undefined, library = movies) => ({
  ...library,
  language: "en",
  country: "US",
  language_follows: true,
  country_follows: true,
  locations: [
    {
      id: "f",
      connection: "c",
      root: "/media/Movies",
      reachable: true,
      files: 10,
      watched: true,
      walk_every_hours: 24,
      missing: 0,
      holding: false,
      last_scanned: null,
    },
  ],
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
  retrying: [],
  waiting: "quiet_hours",
  asked_now: false,
  can_make_now: true,
  ...more,
});

function signedIn(more: Record<string, Route> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/libraries/order": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: detail({ previews: true, subtitles: true, strm: false, previews_bytes: 7_200_000_000 }),
    }),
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

test("Libraries has one line on seek previews, with See Tasks, and no section at its foot", async () => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [kind()] } }),
  });
  start("/settings/libraries");
  expect(await screen.findByText(/^Seek previews: 5,174 of 6,378 made, about 2 nights to go\./)).toBeTruthy();
  expect(screen.getByRole("link", { name: "See Tasks" }).getAttribute("href")).toBe("/activity/tasks");
  expect(screen.queryByRole("heading", { name: "Background work" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Make them now" })).toBeNull();
});

test("the line says when seek previews are paused, and when all are made", async () => {
  let answer = kind({ state: "paused", paused: { by: "Sam", since: new Date().toISOString() } });
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
  });
  start("/settings/libraries");
  expect(await screen.findByText(/^Seek previews: 5,174 of 6,378 made, paused\./)).toBeTruthy();
  cleanup();
  answer = kind({ state: "done", done: 6378, to_go: 0, nights_left: null });
  start("/settings/libraries");
  expect(await screen.findByText(/^Seek previews: all 6,378 made\./)).toBeTruthy();
});

test("the line says one video as one, and those that couldn't be made as not made", async () => {
  const done = { state: "done", to_go: 0, nights_left: null } as const;
  let answer = kind({ ...done, files: 1, done: 1 });
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
  });
  const says = async (words: RegExp) => {
    start("/settings/libraries");
    expect((await screen.findByText(/^Seek previews: /)).textContent).toMatch(words);
    cleanup();
  };
  await says(/^Seek previews: the one video has them\./);
  answer = kind({ ...done, files: 1, done: 0, failed: 1 });
  await says(/^Seek previews: 0 of 1 made\. 1 video couldn't be made\./);
  answer = kind({ ...done, files: 5, done: 3, failed: 2 });
  await says(/^Seek previews: 3 of 5 made\. 2 videos couldn't be made\./);
  // A newer transcoder makes them all again.
  answer = kind({ state: "waiting", files: 5, done: 5, to_go: 5, nights_left: 2 });
  await says(/^Seek previews: 5 of 5 made, about 2 nights to go\./);
});

test("quiet hours are in Settings → Server: learned or these hours, each saving on its own", async () => {
  let set = hours;
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "en",
        country: "US",
        time_zone: "America/New_York",
        time_zone_set: true,
        host_time_zone: "America/New_York",
      },
    }),
    "GET /api/v1/server/history": () => ({ status: 200, body: { keep: "1y" } }),
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: set, kinds: [kind()] } }),
    "PUT /api/v1/libraries/background/hours": (body) => {
      const b = body as { learned: boolean; from?: number; to?: number };
      set = b.learned ? hours : { ...hours, learned: false, from: b.from!, to: b.to! };
      return { status: 204 };
    },
  });
  start("/settings/server");
  const section = (await screen.findByRole("heading", { name: "Quiet hours" })).closest("section") as HTMLElement;
  expect(within(section).getByRole("link", { name: "See how it's going" }).getAttribute("href")).toBe(
    "/activity/tasks",
  );
  await waitFor(() => expect(section.textContent).toMatch(/now 2:00\sAM to 6:00\sAM\./));
  expect(within(section).getByText("On the server's clock, America/New_York.")).toBeTruthy();
  await userEvent.click(within(section).getByRole("radio", { name: /These hours/ }));
  const fromBox = await within(section).findByRole("combobox", { name: "From" });
  await userEvent.selectOptions(fromBox, String(1));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/libraries/background/hours").map((s) => s.body)).toEqual([
      { learned: false, from: 2, to: 6 },
      { learned: false, from: 1, to: 6 },
    ]),
  );
});

test("quiet hours keep the focus as they save, and send a choice made meanwhile after it", async () => {
  let set = { ...hours, learned: false };
  const save = held();
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "en",
        country: "US",
        time_zone: "America/New_York",
        time_zone_set: true,
        host_time_zone: "America/New_York",
      },
    }),
    "GET /api/v1/server/history": () => ({ status: 200, body: { keep: "1y" } }),
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: set, kinds: [kind()] } }),
    "PUT /api/v1/libraries/background/hours": async (body, url) => {
      const answer = await save.route(body, url);
      if (answer.status === 204) set = { ...hours, ...(body as object) };
      return answer;
    },
  });
  const puts = () => sent.filter((s) => s.route === "PUT /api/v1/libraries/background/hours").map((s) => s.body);
  const reads = () => sent.filter((s) => s.route === "GET /api/v1/libraries/background").length;
  start("/settings/server");
  const from = await screen.findByRole<HTMLSelectElement>("combobox", { name: "From" });
  const to = screen.getByRole<HTMLSelectElement>("combobox", { name: "to" });
  const learn = screen.getByRole<HTMLInputElement>("radio", { name: /Learn/ });

  // Neither goes off, which would take the focus; the second builds on the first, and waits for it.
  await userEvent.selectOptions(from, "1");
  await waitFor(() => expect(puts()).toEqual([{ learned: false, from: 1, to: 6 }]));
  expect([from, to, learn].some((control) => control.disabled)).toBe(false);
  expect(document.activeElement).toBe(from);
  await userEvent.selectOptions(to, "7");
  expect([from.value, to.value]).toEqual(["1", "7"]);
  expect(puts()).toHaveLength(1);
  const before = reads();
  await save.answer({ status: 204 });
  await waitFor(() =>
    expect(puts()).toEqual([
      { learned: false, from: 1, to: 6 },
      { learned: false, from: 1, to: 7 },
    ]),
  );
  expect(reads()).toBe(before);
  expect(screen.queryByText("Saved")).toBeNull();
  await save.answer({ status: 204 });
  // Read back once, after the last.
  await waitFor(() => expect(reads()).toBe(before + 1));
  expect([from.value, to.value]).toEqual(["1", "7"]);
  expect(document.activeElement).toBe(to);
  expect(await screen.findByText("Saved")).toBeTruthy();

  // Refused, it's said, and what's saved is shown again.
  await userEvent.click(learn);
  expect(learn.checked).toBe(true);
  await save.answer(broken);
  expect(await screen.findByText(/Something went wrong/)).toBeTruthy();
  expect(learn.checked).toBe(false);
  expect(document.activeElement).toBe(learn);
  expect(screen.queryByText("Saved")).toBeNull();
  expect(screen.getByRole<HTMLSelectElement>("combobox", { name: "to" }).value).toBe("7");
});

test("a server without background work has no quiet hours to set", async () => {
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "en",
        country: "US",
        time_zone: "America/New_York",
        time_zone_set: true,
        host_time_zone: "America/New_York",
      },
    }),
    "GET /api/v1/server/history": () => ({ status: 200, body: { keep: "1y" } }),
    "GET /api/v1/libraries/background": () => ({
      status: 503,
      body: { code: "unavailable", message: "The server makes no background work." },
    }),
  });
  const { client } = start("/settings/server");
  expect(await screen.findByRole("heading", { name: "History" })).toBeTruthy();
  // The server has said it makes none.
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/libraries/background")).toBe(true));
  await settled(client);
  expect(screen.queryByRole("heading", { name: "Quiet hours" })).toBeNull();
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
  // .strm copies get none whatever the switch, so it isn't offered (scanning.md#strm-files).
  expect(within(section).queryByRole("switch", { name: /strm/i })).toBeNull();
  expect(within(section).queryByText(/\.strm/)).toBeNull();
  expect(within(section).getByText("On. The seek bar shows a picture of where it would go.")).toBeTruthy();
  expect(within(section).getByRole("link", { name: "See how it's going" }).getAttribute("href")).toBe(
    "/activity/tasks",
  );
  await userEvent.click(toggle);
  expect(
    await within(section).findByText("Off. The 7.2 GB already made is kept, so it's back at once if you turn it on."),
  ).toBeTruthy();
  expect(sent.find((s) => s.route === "PATCH /api/v1/libraries/l1")?.body).toEqual({ background: { previews: false } });
  await userEvent.click(within(section).getByRole("button", { name: /^Remove 7.2.GB of seek previews…$/ }));
  const dialog = await screen.findByRole("dialog", { name: "Remove the seek previews made for Movies?" });
  expect(
    within(dialog).getByText("Frees 7.2 GB in Bosh's data folder. Nothing in your media folders is touched."),
  ).toBeTruthy();
  // Cancel has focus, and nothing's removed until confirmed.
  expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(sent.some((s) => s.route.startsWith("DELETE"))).toBe(false);
  await userEvent.click(within(dialog).getByRole("button", { name: /^Remove 7.2.GB$/ }));
  expect(await within(section).findByText("Off. Nothing is kept for Movies.")).toBeTruthy();
  expect(within(section).queryByRole("button", { name: /Remove .* of seek previews/ })).toBeNull();
});

test("a library that can't have seek previews has no Background work on its Edit page", async () => {
  const music = { id: "l1", name: "Music", kind: "music" };
  signedIn({
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: detail({ previews: false, subtitles: true, strm: false, previews_bytes: 0 }, music),
    }),
  });
  start("/settings/libraries/l1");
  expect(await screen.findByRole("heading", { name: "Music" })).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Background work" })).toBeNull();
});
