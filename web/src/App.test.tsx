import { cleanup, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { at, me, serve, start, type Handler } from "./testing";

// jsdom has no Media Source Extensions: hls.js only says what it loads.
const hlsLoaded: string[] = [];
vi.mock("hls.js", () => ({
  default: class {
    static Events = { ERROR: "hlsError" };
    on() {}
    loadSource(url: string) {
      hlsLoaded.push(url);
    }
    attachMedia() {}
    destroy() {}
  },
}));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test("a new server is set up with the code, then shows its libraries", async () => {
  let setUp = false;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: !setUp } }),
    "POST /api/v1/auth/setup": (body) => {
      const { code } = body as { code: string };
      if (code !== "ABCD-EFGH-JKLM") return { status: 403, body: { code: "forbidden", message: "The setup code is wrong." } };
      setUp = true;
      return { status: 200, body: me };
    },
    "GET /api/v1/me": () => (setUp ? { status: 200, body: me } : { status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  const user = userEvent.setup();
  start();

  await user.type(await screen.findByLabelText("Setup code"), "WRONG-CODE");
  await user.click(screen.getByRole("button", { name: "Next" }));
  await user.type(screen.getByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Set up" }));
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "The setup code is wrong.");

  await user.clear(screen.getByLabelText("Setup code"));
  await user.type(screen.getByLabelText("Setup code"), "ABCD-EFGH-JKLM");
  await user.click(screen.getByRole("button", { name: "Next" }));
  await user.type(screen.getByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Set up" }));

  expect(await screen.findByRole("heading", { name: "No libraries yet" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "User menu for Sam" })).toBeTruthy();
  const post = sent.find((s) => s.route === "POST /api/v1/auth/setup" && (s.body as { code: string }).code === "ABCD-EFGH-JKLM");
  expect(post?.headers.get("X-Requested-With")).toBe("web");
});

test("signing in says what went wrong, and when to try again", async () => {
  let answer: ReturnType<Handler> = { status: 401, body: { code: "unauthorized", message: "The sign-in name or password is wrong." } };
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
    "POST /api/v1/auth/sign-in": () => answer,
  });
  const user = userEvent.setup();
  start();

  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  await user.type(screen.getByLabelText("Password"), "wrong password");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "The sign-in name or password is wrong.");

  answer = {
    status: 429,
    body: { code: "too_many_requests", message: "Too many attempts. Wait a while, then try again." },
    headers: { "Retry-After": "600" },
  };
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByText(/Try again in 10 minutes\./)).toBeTruthy();
});

test("a server that can't be reached says so", async () => {
  vi.stubGlobal("fetch", () => Promise.reject(new TypeError("Failed to fetch")));
  start();
  expect((await screen.findByRole("alert")).textContent).toMatch(/Can't reach the server/);
});

test("a session that ends goes back to signing in", async () => {
  let signedIn = true;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => (signedIn ? { status: 200, body: me } : { status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
    "GET /api/v1/libraries": () => {
      signedIn = false;
      return { status: 401, body: { code: "unauthorized", message: "Sign in first." } };
    },
  });
  start();
  expect(await screen.findByLabelText("Sign-in name")).toBeTruthy();
});

test("signing in waits for setup on a new server", async () => {
  serve({ "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: true } }) });
  start("/sign-in");
  expect(await screen.findByLabelText("Setup code")).toBeTruthy();
});

test("the link in the server's log fills in the setup code", async () => {
  let sentCode = "";
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: true } }),
    "POST /api/v1/auth/setup": (body) => {
      sentCode = (body as { code: string }).code;
      return { status: 200, body: me };
    },
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  const user = userEvent.setup();
  start("/setup?code=ABCD-EFGH-JKLM");

  await user.type(await screen.findByLabelText("Sign-in name"), "Sam");
  expect(at.current).toBe("/setup");
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Set up" }));
  expect(await screen.findByRole("heading", { name: "No libraries yet" })).toBeTruthy();
  expect(sentCode).toBe("ABCD-EFGH-JKLM");
});

