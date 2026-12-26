import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { refused } from "../forms/testing";
import {
  alex,
  at,
  DROPPED,
  framesAtOnce,
  me,
  noConnection,
  serve,
  settled,
  start,
  twoTabs,
  type Route,
} from "../testing";
import { held, press, type } from "../forms/testing";
import { formatCode } from "./FirstAccount";
import { encoderNames } from "./PlaybackStep";
import { forgetDoorShown } from "../signin/Door";
import { forgetProgress, setupProgressQuery, useProgress, type Progress } from "./progress";

// Settings' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

/** Setup's progress as the server keeps it: none until the account is made. */
let kept: Progress | null = null;
/** Whether the server says it runs in Docker. */
let docker = false;
/** The zone the mock server's host says it's in. */
let hostZone = "Europe/London";

/** What the server keeps of setup. */
function readProgress(_account: string): Progress | null {
  return kept;
}

/** Setup's progress, kept on the server. */
function writeProgress(_account: string, progress: Progress) {
  kept = progress;
}

beforeEach(() => {
  kept = null;
  docker = false;
  hostZone = "Europe/London";
  localStorage.clear();
  sessionStorage.clear();
  forgetProgress();
  forgetDoorShown();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const code = "K7QM-3XRP-9TWD";
const wrong = { status: 403, body: { code: "forbidden", message: "The setup code is wrong." } };
const needsName = {
  status: 422,
  body: {
    code: "invalid",
    message: "Check the name.",
    details: { fields: { name: "a name needs 1 to 64 characters" } },
  },
};

const hardware = {
  transcoder: {
    version: "1.0",
    ffmpeg: "7.1",
    hardware: ["h264_qsv", "hevc_qsv"],
    cores: 4,
    burns_pictures: true,
    rockchip_chip_unknown: false,
  },
  video_conversions: { value: 4, set: null, default: 4, at_most: 32 },
  streams: { value: 8, set: null, default: 8, at_most: 64 },
  convert_video: true,
  picture_subtitles: "burn",
};

/**
 * A new server: no account until the setup code and an account are sent,
 * then signed in as its owner; `routes` over the rest.
 */
function newServer(routes: Record<string, Route> = {}) {
  let made = false;
  let libraries: { id: string; name: string; kind: string }[] = [];
  let settings = {
    name: null as string | null,
    language: "en",
    country: "US",
    time_zone: hostZone,
    time_zone_set: false,
    host_time_zone: hostZone,
  };
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({
      status: 200,
      body: { needed: !made, keys_needed: false, docker: !made && docker },
    }),
    "POST /api/v1/auth/setup/code": (body) => {
      if (made) return { status: 409, body: { code: "conflict", message: "The server is already set up. Sign in." } };
      const b = body as { code: string };
      return b.code.replace(/-/g, "").toUpperCase() === code.replace(/-/g, "") ? { status: 204 } : wrong;
    },
    "GET /api/v1/server/setup": () =>
      made
        ? {
            status: 200,
            body: {
              ...(kept ?? { at: "server", done: [], skipped: [] }),
              finished: kept ? kept.finished === true : true,
              docker,
            },
          }
        : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
    "PUT /api/v1/server/setup": (body) => {
      kept = body as Progress;
      return { status: 200, body: { ...kept, docker } };
    },
    "POST /api/v1/auth/setup": (body) => {
      const b = body as { code: string; name: string; password: string };
      if (made) return { status: 409, body: { code: "conflict", message: "The server is already set up. Sign in." } };
      if (b.code.replace(/-/g, "").toUpperCase() !== code.replace(/-/g, "")) return wrong;
      if (!b.name.trim()) return needsName;
      if (b.password === "password1")
        return {
          status: 422,
          body: {
            code: "invalid",
            message: "Check the password.",
            details: { fields: { password: "that password is one of the most common: choose another" } },
          },
        };
      made = true;
      kept = { at: "server", done: [], skipped: [], finished: false };
      return { status: 200, body: me };
    },
    "GET /api/v1/me": () =>
      made ? { status: 200, body: me } : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: settings.name } }),
    "GET /api/v1/server/settings": () => ({ status: 200, body: settings }),
    "PATCH /api/v1/server/settings": (body) => {
      settings = { ...settings, ...(body as object) };
      // None sent leaves the host's.
      settings.time_zone ??= hostZone;
      return { status: 200, body: { settings, refetch: [] } };
    },
    "GET /api/v1/integrations": () => ({
      status: 200,
      body: { items: [{ id: "tmdb", roles: [], built_in: ["api_key"] }] },
    }),
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: libraries } }),
    "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: { queued: true, scanning: false } }),
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: {
        ...libraries[0],
        language: "en",
        country: "US",
        language_follows: true,
        country_follows: true,
        locations: [{ id: "x", connection: "c", root: "/media/Movies", reachable: true }],
      },
    }),
    "POST /api/v1/libraries": (body) => {
      const b = body as { name: string; kind: string };
      libraries = [{ id: "l1", name: b.name, kind: b.kind }];
      return {
        status: 201,
        body: { ...libraries[0], language: "en", country: "US", language_follows: true, country_follows: true },
      };
    },
    "GET /api/v1/folders": () => ({
      status: 200,
      body: { path: "/media/Movies", parent: "/media", items: [], more: false },
    }),
    "GET /api/v1/network/settings": () => ({ status: 200, body: { casting: false } }),
    "PATCH /api/v1/network/settings": (body) => ({ status: 200, body }),
    "GET /api/v1/playback/settings": () => ({ status: 200, body: hardware }),
    "PATCH /api/v1/playback/settings": () => ({ status: 200, body: hardware }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    ...routes,
  });
  return {
    sent,
    madeAlready() {
      made = true;
    },
    withLibrary() {
      libraries = [{ id: "l1", name: "Movies", kind: "movies" }];
    },
  };
}

const sentTo = (sent: ReturnType<typeof serve>, route: string) => sent.filter((s) => s.route === route);

/** Signed in as the owner, setup's progress kept at `progress`. */
function midway(progress: Partial<Progress>, routes: Record<string, Route> = {}) {
  const server = newServer(routes);
  server.madeAlready();
  writeProgress(me.account.id, { at: "server", done: [], skipped: [], ...progress });
  return server;
}

test("the code is shown as the log prints it, whatever was typed or pasted", () => {
  expect(formatCode("k7qm3xrp9twd")).toBe("K7QM-3XRP-9TWD");
  expect(formatCode("k7qm 3xrp-9twd")).toBe("K7QM-3XRP-9TWD");
  expect(formatCode("K7QM-3XRP-9TWDXYZ")).toBe("K7QM-3XRP-9TWD");
  expect(
    formatCode(
      "WARN Bosh has no account yet: open http://localhost:2674/setup?code=K7QM-3XRP-9TWD to make the first one (the setup code is K7QM-3XRP-9TWD, and a restart makes a new one)",
    ),
  ).toBe("K7QM-3XRP-9TWD");
});

test("hardware encoders are named as people know them, each once", () => {
  expect(encoderNames(["h264_qsv", "hevc_qsv", "h264_nvenc"])).toEqual(["Intel Quick Sync", "NVIDIA NVENC"]);
  expect(encoderNames(["h264_rkmpp", "hevc_rkmpp"])).toEqual(["Rockchip MPP"]);
  expect(encoderNames(["h264_odd"])).toEqual(["h264_odd"]);
});

