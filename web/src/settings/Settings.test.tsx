import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { MemoryRouter, Route, Routes, useNavigate } from "react-router";
import { pages } from "../ahead";
import { held } from "../forms/testing";
import { forgetShellShown } from "../shell/Shell";
import { setTvMode, startTv, stopTv } from "../shell/tv";
import {
  alex,
  at,
  DROPPED,
  events,
  lineBefore,
  me,
  serve,
  settled,
  start,
  twoTabs,
  type Route as Answers,
} from "../testing";
import { useFlash } from "./common";
import { ownLanguageName } from "./places";
import { connectionsPolledQuery, connectionsQuery } from "./tasks";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.settings(), pages.activity()]);

const movies = { id: "l1", name: "Movies", kind: "movies" };
const shows = { id: "l2", name: "Shows", kind: "shows" };
const detail = (library: typeof movies, root: string) => ({
  ...library,
  language: "en",
  country: "US",
  language_follows: true,
  country_follows: true,
  locations: [
    {
      id: `${library.id}-f`,
      connection: "c",
      root,
      reachable: true,
      files: 1342,
      watched: true,
      walk_every_hours: 24,
      missing: 0,
      holding: false,
      last_scanned: "2026-11-24T09:31:00Z",
    },
  ],
});
const member = { account: { id: "b", name: "Alex" }, profile: { id: "q", name: "Alex", role: "member" } };

/** Signed in as `who`, with the shell's own routes, and `more`. */
function signedIn(more: Record<string, Answers> = {}, who: unknown = me) {
  const routes: Record<string, Answers> = {
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    ...more,
  };
  // The shared order Settings reads: the same as the list, unless a test says otherwise.
  routes["GET /api/v1/libraries/order"] ??= routes["GET /api/v1/libraries"]!;
  return serve(routes);
}

const sentTo = (sent: { route: string; body: unknown }[], route: string) => sent.filter((s) => s.route === route);

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("a member is told Settings are for administrators", async () => {
  const sent = signedIn({}, member);
  start("/settings/server");
  expect(await screen.findByText(/Settings are for the server's administrators/)).toBeTruthy();
  expect(sent.some((s) => s.route.includes("/settings"))).toBe(false);
});

test("a member is told who runs the server by name, where the server says", async () => {
  signedIn({}, { ...member, server: { owner: "Simon" } });
  start("/settings/server");
  expect(
    await screen.findByText(
      "Settings are for the server's administrators. Ask Simon, who runs this server, if something needs changing.",
    ),
  ).toBeTruthy();
});

test("Activity's old addresses under Settings go to Activity", async () => {
  signedIn();
  start("/settings/activity/tasks");
  await waitFor(() => expect(at.current).toBe("/activity/tasks"));
  cleanup();
  signedIn();
  start("/settings/activity");
  await waitFor(() => expect(at.current).toBe("/activity"));
});

test("every built area's entry shows, in four groups", async () => {
  signedIn();
  start("/settings");
  // A wide screen opens the first area.
  await waitFor(() => expect(at.current).toBe("/settings/libraries"));
  const nav = await screen.findByRole("navigation", { name: "Settings" });
  for (const group of ["Media", "People", "This server", "Upkeep"]) expect(within(nav).getByText(group)).toBeTruthy();
  expect(within(nav).getAllByRole("link")).toHaveLength(11);
  // Activity is the sidebar's, not an area.
  for (const later of ["Activity", "Sharing", "Servers", "Automation", "Notifications"])
    expect(within(nav).queryByRole("link", { name: later })).toBeNull();
  expect(within(nav).getByRole("link", { name: "Libraries" }).getAttribute("aria-current")).toBe("page");
  await userEvent.click(within(nav).getByRole("link", { name: "Logs" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Logs" })).toBeTruthy();
  expect(at.current).toBe("/settings/logs");
  const guide = screen.getByRole("link", { name: "Guide (opens in a new tab)" });
  expect(guide.getAttribute("href")).toBe("https://bosh.media/docs/troubleshooting/logs/");
  expect(guide.getAttribute("target")).toBe("_blank");
  expect(guide.getAttribute("rel")).toBe("noopener noreferrer");
});

test("sign-in artwork is an explicit server choice", async () => {
  const settings = {
    name: null,
    language: "en",
    country: "US",
    time_zone: "UTC",
    host_time_zone: "UTC",
    time_zone_set: false,
    sign_in_art: false,
  };
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({ status: 200, body: settings }),
    "PATCH /api/v1/server/settings": () => ({
      status: 200,
      body: { settings: { ...settings, sign_in_art: true }, refetch: [] },
    }),
  });
  start("/settings/server");
  const control = await screen.findByRole("switch", { name: "Show artwork behind sign-in" });
  expect(control.getAttribute("aria-checked")).toBe("false");
  await userEvent.click(control);
  await waitFor(() => expect(control.getAttribute("aria-checked")).toBe("true"));
  expect(sentTo(sent, "PATCH /api/v1/server/settings")[0]?.body).toEqual({ sign_in_art: true });
});

test("the server's name saves when it changes; one never set isn't wrong for passing through", async () => {
  let name: string | null = null;
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name,
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "PATCH /api/v1/server/settings": (body) => {
      name = (body as { name: string }).name;
      return {
        status: 200,
        body: {
          settings: {
            name,
            language: "en",
            country: "US",
            time_zone: "Europe/London",
            time_zone_set: false,
            host_time_zone: "Europe/London",
          },
          refetch: [],
        },
      };
    },
  });
  start("/settings/server");
  const field = await screen.findByLabelText("Server name");
  // Not named yet: passing through says nothing.
  await userEvent.click(field);
  await userEvent.tab();
  expect(field.getAttribute("aria-invalid")).toBeNull();
  expect(screen.queryByText(/Enter a name/)).toBeNull();

  await userEvent.type(field, "Sam's");
  await userEvent.tab();
  await waitFor(() => expect(sentTo(sent, "PATCH /api/v1/server/settings")).toHaveLength(1));
  expect(sentTo(sent, "PATCH /api/v1/server/settings")[0]?.body).toEqual({ name: "Sam's" });
  expect(await screen.findByText("Saved")).toBeTruthy();

  // Emptied once it has one: said, and not sent.
  await userEvent.clear(field);
  await userEvent.tab();
  expect(await screen.findByText("Enter a name. People see it when they sign in.")).toBeTruthy();
  expect(field.getAttribute("aria-invalid")).toBe("true");
  expect(sentTo(sent, "PATCH /api/v1/server/settings")).toHaveLength(1);
});

test("changing the language says what's looked up again, and only that", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies, shows] } }),
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "PATCH /api/v1/server/settings": () => ({
      status: 200,
      body: {
        settings: {
          name: "Home",
          language: "fr",
          country: "US",
          time_zone: "Europe/London",
          time_zone_set: false,
          host_time_zone: "Europe/London",
        },
        refetch: [{ what: "titles", libraries: ["l1", "l2"] }],
      },
    }),
  });
  start("/settings/server");
  const language = await screen.findByLabelText("Language for titles and summaries");
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/libraries")).toBe(true));
  await userEvent.selectOptions(language, "fr");
  expect(
    await screen.findByText(/^Movies and Shows now follow French: works waiting for a match are looked up again/),
  ).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/server/settings")[0]?.body).toEqual({ language: "fr" });
});

test("changing the country asks who's signed in again, which carries where ratings start", async () => {
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "PATCH /api/v1/server/settings": () => ({
      status: 200,
      body: {
        settings: {
          name: "Home",
          language: "en",
          country: "GB",
          time_zone: "Europe/London",
          time_zone_set: false,
          host_time_zone: "Europe/London",
        },
        refetch: [],
      },
    }),
  });
  start("/settings/server");
  const country = await screen.findByLabelText("Country");
  const asked = sentTo(sent, "GET /api/v1/me").length;
  await userEvent.selectOptions(country, "GB");
  await waitFor(() => expect(sentTo(sent, "GET /api/v1/me").length).toBeGreaterThan(asked));
});

test("an unknown time zone is cleared from its notice, back to the server's own", async () => {
  const settings = { name: "Home", language: "en", country: "US", time_zone: "Europe/London" };
  const zone = { time_zone_set: false, host_time_zone: "Europe/London" };
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: { ...settings, ...zone, unknown_time_zone: "Mars/Olympus" },
    }),
    "PATCH /api/v1/server/settings": () => ({ status: 200, body: { settings: { ...settings, ...zone }, refetch: [] } }),
  });
  start("/settings/server");
  await userEvent.click(await screen.findByRole("button", { name: "Use the server's own" }));
  await waitFor(() => expect(screen.queryByText(/Mars\/Olympus/)).toBeNull());
  expect(sentTo(sent, "PATCH /api/v1/server/settings").map((s) => s.body)).toEqual([{ time_zone: null }]);
  expect(document.activeElement).toBe(screen.getByLabelText("Server time zone"));
});