test("an administrator adds a library from a folder on the server", async () => {
  const libraries: { id: string; name: string; kind: string }[] = [];
  const folders: Record<string, unknown> = {
    "": { path: null, parent: null, more: false, items: [{ name: "volume1", path: "/volume1" }] },
    "/volume1": { path: "/volume1", parent: "/", more: false, items: [{ name: "Movies", path: "/volume1/Movies" }] },
    "/volume1/Movies": { path: "/volume1/Movies", parent: "/volume1", more: false, items: [] },
  };
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: libraries } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/folders": (_, url) => ({ status: 200, body: folders[url.searchParams.get("path") ?? ""] }),
    "POST /api/v1/libraries": (body) => {
      const { name, kind } = body as { name: string; kind: string };
      if (name.trim() === "") {
        return { status: 422, body: { code: "invalid", message: "Check the name.", details: { fields: { name: "It's empty." } } } };
      }
      libraries.push({ id: "l1", name, kind });
      return { status: 201, body: { id: "l1", name, kind, language: "en", country: "US", locations: [] } };
    },
  });
  const user = userEvent.setup();
  start();

  await user.click(await screen.findByRole("button", { name: "Add a library" }));
  await user.click(await screen.findByRole("button", { name: "volume1" }));
  await user.click(await screen.findByRole("button", { name: "Movies" }));
  await user.click(await screen.findByRole("button", { name: "Use this folder" }));
  expect(screen.getByText("/volume1/Movies", { selector: "strong" })).toBeTruthy();
  await user.selectOptions(screen.getByLabelText("Kind"), "movies");
  // A blank name can't be sent by the form, so the server's check is shown
  // by sending spaces.
  await user.type(screen.getByLabelText("Name"), " ");
  await user.click(screen.getByRole("button", { name: "Add" }));
  expect(await screen.findByText("It's empty.")).toBeTruthy();

  await user.clear(screen.getByLabelText("Name"));
  await user.type(screen.getByLabelText("Name"), "Movies");
  await user.click(screen.getByRole("button", { name: "Add" }));
  // It joins the sidebar, and Home waits for its works.
  expect(await screen.findByRole("link", { name: "Movies" })).toBeTruthy();
  expect(await screen.findByRole("heading", { name: "Nothing here yet" })).toBeTruthy();
  const post = sent.filter((s) => s.route === "POST /api/v1/libraries").at(-1);
  expect(post?.body).toEqual({ name: "Movies", kind: "movies", locations: [{ root: "/volume1/Movies" }] });
});

test("members don't see Add a library", async () => {
  const member = { ...me, profile: { ...me.profile, role: "member" } };
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: member }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  start();
  expect(await screen.findByRole("heading", { name: "No libraries yet" })).toBeTruthy();
  expect(screen.getByText(/Ask them to add one/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Add a library" })).toBeNull();
});

const decision = {
  session: "s1",
  copy: "c1",
  method: "remux",
  url: "/api/v1/streams/k3y/file.mp4",
  seekable: true,
  start_ms: 125_000,
  duration_ms: 6_000_000,
  audio: 1,
  quality: {
    chosen: "auto",
    playing: "original",
    offered: [
      { id: "4m", kbps: 4_000, lines: 720 },
      { id: "2m", kbps: 2_000, lines: 480 },
    ],
    server_choice: "original",
  },
  adaptive: false,
  original_only: false,
  reasons: ["container"],
  subtitles: null,
  subtitle_tracks: [],
};

test("a work plays from its page, and its player reports where it is", async () => {
  const direct = { ...decision, method: "direct", reasons: [] };
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l1", name: "Movies", kind: "movies" }] } }),
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        id: "w1",
        kind: "movie",
        title: "Heat",
        year: 1995,
        origin: "provider",
        available: true,
        watched: false,
        library: { id: "l1", name: "Movies", kind: "movies" },
        copies: [{ id: "c1", available: true, audio_tracks: [], subtitle_tracks: [], subtitles: null }],
      },
    }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/works/w1");

  await user.click(await screen.findByRole("button", { name: "Play" }));
  expect(at.current).toBe("/play/w1");
  expect(await screen.findByRole("heading", { name: "Heat" })).toBeTruthy();
  expect(await screen.findByText("Plays as it is.")).toBeTruthy();
  const video = screen.getByLabelText("Player") as HTMLVideoElement;
  await vi.waitFor(() => expect(video.src).toBe(`${location.origin}/api/v1/streams/k3y/file.mp4`));

  const play = sent.find((s) => s.route === "POST /api/v1/play")?.body as {
    work: string;
    device: string;
    profile: { hls: unknown };
    start_ms: number | null;
    copy: string | null;
  };
  expect(play.work).toBe("w1");
  expect(play.device).toMatch(/^[0-9a-f-]{36}$/);
  expect(play.profile).toHaveProperty("hls");
  // Play, with no place to resume, plays from the start, on the copy the server chooses.
  expect(play.start_ms).toBe(0);
  expect(play.copy).toBeNull();

  // Leaving reports a stop, at where it started, as it never played.
  await user.click(screen.getByRole("link", { name: "Back to Heat" }));
  expect(at.current).toBe("/works/w1");
  await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/playback/s1/report")).toBe(true));
  const stop = sent.find((s) => s.route === "POST /api/v1/playback/s1/report");
  expect(stop?.body).toEqual({ position_ms: 125_000, state: "stopped" });
});