test("the code step says where to find the code, one way of running at a time", async () => {
  docker = true;
  newServer();
  const user = userEvent.setup();
  start("/setup");
  expect(await screen.findByRole("heading", { name: "Enter the setup code" })).toBeTruthy();
  const summary = screen.getByText("Where to find the code");
  const where = summary.closest("details")!;
  expect(where.open).toBe(false);
  await user.click(summary);
  expect(where.open).toBe(true);
  expect(within(where).getByText("docker logs bosh")).toBeTruthy();
  expect(within(where).getByText("XXXX-XXXX-XXXX").tagName).toBe("MARK");
  expect(within(where).getByText(/Restarting the server makes a new code/)).toBeTruthy();
  await user.click(within(where).getByLabelText("Service"));
  expect(within(where).getByText("logs/bosh.log")).toBeTruthy();
  expect(within(where).queryByText("docker logs bosh")).toBeNull();
  await user.click(within(where).getByLabelText("Started by hand"));
  expect(within(where).getByText("In the terminal you started it from.")).toBeTruthy();
  // The step list: the code current, the account next, the later steps not open yet.
  const steps = screen.getByRole("navigation", { name: "Setup" });
  expect(within(steps).getAllByText("Setup code")[0]?.closest("li")?.getAttribute("aria-current")).toBe("step");
  expect(within(steps).queryByRole("link")).toBeNull();
  expect(within(steps).getByText(/Step 1 of 6/)).toBeTruthy();
  expect(screen.queryByText("Finish setup later")).toBeNull();
});

test("an empty folder list opens Docker help", async () => {
  docker = true;
  midway(
    { at: "libraries" },
    { "GET /api/v1/folders": () => ({ status: 200, body: { path: null, parent: null, items: [], more: false } }) },
  );
  start("/setup/libraries");
  await userEvent.setup().click(await screen.findByRole("button", { name: "Choose folder…" }));
  await vi.waitFor(() => expect(screen.getByText("Can't find your folder?").closest("details")?.open).toBe(true));
});

test("outside Docker, the code step starts with the service's log", async () => {
  newServer();
  start("/setup");
  const where = (await screen.findByText("Where to find the code")).closest("details")!;
  expect((within(where).getByLabelText("Service") as HTMLInputElement).checked).toBe(true);
  expect(within(where).queryByText("docker logs bosh")).toBeNull();
});

test("the code field formats as it's typed, and a code of the wrong shape isn't sent", async () => {
  const { sent } = newServer();
  const user = userEvent.setup();
  start("/setup");
  const field = (await screen.findByLabelText("Setup code")) as HTMLInputElement;
  await user.type(field, "k7qm3xrp9t");
  expect(field.value).toBe("K7QM-3XRP-9T");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByText("Enter all 12 characters of the code.")).toBeTruthy();
  await user.clear(field);
  await user.type(field, "K7QM3XRP9TW0");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByText(/That isn't a setup code/)).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/auth/setup/code")).toHaveLength(0);
});

test("a wrong code is said beside the field", async () => {
  newServer();
  const user = userEvent.setup();
  start("/setup");
  await user.type(await screen.findByLabelText("Setup code"), "ABCD-EFGH-JKLM");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText(/That code doesn't match/)).toBeTruthy();
  expect(screen.getByText("Where to find the code").closest("details")?.open).toBe(true);
  expect(screen.getByLabelText("Setup code").getAttribute("aria-invalid")).toBe("true");
});

test("too many wrong codes says how long to wait, and Continue waits", async () => {
  newServer({
    "POST /api/v1/auth/setup/code": () => ({
      status: 429,
      body: { code: "too_many_requests", message: "Too many attempts. Wait a while, then try again." },
      headers: { "Retry-After": "720" },
    }),
  });
  const user = userEvent.setup();
  start("/setup");
  await user.type(await screen.findByLabelText("Setup code"), code);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  // The alert is in the page, empty, from the start.
  await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Too many tries. Try again in 12 minutes."));
  expect(screen.getByRole("button", { name: "Continue" }).getAttribute("aria-disabled")).toBe("true");
});

test("a new server is set up: the code, the account, and on to Your server", async () => {
  const { sent } = newServer();
  const user = userEvent.setup();
  start("/setup");
  await user.type(await screen.findByLabelText("Setup code"), code.toLowerCase());
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Create your account" })).toBeTruthy();
  // The code was checked on its own.
  expect(sentTo(sent, "POST /api/v1/auth/setup/code")[0]?.body).toEqual({ code });

  await user.type(screen.getByLabelText("Email address (optional)"), "sam@example.com");
  // Rules, as they're typed.
  await user.type(screen.getByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "short");
  const rules = screen.getByRole("list", { name: "Password rules" });
  expect(within(rules).getAllByRole("listitem")[0]?.textContent).toBe("At least 8 characters");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(screen.getByText("Use at least 8 characters.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/auth/setup")).toHaveLength(0);

  // A common password only the server can say.
  await user.clear(screen.getByLabelText("Password"));
  await user.type(screen.getByLabelText("Password"), "password1");
  expect(within(rules).getAllByRole("listitem")[0]?.textContent).toBe("Done: At least 8 characters");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByText(/one of the most common/)).toBeTruthy();
  expect(within(rules).getByText("Not a common password")).toBeTruthy();

  await user.clear(screen.getByLabelText("Password"));
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByRole("heading", { name: "Your server" })).toBeTruthy();
  expect(at.current).toBe("/setup/server");
  // Straight there: not sent back to the setup code on the way.
  expect(at.visited.slice(at.visited.indexOf("/setup/server"))).toEqual(["/setup/server"]);
  // Just made, not come back to.
  expect(screen.queryByText("Welcome back.")).toBeNull();
  expect(sentTo(sent, "POST /api/v1/auth/setup").at(-1)?.body).toEqual({
    code,
    name: "Sam",
    email: "sam@example.com",
    password: "correct horse battery",
    profile_name: null,
  });
  expect(sent.at(-1)?.headers.get("X-Requested-With")).toBe("web");
  expect(readProgress(me.account.id)?.at).toBe("server");
  // The account made: the later steps open, "Step 3 of 6".
  const steps = screen.getByRole("navigation", { name: "Setup" });
  expect(within(steps).getByText(/Step 3 of 6/)).toBeTruthy();
  expect(within(steps).getByRole("link", { name: "5 Libraries" })).toBeTruthy();
  expect(within(steps).getAllByText("Done:", { exact: false })[0]?.closest("li")?.textContent).toContain("Setup code");
  expect(screen.getByRole("link", { name: "Finish setup later" })).toBeTruthy();
});

test("a refused field of the account takes focus with its reason, whenever a frame comes", async () => {
  newServer();
  const user = userEvent.setup();
  start(`/setup?code=${code}`);
  const name = await screen.findByLabelText("Sign-in name");
  const password = screen.getByLabelText("Password");
  await user.type(password, "password1");
  framesAtOnce();
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(screen.getByText("Choose a sign-in name.")).toBeTruthy();
  expect(document.activeElement).toBe(name);
  await user.type(name, "Sam");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByText(/one of the most common/)).toBeTruthy();
  expect(document.activeElement).toBe(password);
});

test("a refused profile name stops being refused as it's changed", async () => {
  newServer({ "POST /api/v1/auth/setup": () => refused({ profile_name: "Use a shorter name." }) });
  const user = userEvent.setup();
  start(`/setup?code=${code}`);
  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  const profile = screen.getByLabelText(/^Profile name/);
  await user.type(profile, "Samuel");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByText("Use a shorter name.")).toBeTruthy();
  expect(document.activeElement).toBe(profile);
  await user.type(profile, "{Backspace}");
  expect(profile.getAttribute("aria-invalid")).toBeNull();
});

test("the link in the server's log opens at the account, its code done", async () => {
  newServer();
  start(`/setup?code=${code}`);
  expect(await screen.findByRole("heading", { name: "Create your account" })).toBeTruthy();
  expect(screen.queryByLabelText("Setup code")).toBeNull();
  await waitFor(() => expect(at.current).toBe("/setup"));
});