test("the time zone saves when it's chosen, and can follow the computer's again", async () => {
  let zone = {
    unknown_time_zone: "Mars/Olympus",
    time_zone: "Europe/London",
    time_zone_set: false,
    host_time_zone: "Europe/London",
  };
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: { name: "Home", language: "en", country: "US", ...zone },
    }),
    "PATCH /api/v1/server/settings": (body) => {
      const sentZone = (body as { time_zone: string | null }).time_zone;
      zone = {
        ...zone,
        unknown_time_zone: "",
        time_zone: sentZone ?? zone.host_time_zone,
        time_zone_set: sentZone !== null,
      };
      return { status: 200, body: { settings: { name: "Home", language: "en", country: "US", ...zone }, refetch: [] } };
    },
  });
  start("/settings/server");
  const field = (await screen.findByLabelText("Server time zone")) as HTMLSelectElement;
  expect(screen.getByText(/Mars\/Olympus.*Europe\/London/)).toBeTruthy();
  // Following the computer's, named.
  expect(field.value).toBe("");
  expect(within(field).getByRole("option", { name: /^The computer Bosh runs on: Europe\/London/ })).toBeTruthy();
  await userEvent.selectOptions(field, "Asia/Tokyo");
  await waitFor(() => expect(sentTo(sent, "PATCH /api/v1/server/settings")).toHaveLength(1));
  expect(sentTo(sent, "PATCH /api/v1/server/settings")[0]?.body).toEqual({ time_zone: "Asia/Tokyo" });
  await waitFor(() => expect(field.value).toBe("Asia/Tokyo"));
  expect(screen.queryByText(/Mars\/Olympus/)).toBeNull();
  await userEvent.selectOptions(field, "");
  await waitFor(() => expect(sentTo(sent, "PATCH /api/v1/server/settings")).toHaveLength(2));
  expect(sentTo(sent, "PATCH /api/v1/server/settings")[1]?.body).toEqual({ time_zone: null });
});

test("a language the browser can't name as a locale doesn't break the page", () => {
  expect(ownLanguageName("en-a")).toBeTruthy();
  expect(ownLanguageName("fr")).toBe("Français");
});

const tmdb = (secrets: boolean, state = "online") => ({
  id: "t",
  integration: "tmdb",
  name: "TMDB",
  roles: ["metadata_provider"],
  config: {},
  secrets_set: secrets ? ["api_key"] : [],
  secret_endings: secrets ? { api_key: "cdef" } : {},
  health: { state },
});

test("TMDB says whose key it uses, never more than its last four characters", async () => {
  let builtIn: string[] = ["api_key"];
  let connections: unknown[] = [tmdb(false)];
  signedIn({
    "GET /api/v1/integrations": () => ({
      status: 200,
      body: { items: [{ id: "tmdb", roles: [], built_in: builtIn }] },
    }),
    "GET /api/v1/connections": () => ({ status: 200, body: { items: connections } }),
  });
  start("/settings/connections");
  expect(await screen.findByText("Bosh's own, built into this copy")).toBeTruthy();
  expect(screen.getByText("Working")).toBeTruthy();
  cleanup();
  forgetShellShown();

  connections = [tmdb(true)];
  start("/settings/connections");
  expect(await screen.findByText("cdef")).toBeTruthy();
  expect(screen.getByText(/Yours, ending in/)).toBeTruthy();
  cleanup();
  forgetShellShown();

  builtIn = [];
  connections = [];
  start("/settings/connections");
  expect(await screen.findByText("TMDB needs a key.")).toBeTruthy();
  expect(screen.getByText("No key")).toBeTruthy();
  expect(screen.getByText(/not endorsed or certified by TMDB/)).toBeTruthy();
});

test("a TMDB key the environment sets says so, and isn't replaced or removed", async () => {
  signedIn({
    "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "tmdb", roles: [], built_in: [] }] } }),
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [{ ...tmdb(true), set_by: "environment" }] } }),
  });
  start("/settings/connections");
  const line = await screen.findByText(/^Set by/);
  expect(line.textContent).toBe("Set by BOSH_TMDB_API_KEY in the server’s environment.");
  expect(screen.getByText("cdef")).toBeTruthy();
  expect(screen.getByText("Working")).toBeTruthy();
  expect(screen.queryByLabelText("Replace your key")).toBeNull();
  expect(screen.queryByText("Remove your key…")).toBeNull();
});