test("the player says why a work plays as it does, or doesn't", async () => {
  let answer: ReturnType<Handler> = { status: 200, body: decision };
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => answer,
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
  });
  start("/play/w1");
  expect(await screen.findByText("Streams the file's video and audio as they are.")).toBeTruthy();
  await vi.waitFor(() => expect(hlsLoaded).toEqual([`${location.origin}/api/v1/streams/k3y/file.mp4`]));
  expect(screen.getByText("This browser doesn't open the file's format.")).toBeTruthy();
  cleanup();

  answer = { status: 422, body: { code: "not_playable", message: "No copy of this plays on this device.", details: { reasons: ["video_codec"] } } };
  start("/play/w1");
  expect((await screen.findByRole("alert")).textContent).toBe(
    "No copy of this plays on this device. It can't play in this browser.",
  );
});

test("a work played to its end reports a stop and offers to play again, as it was chosen", async () => {
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, method: "direct", reasons: [] } }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0, copy: "c1", audio: 2 } });
  expect(await screen.findByText("Plays as it is.")).toBeTruthy();
  // What the page chose counts once: a reload plays from the resume point.
  await vi.waitFor(() => expect(at.state).toEqual({ title: "Heat" }));
  const video = screen.getByLabelText("Player") as HTMLVideoElement;
  video.dispatchEvent(new Event("ended"));
  await user.click(await screen.findByRole("button", { name: "Play again" }));
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/playback/s1/report")?.body).toMatchObject({ state: "stopped" }),
  );
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(2));
  const [first, second] = sent.filter((s) => s.route === "POST /api/v1/play").map((s) => s.body);
  expect(first).toMatchObject({ start_ms: 0, copy: "c1", audio: 2 });
  // The audio chosen stays with its copy.
  expect(second).toMatchObject({ copy: "c1", audio: 2 });
});

test("a copy chosen without audio stays when it plays again", async () => {
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, copy: "c2", method: "direct", reasons: [] } }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", copy: "c2" } });
  expect(await screen.findByText("Plays as it is.")).toBeTruthy();
  (screen.getByLabelText("Player") as HTMLVideoElement).dispatchEvent(new Event("ended"));
  await user.click(await screen.findByRole("button", { name: "Play again" }));
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(2));
  const [, second] = sent.filter((s) => s.route === "POST /api/v1/play").map((s) => s.body);
  expect(second).toMatchObject({ copy: "c2", audio: null });
});

test("a stream that fails is asked for again of any copy, though the page named one", async () => {
  let plays = 0;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => {
      plays += 1;
      return { status: 200, body: { ...decision, session: `s${plays}`, method: "direct", reasons: [] } };
    },
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "POST /api/v1/playback/s2/report": () => ({ status: 200, body: {} }),
  });
  // Subtitles chosen on a work's page name their copy.
  start("/play/w1", { state: { title: "Heat", copy: "c1", subtitles: 3 } });
  const first = (await screen.findByLabelText("Player")) as HTMLVideoElement;
  // Once it's set going, it hears its failure.
  await vi.waitFor(() => expect(first.src).not.toBe(""));
  first.dispatchEvent(new Event("error"));
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(2));
  const [asked, again] = sent.filter((s) => s.route === "POST /api/v1/play").map((s) => s.body);
  expect(asked).toMatchObject({ copy: "c1", subtitles: 3 });
  expect(again).toMatchObject({ copy: null, replaces: "s1" });
});

test("played again after it kept failing, any copy may play", async () => {
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, method: "direct", reasons: [] } }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", copy: "c1" } });
  for (let failed = 1; ; failed += 1) {
    const video = (await screen.findByLabelText("Player")) as HTMLVideoElement;
    await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(failed));
    await vi.waitFor(() => expect(video.src).not.toBe(""));
    video.dispatchEvent(new Event("error"));
    if (await screen.findByRole("button", { name: "Play again" }).then(() => true, () => false)) break;
  }
  const before = sent.filter((s) => s.route === "POST /api/v1/play").length;
  await user.click(screen.getByRole("button", { name: "Play again" }));
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(before + 1));
  expect(sent.filter((s) => s.route === "POST /api/v1/play").at(-1)?.body).toMatchObject({ copy: null });
});

