import { focusManager, onlineManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, screen, within, render, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { MemoryRouter } from "react-router";
import { FRESH_FOR } from "../queries";
import { pages } from "../ahead";
import { OfflineSwitch } from "../offline/OfflinePage";
import { App } from "../App";
import { Failure, retry } from "../api";
import { i18n } from "../i18n";
import { held } from "../forms/testing";
import {
  ARABIC,
  at,
  events,
  HEBREW,
  leftToRight,
  me,
  noConnection,
  serve,
  settled,
  start,
  type Route,
  UNREACHABLE,
} from "../testing";
import { CHANGED as DOWNLOADS_CHANGED } from "../downloads/collector";
import { forgetPageVersion } from "./serverReach";
import { forgetShellShown } from "./Shell";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.activity(), pages.settings()]);

/** Whether this device collects the profile's downloads. */
const keeping = vi.hoisted(() => ({ on: false }));
vi.mock("../downloads/access", async (original) => {
  const real = await original<typeof import("../downloads/access")>();
  return { ...real, useCollects: () => keeping.on };
});
vi.mock("../downloads/collector", async (original) => {
  const real = await original<typeof import("../downloads/collector")>();
  return { ...real, startCollecting: () => () => undefined };
});

const library = { id: "l1", name: "Movies", kind: "movies" };

function signedIn(more: Record<string, Route> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [library] } }),
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    ...more,
  });
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
  onlineManager.setOnline(true);
  focusManager.setFocused(undefined);
  forgetPageVersion();
  forgetShellShown();
  keeping.on = false;
  delete document.documentElement.dataset.theme;
  vi.useRealTimers();
  vi.restoreAllMocks();
});

test.each([
  ["/", true, null, "idle"],
  ["/", true, null, "failed refresh"],
  ["/", false, null, "never"],
  // An older build's worker, or this one's: it can't tell which files that has.
  ["/", true, {}, "idle"],
  ["/libraries/l1", true, {}, "now"],
  ["/settings/backups", true, null, "never"],
  ["/libraries/l1", true, null, "now"],
] as const)("preparing Downloads at %s (collects %s, controller %j) %s", async (path, collects, controller, when) => {
  keeping.on = collects;
  Object.defineProperty(navigator, "serviceWorker", {
    configurable: true,
    value: Object.assign(new EventTarget(), { controller }),
  });
  onTestFinished(() => void Reflect.deleteProperty(navigator, "serviceWorker"));
  const load = vi.spyOn(pages, "downloads").mockImplementation(() => new Promise(() => {}));
  const idle = vi.fn((_run: () => void) => 1);
  vi.stubGlobal("requestIdleCallback", idle);
  vi.stubGlobal("cancelIdleCallback", vi.fn());
  const first = held();
  const refresh = when === "failed refresh" ? held() : null;
  const sent = signedIn({
    ...(refresh && {
      "GET /api/v1/libraries": async (body, url) => (refresh.answered() ? { status: 503 } : refresh.route(body, url)),
    }),
    "GET /api/v1/home": first.route,
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1" } }),
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: FRESH_FOR } } });
  if (refresh) client.setQueryData(["libraries"], { items: [library] }, { updatedAt: 1 });
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[path]}>
        <OfflineSwitch initial={false}>
          <App />
        </OfflineSwitch>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  await screen.findByRole("link", { name: "Skip to content" });
  if (path === "/") await first.sent();
  if (refresh) {
    // Fail the shared read once Home and the shell are both listening. A later
    // subscriber can start another read if the first one already failed.
    await refresh.answer({ status: 503 });
    await waitFor(() => expect(client.getQueryState(["libraries"])?.status).toBe("error"));
  }
  expect(idle).not.toHaveBeenCalled();
  expect(load).toHaveBeenCalledTimes(when === "now" ? 1 : 0);
  if (path === "/") {
    const reads = sent.map((s) => s.route);
    for (const route of ["GET /api/v1/home", "GET /api/v1/libraries", "GET /api/v1/server"])
      expect(reads.filter((read) => read === route)).toHaveLength(1);
    expect(reads.indexOf("GET /api/v1/home")).toBeLessThan(reads.indexOf("GET /api/v1/notifications"));
    // Once Home renders, its children may retry a failed refresh.
    await first.answer({ status: 200, body: { rows: [] } });
    await settled(client);
    expect(idle).toHaveBeenCalledTimes(when === "never" ? 0 : 1);
    expect(load).not.toHaveBeenCalled();
    if (when === "idle") {
      const run = idle.mock.calls[0]![0];
      const connected = vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
      run();
      expect(load).not.toHaveBeenCalled();
      connected.mockRestore();
      run();
      expect(load).toHaveBeenCalledOnce();
    }
  }
});