test("one DNS warning for the server clears after a successful lookup", async () => {
  signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { dns_down: true, items: [] } }),
  });
  const { client } = start("/settings/connections");
  expect(await screen.findByText(/This server can't look up addresses/)).toBeTruthy();
  client.setQueryData(["settings", "connections"], { items: [] });
  await waitFor(() => expect(screen.queryByText(/This server can't look up addresses/)).toBeNull());
});

test("the DNS warning's own check never asks for the password", async () => {
  let refused = false;
  const sent = signedIn({
    "GET /api/v1/connections": () =>
      refused
        ? { status: 403, body: { code: "confirmation_required", message: "Confirm it's you." } }
        : { status: 200, body: { dns_down: true, items: [] } },
  });
  const { client } = start("/settings/connections");
  expect(await screen.findByText(/This server can't look up addresses/)).toBeTruthy();
  expect(sent.filter((s) => s.route === "GET /api/v1/connections")).toHaveLength(1);
  refused = true;
  await client.refetchQueries({ queryKey: connectionsPolledQuery.queryKey });
  expect(client.getQueryState(connectionsPolledQuery.queryKey)?.status).toBe("error");
  expect(screen.queryByRole("dialog")).toBeNull();
  // The page's own read does.
  void client.refetchQueries({ queryKey: connectionsQuery.queryKey, exact: true });
  expect(await screen.findByRole("dialog")).toBeTruthy();
});

test("a key TMDB refuses says why, and removing yours asks first", async () => {
  const sent = signedIn({
    "GET /api/v1/integrations": () => ({
      status: 200,
      body: { items: [{ id: "tmdb", roles: [], built_in: ["api_key"] }] },
    }),
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [tmdb(true)] } }),
    "PATCH /api/v1/connections/t": (body) =>
      (body as { settings: { api_key: string | null } }).settings.api_key === null
        ? { status: 200, body: { connection: tmdb(false), facts: [] } }
        : {
            status: 422,
            body: { code: "invalid", message: "The connection didn't open.", details: { reason: "tmdb.key_refused" } },
          },
  });
  start("/settings/connections");
  await userEvent.type(await screen.findByLabelText("Replace your key"), "ffff");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText(/TMDB refused that key/)).toBeTruthy();

  await userEvent.click(screen.getByRole("button", { name: "Remove your key…" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove your TMDB key?" });
  expect(document.activeElement?.textContent).toBe("Cancel");
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(sentTo(sent, "PATCH /api/v1/connections/t")).toHaveLength(1);
  await userEvent.click(screen.getByRole("button", { name: "Remove your key…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Remove the key" }));
  await waitFor(() => expect(sentTo(sent, "PATCH /api/v1/connections/t")).toHaveLength(2));
  expect(sentTo(sent, "PATCH /api/v1/connections/t")[1]?.body).toEqual({ settings: { api_key: null } });
});

/** When a disk counts as low, as a server never changed has it. */
const lowDisk = { low_disk_gb: 5, low_disk_at_most_gb: 1000, low_disk_percent: 5, low_disk_at_most_percent: 50 };

test("playback's limits stay within what they can be, and video conversion turns off", async () => {
  let view = {
    transcoder: {
      version: "1.0",
      ffmpeg: "7.1",
      hardware: ["h264_qsv"],
      cores: 4,
      burns_pictures: true,
      rockchip_chip_unknown: false,
    },
    video_conversions: { value: 4, set: null as number | null, default: 4, at_most: 32 },
    streams: { value: 8, set: null as number | null, default: 8, at_most: 64 },
    convert_video: true,
    picture_subtitles: "burn",
    ...lowDisk,
  };
  const sent = signedIn({
    "GET /api/v1/playback/settings": () => ({ status: 200, body: view }),
    "PATCH /api/v1/playback/settings": (body) => {
      const change = body as { video_conversions?: number | null; convert_video?: boolean };
      const set = change.video_conversions === undefined ? view.video_conversions.set : change.video_conversions;
      view = {
        ...view,
        video_conversions: { ...view.video_conversions, set, value: set ?? 4 },
        convert_video: change.convert_video ?? view.convert_video,
      };
      return { status: 200, body: view };
    },
  });
  start("/settings/playback");
  expect(await screen.findByText("h264_qsv")).toBeTruthy();
  // FFmpeg's version alone: the transcoder's is always Bosh's own.
  expect(screen.getByText("Version").nextElementSibling?.textContent).toBe("FFmpeg 7.1");
  const conversions = screen.getByLabelText("Video conversions");
  await userEvent.clear(conversions);
  await userEvent.type(conversions, "40");
  await userEvent.tab();
  await waitFor(() => expect(sentTo(sent, "PATCH /api/v1/playback/settings")).toHaveLength(1));
  expect(sentTo(sent, "PATCH /api/v1/playback/settings")[0]?.body).toEqual({ video_conversions: 32 });
  await userEvent.click(await screen.findByRole("button", { name: "Use the defaults" }));
  await waitFor(() => expect(sentTo(sent, "PATCH /api/v1/playback/settings")).toHaveLength(2));
  expect(sentTo(sent, "PATCH /api/v1/playback/settings")[1]?.body).toEqual({ video_conversions: null, streams: null });

  await userEvent.click(screen.getByRole("switch", { name: "Convert video for devices that can't play it" }));
  await waitFor(() => expect(screen.getByText(/Off: devices play only copies/)).toBeTruthy());
  expect(sentTo(sent, "PATCH /api/v1/playback/settings").at(-1)?.body).toEqual({ convert_video: false });
});

test("playback says when Rockchip's engines can't tell their chip, and how to show it to them", async () => {
  let hidden: string | undefined;
  const view = (unknown: boolean) => ({
    transcoder: {
      version: "1.0",
      ffmpeg: "7.1",
      hardware: ["h264_rkmpp", "hevc_rkmpp"],
      cores: 8,
      burns_pictures: true,
      rockchip_chip_unknown: unknown,
      ...(hidden ? { rockchip_chip_hidden: hidden } : {}),
    },
    video_conversions: { value: 4, set: null, default: 4, at_most: 32 },
    streams: { value: 8, set: null, default: 8, at_most: 64 },
    convert_video: true,
    picture_subtitles: "burn",
    ...lowDisk,
  });
  let unknown = true;
  signedIn({ "GET /api/v1/playback/settings": () => ({ status: 200, body: view(unknown) }) });
  start("/settings/playback");
  const notice = (await screen.findByText("Rockchip's video engines can't tell which chip they're on.")).closest(
    "[role=status]",
  ) as HTMLElement;
  expect(within(notice).getByText(/convert H\.264 here, but not HEVC, VP9 or AV1/)).toBeTruthy();
  expect(within(notice).getByText("systempaths=unconfined").tagName).toBe("CODE");
  expect(within(notice).getByText("apparmor=unconfined").tagName).toBe("CODE");
  expect(within(notice).getByText(/compose\.rockchip\.apparmor\.yaml/)).toBeTruthy();

  // Refused by AppArmor, the file shown already: its option alone.
  const shown = async () =>
    (await screen.findByText("Rockchip's video engines can't tell which chip they're on.")).closest(
      "[role=status]",
    ) as HTMLElement;
  cleanup();
  hidden = "apparmor";
  start("/settings/playback");
  const apparmor = await shown();
  expect(within(apparmor).getByText(/which AppArmor keeps from them/)).toBeTruthy();
  expect(within(apparmor).getByText("apparmor=unconfined").tagName).toBe("CODE");
  expect(within(apparmor).queryByText("systempaths=unconfined")).toBeNull();

  // Refused by SELinux: its option, not AppArmor's.
  cleanup();
  hidden = "selinux";
  start("/settings/playback");
  const selinux = await shown();
  expect(within(selinux).getByText(/which SELinux keeps from them/)).toBeTruthy();
  expect(within(selinux).getByText("label=disable").tagName).toBe("CODE");
  expect(within(selinux).queryByText("apparmor=unconfined")).toBeNull();

  // Shown the device tree: no notice.
  cleanup();
  unknown = false;
  start("/settings/playback");
  expect(await screen.findByText("h264_rkmpp, hevc_rkmpp")).toBeTruthy();
  expect(screen.queryByText("Rockchip's video engines can't tell which chip they're on.")).toBeNull();
});

test("libraries move in order, and removing one asks first and says so once", async () => {
  let order = [movies, shows];
  const sent = signedIn({
    // The administrator keeps their own order, which Settings neither shows nor moves from (#172).
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [...order].reverse() } }),
    "GET /api/v1/libraries/order": () => ({ status: 200, body: { items: order } }),
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }),
    "GET /api/v1/libraries/l2": () => ({ status: 200, body: detail(shows, "/media/Shows") }),
    "PUT /api/v1/libraries/order": (body) => {
      const ids = (body as { libraries: string[] }).libraries;
      order = ids.map((id) => (id === "l1" ? movies : shows));
      return { status: 200, body: { items: [...order].reverse() } };
    },
    "DELETE /api/v1/libraries/l1": () => {
      order = [shows];
      return { status: 204 };
    },
  });
  start("/settings/libraries");
  expect(await screen.findByText("/media/Movies")).toBeTruthy();
  expect((screen.getByRole("button", { name: "Move Movies up" }) as HTMLButtonElement).disabled).toBe(true);
  const down = screen.getByRole<HTMLButtonElement>("button", { name: "Move Movies down" });
  await userEvent.click(down);
  await waitFor(() =>
    expect(sentTo(sent, "PUT /api/v1/libraries/order")[0]?.body).toEqual({ libraries: ["l2", "l1"] }),
  );
  const list = screen.getByRole("list", { name: "Shows' folders" }).closest("ol") as HTMLElement;
  await waitFor(() =>
    expect(
      within(list)
        .getAllByRole("heading", { level: 2 })
        .map((t) => t.textContent),
    ).toEqual(["Shows", "Movies"]),
  );
  // Focus stays on the button pressed, in its new row, though Movies is last now.
  expect(down.isConnected).toBe(true);
  expect(down.getAttribute("aria-disabled")).toBe("true");
  expect(down.disabled).toBe(false);
  expect(document.activeElement).toBe(down);

  await userEvent.click(screen.getByRole("link", { name: "Edit Movies" }));
  await userEvent.click(await screen.findByRole("button", { name: "Remove Movies…" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove Movies?" });
  expect(within(dialog).getByText(/Nothing on disk is touched/)).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(sent.some((s) => s.route === "DELETE /api/v1/libraries/l1")).toBe(false);
  await userEvent.click(screen.getByRole("button", { name: "Remove Movies…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Remove the library" }));
  await waitFor(() => expect(at.current).toBe("/settings/libraries"));
  expect(sent.some((s) => s.route === "DELETE /api/v1/libraries/l1")).toBe(true);
  expect(await screen.findByText(/Removed Movies. Its files on disk are untouched./)).toBeTruthy();
});

test.each([
  ["removed", 204],
  ["not removed after all", 500],
])("a library being removed isn't read again before the answer, and is after: %s", async (_, status) => {
  const stream = events();
  let gone = false;
  let answer = () => {};
  const waits = new Promise<void>((resolve) => (answer = resolve));
  const sent = signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: gone ? [shows] : [movies, shows] } }),
    "GET /api/v1/libraries/l1": () =>
      gone
        ? { status: 404, body: { code: "not_found", message: "There's no such library." } }
        : { status: 200, body: detail(movies, "/media/Movies") },
    "GET /api/v1/libraries/l2": () => ({ status: 200, body: detail(shows, "/media/Shows") }),
    "DELETE /api/v1/libraries/l1": async () => {
      gone = true;
      await waits;
      if (status !== 204) gone = false;
      return status === 204 ? { status } : { status, body: { code: "internal", message: "It wasn't removed." } };
    },
  });
  const { client } = start("/settings/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "Remove Movies…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Remove the library" }));
  await waitFor(() => expect(gone).toBe(true));
  sent.length = 0;
  // Its scan ends with it.
  stream.send("library_changed", { library: "l1", files: true });
  stream.send("scan_finished", { library: "l1", location: "f1", scan: 1 });
  stream.send("reset");
  expect(client.isFetching()).toBe(0);
  // Another library's are read at once.
  stream.send("scan_queued", { library: "l2", location: "f2", queued: false });
  await waitFor(() => expect(sentTo(sent, "GET /api/v1/libraries/l2")).toHaveLength(1));
  expect(sentTo(sent, "GET /api/v1/libraries/l1")).toEqual([]);
  expect(screen.getByRole("dialog", { name: "Remove Movies?" })).toBeTruthy();
  answer();
  if (status !== 204) {
    expect(await screen.findByText("It wasn't removed.")).toBeTruthy();
    await settled(client);
    expect(sentTo(sent, "GET /api/v1/libraries/l1")).not.toEqual([]);
    return;
  }
  await waitFor(() => expect(at.current).toBe("/settings/libraries"));
  await settled(client);
  expect(screen.getByText(/Removed Movies. Its files on disk are untouched./)).toBeTruthy();
});