test("the quality menu lists what the copy offers, and a pick takes over once its stream is ready", async () => {
  let plays = 0;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => {
      plays += 1;
      if (plays === 1) return { status: 200, body: { ...decision, method: "direct", reasons: [] } };
      return {
        status: 200,
        body: {
          ...decision,
          session: "s2",
          url: "/api/v1/streams/n3w/master.m3u8",
          method: "transcode",
          quality: { ...decision.quality, chosen: "4m", playing: "4m" },
          reasons: ["quality"],
        },
      };
    },
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "POST /api/v1/playback/s2/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/play/w1");
  const menu = (await screen.findByLabelText("Quality")) as HTMLSelectElement;
  expect([...menu.options].map((o) => o.text)).toEqual(["Original", "Automatic · Original", "4 Mbps 720p", "2 Mbps 480p"]);
  expect(menu.value).toBe("auto");
  expect((sent.find((s) => s.route === "POST /api/v1/play")?.body as { quality: unknown }).quality).toBeNull();

  await user.selectOptions(menu, "4m");
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(2));
  const asked = sent.filter((s) => s.route === "POST /api/v1/play")[1]?.body;
  expect(asked).toMatchObject({ quality: "4m", copy: "c1", replaces: "s1", keep_previous: true, start_ms: 125_000 });
  // The new stream loads beside the one playing, which plays on.
  expect((screen.getByLabelText("Player") as HTMLVideoElement).src).toBe(`${location.origin}/api/v1/streams/k3y/file.mp4`);
  const beside = [...document.querySelectorAll("video")].find((v) => v.getAttribute("aria-hidden") === "true")!;
  beside.dispatchEvent(new Event("canplay"));
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(1));
  expect(screen.getByText("A lower quality was chosen.")).toBeTruthy();
  expect((screen.getByLabelText("Quality") as HTMLSelectElement).value).toBe("4m");
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/playback/s1/report")?.body).toMatchObject({ state: "stopped" }),
  );
});

test("a step of Automatic in a report's answer plays again at Automatic, and says it went down", async () => {
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, method: "direct", reasons: [] } }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { change: { quality: "4m", reason: "network" } } }),
  });
  start("/play/w1");
  await screen.findByLabelText("Quality");
  screen.getByLabelText("Player").dispatchEvent(new Event("playing"));
  expect(await screen.findByText("Quality lowered to 4 Mbps 720p.")).toBeTruthy();
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(2));
  expect(sent.filter((s) => s.route === "POST /api/v1/play")[1]?.body).toMatchObject({
    quality: "auto",
    replaces: "s1",
    keep_previous: true,
  });
});

test("a stream that takes over mid-watch plays on muted where the browser refuses sound, the first waits", async () => {
  let plays = 0;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => {
      plays += 1;
      return { status: 200, body: { ...decision, session: `s${plays}`, method: "direct", reasons: [] } };
    },
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "POST /api/v1/playback/s2/report": () => ({ status: 200, body: {} }),
  });
  // Safari: no sound without a gesture.
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(function (this: HTMLMediaElement) {
    return this.muted ? Promise.resolve() : Promise.reject(new DOMException("No gesture", "NotAllowedError"));
  });
  start("/play/w1");
  const first = (await screen.findByLabelText("Player")) as HTMLVideoElement;
  await Promise.resolve();
  expect(first.muted).toBe(false);
  expect(screen.getByRole("status").textContent).toBe("");
  // The stream fails, and is asked for again replacing it.
  first.dispatchEvent(new Event("error"));
  expect(await screen.findByText("The sound was turned off to play on: turn it on in the player.")).toBeTruthy();
  expect((screen.getByLabelText("Player") as HTMLVideoElement).muted).toBe(true);
  vi.restoreAllMocks();
});