test("the shell leads to Home, the libraries and Settings, and the page takes focus after moving", async () => {
  signedIn();
  const user = userEvent.setup();
  start("/", { strict: true });
  const nav = await screen.findByRole("navigation", { name: "Main navigation" });
  // The first page keeps the browser's focus.
  expect(document.activeElement).toBe(document.body);
  expect(window.scrollTo).not.toHaveBeenCalled();
  expect(within(nav).getByRole("link", { name: "Home" }).getAttribute("aria-current")).toBe("page");
  expect(screen.getByRole("link", { name: "Settings" }).getAttribute("href")).toBe("/settings");
  expect(screen.getByRole("link", { name: "Skip to content" }).getAttribute("href")).toBe("#content");

  // A library opens on Recommended.
  await user.click(await within(nav).findByRole("link", { name: "Movies" }));
  expect(at.current).toBe("/libraries/l1/recommended");
  expect(within(nav).getByRole("link", { name: "Movies" }).getAttribute("aria-current")).toBe("page");
  expect(document.activeElement?.id).toBe("content");
  expect(window.scrollTo).toHaveBeenCalledWith(0, 0);
});

test("an administrator's sidebar has Activity above Settings, with what's playing; a member's doesn't", async () => {
  signedIn({ "GET /api/v1/activity/sessions/count": () => ({ status: 200, body: { count: 2 } }) });
  const user = userEvent.setup();
  start("/");
  const activity = await screen.findByRole("link", { name: /^Activity/ });
  expect(activity.getAttribute("href")).toBe("/activity");
  expect(await within(activity).findByText("2 playing")).toBeTruthy();
  expect(activity.compareDocumentPosition(screen.getByRole("link", { name: "Settings" }))).toBe(
    Node.DOCUMENT_POSITION_FOLLOWING,
  );
  await user.click(activity);
  expect(at.current).toBe("/activity");
  expect(activity.getAttribute("aria-current")).toBe("page");
  cleanup();

  signedIn({
    "GET /api/v1/me": () => ({ status: 200, body: { ...me, profile: { ...me.profile, role: "member" } } }),
  });
  start("/");
  await screen.findByRole("link", { name: "Settings" });
  expect(screen.queryByRole("link", { name: /^Activity/ })).toBeNull();
});

test("selecting a sidebar destination with the remote keeps focus on its link", async () => {
  signedIn();
  const user = userEvent.setup();
  document.documentElement.classList.add("tv");
  try {
    start("/");
    const nav = await screen.findByRole("navigation", { name: "Main navigation" });
    const movies = await within(nav).findByRole("link", { name: "Movies" });
    movies.focus();
    await user.keyboard("{Enter}");
    expect(at.current).toBe("/libraries/l1/recommended");
    expect(window.scrollTo).toHaveBeenCalledWith(0, 0);
    expect(document.activeElement).toBe(movies);
    // A click without native focus, as in WebKit.
    const home = within(nav).getByRole("link", { name: "Home" });
    fireEvent.click(home);
    expect(at.current).toBe("/");
    expect(document.activeElement).toBe(home);
  } finally {
    document.documentElement.classList.remove("tv");
  }
});

test("/ goes to search from anywhere but a field", async () => {
  signedIn();
  const user = userEvent.setup();
  start();
  const field = await screen.findByLabelText("Search");
  await user.keyboard("/");
  expect(document.activeElement).toBe(field);
  // Typed into the field, it's a letter.
  await user.keyboard("/");
  expect((field as HTMLInputElement).value).toBe("/");
});