test("a link with an old code opens the code step with it filled in", async () => {
  newServer();
  start("/setup?code=ABCD-EFGH-JKLM");
  expect(await screen.findByText(/That code doesn't match/)).toBeTruthy();
  expect((screen.getByLabelText("Setup code") as HTMLInputElement).value).toBe("ABCD-EFGH-JKLM");
  await waitFor(() => expect(at.current).toBe("/setup"));
});

test("a code gone wrong by the time the account is sent goes back to the code", async () => {
  let restarted = false;
  newServer({
    "POST /api/v1/auth/setup": (body) => {
      const b = body as { name: string };
      if (!b.name) return needsName;
      restarted = true;
      return wrong;
    },
  });
  const user = userEvent.setup();
  start("/setup");
  await user.type(await screen.findByLabelText("Setup code"), code);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByText(/That code doesn't match/)).toBeTruthy();
  expect(restarted).toBe(true);
  // Focus goes to the field in error, not the screen's title.
  await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Setup code")));
});

test("Your server: the name, and the language and country from the browser, then the next step", async () => {
  vi.stubGlobal("navigator", { ...navigator, languages: ["fr-CA", "en"] });
  const { sent } = midway({});
  const user = userEvent.setup();
  start("/setup/server");
  const name = (await screen.findByLabelText("Name")) as HTMLInputElement;
  expect(name.value).toBe("Sam's server");
  expect((screen.getByLabelText("Language for titles and summaries") as HTMLSelectElement).value).toBe("fr");
  expect((screen.getByLabelText("Country") as HTMLSelectElement).value).toBe("CA");
  expect(screen.getByText("Found from this browser's settings.")).toBeTruthy();
  // The time zone, the computer's until it's confirmed here.
  expect((screen.getByLabelText("Time zone") as HTMLSelectElement).value).toBe("Europe/London");
  expect(screen.getByText(/^From the computer Bosh runs on\./)).toBeTruthy();
  // This copy has TMDB's key: nothing to ask.
  expect(screen.queryByLabelText("TMDB API key (optional)")).toBeNull();
  expect(screen.getByText(/not endorsed or certified by TMDB/)).toBeTruthy();
  await user.selectOptions(screen.getByLabelText("Country"), "GB");
  expect(screen.queryByText("Found from this browser's settings.")).toBeNull();
  await user.clear(name);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByText("Name your server, or skip this step to name it later.")).toBeTruthy();
  await user.type(name, "Den");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "How do you want to start?" })).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/server/settings")[0]?.body).toEqual({
    name: "Den",
    language: "fr",
    country: "GB",
    time_zone: null,
  });
  // Where setup resumes follows the step shown, which may come a render after the step was done.
  await vi.waitFor(() => expect(readProgress(me.account.id)).toMatchObject({ at: "start", done: ["server"] }));
});

test("Your server: a host that says UTC suggests the browser's time zone, which is set", async () => {
  hostZone = "UTC";
  const resolved = Intl.DateTimeFormat.prototype.resolvedOptions;
  vi.spyOn(Intl.DateTimeFormat.prototype, "resolvedOptions").mockImplementation(function (this: Intl.DateTimeFormat) {
    return { ...resolved.call(this), timeZone: "Asia/Tokyo" };
  });
  const { sent } = midway({});
  const user = userEvent.setup();
  start("/setup/server");
  const zone = (await screen.findByLabelText("Time zone")) as HTMLSelectElement;
  expect(zone.value).toBe("Asia/Tokyo");
  expect(screen.getByText(/^From this browser: the computer Bosh runs on says UTC\./)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "How do you want to start?" })).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/server/settings")[0]?.body).toMatchObject({ time_zone: "Asia/Tokyo" });
});

test("a build without TMDB's key asks for the owner's, and says when TMDB refuses it", async () => {
  let refuse = true;
  const { sent } = midway(
    {},
    {
      "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "tmdb", roles: [], built_in: [] }] } }),
      "POST /api/v1/connections": () =>
        refuse
          ? {
              status: 422,
              body: { code: "invalid", message: "TMDB refused the key.", details: { reason: "tmdb.key_refused" } },
            }
          : {
              status: 201,
              body: {
                connection: {
                  id: "t",
                  integration: "tmdb",
                  name: "TMDB",
                  roles: [],
                  config: {},
                  secrets_set: ["api_key"],
                  secret_endings: { api_key: "cdef" },
                  health: { state: "starting" },
                },
              },
            },
    },
  );
  const user = userEvent.setup();
  start("/setup/server");
  const key = await screen.findByLabelText("TMDB API key (optional)");
  expect(screen.getByRole("link", { name: /Get a key at themoviedb.org/ }).getAttribute("target")).toBe("_blank");
  await user.type(key, "abc");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("TMDB refused that key. Check it in your TMDB account's API settings.")).toBeTruthy();
  expect(at.current).toBe("/setup/server");
  refuse = false;
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "How do you want to start?" })).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/connections").at(-1)?.body).toEqual({
    integration: "tmdb",
    name: "TMDB",
    settings: { api_key: "abc" },
  });
});

describe("Your server, as another tab switches profile between its settings and TMDB's key", () => {
  const SETTINGS = "PATCH /api/v1/server/settings";
  const typeKey = async () => {
    midway(
      {},
      {
        "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "tmdb", roles: [], built_in: [] }] } }),
      },
    );
    const tabs = twoTabs();
    const { client } = start("/setup/server");
    await userEvent.type(await screen.findByLabelText("TMDB API key (optional)"), "abc");
    return { ...tabs, client };
  };

  test("says the key wasn't saved, and sends it as nobody else", async () => {
    const { client, done, refused, switchAfter } = await typeKey();
    switchAfter(SETTINGS, client);
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText(DROPPED)).toBeTruthy();
    await waitFor(() => expect(at.current).toBe("/"));
    expect(done).toEqual([`Sam: ${SETTINGS}`]);
    expect(refused).toEqual([]);
  });

  test("says so in setup to another administrator, until the next step, with nothing typed left there", async () => {
    const { client, done, switchAfter } = await typeKey();
    switchAfter(SETTINGS, client, alex);
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText(DROPPED)).toBeTruthy();
    expect(at.current).toBe("/setup/server");
    // The step is read again for Alex, and what's said is there before it.
    expect((await screen.findByLabelText<HTMLInputElement>("TMDB API key (optional)")).value).toBe("");
    expect(done).toEqual([`Sam: ${SETTINGS}`]);
    await userEvent.click(screen.getByRole("button", { name: "Skip for now" }));
    expect(await screen.findByRole("heading", { name: "How do you want to start?" })).toBeTruthy();
    expect(screen.queryByText(DROPPED)).toBeNull();
  });

  test("and doesn't say it again once setup's left for Home", async () => {
    const { client, switchAfter } = await typeKey();
    switchAfter(SETTINGS, client, alex);
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText(DROPPED)).toBeTruthy();
    await userEvent.click(screen.getByRole("link", { name: "Finish setup later" }));
    await waitFor(() => expect(at.current).toBe("/"));
    await settled(client);
    expect(screen.queryByText(DROPPED)).toBeNull();
  });
});

test("a step skipped is marked, and the next step says where it's found", async () => {
  const { sent } = midway({});
  const user = userEvent.setup();
  start("/setup/server");
  await user.click(await screen.findByRole("button", { name: "Skip for now" }));
  expect(await screen.findByRole("heading", { name: "How do you want to start?" })).toBeTruthy();
  expect(within(screen.getByRole("main")).getByText("Skipped your server.")).toBeTruthy();
  expect(screen.getByText("It's in Settings → Server whenever you want it.")).toBeTruthy();
  const steps = screen.getByRole("navigation", { name: "Setup" });
  expect(within(steps).getByRole("link", { name: /Skipped: Server/ })).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/server/settings")).toHaveLength(0);
  await vi.waitFor(() => expect(readProgress(me.account.id)).toMatchObject({ skipped: ["server"] }));
});

test("Libraries: one added with the folder picker is listed with its folder, then Continue", async () => {
  const { sent } = midway({ at: "libraries", done: ["server"] });
  const user = userEvent.setup();
  start("/setup/libraries");
  expect(await screen.findByRole("heading", { name: "Add a library" })).toBeTruthy();
  expect(await screen.findByText("Home stays empty until you add a library in Settings.")).toBeTruthy();
  await user.type(await screen.findByLabelText("Name"), "Movies");
  await user.click(await screen.findByRole("button", { name: "Choose folder…" }));
  await user.click(await screen.findByRole("button", { name: "Use this folder" }));
  await user.click(screen.getByRole("button", { name: "Add library" }));
  expect(await screen.findByRole("heading", { name: "Your libraries" })).toBeTruthy();
  const added = screen.getByRole("list", { name: "Libraries added" });
  expect(within(added).getByText("Movies")).toBeTruthy();
  expect(await within(added).findByText("/media/Movies")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/libraries")[0]?.body).toMatchObject({
    name: "Movies",
    kind: "movies",
    locations: [{ root: "/media/Movies" }],
  });
  // Another can be added, or left for later.
  await user.click(screen.getByRole("button", { name: "Add another library" }));
  expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Playback" })).toBeTruthy();
});