test("what a page said when it sent you on is said once, not again on Back and Forward", async () => {
  function Page() {
    const flash = useFlash();
    const navigate = useNavigate();
    return (
      <>
        <p>{flash ?? "Nothing said"}</p>
        <button type="button" onClick={() => navigate(-1)}>
          Back
        </button>
        <button type="button" onClick={() => navigate(1)}>
          Forward
        </button>
      </>
    );
  }
  render(
    <MemoryRouter
      initialEntries={["/before", { pathname: "/after", state: { flash: "Removed Movies." } }]}
      initialIndex={1}
    >
      <Page />
    </MemoryRouter>,
  );
  expect(screen.getByText("Removed Movies.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Back" }));
  await userEvent.click(screen.getByRole("button", { name: "Forward" }));
  // The same page, kept: what it said stays until it goes.
  expect(screen.getByText("Removed Movies.")).toBeTruthy();
  cleanup();

  // Opened again at that history entry, it says nothing.
  function Elsewhere() {
    const navigate = useNavigate();
    return (
      <button type="button" onClick={() => navigate(-1)}>
        Back again
      </button>
    );
  }
  function Away() {
    const navigate = useNavigate();
    return (
      <>
        <Page />
        <button type="button" onClick={() => navigate("/elsewhere")}>
          Away
        </button>
      </>
    );
  }
  render(
    <MemoryRouter
      initialEntries={["/before", { pathname: "/after", state: { flash: "Removed Movies." } }]}
      initialIndex={1}
    >
      <Routes>
        <Route path="/after" element={<Away />} />
        <Route path="*" element={<Elsewhere />} />
      </Routes>
    </MemoryRouter>,
  );
  expect(screen.getByText("Removed Movies.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Away" }));
  await userEvent.click(await screen.findByRole("button", { name: "Back again" }));
  expect(await screen.findByText("Nothing said")).toBeTruthy();
});

test("a new library follows the server's language and country unless another is chosen", async () => {
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "fr",
        country: "GB",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "GET /api/v1/folders": () => ({ status: 200, body: { path: "/media", parent: null, items: [], more: false } }),
    "POST /api/v1/libraries": (body) => ({ status: 201, body: { ...movies, name: (body as { name: string }).name } }),
  });
  start("/settings/libraries/new");
  const language = (await screen.findByLabelText("Language for titles and summaries")) as HTMLSelectElement;
  expect(language.selectedOptions[0]?.textContent).toBe("The server's (Français)");
  const country = screen.getByLabelText("Country") as HTMLSelectElement;
  expect(country.selectedOptions[0]?.textContent).toBe("The server's (United Kingdom)");
  // The server's is set apart from the rest by a line.
  expect(lineBefore(language)).toBe(1);
  expect(lineBefore(country)).toBe(1);
  await userEvent.selectOptions(screen.getByLabelText("Country"), "IE");
  await userEvent.type(screen.getByLabelText("Name"), "Films");
  await userEvent.click(screen.getByRole("button", { name: "Add a folder" }));
  await userEvent.click(await screen.findByRole("button", { name: "Use this folder" }));
  await userEvent.click(screen.getByRole("button", { name: "Add library" }));
  await waitFor(() => expect(sentTo(sent, "POST /api/v1/libraries")).toHaveLength(1));
  // The language left on the server's isn't sent, so it follows; the
  // country chosen is set.
  expect(sentTo(sent, "POST /api/v1/libraries")[0]?.body).toEqual({
    name: "Films",
    kind: "movies",
    country: "IE",
    locations: [{ root: "/media" }],
  });
  expect(await screen.findByText(/Added Films/)).toBeTruthy();
});

test("a library's language is set, and follows the server's again when that's chosen", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }),
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "PATCH /api/v1/libraries/l1": (body) => {
      const { language } = body as { language: string | null };
      return {
        status: 200,
        body: { ...detail(movies, "/media/Movies"), language: language ?? "en", language_follows: language === null },
      };
    },
  });
  start("/settings/libraries/l1");
  const language = (await screen.findByLabelText("Language for titles and summaries")) as HTMLSelectElement;
  expect(language.selectedOptions[0]?.textContent).toBe("The server's (English)");
  expect(lineBefore(language)).toBe(1);
  expect(lineBefore(screen.getByLabelText("Country") as HTMLSelectElement)).toBe(1);
  await userEvent.selectOptions(language, "en");
  await waitFor(() => expect(sentTo(sent, "PATCH /api/v1/libraries/l1")[0]?.body).toEqual({ language: "en" }));
  await waitFor(() => expect(language.selectedOptions[0]?.textContent).toBe("English"));
  await userEvent.selectOptions(language, "The server's (English)");
  await waitFor(() => expect(sentTo(sent, "PATCH /api/v1/libraries/l1")[1]?.body).toEqual({ language: null }));
});

test("without the server's language and country, a new library shows none to choose and isn't sent", async () => {
  const sent = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 500,
      body: { code: "internal", message: "The settings can't be read." },
    }),
    "GET /api/v1/folders": () => ({ status: 200, body: { path: "/media", parent: null, items: [], more: false } }),
  });
  start("/settings/libraries/new");
  expect(await screen.findByText("The settings can't be read.")).toBeTruthy();
  expect(screen.queryByLabelText("Language for titles and summaries")).toBeNull();
  await userEvent.type(screen.getByLabelText("Name"), "Films");
  await userEvent.click(screen.getByRole("button", { name: "Add a folder" }));
  await userEvent.click(await screen.findByRole("button", { name: "Use this folder" }));
  await userEvent.click(screen.getByRole("button", { name: "Add library" }));
  expect(sentTo(sent, "POST /api/v1/libraries")).toHaveLength(0);
});

test("a library's folder is added from the server's folders", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }),
    "GET /api/v1/folders": (_, url) =>
      url.searchParams.get("path") === "/media"
        ? {
            status: 200,
            body: { path: "/media", parent: null, items: [{ name: "More", path: "/media/More" }], more: false },
          }
        : { status: 200, body: { path: null, parent: null, items: [{ name: "media", path: "/media" }], more: false } },
    "POST /api/v1/libraries/l1/locations": (body) => ({
      status: 201,
      body: { id: "f2", connection: "c", root: (body as { root: string }).root, reachable: true },
    }),
  });
  start("/settings/libraries/l1");
  expect(await screen.findByRole("heading", { level: 1, name: "Movies" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Add a folder" }));
  await userEvent.click(await screen.findByRole("button", { name: "media" }));
  await userEvent.click(await screen.findByRole("button", { name: "Use this folder" }));
  await waitFor(() => expect(sentTo(sent, "POST /api/v1/libraries/l1/locations")[0]?.body).toEqual({ root: "/media" }));
});

test("a folder that can't be read is left the way it came", async () => {
  signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "GET /api/v1/folders": (_, url) =>
      url.searchParams.get("path") === "/locked"
        ? { status: 404, body: { code: "not_found", message: "That folder isn't there, or can't be read." } }
        : {
            status: 200,
            body: { path: null, parent: null, items: [{ name: "locked", path: "/locked" }], more: false },
          },
  });
  start("/settings/libraries/new");
  await userEvent.click(await screen.findByRole("button", { name: "Add a folder" }));
  await userEvent.click(await screen.findByRole("button", { name: "locked" }));
  expect(await screen.findByText("That folder isn't there, or can't be read.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Go back" }));
  expect(await screen.findByRole("button", { name: "locked" })).toBeTruthy();
});

test("once a removal is sent, Cancel waits for it", async () => {
  let answer: (value: Response) => void = () => {};
  signedIn({ "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }) });
  const served = globalThis.fetch;
  vi.stubGlobal("fetch", (request: Request) =>
    request.method === "DELETE" ? new Promise<Response>((resolve) => (answer = resolve)) : served(request),
  );
  start("/settings/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "Remove Movies…" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove Movies?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Remove the library" }));
  expect((within(dialog).getByRole("button", { name: "Cancel" }) as HTMLButtonElement).disabled).toBe(true);
  answer(new Response(null, { status: 204 }));
  await waitFor(() => expect(at.current).toBe("/settings/libraries"));
});