test("the search field keeps what's typed, and follows the address when it changes elsewhere", async () => {
  signedIn({ "GET /api/v1/search": () => ({ status: 200, body: { titles: [] } }) });
  const user = userEvent.setup();
  start();
  const field = (await screen.findByLabelText("Search")) as HTMLInputElement;
  await user.type(field, "heat ");
  expect(field.value).toBe("heat ");
  expect(at.current).toBe("/search?q=heat%20");
  // Going Home clears it.
  const nav = screen.getByRole("navigation", { name: "Main navigation" });
  await user.click(within(nav).getByRole("link", { name: "Home" }));
  expect(field.value).toBe("");
  act(() => at.go(-1));
  await vi.waitFor(() => expect(field.value).toBe("heat "));
});

test("burst typing creates one search history entry and Back clears the field", async () => {
  signedIn({ "GET /api/v1/search": () => ({ status: 200, body: { titles: [] } }) });
  start();
  const field = (await screen.findByLabelText("Search")) as HTMLInputElement;
  act(() => {
    for (const value of ["s", "si", "sin", "sintel"]) fireEvent.change(field, { target: { value } });
  });
  await vi.waitFor(() => expect(at.current).toBe("/search?q=sintel"));
  expect(field.value).toBe("sintel");
  act(() => at.go(-1));
  await vi.waitFor(() => expect(at.current).toBe("/"));
  expect(field.value).toBe("");
});

test("the phone bar links straight to My List and opens a picker for libraries", async () => {
  signedIn();
  const user = userEvent.setup();
  start();
  const bar = within(await screen.findByRole("navigation", { name: "Main navigation on phones" }));
  expect(bar.getByRole("link", { name: "My List" }).getAttribute("href")).toBe("/my-list");
  const libraries = bar.getByRole("button", { name: "Libraries" });
  await user.click(libraries);
  const picker = within(screen.getByRole("dialog", { name: "Libraries" }));
  expect(picker.queryByRole("link", { name: "My List" })).toBeNull();
  await user.click(await picker.findByRole("link", { name: "Movies" }));
  expect(at.current).toBe("/libraries/l1/recommended");
  expect(libraries.getAttribute("aria-current")).toBe("location");
  expect(screen.queryByRole("dialog", { name: "Libraries" })).toBeNull();
});

test("signing out from the user menu goes to signing in", async () => {
  let out = false;
  signedIn({
    "POST /api/v1/auth/sign-out": () => {
      out = true;
      return { status: 204 };
    },
  });
  const user = userEvent.setup();
  start();
  await user.click(await screen.findByRole("button", { name: "User menu for Sam" }));
  await user.click(screen.getByRole("button", { name: "Sign out" }));
  await vi.waitFor(() => expect(at.current).toBe("/sign-in"));
  expect(out).toBe(true);
});

test("Sign out keeps focus while it works, and once it couldn't", async () => {
  let answer = () => {};
  const waits = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "POST /api/v1/auth/sign-out": async () => {
      await waits;
      return { status: 500, body: { code: "internal", message: "Something went wrong." } };
    },
  });
  const user = userEvent.setup();
  start();
  await user.click(await screen.findByRole("button", { name: "User menu for Sam" }));
  await user.click(screen.getByRole("button", { name: "Sign out" }));
  const busy = await screen.findByRole<HTMLButtonElement>("button", { name: "Signing out…" });
  expect(busy.disabled).toBe(false);
  expect(document.activeElement).toBe(busy);
  answer();
  expect(await screen.findByText("Something went wrong.")).toBeTruthy();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Sign out" }));
});