test("in Docker, Libraries says Bosh sees only the folders mounted into it", async () => {
  docker = true;
  midway({ at: "libraries" });
  start("/setup/libraries");
  const user = userEvent.setup();
  const help = await screen.findByText("Can't find your folder?");
  expect(help.closest("details")?.open).toBe(false);
  await user.click(help);
  expect(help.closest("details")?.open).toBe(true);
  expect(await screen.findByText(/Bosh runs in Docker, so it sees only the folders you mount/)).toBeTruthy();
  expect(screen.getByText("-v /path/to/media:/media:ro")).toBeTruthy();
});

test("outside Docker, Libraries says nothing of it, whatever way of running was chosen for the code", async () => {
  localStorage.setItem("bosh-where", "docker");
  midway({ at: "libraries" });
  start("/setup/libraries");
  expect(await screen.findByRole("heading", { name: "Add a library" })).toBeTruthy();
  expect(screen.queryByText(/Bosh runs in Docker/)).toBeNull();
});

test("a step change names only that step, even with another step already done", async () => {
  const { sent } = midway({ at: "libraries", done: ["server"] });
  start("/setup/libraries");
  await userEvent.click(await screen.findByRole("button", { name: "Skip for now" }));
  await waitFor(() =>
    expect(sentTo(sent, "PUT /api/v1/server/setup")[0]?.body).toMatchObject({ changed: ["libraries"] }),
  );
});

test("a step finished is saved once, with the next as where to come back to", async () => {
  const { sent } = midway({});
  const { client } = start("/setup/server");
  // It goes on once the server's settings are saved, not as it's pressed.
  await userEvent.click(await screen.findByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "How do you want to start?" })).toBeTruthy();
  await settled(client);
  // Never the step just left, where a page closed between two saves would come back to.
  expect(sentTo(sent, "PUT /api/v1/server/setup").map(({ body }) => (body as Progress).at)).toEqual(["start"]);
  // Another opened from the list is saved too.
  await userEvent.click(screen.getByRole("link", { name: /Server/ }));
  await waitFor(() => expect(readProgress(me.account.id)?.at).toBe("server"));
});

test.each([
  ["with its choices", {}, { done: ["server", "playback"], skipped: [] }],
  [
    "with nothing to confirm",
    { "GET /api/v1/playback/settings": () => ({ status: 500, body: { code: "internal", message: "Broke." } }) },
    { done: ["server"], skipped: ["playback"] },
  ],
])(
  "finishing setup %s is one save, tried again from Playback where the server didn't keep it",
  async (_, more, kept) => {
    const saving = held();
    const { sent } = midway(
      { at: "playback", done: ["server"] },
      { "PUT /api/v1/server/setup": saving.route, ...more },
    );
    const { client } = start("/setup/playback");
    const saves = () => sentTo(sent, "PUT /api/v1/server/setup").map(({ body }) => body);
    const whole = { at: "playback", finished: true, changed: ["playback"], ...kept };
    await userEvent.click(await screen.findByRole("button", { name: "Finish setup" }));
    expect(await screen.findByRole("heading", { name: "Bosh is ready" })).toBeTruthy();
    await saving.sent();
    // The page may close now: the server has all of it, or none.
    expect(saves()).toEqual([whole]);
    await saving.answer({ status: 422, body: { code: "invalid", message: "Not now." } });
    await settled(client);
    expect(saves()).toHaveLength(1);
    act(() => at.navigate("/"));
    await waitFor(() => expect(at.current).toBe("/setup/playback"));
    await userEvent.click(await screen.findByRole("button", { name: "Finish setup" }));
    await saving.sent();
    expect(saves()).toEqual([whole, whole]);
    await saving.answer({ status: 200, body: { ...whole, docker: false } });
  },
);

test("a step the server didn't keep goes with the next change, even after setup was left", async () => {
  let down = true;
  const sent = serve({
    "PUT /api/v1/server/setup": (body) =>
      down
        ? { status: 422, body: { code: "invalid", message: "Not now." } }
        : { status: 200, body: { ...(body as object), docker: false } },
  });
  const client = new QueryClient();
  client.setQueryData(setupProgressQuery.queryKey, { at: "libraries", done: ["server"], skipped: [], docker: false });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const changed = () =>
    sentTo(sent, "PUT /api/v1/server/setup").map(({ body }) => (body as { changed: string[] }).changed);
  const first = renderHook(() => useProgress(), { wrapper });
  act(() => first.result.current[1](({ skipped }) => ({ at: "playback", done: [], skipped }), ["libraries"]));
  await waitFor(() => expect(changed()).toEqual([["libraries"]]));
  await waitFor(() => expect(client.isMutating()).toBe(0));
  first.unmount();
  down = false;
  const again = renderHook(() => useProgress(), { wrapper });
  act(() => again.result.current[1]((was) => was, ["playback"]));
  await waitFor(() => expect(changed().at(-1)).toEqual(["libraries", "playback"]));
  await waitFor(() => expect(client.isMutating()).toBe(0));
  // Kept now: not sent again.
  act(() => again.result.current[1]((was) => was, ["server"]));
  await waitFor(() => expect(changed().at(-1)).toEqual(["server"]));
});

test("Playback saves discovery in Network only when changed", async () => {
  const { sent } = midway({ at: "playback" });
  const user = userEvent.setup();
  start("/setup/playback");
  await user.click(await screen.findByRole("switch", { name: "Look for TVs and speakers" }));
  await user.click(screen.getByRole("button", { name: "Finish setup" }));
  expect(await screen.findByText(/is ready/)).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/network/settings")[0]?.body).toEqual({ casting: true });
  expect(sentTo(sent, "PATCH /api/v1/playback/settings")).toHaveLength(0);
});

test("Playback says why devices can't reach Bosh, as Settings → Network does", async () => {
  midway(
    { at: "playback" },
    {
      "GET /api/v1/network/settings": () => ({
        status: 200,
        body: { casting: false, reachable: false, docker_bridge: true },
      }),
    },
  );
  start("/setup/playback");
  expect(await screen.findByText("Devices can't reach Bosh.")).toBeTruthy();
  expect(screen.getByText("--listen 0.0.0.0:2674")).toBeTruthy();
  expect(screen.getByText(/without the host's network/)).toBeTruthy();
  expect(screen.getByText("network_mode: host")).toBeTruthy();
});

test("a failed discovery change leaves Playback open for another try", async () => {
  let failed = true;
  const { sent } = midway(
    { at: "playback" },
    {
      "PATCH /api/v1/network/settings": (body) =>
        failed ? { status: 500, body: { code: "internal", message: "Discovery failed." } } : { status: 200, body },
    },
  );
  const user = userEvent.setup();
  start("/setup/playback");
  const choice = await screen.findByRole("switch", { name: "Look for TVs and speakers" });
  await user.click(choice);
  await user.click(screen.getByRole("button", { name: "Finish setup" }));
  expect(await screen.findByText("Discovery failed.")).toBeTruthy();
  expect(choice.getAttribute("aria-checked")).toBe("true");
  failed = false;
  await user.click(screen.getByRole("button", { name: "Finish setup" }));
  expect(await screen.findByText(/is ready/)).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/network/settings")).toHaveLength(2);
});

test("Playback: what was found, limits changed, and Finish setup arrives", async () => {
  const { sent } = midway({ at: "playback", done: ["server"], skipped: ["libraries"] });
  const user = userEvent.setup();
  start("/setup/playback");
  const limits = await screen.findByText(/Playback limits/);
  expect(limits.closest("details")?.open).toBe(false);
  await user.click(limits);
  const found = await screen.findByRole("region", { name: "What Bosh found" });
  expect(within(found).getByText("Intel Quick Sync")).toBeTruthy();
  expect(within(found).getByText("4 cores")).toBeTruthy();
  expect(screen.getByText("You skipped libraries. Skipped steps wait in Settings.")).toBeTruthy();
  // The last step: no Skip, Finish setup keeps the defaults.
  expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "More: Video conversions" }));
  await user.click(screen.getByRole("button", { name: "Finish setup" }));
  expect(await screen.findByText(/is ready/)).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/playback/settings")[0]?.body).toEqual({ video_conversions: 5 });
  await waitFor(() => expect(readProgress(me.account.id)?.finished).toBe(true));
});

