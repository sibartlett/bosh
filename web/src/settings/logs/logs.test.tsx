import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../../ahead";
import { forgetShellShown } from "../../shell/Shell";
import { setTvMode, startTv, stopTv } from "../../shell/tv";
import { at, me, serve, start, type Handler } from "../../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

const ago = (minutes: number) => new Date(Date.now() - minutes * 60e3).toISOString();
const REQUEST = "0d4c2f5e-8a61-4b1e-9f2a-3c7d5e6f7a8b";

function line(n: number, more: Record<string, unknown> = {}) {
  return {
    at: `0000000000000001-${n * 100}`,
    log: "server",
    time: ago(30 - n),
    level: "info",
    area: "scan",
    message: `Line ${n}`,
    fields: {},
    ...more,
  };
}

const lines = [
  line(1),
  line(2, { level: "warn", message: "The folder took long to read", fields: { path: "/media/films" } }),
  line(3, {
    level: "error",
    area: "playback",
    message: "The stream stopped",
    request: REQUEST,
    route: "GET /api/v1/x",
  }),
];

function page(more: Record<string, unknown> = {}) {
  return {
    lines,
    earlier: null,
    end: "0000000000000001-400",
    reaches: ago(600),
    counts: { errors: 1, warnings: 1, all: 3 },
    file: "logs/bosh.log",
    exists: true,
    transcoder_connected: true,
    ...more,
  };
}

function signedIn(more: Record<string, Handler> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/order": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/server/logs": () => ({ status: 200, body: page() }),
    "GET /api/v1/server/logs/levels": () => ({ status: 200, body: { configured: "info", raised: [] } }),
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
  // Where focus was in one test isn't where the next starts.
  stopTv();
});

test("the log reads oldest first, with its errors and warnings as shortcuts", async () => {
  const sent = signedIn();
  start("/settings/logs");
  const list = await screen.findByRole("region", { name: "Log lines" });
  const rows = await within(list).findAllByRole("button", { expanded: false });
  expect(rows.map((r) => r.textContent)).toEqual([
    expect.stringContaining("Line 1"),
    expect.stringContaining("The folder took long to read"),
    expect.stringContaining("The stream stopped"),
  ]);
  expect(screen.getByText("Following new lines")).toBeTruthy();
  const asked = sent.filter((s) => s.route === "GET /api/v1/server/logs");
  expect(asked).toHaveLength(1);
  await userEvent.click(screen.getByRole("button", { name: /1 error/ }));
  await waitFor(() => expect((screen.getByLabelText("Level") as HTMLSelectElement).value).toBe("error"));
});

test("a level asks the server for it, and nothing matching says so", async () => {
  const urls: URL[] = [];
  signedIn({
    "GET /api/v1/server/logs": (_, url) => {
      urls.push(url!);
      return url!.searchParams.get("level") === "error"
        ? { status: 200, body: page({ lines: [], counts: undefined }) }
        : { status: 200, body: page() };
    },
  });
  start("/settings/logs");
  await screen.findByText("Line 1");
  await userEvent.selectOptions(screen.getByLabelText("Level"), "error");
  expect(await screen.findByText("No errors in the last hour.")).toBeTruthy();
  expect(urls.at(-1)?.searchParams.get("log")).toBe("server");
  expect(urls.at(-1)?.searchParams.get("since")).toBeTruthy();
});

test("a line opens to its request's lines from both logs", async () => {
  signedIn({
    [`GET /api/v1/server/logs/requests/${REQUEST}`]: () => ({
      status: 200,
      body: {
        lines: [
          lines[2],
          { ...lines[2], at: "00000000000000a2-10", log: "transcoder", area: "streams", message: "Ffmpeg quit" },
        ],
        server_reaches: ago(600),
        transcoder_reaches: ago(600),
      },
    }),
  });
  start("/settings/logs");
  await userEvent.click(await screen.findByRole("button", { name: /The stream stopped/ }));
  await userEvent.click(screen.getByRole("link", { name: "All this request's lines" }));
  expect(at.current).toBe(`/settings/logs/request/${REQUEST}`);
  expect(await screen.findByRole("heading", { level: 1, name: "One request" })).toBeTruthy();
  expect(await screen.findByText("Ended in an error")).toBeTruthy();
  expect(screen.getByText("Ffmpeg quit")).toBeTruthy();
});