test("a playback part that fails says so under itself, isn't 'Saved', and shows what's saved", async () => {
  let fail = false;
  const view = {
    transcoder: null,
    video_conversions: { value: null, set: null, default: null, at_most: 32 },
    streams: { value: null, set: null, default: null, at_most: 64 },
    convert_video: true,
    picture_subtitles: "burn",
    ...lowDisk,
  };
  signedIn({
    "GET /api/v1/playback/settings": () => ({ status: 200, body: view }),
    "PATCH /api/v1/playback/settings": () =>
      fail
        ? { status: 500, body: { code: "internal", message: "It couldn't be saved." } }
        : { status: 200, body: view },
  });
  start("/settings/playback");
  const limits = (await screen.findByRole("heading", { name: "Limits" })).closest("section") as HTMLElement;
  await userEvent.click(within(limits).getByRole("button", { name: "More: Video conversions" }));
  expect(await within(limits).findByText("Saved")).toBeTruthy();
  fail = true;
  await userEvent.click(within(limits).getByRole("button", { name: "More: Video conversions" }));
  expect(await within(limits).findByText("It couldn't be saved.")).toBeTruthy();
  expect(within(limits).queryByText("Saved")).toBeNull();
  expect((within(limits).getByLabelText("Video conversions") as HTMLInputElement).value).toBe("1");
  expect(document.activeElement?.getAttribute("aria-label")).toBe("More: Video conversions");
  // Another part saving doesn't hide it.
  fail = false;
  const subtitles = screen.getByRole("heading", { name: "Subtitles" }).closest("section") as HTMLElement;
  await userEvent.click(within(subtitles).getByRole("radio", { name: /Leave them out/ }));
  expect(await within(subtitles).findByText("Saved")).toBeTruthy();
  expect(within(limits).getByText("It couldn't be saved.")).toBeTruthy();
});

test("a country nothing follows is just said, and library names keep their case", async () => {
  let refetch: unknown[] = [];
  signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l3", name: "iTunes", kind: "music" }] } }),
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "PATCH /api/v1/server/settings": () => ({
      status: 200,
      body: {
        settings: {
          name: "Home",
          language: "en",
          country: "GB",
          time_zone: "Europe/London",
          time_zone_set: false,
          host_time_zone: "Europe/London",
        },
        refetch,
      },
    }),
  });
  start("/settings/server");
  const country = await screen.findByLabelText("Country");
  await screen.findAllByText("iTunes");
  await userEvent.selectOptions(country, "GB");
  expect(await screen.findByText("Saved")).toBeTruthy();
  expect(screen.queryByText("Looking up again in the background")).toBeNull();
  refetch = [{ what: "ratings", libraries: ["l3"] }];
  await userEvent.selectOptions(country, "IE");
  expect(await screen.findByText(/^iTunes now follows the United Kingdom/)).toBeTruthy();
});

test("the creation form follows the server's scan capabilities", async () => {
  signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [], scan_kinds: ["shows"] } }),
  });
  start("/settings/libraries/new");
  const field = (await screen.findByLabelText("Kind")) as HTMLSelectElement;
  expect(Array.from(field.options, (option) => option.value)).toEqual(["shows"]);
  expect(field.value).toBe("shows");
});

test("existing unsupported libraries remain editable without scan controls", async () => {
  const music = { id: "l3", name: "Albums", kind: "music" };
  signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [music], scan_kinds: ["movies", "shows"] } }),
    "GET /api/v1/libraries/l3": () => ({ status: 200, body: detail(music, "/media/Albums") }),
  });
  start("/settings/libraries");
  await screen.findByText("/media/Albums");
  expect(screen.queryByRole("button", { name: "Scan now" })).toBeNull();
  await userEvent.click(screen.getByRole("link", { name: /Edit Albums/ }));
  expect(await screen.findByDisplayValue("Albums")).toBeTruthy();
});

test("movie and show libraries offer Scan now", async () => {
  signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies, shows] } }),
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }),
    "GET /api/v1/libraries/l2": () => ({ status: 200, body: detail(shows, "/media/Shows") }),
  });
  start("/settings/libraries");
  expect(await screen.findByText("/media/Shows")).toBeTruthy();
  expect(screen.getAllByRole("button", { name: "Scan now" })).toHaveLength(2);
});

test("an order the server refuses goes back, and the list is read again", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies, shows] } }),
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }),
    "GET /api/v1/libraries/l2": () => ({ status: 200, body: detail(shows, "/media/Shows") }),
    "PUT /api/v1/libraries/order": () => ({
      status: 422,
      body: { code: "invalid", message: "Send every library once." },
    }),
  });
  start("/settings/libraries");
  await screen.findByText("/media/Movies");
  const reads = sentTo(sent, "GET /api/v1/libraries/order").length;
  await userEvent.click(screen.getByRole("button", { name: "Move Movies down" }));
  expect(await screen.findByText("Send every library once.")).toBeTruthy();
  await waitFor(() => expect(sentTo(sent, "GET /api/v1/libraries/order").length).toBeGreaterThan(reads));
});

describe("a TMDB key typed while the one before is being saved", () => {
  const field = () => screen.getByLabelText<HTMLInputElement>("Replace your key");
  const marked = () => field().getAttribute("aria-invalid") === "true";
  const asking = async () => {
    const it = held();
    signedIn({
      "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "tmdb", roles: [], built_in: [] }] } }),
      "GET /api/v1/connections": () => ({ status: 200, body: { items: [tmdb(true)] } }),
      "PATCH /api/v1/connections/t": it.route,
    });
    const { client } = start("/settings/connections");
    await userEvent.type(await screen.findByLabelText("Replace your key"), "abcdef");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await it.sent();
    return { ...it, client };
  };
  const refusal = {
    status: 422,
    body: { code: "invalid", message: "The connection didn't open.", details: { reason: "tmdb.key_refused" } },
  };

  test("stays as it's typed once that one is kept", async () => {
    const { answer, client } = await asking();
    await userEvent.type(field(), "0");
    await answer({ status: 200, body: { connection: tmdb(true), facts: [] } });
    await settled(client);
    expect(field().value).toBe("abcdef0");
  });

  test("isn't marked as the one refused, and why is said", async () => {
    const { answer, client } = await asking();
    await userEvent.type(field(), "0");
    await answer(refusal);
    await settled(client);
    expect(marked()).toBe(false);
    expect(screen.getAllByText(/TMDB refused that key/)).toHaveLength(1);
    // Sent as it is now, it is, until it's changed.
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await answer(refusal);
    await settled(client);
    expect(marked()).toBe(true);
    expect(screen.getAllByText(/TMDB refused that key/)).toHaveLength(1);
    await userEvent.type(field(), "1");
    expect(marked()).toBe(false);
    expect(screen.queryByText(/TMDB refused that key/)).toBeNull();
  });

  test("the one sent, unchanged, is cleared once it's kept", async () => {
    const { answer, client } = await asking();
    await answer({ status: 200, body: { connection: tmdb(true), facts: [] } });
    await settled(client);
    expect(field().value).toBe("");
  });
});

test("a TMDB key saved a second time changes the connection the first made", async () => {
  const added = tmdb(true);
  const sent = signedIn({
    "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "tmdb", roles: [], built_in: [] }] } }),
    // Read again, it fails: the page has only the answer to go on.
    "GET /api/v1/connections": () =>
      sentTo(sent, "POST /api/v1/connections").length === 0
        ? { status: 200, body: { items: [] } }
        : { status: 500, body: { code: "internal", message: "Not now." } },
    "POST /api/v1/connections": () => ({ status: 201, body: { connection: added, facts: [] } }),
    "PATCH /api/v1/connections/t": () => ({ status: 200, body: { connection: added, facts: [] } }),
  });
  start("/settings/connections");
  await userEvent.type(await screen.findByLabelText("TMDB API key"), "abcdefabcdefabcdef");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await userEvent.type(await screen.findByLabelText("Replace your key"), "fedcbafedcbafedcba");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(sentTo(sent, "PATCH /api/v1/connections/t")).toHaveLength(1));
  expect(sentTo(sent, "POST /api/v1/connections")).toHaveLength(1);
});