test("Playback's limits left as they are aren't sent, so they follow the hardware", async () => {
  const { sent } = midway({ at: "playback" });
  const user = userEvent.setup();
  start("/setup/playback");
  await user.click(await screen.findByRole("button", { name: "Finish setup" }));
  expect(await screen.findByText(/is ready/)).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/playback/settings")).toHaveLength(0);
});

test("all streams can't be fewer than the video conversions", async () => {
  const { sent } = midway({ at: "playback" });
  const user = userEvent.setup();
  start("/setup/playback");
  await user.click(await screen.findByText(/Playback limits/));
  for (let i = 0; i < 5; i++) await user.click(await screen.findByRole("button", { name: "More: Video conversions" }));
  await user.click(screen.getByRole("button", { name: "Fewer: All streams" }));
  await user.click(screen.getByRole("button", { name: "Finish setup" }));
  expect(screen.getByText("All streams can't be fewer than the video conversions.")).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/playback/settings")).toHaveLength(0);
});

test("without a hardware encoder, Playback says what that means", async () => {
  midway(
    { at: "playback" },
    {
      "GET /api/v1/playback/settings": () => ({
        status: 200,
        body: {
          ...hardware,
          transcoder: { ...hardware.transcoder, hardware: [] },
          video_conversions: { value: 1, set: null, default: 1, at_most: 32 },
        },
      }),
    },
  );
  start("/setup/playback");
  expect(await screen.findByText("Converting 4K is slow without a hardware encoder.")).toBeTruthy();
  expect(screen.getByText("None found, so the processor converts")).toBeTruthy();
  expect(screen.getByText(/1 for every 4 cores without a hardware encoder/)).toBeTruthy();
});

test("Rockchip's engines that can't tell their chip are said in Playback, with the fix", async () => {
  midway(
    { at: "playback" },
    {
      "GET /api/v1/playback/settings": () => ({
        status: 200,
        body: {
          ...hardware,
          transcoder: { ...hardware.transcoder, hardware: ["h264_rkmpp"], rockchip_chip_unknown: true },
        },
      }),
    },
  );
  start("/setup/playback");
  expect(await screen.findByText("Rockchip's video engines can't tell which chip they're on.")).toBeTruthy();
  expect(screen.getByText("systempaths=unconfined").tagName).toBe("CODE");
  expect(screen.queryByText("Converting 4K is slow without a hardware encoder.")).toBeNull();
});

test("a transcoder that isn't answering is said, with Try again, and setup can still finish", async () => {
  let running = false;
  midway(
    { at: "playback" },
    {
      "GET /api/v1/playback/settings": () => ({
        status: 200,
        body: running ? hardware : { ...hardware, transcoder: null },
      }),
    },
  );
  const user = userEvent.setup();
  start("/setup/playback");
  expect(await screen.findByText("The transcoder isn't answering.")).toBeTruthy();
  expect(screen.queryByLabelText("Video conversions")).toBeNull();
  await user.click(await screen.findByRole("switch", { name: "Look for TVs and speakers" }));
  running = true;
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("region", { name: "What Bosh found" })).toBeTruthy();
  expect(screen.queryByText("The transcoder isn't answering.")).toBeNull();
  expect((await screen.findByRole("switch", { name: "Look for TVs and speakers" })).getAttribute("aria-checked")).toBe(
    "true",
  );
});

test.each([
  [
    { first: true, scanning: true, listed: true, found: 240, grouped: 60, seconds_left: 120 },
    /60 of 240 files ready · About 2 minutes left/,
  ],
  [{ first: true, scanning: true, listed: false, grouped: 3 }, "3 files ready so far"],
  [{ first: false, scanning: false, queued: false }, "Open Home to see what Bosh found."],
])("the end of setup describes the current scan stage %j", async (status, line) => {
  const server = midway(
    { at: "playback", finished: true },
    {
      "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: status }),
    },
  );
  server.withLibrary();
  start("/setup/ready");
  expect(await screen.findByText(line)).toBeTruthy();
});