test("pasting a request id into Find opens its lines", async () => {
  signedIn({
    [`GET /api/v1/server/logs/requests/${REQUEST}`]: () => ({
      status: 200,
      body: { lines: [], server_reaches: ago(600), transcoder_reaches: null },
    }),
  });
  start("/settings/logs");
  await screen.findByText("Line 1");
  await userEvent.click(screen.getByLabelText("Find"));
  await userEvent.paste(REQUEST);
  expect(await screen.findByText(/No lines carry the request id/)).toBeTruthy();
  expect(at.current).toBe(`/settings/logs/request/${REQUEST}`);
});

test("logging more detail raises an area for an hour, and goes back", async () => {
  let raised: unknown[] = [];
  const sent = signedIn({
    "GET /api/v1/server/logs/levels": () => ({ status: 200, body: { configured: "info", raised } }),
    "POST /api/v1/server/logs/levels": (body) => {
      raised = [{ ...(body as object), until: new Date(Date.now() + 3600e3).toISOString() }];
      return { status: 200, body: { configured: "info", raised } };
    },
    "DELETE /api/v1/server/logs/levels": () => {
      raised = [];
      return { status: 200, body: { configured: "info", raised } };
    },
  });
  start("/settings/logs");
  await screen.findByText("Line 1");
  await userEvent.click(screen.getByRole("button", { name: "Log more detail…" }));
  const dialog = await screen.findByRole("dialog");
  await userEvent.click(within(dialog).getByRole("button", { name: /Log more until/ }));
  expect(sent.find((s) => s.route === "POST /api/v1/server/logs/levels")?.body).toEqual({
    log: "server",
    area: "scan",
    level: "debug",
  });
  expect(await screen.findByText(/is writing debug lines until/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Back to info now" }));
  expect(await screen.findByText("Scan is back to info.")).toBeTruthy();
});

test("the transcoder's log says when it isn't connected", async () => {
  signedIn({
    "GET /api/v1/server/logs": (_, url) => ({
      status: 200,
      body: page(url!.searchParams.get("log") === "transcoder" ? { transcoder_connected: false } : {}),
    }),
  });
  start("/settings/logs/transcoder");
  expect(await screen.findByText(/The transcoder isn't connected, since/)).toBeTruthy();
  expect(screen.getByText("Waiting for the transcoder")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to Playback" })).toBeTruthy();
});

test("copying the lines copies the server's text, with placeholders", async () => {
  const writeText = vi.fn(() => Promise.resolve());
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  signedIn({
    "GET /api/v1/server/logs": (_, url) =>
      url!.searchParams.get("as") === "support"
        ? { status: 200, raw: "2026-12-02 10:12:03.123 INFO  scan Line 1", headers: { "Content-Type": "text/plain" } }
        : { status: 200, body: page() },
  });
  start("/settings/logs");
  await screen.findByText("Line 1");
  await userEvent.click(screen.getByRole("button", { name: "Copy 3 lines" }));
  await waitFor(() => expect(writeText).toHaveBeenCalledWith("2026-12-02 10:12:03.123 INFO  scan Line 1"));
  // Shown where Copy was, and said in the live region a frame later: the
  // same words twice, once each.
  await waitFor(() => expect(screen.getAllByText(/as a support bundle has them/)).toHaveLength(2));
  const said = screen.getAllByRole("status").filter((s) => /as a support bundle has them/.test(s.textContent ?? ""));
  expect(said).toHaveLength(1);
});

test("an opened line from an address says where it is, with the list's credit", async () => {
  const dbip = { text: "IP Geolocation by DB-IP", link: "https://db-ip.com" };
  const from = line(4, {
    area: "auth",
    message: "A sign-in failed",
    fields: { address: "203.0.113.42" },
    place: { kind: "country", country: "PT", places_by: dbip },
  });
  signedIn({ "GET /api/v1/server/logs": () => ({ status: 200, body: page({ lines: [...lines, from] }) }) });
  start("/settings/logs");
  expect(screen.queryByText("Portugal")).toBeNull();
  await userEvent.click(await screen.findByRole("button", { name: /A sign-in failed/ }));
  const place = await screen.findByText("Portugal");
  expect(place.previousElementSibling?.textContent).toBe("Place");
  expect(screen.getByRole("link", { name: "IP Geolocation by DB-IP" }).getAttribute("href")).toBe("https://db-ip.com");
});

test("on a TV, Logs opens on its link in the list, following, and stops once someone moves up through the lines", async () => {
  // jsdom lays nothing out: each control is drawn in a row of its own, down the page.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const all = [...document.querySelectorAll("a, button, input, select, h1, .lg-scroll")];
    const at = all.indexOf(this);
    return at < 0 ? new DOMRect(0, 0, 900, 700) : new DOMRect(this.closest("[data-tv=list]") ? 0 : 300, at * 10, 80, 8);
  });
  vi.spyOn(HTMLElement.prototype, "offsetParent", "get").mockReturnValue(document.body);
  const scrolledTo: unknown[] = [];
  // A line cut at the edge scrolls into view.
  HTMLElement.prototype.scrollIntoView = function (to) {
    scrolledTo.push(to);
    this.closest(".lg-scroll")?.dispatchEvent(new Event("scroll"));
  };
  startTv();
  setTvMode(true);
  try {
    signedIn();
    start("/settings/logs");
    const newest = await screen.findByRole("button", { name: /The stream stopped/ });
    const list = document.querySelector<HTMLElement>("[data-tv=list]")!;
    await waitFor(() => expect(document.activeElement).toBe(within(list).getByRole("link", { name: "Logs" })));
    expect(screen.getByText("Following new lines")).toBeTruthy();
    // Down from the bar into the lines: the newest, though an older one is nearer.
    screen.getByRole("button", { name: /1 warning/ }).focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(newest);
    // The page stays where it is: the lines' area fits the screen.
    expect(scrolledTo.at(-1)).toMatchObject({ block: "nearest" });
    expect(screen.getByText("Following new lines")).toBeTruthy();
    // Into the newest line's own details and back: still the newest.
    await userEvent.keyboard("{Enter}{ArrowDown}");
    expect(document.activeElement).not.toBe(newest);
    await userEvent.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(newest);
    expect(screen.getByText("Following new lines")).toBeTruthy();
    await userEvent.keyboard("{ArrowUp}");
    expect(document.activeElement?.textContent).toContain("The folder took long to read");
    expect(screen.getByText("Reading earlier lines")).toBeTruthy();
  } finally {
    localStorage.removeItem("bosh-tv");
    // @ts-expect-error -- jsdom has none: the fake, gone again.
    delete HTMLElement.prototype.scrollIntoView;
    vi.restoreAllMocks();
  }
});

test("Load earlier lines leaves focus on the nearest line it brought", async () => {
  const more = [
    { lines: [line(-3), line(-2)], earlier: "0000000000000001-50" },
    { lines: [], earlier: null },
  ];
  signedIn({
    "GET /api/v1/server/logs": (_, url) => ({
      status: 200,
      body: url.searchParams.has("before") ? page(more.shift()) : page({ earlier: "0000000000000001-100" }),
    }),
  });
  start("/settings/logs");
  const load = await screen.findByRole("button", { name: "Load earlier lines" });
  await userEvent.click(load);
  const nearest = await screen.findByRole("button", { name: /Line -2/ });
  expect(document.activeElement).toBe(nearest);
  // Following no more, which would take the line out of sight.
  expect(screen.queryByText("Following new lines")).toBeNull();
  // It brings none, and goes: the first line there is.
  await userEvent.click(screen.getByRole("button", { name: "Load earlier lines" }));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /Line -3/ })));
  expect(screen.queryByRole("button", { name: "Load earlier lines" })).toBeNull();
});

