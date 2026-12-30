import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { StrictMode, Suspense } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { onDemand } from "./onDemand";
import { discardReceiver, openPlayer, playTogether, usePlaying } from "./player/store";
import { Receiver } from "./player/synchronized";
import { at, me, serve, start } from "./testing";
import { LoadBoundary } from "./ui";

const gone = () => new TypeError("Failed to fetch dynamically imported module");

// Each part's import fails while `network.down`, as the browser's does.
const network = vi.hoisted(() => ({ down: false }));
vi.mock("./i18n", async (actual) => {
  const real = await actual<typeof import("./i18n")>();
  return {
    ...real,
    withWords: (...asked: Parameters<typeof real.withWords>) =>
      network.down
        ? Promise.reject(new TypeError("Failed to fetch dynamically imported module"))
        : real.withWords(...asked),
  };
});
vi.mock("./Player", () => ({ PlayerPage: ({ work }: { work: string }) => <p>{`Playing ${work}`}</p> }));

beforeEach(() => {
  network.down = false;
  vi.spyOn(console, "error").mockImplementation(() => undefined);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  document.head.querySelectorAll("link").forEach((link) => link.remove());
});

const film = { id: "w1", kind: "movie", title: "Tenet", available: true, copies: 1, ids: [] };
function home() {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l1", kind: "movies", name: "Movies" }] } }),
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [{ kind: "recently_added", title: "Recently Added", library: "l1", items: [film] }] },
    }),
    "GET /api/v1/people/p1": () => ({ status: 200, body: { id: "p1", name: "Elizabeth Debicki", works: [] } }),
  });
}
const reload = () => screen.findByRole("button", { name: "Reload" });

test("a page that failed once opens on the next visit", async () => {
  home();
  network.down = true;
  start("/people/p1");
  await reload();
  network.down = false;
  await act(() => at.navigate("/"));
  await screen.findByRole("link", { name: /Tenet/ });
  await act(() => at.navigate("/people/p1"));
  expect(await screen.findByRole("heading", { name: "Elizabeth Debicki" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Reload" })).toBeNull();
});

test("a card's menu that failed once opens on the next press", async () => {
  home();
  start("/");
  const card = await screen.findByRole("link", { name: /Tenet/ });
  network.down = true;
  fireEvent.keyDown(card, { key: "ContextMenu" });
  fireEvent.keyDown(await reload(), { key: "Escape" });
  network.down = false;
  fireEvent.keyDown(card, { key: "ContextMenu" });
  expect(await screen.findByRole("button", { name: "Manage" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Reload" })).toBeNull();
});

test("a synchronized player that cannot load releases its ticket and leaves the notice for this visit", async () => {
  home();
  start("/");
  await screen.findByRole("link", { name: /Tenet/ });
  network.down = true;
  const send = vi.fn();
  const receiver = new Receiver(
    {
      mode: "prepare",
      session: "group",
      ticket: "private",
      work: "w1",
      revision: 1,
      at_ms: 0,
      position_ms: 0,
      rate_per_mille: 1000,
      status: "waiting",
    },
    "device",
    send,
    vi.fn(),
    (changed) => {
      changed(0);
      return () => {};
    },
  );
  await act(async () => {
    playTogether(receiver);
    at.navigate("/play/w1", { state: { synchronized: true } });
  });
  await waitFor(() => expect(send).toHaveBeenCalledWith(expect.objectContaining({ state: "failed" })));
  await act(async () => discardReceiver(receiver));
  expect((await screen.findByRole("alert")).textContent).toContain("The player couldn't load.");
  network.down = false;
  await act(async () => at.navigate("/"));
  await screen.findByRole("link", { name: /Tenet/ });
  await act(async () => at.go(-1));
  await waitFor(() => expect(at.current).toBe("/"));
  expect(screen.queryByRole("alert")).toBeNull();
});

// Before the test that loads the player: once it has come, it's kept.
test("a player that fails while it's small is closed", async () => {
  home();
  const { result: playing } = renderHook(() => usePlaying());
  start("/");
  await screen.findByRole("link", { name: /Tenet/ });
  network.down = true;
  act(() => openPlayer("w1", null));
  expect(playing.current?.work).toBe("w1");
  await waitFor(() => expect(playing.current).toBeNull());
  expect(await screen.findByText("The player had a problem and closed.")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
});

test("a player that failed is left with its page, and plays the next time", async () => {
  home();
  const { result: playing } = renderHook(() => usePlaying());
  network.down = true;
  start("/play/w1");
  expect((await screen.findByRole("alert")).textContent).toContain("The player couldn't load.");
  await act(() => at.navigate("/"));
  await screen.findByRole("link", { name: /Tenet/ });
  expect(screen.queryByRole("button", { name: "Reload" })).toBeNull();
  expect(playing.current).toBeNull();
  network.down = false;
  await act(() => at.navigate("/play/w1"));
  expect(await screen.findByText("Playing w1")).toBeTruthy();
});

test("a downloaded copy's player that failed says so, rather than leaving the window blank", async () => {
  home();
  network.down = true;
  start("/play/w1/downloaded");
  expect((await screen.findByRole("alert")).textContent).toContain("The player couldn't load.");
});

/** A part that comes or not as told, and how often it was asked for. */
function part() {
  const answers: ((come: boolean) => Promise<void>)[] = [];
  const load = vi.fn(
    () =>
      new Promise<{ Shown: () => React.JSX.Element }>((resolve, reject) =>
        answers.push((come) => act(async () => (come ? resolve({ Shown: () => <p>The part</p> }) : reject(gone())))),
      ),
  );
  const Part = onDemand(load, (m) => m.Shown);
  const show = (address: string, shown = true) => (
    <StrictMode>
      <LoadBoundary what="The part" at={address}>
        <Suspense fallback="Loading">{shown && <Part />}</Suspense>
      </LoadBoundary>
    </StrictMode>
  );
  return { load, answers, show };
}

test("a failure is shown once, not asked for over and over", async () => {
  const { load, answers, show } = part();
  const view = render(show("/a"));
  await answers[0]!(false);
  await reload();
  view.rerender(show("/a"));
  expect(load).toHaveBeenCalledOnce();
  // Another address: asked for once more.
  view.rerender(show("/b"));
  await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
  await answers[1]!(false);
  await reload();
  expect(load).toHaveBeenCalledTimes(2);
});

test("a page left before it failed opens on the next visit", async () => {
  const { load, answers, show } = part();
  const view = render(show("/a"));
  view.rerender(show("/", false));
  await answers[0]!(false);
  view.rerender(show("/a"));
  await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
  await answers[1]!(true);
  expect(screen.getByText("The part")).toBeTruthy();
});

test("moving to another address doesn't draw what's open again", async () => {
  let drawn = 0;
  const Shown = () => <p>Open {(drawn += 1)}</p>;
  const Part = onDemand(
    () => Promise.resolve({ Shown }),
    (m) => m.Shown,
  );
  const shown = (
    <Suspense>
      <Part />
    </Suspense>
  );
  const at = (address: string) => (
    <LoadBoundary what="The page" at={address}>
      {shown}
    </LoadBoundary>
  );
  const { rerender } = render(at("/a"));
  await screen.findByText("Open 1");
  rerender(at("/b"));
  expect(screen.getByText("Open 1")).toBeTruthy();
});