test("the subtitles menu lists the copy's tracks, and text chosen comes beside the stream", async () => {
  const tracks = [
    { id: 2, codec: "subrip", language: "eng", title: null, forced: false, default: false, hearing_impaired: true, picture: false, external: false },
    { id: 3, codec: "hdmv_pgs_subtitle", language: "fre", title: null, forced: true, default: false, hearing_impaired: false, picture: true, external: false },
  ];
  let plays = 0;
  // jsdom has no text tracks: one that says what it's given.
  const cues: string[] = [];
  const track = { mode: "disabled", addCue: (cue: { text: string }) => cues.push(cue.text) };
  HTMLMediaElement.prototype.addTextTrack = vi.fn(() => track as unknown as TextTrack);
  vi.stubGlobal(
    "VTTCue",
    class {
      constructor(
        readonly startTime: number,
        readonly endTime: number,
        readonly text: string,
      ) {}
    },
  );
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => {
      plays += 1;
      if (plays === 1) return { status: 200, body: { ...decision, method: "direct", reasons: [], subtitle_tracks: tracks } };
      return {
        status: 200,
        body: {
          ...decision,
          session: "s2",
          url: "/api/v1/streams/n3w/file.mp4",
          method: "direct",
          reasons: [],
          subtitle_tracks: tracks,
          subtitles: { track: 2, delivery: "beside", url: "/api/v1/streams/n3w/subtitles.vtt" },
        },
      };
    },
    "GET /api/v1/streams/n3w/subtitles.vtt": () => ({
      status: 200,
      raw: "WEBVTT\n\n00:00:01.000 --> 00:00:02.500\nHello\n\n00:03.000 --> 00:04.000 align:start\n<i>there</i>\n",
      headers: { "Content-Type": "text/vtt", "X-Bosh-Complete": "1" },
    }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "POST /api/v1/playback/s2/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/play/w1");
  const menu = (await screen.findByLabelText("Subtitles")) as HTMLSelectElement;
  expect([...menu.options].map((o) => o.text)).toEqual(["Off", "English · SDH", "French · Forced"]);
  expect(menu.value).toBe("off");
  expect(sent.find((s) => s.route === "POST /api/v1/play")?.body).not.toHaveProperty("subtitles");

  await user.selectOptions(menu, "2");
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(2));
  expect(sent.filter((s) => s.route === "POST /api/v1/play")[1]?.body).toMatchObject({
    subtitles: 2,
    replaces: "s1",
    keep_previous: true,
    copy: "c1",
  });
  const beside = [...document.querySelectorAll("video")].find((v) => v.getAttribute("aria-hidden") === "true")!;
  beside.dispatchEvent(new Event("canplay"));
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(1));
  await vi.waitFor(() => expect(cues).toEqual(["Hello", "<i>there</i>"]));
  expect(track.mode).toBe("showing");
  expect((screen.getByLabelText("Subtitles") as HTMLSelectElement).value).toBe("2");

  // A quality changed later keeps the track picked.
  await user.selectOptions(screen.getByLabelText("Quality"), "4m");
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(3));
  expect(sent.filter((s) => s.route === "POST /api/v1/play")[2]?.body).toMatchObject({ quality: "4m", subtitles: 2 });
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  delete (HTMLMediaElement.prototype as { addTextTrack?: unknown }).addTextTrack;
});

test("subtitles the server refused aren't asked for again", async () => {
  const tracks = [{ id: 2, codec: "subrip", language: "eng", title: null, forced: false, default: false, hearing_impaired: false, picture: false, external: false }];
  let plays = 0;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => {
      plays += 1;
      if (plays === 2) return { status: 429, body: { code: "too_many", message: "The transcoder is busy." } };
      return { status: 200, body: { ...decision, session: `s${plays}`, method: "direct", reasons: [], subtitle_tracks: tracks } };
    },
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/play/w1");
  const menu = (await screen.findByLabelText("Subtitles")) as HTMLSelectElement;
  await user.selectOptions(menu, "2");
  await screen.findByText(/That can't change now/);
  expect((screen.getByLabelText("Subtitles") as HTMLSelectElement).value).toBe("off");

  await user.selectOptions(screen.getByLabelText("Quality"), "4m");
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(3));
  expect(sent.filter((s) => s.route === "POST /api/v1/play")[2]?.body).not.toHaveProperty("subtitles");
});

test("subtitles the server left out aren't asked for again", async () => {
  const tracks = [{ id: 5, codec: "hdmv_pgs_subtitle", language: "eng", title: null, forced: false, default: false, hearing_impaired: false, picture: true, external: false }];
  let plays = 0;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "POST /api/v1/play": () => {
      plays += 1;
      const reasons = plays === 2 ? ["subtitles_left_out"] : [];
      return { status: 200, body: { ...decision, session: `s${plays}`, method: "direct", reasons, subtitle_tracks: tracks } };
    },
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "POST /api/v1/playback/s2/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/play/w1");
  await user.selectOptions(await screen.findByLabelText("Subtitles"), "5");
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(2));
  const beside = [...document.querySelectorAll("video")].find((v) => v.getAttribute("aria-hidden") === "true")!;
  beside.dispatchEvent(new Event("canplay"));
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(1));
  expect((screen.getByLabelText("Subtitles") as HTMLSelectElement).value).toBe("off");

  await user.selectOptions(screen.getByLabelText("Quality"), "4m");
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(3));
  expect(sent.filter((s) => s.route === "POST /api/v1/play")[2]?.body).not.toHaveProperty("subtitles");
});