test("a scan the server can't say is over isn't called finished, and is asked for again", async () => {
  let status: Record<string, unknown> = { scanning: false, queued: null };
  const server = midway(
    { at: "playback", finished: true },
    { "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: status }) },
  );
  server.withLibrary();
  start("/setup/ready");
  expect(await screen.findByText(/It's reading your library now/)).toBeTruthy();
  status = { first: true, scanning: true, queued: true, listed: true, found: 240, grouped: 60 };
  expect(await screen.findByText(/60 of 240 files ready/, undefined, { timeout: 5000 })).toBeTruthy();
  // It yields to other work: still this library's, by the files it has.
  status = { first: false, scanning: false, queued: true, listed: true, found: 0, grouped: 0, files: 70 };
  expect(await screen.findByText(/70 files ready so far/, undefined, { timeout: 5000 })).toBeTruthy();
  // Ended.
  status = { ...status, queued: false, files: 240 };
  expect(await screen.findByText("Open Home to see what Bosh found.", undefined, { timeout: 5000 })).toBeTruthy();
});

test("a failed scan read can be retried without leaving setup", async () => {
  let failed = true;
  const server = midway(
    { at: "playback", finished: true },
    {
      "GET /api/v1/libraries/l1/scan": () =>
        failed
          ? { status: 503, body: { code: "unavailable", message: "Scan unavailable." } }
          : { status: 200, body: { scanning: false } },
    },
  );
  server.withLibrary();
  start("/setup/ready");
  const retry = await screen.findByRole("button", { name: "Try again" });
  failed = false;
  await userEvent.setup().click(retry);
  expect(await screen.findByText("Open Home to see what Bosh found.")).toBeTruthy();
});

test("the end of setup with a library goes Home when the owner chooses", async () => {
  const server = midway({ at: "playback", finished: true });
  server.withLibrary();
  start("/setup/ready");
  expect(await screen.findByText("It's reading your library now.", { exact: false })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to Home" }).getAttribute("href")).toBe("/");
  expect(screen.queryByRole("navigation", { name: "Setup" })).toBeNull();
});

test("the end of setup without a library leads with Add a library", async () => {
  midway({ at: "playback", finished: true });
  start("/setup/ready");
  expect(await screen.findByRole("heading", { name: "Bosh is ready" })).toBeTruthy();
  expect((await screen.findByRole("link", { name: "Add a library" })).getAttribute("href")).toBe(
    "/settings/libraries/new",
  );
  expect(screen.getByRole("link", { name: "Go to Home" })).toBeTruthy();
});

test("coming back to Bosh resumes setup where it was, naming what's left", async () => {
  midway({ at: "libraries", done: ["server"] });
  start("/");
  expect(await screen.findByRole("heading", { name: "Add a library" })).toBeTruthy();
  expect(at.current).toBe("/setup/libraries");
  expect(screen.getByText("Welcome back.")).toBeTruthy();
  expect(screen.getByText("Setup picks up where you left off, with libraries and playback still to go.")).toBeTruthy();
  expect(
    within(screen.getByRole("navigation", { name: "Setup" })).getByRole("link", { name: /Done: Server/ }),
  ).toBeTruthy();
});

test("a progress check that fails once is asked again at the next page, and setup resumes (#223)", async () => {
  let fails = 1;
  midway(
    { at: "libraries", done: ["server"] },
    {
      "GET /api/v1/server/setup": () =>
        fails-- > 0
          ? { status: 500, body: { code: "internal", message: "Something went wrong." } }
          : { status: 200, body: { at: "libraries", done: ["server"], skipped: [], finished: false, docker: false } },
    },
  );
  const user = userEvent.setup();
  start("/");
  // The pages show, rather than wait.
  expect(await screen.findByRole("heading", { name: "Nothing to watch yet" })).toBeTruthy();
  await user.click(screen.getByRole("link", { name: "Settings" }));
  expect(await screen.findByRole("heading", { name: "Add a library" })).toBeTruthy();
  expect(at.current).toBe("/setup/libraries");
});

test("Finish setup later goes Home and stays there for the visit", async () => {
  midway({ at: "libraries" });
  const user = userEvent.setup();
  start("/setup/libraries");
  await user.click(await screen.findByRole("link", { name: "Finish setup later" }));
  expect(await screen.findByRole("heading", { name: "Nothing to watch yet" })).toBeTruthy();
  expect(at.current).toBe("/");
});

test("a later step is visited from the list, in any order", async () => {
  midway({ at: "server" });
  const user = userEvent.setup();
  start("/setup/server");
  await user.click(await screen.findByRole("link", { name: "6 Playback" }));
  expect(await screen.findByRole("heading", { name: "Playback" })).toBeTruthy();
  await waitFor(() => expect(readProgress(me.account.id)?.at).toBe("playback"));
});

test("finished, setup's steps go Home", async () => {
  midway({ at: "playback", finished: true });
  start("/setup/server");
  expect(await screen.findByRole("heading", { name: "Nothing to watch yet" })).toBeTruthy();
});

test("a member opening setup goes Home", async () => {
  const server = newServer({
    "GET /api/v1/me": () => ({ status: 200, body: { ...me, profile: { ...me.profile, role: "member" } } }),
  });
  server.madeAlready();
  start("/setup/server");
  expect(await screen.findByRole("heading", { name: "Nothing to watch yet" })).toBeTruthy();
});

test("setup on a server already set up, signed out, goes to sign in", async () => {
  const server = newServer({
    "GET /api/v1/me": () => ({ status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
  });
  server.madeAlready();
  start("/setup/server");
  expect(await screen.findByLabelText("Sign-in name")).toBeTruthy();
});

// What the first review found.

test("a lock with no wait (restart for a new code) ends with a new code", async () => {
  let locked = true;
  newServer({
    "POST /api/v1/auth/setup/code": () =>
      locked
        ? {
            status: 429,
            body: {
              code: "too_many_requests",
              message: "Too many wrong setup codes. Restart the server for a new one.",
            },
          }
        : { status: 204 },
  });
  const user = userEvent.setup();
  start("/setup");
  const field = await screen.findByLabelText("Setup code");
  await user.type(field, code);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toBe("Too many wrong setup codes. Restart the server for a new one."),
  );
  expect(screen.getByRole("button", { name: "Continue" }).getAttribute("aria-disabled")).toBe("true");
  // The server restarted: a new code.
  locked = false;
  await user.clear(field);
  await user.type(field, code);
  expect(screen.getByRole("button", { name: "Continue" }).hasAttribute("aria-disabled")).toBe(false);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Create your account" })).toBeTruthy();
});

test("too many tries as the account is sent keeps the account's fields, and says how long to wait", async () => {
  newServer({
    "POST /api/v1/auth/setup": () => ({
      status: 429,
      body: { code: "too_many_requests", message: "Too many attempts." },
      headers: { "Retry-After": "300" },
    }),
  });
  const user = userEvent.setup();
  start("/setup");
  await user.type(await screen.findByLabelText("Setup code"), code);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  expect(await screen.findByText("Too many tries. Try again in 5 minutes.")).toBeTruthy();
  expect(screen.getByRole("heading", { name: "Create your account" })).toBeTruthy();
  expect((screen.getByLabelText("Sign-in name") as HTMLInputElement).value).toBe("Sam");
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Create account" }).getAttribute("aria-disabled")).toBe("true"),
  );
});

test("focus goes to each new screen's title: the account, and the end", async () => {
  newServer();
  const user = userEvent.setup();
  start("/setup");
  await user.type(await screen.findByLabelText("Setup code"), code);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  const account = await screen.findByRole("heading", { name: "Create your account" });
  await waitFor(() => expect(document.activeElement).toBe(account));
  await user.type(screen.getByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  await screen.findByRole("heading", { name: "Your server" });
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Your server" })));
});

test("Copy copies the command where the browser allows it, and isn't offered where it doesn't", async () => {
  const written: string[] = [];
  // After user-event's own clipboard, which it puts in place as it's set up.
  const user = userEvent.setup();
  vi.stubGlobal("navigator", {
    ...navigator,
    clipboard: { writeText: async (text: string) => void written.push(text) },
  });
  docker = true;
  newServer();
  start("/setup");
  await user.click(await screen.findByText("Where to find the code"));
  await user.click(await screen.findByRole("button", { name: "Copy" }));
  expect(await screen.findByRole("button", { name: "Copied" })).toBeTruthy();
  expect(written).toEqual(["docker logs bosh"]);
  cleanup();
  vi.stubGlobal("navigator", { ...navigator, clipboard: undefined });
  start("/setup");
  expect(await screen.findByText("docker logs bosh")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Copy" })).toBeNull();
});

test.each([
  ["tmdb.key_refused", "beside the key", /TMDB refused that key/],
  ["dns_down", "at the foot", /TMDB can't be found: this server's DNS isn't answering/],
  ["name_not_found", "at the foot", /couldn't find the address for TMDB/],
] as const)("setup explains %s %s until a new one is typed", async (reason, where, words) => {
  midway(
    {},
    {
      "GET /api/v1/integrations": () => ({ status: 200, body: { items: [{ id: "tmdb", roles: [], built_in: [] }] } }),
      "POST /api/v1/connections": () => ({
        status: 422,
        body: { code: "invalid", message: "The connection didn't open.", details: { reason } },
      }),
    },
  );
  const user = userEvent.setup();
  start("/setup/server");
  await user.type(await screen.findByLabelText("TMDB API key (optional)"), "abc");
  framesAtOnce();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText(words)).toBeTruthy();
  const key = screen.getByLabelText("TMDB API key (optional)");
  const pressed = await screen.findByRole("button", { name: "Continue" });
  // Only a key that's refused is the field's, which takes focus: it stays where it was otherwise.
  expect(key.getAttribute("aria-invalid")).toBe(where === "beside the key" ? "true" : null);
  await waitFor(() => expect(document.activeElement).toBe(where === "beside the key" ? key : pressed));
  await user.type(key, "d");
  expect(screen.queryByText("The connection didn't open.")).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
});

test("a step that can't load still lets setup go on", async () => {
  const failing = { status: 500, body: { code: "internal", message: "Something went wrong in the server." } };
  midway({}, { "GET /api/v1/server/settings": () => failing, "GET /api/v1/playback/settings": () => failing });
  const user = userEvent.setup();
  start("/setup/server");
  expect(await screen.findByText("Something went wrong in the server.")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Skip for now" }));
  expect(await screen.findByRole("heading", { name: "How do you want to start?" })).toBeTruthy();
  await user.click(await screen.findByRole("link", { name: "6 Playback" }));
  expect(await screen.findByText("Something went wrong in the server.")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Finish setup" }));
  expect(await screen.findByRole("heading", { name: "Bosh is ready" })).toBeTruthy();
  // Nothing was confirmed: Playback is left skipped.
  await waitFor(() =>
    expect(readProgress(me.account.id)).toMatchObject({ finished: true, skipped: ["server", "playback"] }),
  );
});

test("a library added closes its form at once, so it isn't sent twice", async () => {
  const { sent } = midway({ at: "libraries" });
  const user = userEvent.setup();
  start("/setup/libraries");
  await user.type(await screen.findByLabelText("Name"), "Movies");
  await user.click(await screen.findByRole("button", { name: "Choose folder…" }));
  await user.click(await screen.findByRole("button", { name: "Use this folder" }));
  await user.click(screen.getByRole("button", { name: "Add library" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Add library" })).toBeNull());
  expect(await within(screen.getByRole("main")).findByText(/Added Movies\. Its first scan has started/)).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/libraries")).toHaveLength(1);
});

test("a form opened again after a canceled one's still being saved stays open for another library", async () => {
  const it = held();
  const movies = { id: "l1", name: "Movies", kind: "movies" };
  midway(
    { at: "libraries" },
    {
      "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
      "POST /api/v1/libraries": it.route,
    },
  );
  const user = userEvent.setup();
  const { client } = start("/setup/libraries");
  await user.click(await screen.findByRole("button", { name: "Add another library" }));
  await user.type(await screen.findByLabelText("Name"), "Shows");
  await user.click(await screen.findByRole("button", { name: "Choose folder…" }));
  await user.click(await screen.findByRole("button", { name: "Use this folder" }));
  await user.click(screen.getByRole("button", { name: "Add library" }));
  expect(await screen.findByRole("button", { name: "Adding…" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await user.click(screen.getByRole("button", { name: "Add another library" }));
  await user.type(await screen.findByLabelText("Name"), "Films");
  await it.answer({ status: 201, body: { id: "l2", name: "Shows", kind: "movies", locations: [] } });
  await settled(client);
  // The one added is said, and the form for the next is as it was.
  expect(within(screen.getByRole("main")).getByText(/Added Shows\./)).toBeTruthy();
  expect(screen.getByLabelText<HTMLInputElement>("Name").value).toBe("Films");
});

test("setup offers only scannable kinds and starts reading shows", async () => {
  midway({ at: "libraries" });
  const user = userEvent.setup();
  start("/setup/libraries");
  await user.type(await screen.findByLabelText("Name"), "Shows");
  const kind = screen.getByLabelText("Kind") as HTMLSelectElement;
  expect(Array.from(kind.options, (option) => option.value)).toEqual(["movies", "shows"]);
  await user.selectOptions(kind, "shows");
  await user.click(await screen.findByRole("button", { name: "Choose folder…" }));
  await user.click(await screen.findByRole("button", { name: "Use this folder" }));
  await user.click(screen.getByRole("button", { name: "Add library" }));
  expect(await within(screen.getByRole("main")).findByText(/Added Shows. Its first scan has started/)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.click(await screen.findByRole("button", { name: "Finish setup" }));
  expect(await screen.findByText(/It's reading your library now/)).toBeTruthy();
});

test("a server set up before setup's progress was kept goes Home from a step's address, and starts none", async () => {
  newServer().madeAlready();
  start("/setup/server");
  expect(await screen.findByRole("heading", { name: "Nothing to watch yet" })).toBeTruthy();
  expect(readProgress(me.account.id)).toBeNull();
});

test("welcome back names only the steps not done, once", async () => {
  midway({ at: "libraries", done: ["server", "playback"] });
  start("/setup");
  expect(await screen.findByText("Setup picks up where you left off, with libraries still to go.")).toBeTruthy();
  // The history entry forgets it, so a reload doesn't say it again.
  await waitFor(() => expect(at.state).toBeNull());
  expect(at.current).toBe("/setup/libraries");
});

test("where the browser keeps nothing, setup still remembers its steps for the visit", async () => {
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new DOMException("refused", "SecurityError");
  });
  newServer();
  const user = userEvent.setup();
  start("/setup");
  await user.type(await screen.findByLabelText("Setup code"), code);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  await user.click(await screen.findByRole("button", { name: "Skip for now" }));
  await vi.waitFor(() => expect(at.current).toBe("/setup/start"));
  await user.click(await screen.findByRole("button", { name: "Skip for now" }));
  await vi.waitFor(() => expect(at.current).toBe("/setup/libraries"));
  await user.click(await screen.findByRole("button", { name: "Skip for now" }));
  expect(
    await screen.findByText("You skipped your server and libraries. Skipped steps wait in Settings."),
  ).toBeTruthy();
});

test("a session that ends during setup says so on the sign-in page", async () => {
  let signedIn = true;
  midway(
    { at: "server" },
    {
      "GET /api/v1/me": () =>
        signedIn
          ? { status: 200, body: me }
          : {
              status: 401,
              body: { code: "unauthorized", message: "Sign in first.", details: { reason: "signed_out_by_admin" } },
            },
      "PATCH /api/v1/server/settings": () => {
        signedIn = false;
        return { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
      },
    },
  );
  const user = userEvent.setup();
  const { client } = start("/setup/server");
  await user.click(await screen.findByRole("button", { name: "Continue" }));
  await client.invalidateQueries({ queryKey: ["me"] });
  expect(await screen.findByText("An administrator signed you out of this browser.")).toBeTruthy();
});

// What the second review found.

test("where the browser keeps nothing, Finish setup later stays Home for the visit", async () => {
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new DOMException("refused", "SecurityError");
  });
  newServer();
  const user = userEvent.setup();
  start("/setup");
  await user.type(await screen.findByLabelText("Setup code"), code);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  await user.click(await screen.findByRole("link", { name: "Finish setup later" }));
  expect(await screen.findByRole("heading", { name: "Nothing to watch yet" })).toBeTruthy();
  expect(at.current).toBe("/");
});

test("where the browser's storage is full, the steps taken still count", async () => {
  writeProgress(me.account.id, { at: "server", done: [], skipped: [] });
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new DOMException("full", "QuotaExceededError");
  });
  newServer().madeAlready();
  const user = userEvent.setup();
  start("/setup/server");
  await user.click(await screen.findByRole("button", { name: "Continue" }));
  // The server step has a Skip for now too: it's libraries' once the settings are saved.
  await vi.waitFor(() => expect(at.current).toBe("/setup/start"));
  await user.click(await screen.findByRole("button", { name: "Skip for now" }));
  await vi.waitFor(() => expect(at.current).toBe("/setup/libraries"));
  await user.click(await screen.findByRole("button", { name: "Skip for now" }));
  expect(await screen.findByText("You skipped libraries. Skipped steps wait in Settings.")).toBeTruthy();
  expect(
    within(screen.getByRole("navigation", { name: "Setup" })).getByRole("link", { name: /Done: Server/ }),
  ).toBeTruthy();
});

test("Ready retries a failed library lookup instead of asking for another library", async () => {
  let failed = true;
  midway(
    { at: "playback", finished: true },
    {
      "GET /api/v1/libraries": () =>
        failed
          ? { status: 500, body: { code: "internal", message: "Lookup failed." } }
          : { status: 200, body: { items: [{ id: "l1", name: "Shows", kind: "shows" }] } },
    },
  );
  start("/setup/ready");
  const retry = await screen.findByRole("button", { name: "Try again" });
  expect(screen.queryByRole("link", { name: "Add a library" })).toBeNull();
  failed = false;
  await userEvent.click(retry);
  expect(await screen.findByText(/It's reading your library now/)).toBeTruthy();
});

test("the end of setup counts both movies and shows", async () => {
  midway(
    { at: "playback", finished: true },
    {
      "GET /api/v1/libraries": () => ({
        status: 200,
        body: {
          items: [
            { id: "l1", name: "Movies", kind: "movies" },
            { id: "l2", name: "Shows", kind: "shows" },
          ],
        },
      }),
    },
  );
  start("/setup/ready");
  expect(
    await screen.findByText("It's reading your 2 libraries now. Titles appear on Home as they're found."),
  ).toBeTruthy();
});

test("the first screen since the page loaded leaves focus where the browser has it", async () => {
  newServer();
  start("/setup");
  expect(await screen.findByRole("heading", { name: "Enter the setup code" })).toBeTruthy();
  expect(document.activeElement).toBe(document.body);
});

// What the third review found.

test("setup finished in another browser isn't brought back by this one", async () => {
  midway({ at: "libraries" });
  const user = userEvent.setup();
  start("/setup/libraries");
  await user.click(await screen.findByRole("button", { name: "Skip for now" }));
  expect(await screen.findByRole("heading", { name: "Playback" })).toBeTruthy();
  // Another browser finishes setup.
  kept = { at: "playback", done: [], skipped: ["libraries"], finished: true };
  await user.click(screen.getByRole("link", { name: "Finish setup later" }));
  sessionStorage.clear();
  expect(await screen.findByRole("heading", { name: "Nothing to watch yet" })).toBeTruthy();
  expect(readProgress(me.account.id)?.finished).toBe(true);
});

test("Finish setup with nothing to confirm doesn't say Skipped", async () => {
  midway(
    { at: "playback" },
    {
      "GET /api/v1/playback/settings": () => ({
        status: 500,
        body: { code: "internal", message: "Something went wrong in the server." },
      }),
    },
  );
  const user = userEvent.setup();
  start("/setup/playback");
  await user.click(await screen.findByRole("button", { name: "Finish setup" }));
  expect(await screen.findByRole("heading", { name: "Bosh is ready" })).toBeTruthy();
  expect(screen.queryByText("Skipped playback.")).toBeNull();
});

test("bringing a Plex server over: Your Plex server takes Libraries' place, and the end opens what comes over", async () => {
  const plexServer = { id: "m1", name: "DS920", owned: true, reachable: true, version: "1.41.0" };
  let signed: object = { signed_in: false };
  const { sent } = midway(
    { at: "start", done: ["server"] },
    {
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: signed }),
      "POST /api/v1/moving-in/plex/sign-in": () => {
        signed = { signed_in: true, account: "simon@plex" };
        return { status: 200, body: signed };
      },
      "GET /api/v1/moving-in/plex/servers": () => ({ status: 200, body: [plexServer] }),
      "POST /api/v1/moving-in/plex/server": () => {
        signed = { signed_in: true, account: "simon@plex", server: plexServer };
        return { status: 200, body: plexServer };
      },
    },
  );
  const user = userEvent.setup();
  start("/setup/start");
  await user.click(await screen.findByRole("button", { name: /Bring over my Plex server/ }));
  expect(await screen.findByRole("heading", { name: "Your Plex server" })).toBeTruthy();
  const steps = screen.getByRole("navigation", { name: "Setup" });
  expect(within(steps).queryByText("Libraries")).toBeNull();
  expect(within(steps).getByText("Plex server")).toBeTruthy();
  await user.click(await screen.findByRole("button", { name: "Use an address and token" }));
  await user.type(await screen.findByLabelText("Plex server address"), "192.168.1.20:32400");
  await user.type(screen.getByLabelText("Plex token"), "token");
  await user.click(screen.getByRole("button", { name: "Connect" }));
  await user.click(await screen.findByRole("button", { name: "Continue with DS920" }));
  expect(await screen.findByRole("heading", { name: "Playback" })).toBeTruthy();
  expect(await screen.findByText(/Bosh is looking through DS920 meanwhile/)).toBeTruthy();
  await vi.waitFor(() =>
    expect(readProgress(me.account.id)).toMatchObject({ done: ["server", "start", "plex"], skipped: ["libraries"] }),
  );
  expect(sentTo(sent, "POST /api/v1/moving-in/plex/sign-in")[0]?.body).toEqual({
    token: "token",
    address: "192.168.1.20:32400",
  });
  await user.click(await screen.findByRole("button", { name: "Finish setup" }));
  expect((await screen.findByRole("link", { name: "Choose what comes over" })).getAttribute("href")).toBe(
    "/settings/moving-in/plan/libraries",
  );
});

test("Your Plex server's foot starts fresh instead, back on Libraries' path", async () => {
  midway(
    { at: "plex", done: ["server", "start"], skipped: ["libraries"] },
    { "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: false } }) },
  );
  const user = userEvent.setup();
  start("/setup/plex");
  await user.click(await screen.findByRole("button", { name: "Start fresh instead" }));
  expect(await screen.findByRole("heading", { name: "Add a library" })).toBeTruthy();
  await vi.waitFor(() => expect(readProgress(me.account.id)).toMatchObject({ at: "libraries", skipped: ["plex"] }));
});

test("Your Plex server's page left for Libraries while the server is chosen isn't gone on from", async () => {
  const it = held();
  const plexServer = { id: "m1", name: "DS920", owned: true, reachable: true };
  midway(
    { at: "plex", done: ["server", "start"], skipped: ["libraries"] },
    {
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: true, account: "sam@plex" } }),
      "GET /api/v1/moving-in/plex/servers": () => ({ status: 200, body: [plexServer] }),
      "POST /api/v1/moving-in/plex/server": it.route,
    },
  );
  const { client } = start("/setup/plex");
  await press("Continue with DS920");
  await it.sent();
  await press("Start fresh instead");
  await screen.findByRole("heading", { name: "Add a library" });
  await it.answer({ status: 200, body: plexServer });
  await settled(client);
  expect(at.current).toBe("/setup/libraries");
  expect(screen.getByRole("heading", { name: "Add a library" })).toBeTruthy();
});

test("another Plex server picked while the first is connected is the one gone on with", async () => {
  const it = held();
  const plexServer = { id: "m1", name: "DS920", owned: true, reachable: true };
  const attic = { ...plexServer, id: "m2", name: "Attic" };
  let chosen: object | null = null;
  const { sent } = midway(
    { at: "plex", done: ["server", "start"], skipped: ["libraries"] },
    {
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: true, server: chosen } }),
      "GET /api/v1/moving-in/plex/servers": () => ({ status: 200, body: [plexServer, attic] }),
      "POST /api/v1/moving-in/plex/server": it.route,
    },
  );
  const { client } = start("/setup/plex");
  await press("Continue with DS920");
  await it.sent();
  await userEvent.click(screen.getByRole("radio", { name: /Attic/ }));
  chosen = plexServer;
  await it.answer({ status: 200, body: plexServer });
  await settled(client);
  // Not on to what's found on the first.
  expect(at.current).toBe("/setup/plex");
  expect(screen.getByRole<HTMLInputElement>("radio", { name: /Attic/ }).checked).toBe(true);
  await press("Continue with Attic");
  await it.answer({ status: 200, body: attic });
  expect(await screen.findByRole("heading", { name: "Playback" })).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/moving-in/plex/server").map((s) => s.body)).toEqual([{ id: "m1" }, { id: "m2" }]);
});

test("the token's form, opened while Plex's window is asked for, stays open", async () => {
  const it = held();
  midway(
    { at: "plex", done: ["server", "start"], skipped: ["libraries"] },
    {
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: false } }),
      "POST /api/v1/moving-in/plex/sign-in": it.route,
    },
  );
  vi.stubGlobal("open", vi.fn());
  const { client } = start("/setup/plex");
  await press("Sign in with Plex");
  await it.sent();
  await press("Use an address and token");
  await type("Plex server address", "192.168.1.20:32400");
  await it.answer({ status: 200, body: { url: "https://app.plex.tv/auth" } });
  await settled(client);
  expect(screen.getByLabelText<HTMLInputElement>("Plex server address").value).toBe("192.168.1.20:32400");
});

test("choosing to bring Plex over after Libraries was done leaves Libraries skipped, not done, and stays on Your Plex server", async () => {
  midway(
    { at: "start", done: ["server", "start", "libraries"] },
    { "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: false } }) },
  );
  const user = userEvent.setup();
  start("/setup/start");
  await user.click(await screen.findByRole("button", { name: /Bring over my Plex server/ }));
  await vi.waitFor(() =>
    expect(readProgress(me.account.id)).toMatchObject({
      at: "plex",
      done: ["server", "start"],
      skipped: ["libraries"],
    }),
  );
  expect(await screen.findByRole("heading", { name: "Your Plex server" })).toBeTruthy();
  expect(at.current).toBe("/setup/plex");
});

test("with no connection, a step skipped goes on, and is kept on the server once there's one", async () => {
  const { sent } = midway({ at: "libraries" });
  const { client } = start("/setup/libraries");
  const skip = await screen.findByRole("button", { name: "Skip for now" });
  const { back } = noConnection(client);
  await userEvent.click(skip);
  await waitFor(() => expect(at.current).not.toBe("/setup/libraries"));
  expect(sentTo(sent, "PUT /api/v1/server/setup")).toHaveLength(0);
  await back();
  expect(sentTo(sent, "PUT /api/v1/server/setup").at(-1)?.body).toMatchObject({ skipped: ["libraries"] });
});