test("typing after a name is sent isn't wiped by its answer", async () => {
  let answer: (value: Response) => void = () => {};
  signedIn({ "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }) });
  const served = globalThis.fetch;
  vi.stubGlobal("fetch", (request: Request) =>
    request.method === "PATCH" ? new Promise<Response>((resolve) => (answer = resolve)) : served(request),
  );
  start("/settings/libraries/l1");
  const field = await screen.findByLabelText("Name");
  await userEvent.clear(field);
  await userEvent.type(field, "Films{Enter} HD");
  answer(new Response(JSON.stringify({ ...detail(movies, "/media/Movies"), name: "Films" }), { status: 200 }));
  expect(await screen.findByRole("heading", { level: 1, name: "Films" })).toBeTruthy();
  expect((field as HTMLInputElement).value).toBe("Films HD");
});

test("a dialog the browser shuts while its action is under way is shown again", async () => {
  let answer: (value: Response) => void = () => {};
  signedIn({ "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }) });
  const served = globalThis.fetch;
  vi.stubGlobal("fetch", (request: Request) =>
    request.method === "DELETE" ? new Promise<Response>((resolve) => (answer = resolve)) : served(request),
  );
  start("/settings/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "Remove Movies…" }));
  const dialog = (await screen.findByRole("dialog", { name: "Remove Movies?" })) as HTMLDialogElement;
  await userEvent.click(within(dialog).getByRole("button", { name: "Remove the library" }));
  // The browser closes it by itself (a second Escape).
  dialog.removeAttribute("open");
  dialog.dispatchEvent(new Event("close"));
  expect(await screen.findByRole("dialog", { name: "Remove Movies?" })).toBeTruthy();
  answer(new Response(JSON.stringify({ code: "internal", message: "It couldn't be removed." }), { status: 500 }));
  expect(await within(await screen.findByRole("dialog")).findByText("It couldn't be removed.")).toBeTruthy();
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Cancel"));
});

test("a name typed back to what it was, before the answer, is kept and sent", async () => {
  let answer: (value: Response) => void = () => {};
  const sent = signedIn({ "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }) });
  const served = globalThis.fetch;
  let patches = 0;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (request.method !== "PATCH") return served(request);
    patches += 1;
    if (patches === 1) return new Promise<Response>((resolve) => (answer = resolve));
    return served(request);
  });
  start("/settings/libraries/l1");
  const field = (await screen.findByLabelText("Name")) as HTMLInputElement;
  await userEvent.clear(field);
  await userEvent.type(field, "Films{Enter}");
  await userEvent.clear(field);
  await userEvent.type(field, "Movies");
  // Left before the answer: what it will be is "Films", so "Movies" is sent.
  await userEvent.tab();
  answer(new Response(JSON.stringify({ ...detail(movies, "/media/Movies"), name: "Films" }), { status: 200 }));
  await waitFor(() => expect(patches).toBe(2));
  expect(field.value).toBe("Movies");
  expect(sent.filter((s) => s.route === "GET /api/v1/libraries/l1").length).toBeGreaterThan(0);
});

test("Enter and then leaving the field sends a name once", async () => {
  let answer: (value: Response) => void = () => {};
  signedIn({ "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(movies, "/media/Movies") }) });
  const served = globalThis.fetch;
  let patches = 0;
  vi.stubGlobal("fetch", (request: Request) => {
    if (request.method !== "PATCH") return served(request);
    patches += 1;
    return new Promise<Response>((resolve) => (answer = resolve));
  });
  start("/settings/libraries/l1");
  const field = await screen.findByLabelText("Name");
  await userEvent.clear(field);
  await userEvent.type(field, "Films{Enter}");
  await userEvent.tab();
  answer(new Response(JSON.stringify({ ...detail(movies, "/media/Movies"), name: "Films" }), { status: 200 }));
  expect(await screen.findByRole("heading", { level: 1, name: "Films" })).toBeTruthy();
  expect(patches).toBe(1);
});

test("after your key and its connection are removed, a key saved makes one again", async () => {
  let removed = false;
  const sent = signedIn({
    "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "tmdb", roles: [], built_in: [] }] } }),
    "GET /api/v1/connections": () =>
      removed
        ? { status: 500, body: { code: "internal", message: "Not now." } }
        : { status: 200, body: { items: [tmdb(true)] } },
    "DELETE /api/v1/connections/t": () => {
      removed = true;
      return { status: 204 };
    },
    "POST /api/v1/connections": () => ({ status: 201, body: { connection: tmdb(true), facts: [] } }),
  });
  start("/settings/connections");
  await userEvent.click(await screen.findByRole("button", { name: "Remove your key…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Remove the key" }));
  await userEvent.type(await screen.findByLabelText("TMDB API key"), "abcdefabcdefabcdef");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(sentTo(sent, "POST /api/v1/connections")).toHaveLength(1));
  expect(sent.some((s) => s.route === "PATCH /api/v1/connections/t")).toBe(false);
});

test("going back from a top that can't be read", async () => {
  let sentTops = 0;
  signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Home",
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "GET /api/v1/folders": (_, url) =>
      url.searchParams.get("path") === "/media"
        ? { status: 200, body: { path: "/media", parent: null, items: [], more: false } }
        : sentTops++ === 0
          ? { status: 200, body: { path: null, parent: null, items: [{ name: "media", path: "/media" }], more: false } }
          : { status: 500, body: { code: "internal", message: "The top can't be read." } },
  });
  start("/settings/libraries/new");
  await userEvent.click(await screen.findByRole("button", { name: "Add a folder" }));
  await userEvent.click(await screen.findByRole("button", { name: "media" }));
  await userEvent.click(await screen.findByRole("button", { name: "Up" }));
  expect(await screen.findByText("The top can't be read.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Go back" }));
  expect(await screen.findByRole("button", { name: "Use this folder" })).toBeTruthy();
});

test("a name typed back to what's saved follows a change from elsewhere", async () => {
  let reads = 0;
  signedIn({
    "GET /api/v1/libraries/l1": () => {
      reads += 1;
      return { status: 200, body: { ...detail(movies, "/media/Movies"), name: reads === 1 ? "Movies" : "Films" } };
    },
    "GET /api/v1/folders": () => ({ status: 200, body: { path: "/media", parent: null, items: [], more: false } }),
    "POST /api/v1/libraries/l1/locations": () => ({
      status: 201,
      body: { id: "f2", connection: "c", root: "/media", reachable: true },
    }),
  });
  start("/settings/libraries/l1");
  const field = (await screen.findByLabelText("Name")) as HTMLInputElement;
  await userEvent.type(field, "x{Backspace}");
  // Renamed elsewhere; read again when a folder's added.
  await userEvent.click(screen.getByRole("button", { name: "Add a folder" }));
  await userEvent.click(await screen.findByRole("button", { name: "Use this folder" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Films" })).toBeTruthy();
  await waitFor(() => expect(field.value).toBe("Films"));
});

test("removing your key with Bosh's own to fall back on shows Bosh's own at once", async () => {
  let removed = false;
  signedIn({
    "GET /api/v1/integrations": () => ({
      status: 200,
      body: { items: [{ id: "tmdb", roles: [], built_in: ["api_key"] }] },
    }),
    "GET /api/v1/connections": () =>
      removed
        ? { status: 500, body: { code: "internal", message: "Not now." } }
        : { status: 200, body: { items: [tmdb(true)] } },
    "PATCH /api/v1/connections/t": () => {
      removed = true;
      return { status: 200, body: { connection: tmdb(false), facts: [] } };
    },
  });
  start("/settings/connections");
  await userEvent.click(await screen.findByRole("button", { name: "Remove your key…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Remove the key" }));
  expect(await screen.findByText("Bosh's own, built into this copy")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Remove your key…" })).toBeNull();
});

test("mail setup keeps a failed draft, tests without credentials and asks before disconnecting", async () => {
  const connection = {
    id: "mail",
    integration: "smtp",
    config: { host: "smtp.example.com", from: "library@example.com", port: 2525, encryption: "STARTTLS" },
    health: { state: "online" },
  };
  let saved = false,
    failed = false;
  const sent = signedIn({
    "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "smtp" }] } }),
    "GET /api/v1/connections": () => ({ status: 200, body: { items: saved ? [connection] : [] } }),
    "POST /api/v1/connections": () => {
      if (!failed) {
        failed = true;
        return { status: 422, body: { code: "invalid", message: "Failed", details: { reason: "smtp.sign_in" } } };
      }
      saved = true;
      return { status: 201, body: { connection, facts: [] } };
    },
    "PATCH /api/v1/connections/mail": () => ({ status: 200, body: { connection, facts: [] } }),
    "DELETE /api/v1/connections/mail": () => {
      saved = false;
      return { status: 204 };
    },
  });
  const { client } = start("/settings/connections");
  await userEvent.click(await screen.findByText("Set up email"));
  const host = await screen.findByLabelText("SMTP server");
  await userEvent.type(host, ` ${connection.config.host} `);
  const port = screen.getByLabelText<HTMLInputElement>("Port");
  expect(port.value).toBe("587");
  await userEvent.selectOptions(screen.getByLabelText("Encryption"), "TLS");
  expect(port.value).toBe("465");
  await userEvent.clear(port);
  await userEvent.type(port, "2525");
  await userEvent.selectOptions(screen.getByLabelText("Encryption"), "STARTTLS");
  expect(port.value).toBe("2525");
  await userEvent.type(screen.getByLabelText("From address"), connection.config.from);
  await userEvent.type(screen.getByLabelText("Username"), "user");
  await userEvent.type(screen.getByLabelText("Password"), "pass{Enter}");
  expect(await screen.findByText(/refused the sign-in/)).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/connections")[0]?.body).toMatchObject({
    settings: { host: connection.config.host },
  });
  expect(screen.getByLabelText<HTMLInputElement>("Password").value).toBe("pass");
  await userEvent.click(screen.getByText("Test and save"));
  const again = await screen.findByRole("button", { name: "Test connection" });
  await waitFor(() => expect(document.activeElement).toBe(again));
  expect(await screen.findByText("Mail server connected.")).toBeTruthy();
  await userEvent.click(again);
  // Shown, and read out by the page's live region.
  await waitFor(() => expect(screen.getAllByText("Connection successful.")).toHaveLength(2));
  expect(screen.getAllByText("Connection successful.").some((e) => e.getAttribute("role") === "status")).toBe(true);
  expect(sentTo(sent, "PATCH /api/v1/connections/mail")[0]?.body).toEqual({});
  client.setQueryData(["settings", "connections"], {
    items: [{ ...connection, health: { state: "offline", reason: "cant_connect" } }],
  });
  expect(await screen.findByText(/Couldn’t connect. Check the server/)).toBeTruthy();
  expect(screen.queryByText("Connection successful.", { ignore: "[role=status]" })).toBeNull();
  await userEvent.click(screen.getByText("Replace…"));
  expect((await screen.findByLabelText<HTMLInputElement>("Username")).value).toBe("");
  expect(screen.getByLabelText<HTMLInputElement>("Password").value).toBe("");
  await userEvent.click(screen.getByText("Cancel"));
  const button = await screen.findByText("Disconnect…");
  await userEvent.click(button);
  const dialog = await screen.findByRole("dialog");
  expect(document.activeElement).toBe(within(dialog).getByText("Cancel"));
  dialog.dispatchEvent(new Event("cancel", { cancelable: true }));
  await waitFor(() => expect(document.activeElement).toBe(button));
  expect(saved).toBe(true);
  await userEvent.click(button);
  await userEvent.click(within(await screen.findByRole("dialog")).getByText("Disconnect"));
  expect(await screen.findByText("Set up email")).toBeTruthy();
});

test("Connections says when the mail server or a notification service isn't working, and why", async () => {
  const offline = (integration: string, reason: string, config = {}) => ({
    id: integration,
    integration,
    config,
    health: { state: "offline", reason },
  });
  signedIn({
    "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "smtp" }] } }),
    "GET /api/v1/connections": () => ({
      status: 200,
      body: {
        items: [
          offline("smtp", "not_answering", { from: "library@example.com" }),
          offline("ntfy", "name_not_found"),
          { ...offline("discord", ""), health: { state: "degraded" } },
        ],
      },
    }),
  });
  start("/settings/connections");
  const mail = await screen.findByRole("region", { name: "Mail server" });
  expect(within(mail).getByText("Not working")).toBeTruthy();
  expect(within(mail).getByText(/didn’t answer in time/)).toBeTruthy();
  const services = screen.getByRole("region", { name: "Notifications" });
  expect(within(services).getByText("ntfy isn’t working.")).toBeTruthy();
  expect(within(services).getByText(/couldn't find the address for ntfy/)).toBeTruthy();
  expect(within(services).queryByText("Discord isn’t working.")).toBeNull();
});

test("Connections words why any connection isn't working, never as a code", async () => {
  let reason: string | undefined;
  const offline = (integration: string) => ({
    id: integration,
    integration,
    config: {},
    secrets_set: ["api_key"],
    secret_endings: {},
    health: { state: "offline", ...(reason ? { reason } : {}) },
  });
  signedIn({
    "GET /api/v1/integrations": () => ({
      status: 200,
      body: {
        items: [
          { id: "smtp", built_in: [] },
          { id: "tmdb", built_in: [] },
        ],
      },
    }),
    "GET /api/v1/connections": () => ({
      status: 200,
      body: { items: ["tmdb", "smtp", "ntfy", "discord"].map(offline) },
    }),
  });
  const again = "Bosh tries again by itself.";
  for (const [given, said, retried] of [
    ["cant_connect", "This server can't reach ntfy, or it's having trouble.", true],
    ["not_answering", "ntfy took too long to answer.", true],
    ["address_not_found", "The address saved for ntfy can't be used.", false],
    ["secrets_unreadable", "Bosh can't read the key or password it saved for ntfy. Enter it again.", false],
    ["not_readable", "Bosh couldn't read the settings it saved for ntfy.", false],
    ["integration_missing", "This version of Bosh can't use ntfy.", false],
    ["a_newer_reason", again, true],
    [undefined, again, true],
  ] as const) {
    reason = given;
    start("/settings/connections");
    const services = await screen.findByRole("region", { name: "Notifications" });
    const notice = within(services).getByText("ntfy isn’t working.").parentElement!;
    expect(notice.textContent).toContain(said);
    expect(notice.textContent.includes(again)).toBe(retried);
    // TMDB and the mail server have words for each too.
    const page = document.body.textContent ?? "";
    if (given) expect(page).not.toContain(given);
    if (given === "integration_missing") {
      expect(page).toContain("This version of Bosh can't use TMDB.");
      expect(page).toContain("This version of Bosh can't use the mail server.");
    }
    if (given === "secrets_unreadable") expect(page).toContain("the key or password it saved for TMDB");
    cleanup();
  }
});

test("a mail server the environment sets can be tested, not replaced or disconnected", async () => {
  const connection = {
    id: "mail",
    integration: "smtp",
    config: { host: "smtp.example.com", from: "library@example.com", port: 587, encryption: "STARTTLS" },
    health: { state: "online" },
    set_by: "environment",
  };
  signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [connection] } }),
    "PATCH /api/v1/connections/mail": () => ({ status: 200, body: { connection, facts: [] } }),
  });
  // An address kept from before it was set there.
  start("/settings/connections/smtp/edit");
  const test = await screen.findByRole("button", { name: "Test connection" });
  expect(screen.getByRole("heading", { name: "Mail server" })).toBeTruthy();
  const line = screen.getByText(/^Set by the/);
  expect(line.textContent).toBe("Set by the BOSH_SMTP_… variables in the server’s environment.");
  await userEvent.click(test);
  await waitFor(() => expect(screen.getAllByText("Connection successful.")).toHaveLength(2));
  expect(screen.queryByText("Replace…")).toBeNull();
  expect(screen.queryByText("Disconnect…")).toBeNull();
  expect(screen.queryByLabelText("Password")).toBeNull();
});

test("a mail server waiting for its next try isn't said to be set up wrong", async () => {
  signedIn({
    "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "smtp" }] } }),
    "GET /api/v1/connections": () => ({
      status: 200,
      body: {
        items: [
          {
            id: "smtp",
            integration: "smtp",
            config: { host: "smtp.example.com", from: "library@example.com", port: 587, encryption: "STARTTLS" },
            // The server's DNS failed, and is back.
            health: { state: "offline" },
          },
        ],
      },
    }),
  });
  start("/settings/connections/smtp");
  expect((await screen.findByRole("alert")).textContent).toBe(
    "The mail server isn’t working. Bosh tries again by itself.",
  );
  expect(screen.queryByText(/Check the server address/)).toBeNull();
});

test("replacing the mail server, then going back twice, leads to the notifications it was opened from", async () => {
  const user = userEvent.setup();
  signedIn({
    "GET /api/v1/connections": () => ({
      status: 200,
      body: {
        items: [
          {
            id: "mail",
            integration: "smtp",
            config: { host: "mail.example.com", port: 587, encryption: "STARTTLS", from: "bosh@example.com" },
          },
        ],
      },
    }),
    "GET /api/v1/server/notifications": () => ({
      status: 200,
      body: [
        {
          service: "email",
          revision: "one",
          audience: "admins",
          configured: true,
          paused: false,
          connected: false,
          failed: false,
        },
      ],
    }),
  });
  start("/settings/notifications");
  await user.click(await screen.findByRole("link", { name: "Manage mail server" }));
  await user.click(await screen.findByRole("link", { name: "Replace…" }));
  await user.click(await screen.findByRole("link", { name: "Cancel" }));
  await screen.findByRole("link", { name: "Replace…" });
  await user.click(screen.getByRole("link", { name: "Email notifications" }));
  expect(await screen.findByLabelText("Available to")).toBeTruthy();
});

test("changing who may use ntfy leaves an address being typed unsaved, and saving it can't be sent twice", async () => {
  const user = userEvent.setup();
  let answer = () => {};
  let audience = "admins";
  let origin = "https://old.example.com";
  const sent = signedIn({
    "GET /api/v1/server/notifications": () => ({
      status: 200,
      body: [
        {
          service: "ntfy",
          revision: "one",
          audience,
          origin,
          configured: true,
          paused: true,
          connected: false,
          failed: false,
        },
      ],
    }),
    "PUT /api/v1/server/notifications": async (body) => {
      if ((body as { confirm: boolean }).confirm) await new Promise<void>((done) => (answer = done));
      audience = (body as { audience: string }).audience;
      // Saved as the server writes it.
      origin = (body as { origin: string }).origin.replace(/\/$/, "");
      return { status: 204 };
    },
  });
  start("/settings/notifications");
  const address = await screen.findByLabelText("ntfy server address (HTTPS)");
  await user.clear(address);
  await user.type(address, "https://new.example.com/");
  await user.selectOptions(screen.getByLabelText("Available to"), "everyone");
  await waitFor(() => expect(sentTo(sent, "PUT /api/v1/server/notifications")).toHaveLength(1));
  expect(sentTo(sent, "PUT /api/v1/server/notifications")[0]?.body).toMatchObject({
    audience: "everyone",
    origin: "https://old.example.com",
    confirm: false,
  });
  // Still there once the change is read back.
  await waitFor(() => expect(screen.getByLabelText<HTMLSelectElement>("Available to").value).toBe("everyone"));
  expect(screen.getByLabelText<HTMLInputElement>("ntfy server address (HTTPS)").value).toBe("https://new.example.com/");
  await user.click(screen.getByRole("button", { name: "Save address" }));
  const dialog = await screen.findByRole("dialog");
  await user.click(within(dialog).getByRole("button", { name: "Save address" }));
  await user.click(await within(dialog).findByText("Saving…"));
  expect(sentTo(sent, "PUT /api/v1/server/notifications")).toHaveLength(2);
  expect(sentTo(sent, "PUT /api/v1/server/notifications")[1]?.body).toMatchObject({
    origin: "https://new.example.com/",
    confirm: true,
  });
  answer();
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() =>
    expect(screen.getByLabelText<HTMLInputElement>("ntfy server address (HTTPS)").value).toBe(
      "https://new.example.com",
    ),
  );
});

test("who may use a service keeps the focus as it saves, and sends one chosen meanwhile after it", async () => {
  const user = userEvent.setup();
  let revision = 1;
  let audience = "admins";
  const save = held();
  const changed = { status: 409, body: { code: "conflict", message: "Changed since. Look again." } };
  const sent = signedIn({
    "GET /api/v1/server/notifications": () => ({
      status: 200,
      body: [
        {
          service: "discord",
          revision: `r${revision}`,
          audience,
          configured: true,
          paused: true,
          connected: false,
          failed: false,
        },
      ],
    }),
    // As the server does: each save makes another revision, and one about an old one is refused.
    "PUT /api/v1/server/notifications": async (body, url) => {
      const answer = await save.route(body, url);
      const change = body as { audience: string; revision: string };
      if (answer === changed || change.revision !== `r${revision}`) return changed;
      revision += 1;
      audience = change.audience;
      return answer;
    },
  });
  const puts = () => sentTo(sent, "PUT /api/v1/server/notifications").map((s) => s.body);
  const { client } = start("/settings/notifications");
  const who = await screen.findByLabelText<HTMLSelectElement>("Available to");
  await user.selectOptions(who, "everyone");
  await waitFor(() => expect(puts()).toHaveLength(1));
  expect(who.disabled).toBe(false);
  expect(document.activeElement).toBe(who);
  await user.selectOptions(who, "off");
  expect(who.value).toBe("off");
  expect(puts()).toHaveLength(1);
  await save.answer({ status: 204 });
  await waitFor(() => expect(puts()).toHaveLength(2));
  expect(puts()).toMatchObject([
    { audience: "everyone", revision: "r1" },
    { audience: "off", revision: "r2" },
  ]);
  await save.answer({ status: 204 });
  // The same control, once what was saved is read back.
  await waitFor(() => expect(audience).toBe("off"));
  await settled(client);
  expect(who.isConnected && who.value).toBe("off");
  expect(document.activeElement).toBe(who);
  expect(screen.queryByRole("alert")).toBeNull();

  // Refused, it's said, and who may is shown as it was.
  await user.selectOptions(who, "admins");
  await save.answer(changed);
  expect(await screen.findByText("Changed since. Look again.")).toBeTruthy();
  expect(who.value).toBe("off");
  expect(document.activeElement).toBe(who);

  // Changed by someone else meanwhile, it's refused once, then sent about what it is now.
  revision += 1;
  await user.selectOptions(who, "admins");
  await save.answer({ status: 204 });
  expect(await screen.findByText("Changed since. Look again.")).toBeTruthy();
  await settled(client);
  await user.selectOptions(who, "admins");
  await save.answer({ status: 204 });
  await waitFor(() => expect(audience).toBe("admins"));
  expect(puts().slice(-2)).toMatchObject([{ revision: "r3" }, { revision: "r4" }]);
});

test("who may use a service, chosen as another is saved, isn't sent as the profile another tab switched to", async () => {
  const user = userEvent.setup();
  const save = held();
  const service = {
    service: "discord",
    revision: "r1",
    configured: true,
    paused: true,
    connected: false,
    failed: false,
  };
  signedIn({
    "GET /api/v1/server/notifications": () => ({ status: 200, body: [{ ...service, audience: "admins" }] }),
    "PUT /api/v1/server/notifications": save.route,
  });
  const { done, switchAfter } = twoTabs();
  const { client } = start("/settings/notifications");
  const who = await screen.findByLabelText("Available to");
  await user.selectOptions(who, "everyone");
  await save.sent();
  await user.selectOptions(who, "off");
  switchAfter("PUT /api/v1/server/notifications", client, alex);
  await save.answer({ status: 204 });
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  await settled(client);
  expect(done).toEqual(["Sam: PUT /api/v1/server/notifications"]);
});

test("first notifier setup stays off until saved and needs no shared credentials", async () => {
  const user = userEvent.setup();
  let configured = false;
  const sent = signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/integrations": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/server/notifications": () => ({
      status: 200,
      body: configured
        ? [
            {
              service: "discord",
              revision: "one",
              audience: "everyone",
              configured: true,
              paused: false,
              connected: false,
            },
          ]
        : [],
    }),
    "PUT /api/v1/server/notifications": () => {
      configured = true;
      return { status: 204 };
    },
  });
  start("/settings/connections");
  await user.click(await screen.findByRole("link", { name: "Add Discord" }));
  const audience = await screen.findByLabelText("Available to");
  expect((audience as HTMLSelectElement).value).toBe("off");
  await user.selectOptions(audience, "everyone");
  await user.click(screen.getByRole("link", { name: "Cancel" }));
  expect(sentTo(sent, "PUT /api/v1/server/notifications")).toHaveLength(0);
  await user.click(await screen.findByRole("link", { name: "Add Discord" }));
  await user.selectOptions(await screen.findByLabelText("Available to"), "everyone");
  await user.click(screen.getByRole("button", { name: "Add" }));
  expect(await screen.findByText("Server alerts for administrators")).toBeTruthy();
  expect(sentTo(sent, "PUT /api/v1/server/notifications")[0]?.body).toEqual({
    service: "discord",
    audience: "everyone",
    origin: null,
    confirm: false,
  });
});

