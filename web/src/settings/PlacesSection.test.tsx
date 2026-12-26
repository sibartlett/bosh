import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { me, serve, start, type Handler } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

const dbipBy = { text: "IP Geolocation by DB-IP", link: "https://db-ip.com" };
const december = { maker: "dbip", month: "2026-12", places_by: dbipBy };
const off = { on: false, source: "dbip", file_from_config: false, state: "off" };
const ready = { ...off, on: true, state: "ready", list: december, updated: "2026-12-02T09:00:00Z" };

function signedIn(places: unknown, more: Record<string, Handler> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/network/settings": () => ({
      status: 200,
      body: { casting: false, reachable: true, docker_bridge: false },
    }),
    "GET /api/v1/network/devices": () => ({ status: 200, body: [] }),
    "GET /api/v1/network/proxies": () => ({
      status: 200,
      body: { set_by: null, changes: true, owner: "Sam", proxies: [], suggested: null, you: null },
    }),
    "GET /api/v1/network/airplay-pairings": () => ({ status: 200, body: [] }),
    "GET /api/v1/network/places": () => ({ status: 200, body: places }),
    ...more,
  });
}

async function section() {
  const heading = await screen.findByRole("heading", { name: "Places for addresses" });
  return within(heading.closest("section") as HTMLElement);
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("off by default: the switch says what turning it on fetches, and turning it on downloads", async () => {
  let places: unknown = off;
  const sent = signedIn(places, {
    "GET /api/v1/network/places": () => ({ status: 200, body: places }),
    "PATCH /api/v1/network/places": () => {
      places = {
        ...off,
        on: true,
        state: "downloading",
        download: { month: "2026-12", got: 3_100_000, of: 8_000_000 },
      };
      return { status: 200, body: places };
    },
  });
  start("/settings/network");
  const s = await section();
  expect(await s.findByText(/about 8 MB, and a new one each month/)).toBeTruthy();
  expect(s.getByRole("button", { name: "Use a file on this server instead" })).toBeTruthy();
  expect(s.queryByText("Working")).toBeNull();
  await userEvent.click(s.getByRole("switch", { name: "Show places" }));
  await waitFor(() =>
    expect(sent.filter((r) => r.route === "PATCH /api/v1/network/places").map((r) => r.body)).toEqual([{ on: true }]),
  );
  expect(await s.findByText("Downloading December’s list from db-ip.com…")).toBeTruthy();
  expect(s.getByText("3.1 of 8.0 MB")).toBeTruthy();
  expect(s.getByRole("progressbar", { name: "Downloading the country list" })).toBeTruthy();
  expect(s.getByText("Downloading")).toBeTruthy();
});

test("working: the list, when it was updated, when the next comes, and the credit with its license", async () => {
  signedIn(ready);
  start("/settings/network");
  const s = await section();
  expect(await s.findByText("Working")).toBeTruthy();
  expect(s.getByText("DB-IP’s free country list, December 2026")).toBeTruthy();
  expect(s.getByText("Dec 2, 2026")).toBeTruthy();
  expect(s.getByText("In early January, when DB-IP publishes it")).toBeTruthy();
  const credit = s.getByRole("link", { name: "IP Geolocation by DB-IP" });
  expect(credit.getAttribute("href")).toBe("https://db-ip.com");
  expect(s.getByText(/under the CC BY 4.0 license/)).toBeTruthy();
  expect(s.getByRole("radio", { name: "DB-IP’s, updated monthly" })).toHaveProperty("checked", true);
});

test("couldn't download: says why and when it tries again, and Try now asks at once", async () => {
  const next = new Date();
  next.setHours(23, 30, 0, 0);
  const sent = signedIn(
    {
      ...off,
      on: true,
      state: "failed",
      failure: "unreachable",
      failing_since: new Date().toISOString(),
      next_try: next.toISOString(),
    },
    {
      "POST /api/v1/network/places/update": () => ({ status: 200, body: { ...off, on: true, state: "downloading" } }),
    },
  );
  start("/settings/network");
  const s = await section();
  expect(await s.findByText("Not downloaded")).toBeTruthy();
  expect(s.getByText("Couldn’t download the list.")).toBeTruthy();
  expect(s.getByText(/db-ip.com didn’t answer\. Bosh tries again at 11:30 PM/)).toBeTruthy();
  await userEvent.click(s.getByRole("button", { name: "Try now" }));
  await waitFor(() => expect(sent.some((r) => r.route === "POST /api/v1/network/places/update")).toBe(true));
  expect(await s.findByText("Downloading the list from db-ip.com…")).toBeTruthy();
});

test("out of date: places still come from the old list, with Try now and its facts", async () => {
  signedIn({
    ...ready,
    state: "stale",
    list: { ...december, month: "2026-09" },
    updated: "2026-09-02T09:00:00Z",
    failure: "unreachable",
    failing_since: "2026-10-01T10:00:00Z",
  });
  start("/settings/network");
  const s = await section();
  expect(await s.findByText("Out of date")).toBeTruthy();
  expect(s.getByText("Couldn’t update since Oct 1.")).toBeTruthy();
  expect(s.getByText(/Places still come from September’s list/)).toBeTruthy();
  expect(s.getByRole("button", { name: "Try now" })).toBeTruthy();
  expect(s.getByText("DB-IP’s free country list, September 2026")).toBeTruthy();
  expect(s.getByRole("link", { name: "IP Geolocation by DB-IP" })).toBeTruthy();
});

test("a file: chosen with no path shows no error, then reads it, or says why it can't", async () => {
  let places: unknown = { ...off, on: true, source: "file", state: "waiting" };
  const sent = signedIn(places, {
    "GET /api/v1/network/places": () => ({ status: 200, body: places }),
    "PATCH /api/v1/network/places": (body) => {
      const file = (body as { file: string }).file;
      places = file.endsWith("bad.mmdb")
        ? { ...off, on: true, source: "file", file, state: "unreadable", file_problem: "notAList" }
        : {
            ...off,
            on: true,
            source: "file",
            file,
            state: "ready",
            list: {
              maker: "geolite2",
              month: "2026-11",
              places_by: { text: "GeoLite2 data created by MaxMind", link: "https://www.maxmind.com" },
            },
            updated: "2026-11-28T09:00:00Z",
          };
      return { status: 200, body: places };
    },
  });
  start("/settings/network");
  const s = await section();
  const path = await s.findByLabelText("The list’s file, on this server");
  expect(s.getByText("Bosh reads it again when it changes, and downloads nothing.")).toBeTruthy();
  expect(s.queryByRole("alert")).toBeNull();
  expect(s.queryByText("Can’t read the file")).toBeNull();

  await userEvent.click(s.getByRole("button", { name: "Use this file" }));
  expect(await s.findByText("Enter the file’s path on this server.")).toBeTruthy();

  await userEvent.type(path, "/data/bad.mmdb");
  await userEvent.click(s.getByRole("button", { name: "Use this file" }));
  expect(await s.findByText(/That file isn’t a country list Bosh can read/)).toBeTruthy();
  expect(s.getByText("Can’t read the file")).toBeTruthy();
  expect(path.getAttribute("aria-invalid")).toBe("true");

  await userEvent.clear(path);
  await userEvent.type(path, "/data/GeoLite2-Country.mmdb");
  await userEvent.click(s.getByRole("button", { name: "Use this file" }));
  expect(await s.findByText("MaxMind’s GeoLite2 Country, November 2026")).toBeTruthy();
  expect(s.getByText("Read")).toBeTruthy();
  expect(s.getByRole("link", { name: "GeoLite2 data created by MaxMind" })).toBeTruthy();
  expect(sent.filter((r) => r.route === "PATCH /api/v1/network/places").map((r) => r.body)).toEqual([
    { file: "/data/bad.mmdb" },
    { file: "/data/GeoLite2-Country.mmdb" },
  ]);
});

test("use a file instead turns places on with the file choice, fetching nothing", async () => {
  const sent = signedIn(off, {
    "PATCH /api/v1/network/places": () => ({
      status: 200,
      body: { ...off, on: true, source: "file", state: "waiting" },
    }),
  });
  start("/settings/network");
  const s = await section();
  await userEvent.click(await s.findByRole("button", { name: "Use a file on this server instead" }));
  await waitFor(() =>
    expect(sent.filter((r) => r.route === "PATCH /api/v1/network/places").map((r) => r.body)).toEqual([
      { on: true, source: "file" },
    ]),
  );
  expect(await s.findByLabelText("The list’s file, on this server")).toBeTruthy();
  expect(s.getByRole("radio", { name: "A file on this server" })).toHaveProperty("checked", true);
});

test("a file set in the config file is shown as set there, and can't be changed here", async () => {
  signedIn({
    ...ready,
    source: "file",
    file: "/var/lib/bosh/dbip.mmdb",
    file_from_config: true,
  });
  start("/settings/network");
  const s = await section();
  const path = await s.findByLabelText("The list’s file, on this server");
  expect(path.hasAttribute("readonly")).toBe(true);
  expect(s.getByText(/Set by places_file in the config file/)).toBeTruthy();
  expect(s.getByRole("switch", { name: "Show places" })).toHaveProperty("disabled", true);
  expect(s.queryByRole("button", { name: "Use this file" })).toBeNull();
});