test("with no connection, Sign out says so, and leaves this browser's notifications on", async () => {
  const unsubscribe = vi.fn(async () => true);
  vi.stubGlobal("PushManager", class {});
  vi.stubGlobal("Notification", { permission: "granted" });
  const registration = { pushManager: { getSubscription: async () => ({ unsubscribe }) } };
  const serviceWorker = {
    getRegistration: async () => registration,
    addEventListener: () => {},
    removeEventListener: () => {},
  };
  Object.defineProperty(navigator, "serviceWorker", { configurable: true, value: serviceWorker });
  onTestFinished(() => void Reflect.deleteProperty(navigator, "serviceWorker"));
  localStorage.setItem("bosh.downloads.push", "on");
  signedIn({ "POST /api/v1/auth/sign-out": () => ({ status: 204 }) });
  const { client } = start();
  await userEvent.click(await screen.findByRole("button", { name: "User menu for Sam" }));
  noConnection(client);
  await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  expect(unsubscribe).not.toHaveBeenCalled();
});

test("a local server answering while the browser still says offline unpauses the session check", async () => {
  signedIn({ "GET /api/v1/server": () => ({ status: 200, body: { version: "1" } }) });
  onlineManager.setOnline(false);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={["/downloads"]}>
        <OfflineSwitch initial>
          <App />
        </OfflineSwitch>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  expect(await screen.findByRole("link", { name: "Skip to content" })).toBeTruthy();
});