test("Load earlier lines that finds none, with none shown, gives focus to what else can be done", async () => {
  signedIn({
    "GET /api/v1/server/logs": (_, url) => ({
      status: 200,
      body: page({ lines: [], earlier: url.searchParams.has("before") ? null : "0000000000000001-100" }),
    }),
  });
  start("/settings/logs");
  await userEvent.click(await screen.findByRole("button", { name: "Load earlier lines" }));
  await waitFor(() => expect(document.querySelector(".lg-none button")).toBeTruthy());
  expect(document.activeElement).toBe(document.querySelector(".lg-none button"));
});

test("on a small TV the newest line stays above the screen's foot until the lines are read", async () => {
  // Under the filters, 442 down a screen 540 tall: 74 of the lines' 240 are above its foot, less the page's own 24.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (this.matches(".lg-pane")) return new DOMRect(300, 442, 600, 240);
    return new DOMRect(0, 0, 900, 500);
  });
  vi.spyOn(HTMLElement.prototype, "offsetParent", "get").mockReturnValue(document.body);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(240);
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockReturnValue(1000);
  let tall = 68;
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(() => tall);
  vi.stubGlobal("innerHeight", 540);
  HTMLElement.prototype.scrollIntoView = vi.fn();
  startTv();
  setTvMode(true);
  // Lines of today: another day's have its heading over them, which would take room too.
  vi.useFakeTimers({ toFake: ["Date"], now: new Date(2026, 0, 15, 12) });
  const today = page({ lines: lines.map((l) => ({ ...l, time: new Date().toISOString() })) });
  try {
    signedIn({ "GET /api/v1/server/logs": () => ({ status: 200, body: today }) });
    start("/settings/logs");
    const newest = await screen.findByRole("button", { name: /The stream stopped/ });
    const lines = newest.closest<HTMLElement>(".lg-scroll")!;
    expect(newest.closest<HTMLElement>(".lg-pane")!.style.height).toBe("240px");
    expect(lines.style.paddingBottom).toBe("150px");
    // One too long for that shows its start.
    tall = 113;
    act(() => void window.dispatchEvent(new Event("resize")));
    expect(lines.style.paddingBottom).toBe("127px");
    // One taller than the lines' area, as a scan's is here, makes the area as tall.
    tall = 300;
    act(() => void window.dispatchEvent(new Event("resize")));
    expect(newest.closest<HTMLElement>(".lg-pane")!.style.height).toBe("302px");
    tall = 113;
    act(() => void window.dispatchEvent(new Event("resize")));
    expect(newest.closest<HTMLElement>(".lg-pane")!.style.height).toBe("240px");
    expect(lines.style.paddingBottom).toBe("127px");
    // Being read, they have all their room.
    // As a controller's: jsdom guesses which focus shows from the last key.
    document.documentElement.toggleAttribute("data-pad-focus", true);
    act(() => newest.focus());
    expect(lines.style.paddingBottom).toBe("");
    act(() => document.querySelector<HTMLElement>("[data-tv=list] a[aria-current]")!.focus());
    expect(lines.style.paddingBottom).toBe("127px");
    // A desktop's short window scrolls to the lines.
    act(() => setTvMode(false));
    expect(lines.style.paddingBottom).toBe("");
  } finally {
    vi.useRealTimers();
    document.documentElement.removeAttribute("data-pad-focus");
    localStorage.removeItem("bosh-tv");
    // @ts-expect-error -- jsdom has none: the fake, gone again.
    delete HTMLElement.prototype.scrollIntoView;
    vi.restoreAllMocks();
  }
});