test("on a TV the list of settings ends at the screen's foot, and keeps its place from one page to the next", async () => {
  // Below the top bar, and a notice above the list once there is one.
  vi.spyOn(HTMLElement.prototype, "offsetTop", "get").mockImplementation(function (this: HTMLElement) {
    if (!this.querySelector(":scope > [data-tv=list]")) return 0;
    return screen.queryByText("Bosh can't look up addresses") ? 160 : 76;
  });
  vi.spyOn(HTMLElement.prototype, "offsetParent", "get").mockReturnValue(document.body);
  // Links 50 apart, in a list 300 tall.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const list = this.closest("[data-tv=list]");
    if (!list) return new DOMRect(0, 100, 80, 40);
    if (this === list) return new DOMRect(0, 100, 80, 300);
    return new DOMRect(
      0,
      100 + [...list.querySelectorAll("a")].indexOf(this as HTMLAnchorElement) * 50 - list.scrollTop,
      80,
      40,
    );
  });
  // Where focus was in the tests before isn't where this one starts.
  stopTv();
  startTv();
  setTvMode(true);
  try {
    signedIn();
    start("/settings/network");
    const list = () => document.querySelector<HTMLElement>("[data-tv=list]")!;
    const link = await screen.findByRole("link", { name: "Network" });
    await waitFor(() => expect(document.activeElement).toBe(link));
    expect(list().style.getPropertyValue("--list-top")).toBe("76px");
    // Kept as it is, on the area gone to.
    list().scrollTop = 130;
    const before = list();
    await userEvent.click(screen.getByRole("link", { name: "Moving in" }));
    await waitFor(() => expect(document.querySelector("[data-tv=list] [aria-current]")?.textContent).toBe("Moving in"));
    expect(list()).toBe(before);
    // Its link, 50 down the list, whole with room for its ring.
    expect(list().scrollTop).toBe(38);
    // Out of it with nothing chosen, it's back to the page's own link.
    list().scrollTop = 400;
    act(() => document.querySelector<HTMLElement>("main button")!.focus());
    expect(list().scrollTop).toBe(38);
    // What appears above it moves its foot up.
    act(() =>
      list()
        .closest("main")!
        .prepend(Object.assign(document.createElement("p"), { textContent: "Bosh can't look up addresses" })),
    );
    await waitFor(() => expect(list().style.getPropertyValue("--list-top")).toBe("160px"));
  } finally {
    setTvMode(false);
    stopTv();
    localStorage.removeItem("bosh-tv");
    vi.restoreAllMocks();
  }
});