test.each(["/libraries/l1", "/settings/backups"])("switches in place except during restore at %s", async (path) => {
  keeping.on = true;
  let down = false;
  const sent = signedIn({
    "GET /api/v1/server": () => (down ? { status: 502 } : { status: 200, body: { version: "1" } }),
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[path]}>
        <OfflineSwitch initial={false}>
          <App />
        </OfflineSwitch>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  expect(await screen.findByRole("link", { name: "Skip to content" })).toBeTruthy();
  const asked = () => sent.filter((s) => s.route === "GET /api/v1/me").length;
  const before = asked();
  down = true;
  // The checks are 10 seconds apart.
  const later = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  if (path === "/settings/backups") {
    fireEvent(window, new Event("offline"));
    expect(await screen.findByText(/Can't reach the server/)).toBeTruthy();
    expect(client.getQueryState(["offline", "reachable"])).toBeUndefined();
    return;
  }
  await waitFor(() => expect(client.getQueryData(["offline", "reachable"])).toBe(true));
  // Some way down the page.
  let y = 900;
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => y);
  vi.spyOn(Element.prototype, "scrollHeight", "get").mockReturnValue(5_000);
  vi.stubGlobal("scrollTo", (_: number, to: number) => void (y = to));
  fireEvent.scroll(window);
  vi.useFakeTimers({ shouldAdvanceTime: true });
  // One failed check says so over the page, and so does another in the same moment.
  for (const change of ["offline", "online"]) {
    fireEvent(window, new Event(change));
    await later(100);
  }
  expect(client.getQueryData(["offline", "reachable"])).toBe(false);
  expect(screen.getByText(/Can't reach the server/)).toBeTruthy();
  expect(screen.getByRole("link", { name: "Skip to content" })).toBeTruthy();
  // An answer in between, and it takes two more.
  down = false;
  await later(10_000);
  down = true;
  await later(10_000);
  // A laptop slept meanwhile: the first after it is a first again.
  vi.setSystemTime(Date.now() + 3_600_000);
  await later(10_000);
  expect(screen.getByRole("link", { name: "Skip to content" })).toBeTruthy();
  await later(10_000);
  expect(screen.getAllByText(/server can’t be reached/)).not.toHaveLength(0);
  expect(screen.queryByRole("link", { name: "Skip to content" })).toBeNull();
  y = 0;
  down = false;
  fireEvent(window, new Event("online"));
  await later(100);
  expect(await screen.findByRole("link", { name: "Skip to content" })).toBeTruthy();
  // On the page left, not Downloads, and where it was.
  expect(await screen.findByRole("heading", { level: 1, name: "Movies" })).toBeTruthy();
  await later(500);
  expect(y).toBe(900);
  expect(asked()).toBeGreaterThan(before);
});

test("where the device keeps no downloads, the server bar says Bosh is gone and the page stays", async () => {
  signedIn({ "GET /api/v1/server": () => ({ status: 502 }) });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/libraries/l1"]}>
        <OfflineSwitch initial={false}>
          <App />
        </OfflineSwitch>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  expect(await screen.findByRole("link", { name: "Skip to content" })).toBeTruthy();
  // With nothing on the page asking for anything.
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await act(() => vi.advanceTimersByTimeAsync(11_000));
  expect(await screen.findByText(/Can't reach the server/)).toBeTruthy();
  await act(() => vi.advanceTimersByTimeAsync(25_000));
  expect(client.getQueryData(["offline", "reachable"])).toBe(false);
  expect(screen.getByRole("link", { name: "Skip to content" })).toBeTruthy();
});

test("a server out of reach says so, keeps the page, and says when it's back", async () => {
  let down = false;
  const sent = signedIn({
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"] } }),
  });
  const answer = globalThis.fetch;
  vi.stubGlobal("fetch", (request: Request) =>
    down ? Promise.reject(new TypeError("Failed to fetch")) : answer(request),
  );
  const user = userEvent.setup();
  start("/libraries/l1");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  await vi.waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/server")).toBe(true));

  down = true;
  window.dispatchEvent(new Event("offline"));
  expect(await screen.findByText(/Can't reach the server\./)).toBeTruthy();
  // What's on screen stays.
  expect(screen.getByText("Nothing here yet")).toBeTruthy();

  down = false;
  // As when the browser stays online and the server alone was lost: nothing paused, nothing reconnecting.
  vi.spyOn(onlineManager, "isOnline").mockReturnValue(true);
  const asked = () => sent.filter((s) => s.route === "GET /api/v1/me").length;
  const before = asked();
  await user.click(screen.getByRole("button", { name: "Try now" }));
  expect(await screen.findByText("Connected again.")).toBeTruthy();
  // Back: who's signed in is asked again, for whether it's home or away now.
  await vi.waitFor(() => expect(asked()).toBe(before + 1));
});

test("a newer server offers to reload, or not for now", async () => {
  let version = "1";
  signedIn({ "GET /api/v1/server": () => ({ status: 200, body: { version, api_versions: ["v1"] } }) });
  const user = userEvent.setup();
  const { client } = start();
  // The page's version is the first one the shell is shown: asked again before then, the
  // second answer would be the first. The query tells the page of an answer on a timer of
  // its own; one after it lets the page render with it.
  await vi.waitFor(() => expect(client.getQueryData(["server"])).toMatchObject({ version: "1" }));
  await act(() => new Promise((shown) => setTimeout(shown, 0)));
  version = "2";
  // Coming back online asks the server again.
  window.dispatchEvent(new Event("online"));
  expect(await screen.findByText(/The server has a newer Bosh\./)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Later" }));
  expect(screen.queryByText(/The server has a newer Bosh\./)).toBeNull();
});

test("a refusal isn't asked again; a failure or no answer is, three times", () => {
  expect(retry(0, new Failure(404, "There's nothing here."))).toBe(false);
  expect(retry(0, new Failure(401, "Sign in first."))).toBe(false);
  expect(retry(0, new Failure(503, "Busy."))).toBe(true);
  expect(retry(2, new Failure(0, "Can't reach the server."))).toBe(true);
  expect(retry(3, new Failure(0, "Can't reach the server."))).toBe(false);
});

test("a server behind a proxy that can't reach it is out of reach too, and the page stays", async () => {
  let down = false;
  signedIn({ "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"] } }) });
  const answer = globalThis.fetch;
  vi.stubGlobal("fetch", (request: Request) =>
    down ? Promise.resolve(new Response("Bad Gateway", { status: 502 })) : answer(request),
  );
  start("/libraries/l1");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  down = true;
  // Coming back to the tab asks who's signed in again; it fails.
  focusManager.setFocused(false);
  focusManager.setFocused(true);
  expect(await screen.findByText(/Can't reach the server\./)).toBeTruthy();
  expect(screen.getByRole("navigation", { name: "Main navigation" })).toBeTruthy();
  expect(screen.getByText("Nothing here yet")).toBeTruthy();
});

test("Settings opens in the shell", async () => {
  signedIn();
  const user = userEvent.setup();
  start();
  await user.click(await screen.findByRole("link", { name: "Settings" }));
  // On a wide screen, Settings opens at its first area.
  expect(await screen.findByRole("heading", { level: 1, name: "Libraries" })).toBeTruthy();
  expect(at.current).toBe("/settings/libraries");
  expect(screen.getByRole("navigation", { name: "Main navigation" })).toBeTruthy();
});

test("a scan's word stays with its library", async () => {
  signedIn({
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [library, { id: "l2", name: "Films", kind: "movies" }] },
    }),
    "GET /api/v1/libraries/l2/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    "POST /api/v1/libraries/l1/scan": () => ({ status: 202 }),
  });
  const user = userEvent.setup();
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  const nav = screen.getByRole("navigation", { name: "Main navigation" });
  await user.click(within(nav).getByRole("link", { name: "Films" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Films" })).toBeTruthy();
  expect(screen.queryByText(/A scan is queued/)).toBeNull();
});

test("the server's own 503 is its word, not out of reach; a proxy's is", async () => {
  let proxy = false;
  signedIn({
    "GET /api/v1/libraries/l1/works": () =>
      proxy
        ? { status: 503, raw: "Service Unavailable" }
        : { status: 503, body: { code: "unavailable", message: "The library is being moved." } },
  });
  start("/libraries/l1");
  expect((await screen.findByRole("alert")).textContent).toMatch(/^The library is being moved\./);
  expect(screen.queryByText(/Can't reach the server\./, { selector: "strong" })).toBeNull();
});

test("a proxy's 502 is out of reach", async () => {
  signedIn({ "GET /api/v1/libraries/l1/works": () => ({ status: 502, raw: "Bad Gateway" }) });
  start("/libraries/l1");
  expect(await screen.findByText("Can't reach the server.", { selector: "strong" })).toBeTruthy();
});

test("going back to the first page moves focus to it too", async () => {
  signedIn();
  const user = userEvent.setup();
  start("/", { strict: true });
  const nav = await screen.findByRole("navigation", { name: "Main navigation" });
  await user.click(await within(nav).findByRole("link", { name: "Movies" }));
  (document.activeElement as HTMLElement).blur();
  await user.click(within(nav).getByRole("link", { name: "Home" }));
  expect(at.current).toBe("/");
  expect(document.activeElement?.id).toBe("content");
});

test("a change that gets no answer says the server is out of reach", async () => {
  signedIn({ "POST /api/v1/libraries/l1/scan": () => ({ status: 502, raw: "Bad Gateway" }) });
  const user = userEvent.setup();
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  expect(await screen.findByText("Can't reach the server.", { selector: "strong" })).toBeTruthy();
});

test("Back returns to where the page was scrolled, and to the title focus was on; a new page starts at the top", async () => {
  const works = Array.from({ length: 300 }, (_, i) => ({
    id: `w${i}`,
    kind: "movie",
    title: `Film ${i}`,
    year: 2000,
    available: true,
    watched: false,
  }));
  signedIn({ "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 300, items: works } }) });
  // The page scrolls as a browser's would, as far as it's tall.
  let y = 0;
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => y);
  vi.spyOn(Element.prototype, "scrollHeight", "get").mockReturnValue(40_000);
  const scrolled = vi.fn((_x: number, to: number) => {
    y = to;
    window.dispatchEvent(new Event("scroll"));
  });
  vi.stubGlobal("scrollTo", scrolled);
  const scroll = async (to: number) => {
    await act(async () => {
      y = to;
      window.dispatchEvent(new Event("scroll"));
      await new Promise((done) => requestAnimationFrame(done));
    });
  };
  const user = userEvent.setup();
  try {
    // In StrictMode, as `bun run dev` runs it.
    start("/libraries/l1", { strict: true });
    const film = await screen.findByRole("link", { name: /Film 120 / });
    await scroll(6_000);
    act(() => film.focus());
    await user.click(film);
    expect(at.current).toBe("/works/w120");
    expect(scrolled).toHaveBeenLastCalledWith(0, 0);

    act(() => at.go(-1));
    await vi.waitFor(() => expect(scrolled).toHaveBeenLastCalledWith(0, 6_000));
    await vi.waitFor(() => expect(document.activeElement?.getAttribute("href")).toBe("/works/w120"));

    // Gone to anew, from a link: the top.
    await scroll(9_000);
    await user.click(
      within(screen.getByRole("navigation", { name: "Main navigation" })).getByRole("link", { name: "Home" }),
    );
    await user.click(
      within(screen.getByRole("navigation", { name: "Main navigation" })).getByRole("link", { name: "Movies" }),
    );
    expect(at.current).toBe("/libraries/l1/recommended");
    expect(scrolled).toHaveBeenLastCalledWith(0, 0);
    // And Forward again from Back: where each was.
    act(() => at.go(-2));
    await vi.waitFor(() => expect(scrolled).toHaveBeenLastCalledWith(0, 9_000));
  } finally {
    vi.restoreAllMocks();
  }
});

test("Skip to content and Back from it, a fragment of the same page, leave the page where the fragment put it", async () => {
  signedIn();
  let y = 0;
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => y);
  vi.spyOn(Element.prototype, "scrollHeight", "get").mockReturnValue(40_000);
  const scrolled = vi.fn();
  vi.stubGlobal("scrollTo", scrolled);
  const frame = () =>
    act(async () => {
      await new Promise((done) => requestAnimationFrame(done));
    });
  try {
    start("/libraries/l1");
    await screen.findByRole("heading", { level: 1, name: "Movies" });
    y = 3_000;
    window.dispatchEvent(new Event("scroll"));
    await frame();
    act(() => at.navigate("/libraries/l1#content"));
    // The browser goes to the fragment.
    y = 400;
    await frame();
    act(() => at.go(-1));
    await frame();
    await frame();
    expect(scrolled).not.toHaveBeenCalled();
  } finally {
    vi.restoreAllMocks();
  }
});

test("a picture changed on another device shows in the user menu at once (#326)", async () => {
  const stream = events();
  signedIn();
  start("/");
  const menu = await screen.findByRole("button", { name: "User menu for Sam" });
  expect(menu.querySelector("img")).toBeNull();
  stream.send("profile_changed", {
    profile: "p",
    appearance: { theme: "bosh", fonts: "bosh", size: "standard" },
    picture: "/api/v1/profiles/p/picture?v=2",
  });
  await vi.waitFor(() => expect(menu.querySelector("img")?.getAttribute("src")).toBe("/api/v1/profiles/p/picture?v=2"));
  // Removed there: the initial again.
  stream.send("profile_changed", {
    profile: "p",
    appearance: { theme: "bosh", fonts: "bosh", size: "standard" },
    picture: null,
  });
  await vi.waitFor(() => expect(menu.querySelector("img")).toBeNull());
});

test("limits changed elsewhere ask who's signed in again, so what they now hide goes", async () => {
  const stream = events();
  let asked = 0;
  signedIn({
    "GET /api/v1/me": () => {
      asked += 1;
      return { status: 200, body: me };
    },
  });
  const { client } = start("/");
  await screen.findByRole("navigation", { name: "Main navigation" });
  await settled(client);
  const before = asked;
  stream.send("profile_changed", { profile: "p", appearance: { theme: "bosh", fonts: "bosh", size: "standard" } });
  await settled(client);
  expect(asked).toBe(before);
  stream.send("profile_changed", { profile: "p", limits: true });
  await vi.waitFor(() => expect(asked).toBe(before + 1));
});

test("works changed refresh what each profile sees, by library (#345)", async () => {
  const stream = events();
  signedIn();
  const { client } = start("/");
  await screen.findByRole("navigation", { name: "Main navigation" });
  client.setQueryData(["limits", "p2", "sees"], { libraries: [] });
  client.setQueryData(["limits", "p2"], { limits: {} });
  client.setQueryData(["requests", "list", false], { requests: [] });
  stream.send("works_changed", { libraries: ["l1"] });
  expect(client.getQueryState(["limits", "p2", "sees"])?.isInvalidated).toBe(true);
  // How its requests are going, by the episodes it sees.
  expect(client.getQueryState(["requests", "list", false])?.isInvalidated).toBe(true);
  // The limits themselves didn't change.
  expect(client.getQueryState(["limits", "p2"])?.isInvalidated).toBe(false);
});

test("a download only further on is asked for again, with no check-in", async () => {
  const stream = events();
  signedIn();
  const { client } = start("/");
  await screen.findByRole("navigation", { name: "Main navigation" });
  let checkIns = 0;
  const counted = () => (checkIns += 1);
  window.addEventListener(DOWNLOADS_CHANGED, counted);
  try {
    client.setQueryData(["downloads", "list"], { downloads: [], others: [] });
    client.setQueryData(["downloads", "devices"], { devices: [] });
    stream.send("conversion_changed", { downloads: ["c1"], progress: true });
    expect(client.getQueryState(["downloads", "list"])?.isInvalidated).toBe(true);
    // Only the list moves: the devices stay as they were.
    expect(client.getQueryState(["downloads", "devices"])?.isInvalidated).toBe(false);
    expect(checkIns).toBe(0);
    stream.send("conversion_changed", { downloads: ["c1"] });
    expect(checkIns).toBe(1);
  } finally {
    window.removeEventListener(DOWNLOADS_CHANGED, counted);
  }
});

/** Runs `check` with the page changed to another language: i18next's "cimode", which shows each key. */
async function inAnotherLanguage(check: () => Promise<unknown>) {
  await act(() => i18n.changeLanguage("cimode"));
  try {
    await check();
  } finally {
    await act(() => i18n.changeLanguage("en"));
  }
}

test("a change of language asks the server again, for the words it sends (#345)", async () => {
  const sent = signedIn();
  const { client } = start("/");
  await screen.findByRole("navigation", { name: "Main navigation" });
  await settled(client);
  const asked = () => sent.filter((s) => s.route === "GET /api/v1/libraries").length;
  const before = asked();
  await inAnotherLanguage(() => vi.waitFor(() => expect(asked()).toBeGreaterThan(before)));
});

test("a change of language before a page's first answer brings the server's words in the new one", async () => {
  const first = held();
  const heat = { id: "w1", kind: "movie", title: "Heat", year: 1995, copies: 1, available: true, origin: "provider" };
  const row = (title: string) => ({ kind: "recently_added", title, library: "l1", items: [heat] });
  let asked = 0;
  signedIn({
    "GET /api/v1/home": async (body, url) =>
      (asked += 1) === 1 ? first.route(body, url) : { status: 200, body: { rows: [row("Neue Filme")] } },
  });
  start("/");
  await first.sent();
  await inAnotherLanguage(async () => {
    await first.answer({ status: 200, body: { rows: [row("New movies")] } });
    expect(await screen.findByRole("heading", { name: "Neue Filme" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "New movies" })).toBeNull();
  });
});

test("no event stream while a password an administrator set waits to be changed", async () => {
  const stream = events();
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({
      status: 200,
      body: { ...me, account: { ...me.account, password_change_needed: true } },
    }),
  });
  start("/");
  await screen.findByRole("heading", { name: /password/i });
  expect(stream.opened).toHaveLength(0);
});

test("in the sidebar and the profile menu, a name written right to left has its own direction", async () => {
  const [mine, other] = [HEBREW, ARABIC];
  const pick = { role: "member", main: false, pin_needed: false, picture: null };
  signedIn({
    "GET /api/v1/me": () => ({ status: 200, body: { ...me, profile: { ...me.profile, name: mine } } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ ...library, name: HEBREW }] } }),
    "GET /api/v1/account/profiles": () => ({
      status: 200,
      body: [mine, other].map((name, i) => ({ ...pick, id: i ? "p2" : me.profile.id, name, current: !i })),
    }),
  });
  start("/");
  const nav = await screen.findByRole("navigation", { name: "Main navigation" });
  await within(nav).findByRole("link", { name: HEBREW });
  expect(leftToRight(nav)).toEqual([]);
  await userEvent.click(screen.getByRole("button", { name: /^User menu/ }));
  const menu = await screen.findByRole("dialog");
  await waitFor(() => expect(menu.textContent).toContain(other));
  expect(menu.textContent).toContain(mine);
  expect(leftToRight(menu)).toEqual([]);
});