test("a bar over the page takes its height from the lines' area, and the lines being read stay where they are (#491)", async () => {
  let bar = 0;
  let line = 0;
  const resized: (() => void)[] = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private changed: () => void) {}
      observe(el: Element) {
        if (el.matches("[data-tv=bar]")) resized.push(this.changed);
      }
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (this: HTMLElement) {
    return this.matches("[role=status][data-tv=bar]") ? bar : 0;
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (this.matches(".lg-pane, .lg-scroll")) return new DOMRect(0, 200 + bar, 600, 500);
    return this.matches(".lg-row") ? new DOMRect(0, line + bar, 600, 40) : new DOMRect();
  });
  const intoView = vi.fn();
  HTMLElement.prototype.scrollIntoView = intoView;
  // @ts-expect-error -- jsdom has none: the fake, gone again.
  onTestFinished(() => void delete HTMLElement.prototype.scrollIntoView);
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockReturnValue(3000);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(500);
  onTestFinished(() => void vi.restoreAllMocks());
  vi.stubGlobal("innerHeight", 900);
  const shown = (height: number) => {
    bar = height;
    act(() => resized.forEach((changed) => changed()));
  };
  signedIn();
  start("/settings/logs");
  const newest = await screen.findByRole("button", { name: /The stream stopped/ });
  const lines = newest.closest<HTMLElement>(".lg-scroll")!;
  const pane = newest.closest<HTMLElement>(".lg-pane")!;
  expect(pane.style.height).toBe("676px");
  shown(50);
  expect(pane.style.height).toBe("626px");
  // Following: on the newest still.
  expect(lines.scrollTop).toBe(3000);
  // Reading earlier lines, they keep their place on the screen.
  await new Promise(requestAnimationFrame);
  lines.scrollTop = 1000;
  fireEvent.scroll(lines);
  expect(await screen.findByText("Reading earlier lines")).toBeTruthy();
  shown(0);
  expect([pane.style.height, lines.scrollTop]).toEqual(["676px", 950]);
  // One with focus at the area's top would be pushed out of sight: it comes down with the area.
  act(() => newest.focus());
  line = 200;
  intoView.mockClear();
  shown(50);
  expect([pane.style.height, lines.scrollTop]).toEqual(["626px", 1000]);
  expect(intoView.mock.contexts).toEqual([newest]);
  // One scrolled out of sight already, above or below, stays there.
  for (const there of [120, 720]) {
    shown(0);
    line = there;
    intoView.mockClear();
    shown(50);
    expect(intoView).not.toHaveBeenCalled();
  }
});
