// Where a download, and what follows one, starts as it's come to in turn:
// where its stream would (specs/playback.md#the-queue), by what the server
// said of it, or, out of reach, by what's kept with it.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes, useLocation, useParams } from "react-router";
import { serve } from "../testing";
import { forgetCollecting, watchedHere } from "./collector";
import { DownloadedRoute } from "./DownloadedRoute";
import { beginsInTurn, finishedAt } from "./inTurn";
import type { Kept, Played } from "./kept";
import { OfflinePlayer } from "./OfflinePlayer";
import { forgetStored, keptDownload, storeKept, stored, storePlayed } from "./testing";

vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual()));

const LENGTH = 2_400_000;
const episode = (season: number, number: number, more: Partial<Kept> = {}): Kept =>
  keptDownload({
    id: `d-${season}-${number}`,
    work: `s${season}e${number}`,
    title: `Episode ${number}`,
    show: { id: "show", title: "Slow Horses", season, number },
    durationMs: LENGTH,
    ...more,
  });

let played = vi.fn();
beforeEach(() => {
  path = "";
  played = vi.fn(async () => undefined);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(played);
});
afterEach(() => {
  cleanup();
  forgetStored();
  forgetCollecting();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const video = () => document.querySelector("video")!;
let state: unknown;
let path = "";
function Address() {
  const location = useLocation();
  state = location.state;
  path = location.pathname;
  return null;
}

/** What plays now, once it says how long it is: where it starts, in ms. */
async function starts() {
  await waitFor(() => expect(video()).toBeTruthy());
  // The one at this address: the last stays until the next is read.
  const number = /e(\d)/.exec(path)![1];
  await waitFor(() => expect(document.body.textContent).toContain(`Episode ${number}`));
  await act(async () => {});
  played.mockClear();
  // As a browser has it, from the start of what it's given.
  video().currentTime = 0;
  fireEvent(video(), new Event("loadedmetadata"));
  await waitFor(() => expect(played).toHaveBeenCalled());
  const at = video().currentTime * 1000;
  await act(async () => {});
  return at;
}

function Offline() {
  return <OfflinePlayer profile="p" work={useParams().work!} online={false} />;
}

/** The offline app at `work`'s download, with `kept` here. */
function offline(work: string, ...kept: Kept[]) {
  storeKept(...kept);
  render(
    <MemoryRouter initialEntries={[`/play/${work}`]}>
      <Address />
      <Routes>
        <Route path="/play/:work" element={<Offline />} />
      </Routes>
    </MemoryRouter>,
  );
}

/** What plays ended, or was left for the next at `at`; then `next` plays. */
async function on(next: string, at?: number) {
  if (at === undefined) fireEvent(video(), new Event("ended"));
  else {
    video().currentTime = at / 1000;
    fireEvent(video(), new Event("timeupdate"));
    fireEvent.keyDown(document.body, { key: "n" });
  }
  // Bosh is waited for 2 seconds at most.
  await waitFor(() => expect(path).toContain(next), { timeout: 4_000 });
}

const again = { watched: true, resumeMs: 200_000 };

describe("the next download, with Bosh out of reach", () => {
  it("begins one seen before, as the one before it was finished only now", async () => {
    offline("s1e1", episode(1, 1), episode(1, 2, again));
    expect(await starts()).toBe(0);
    await on("s1e2");
    expect(await starts()).toBe(0);
    // Loaded again, it goes on from where it got to: what it was asked is done with.
    expect(state).not.toHaveProperty("turn");
  });

  it("goes on from the place left the first time", async () => {
    offline("s1e1", episode(1, 1), episode(1, 2, { resumeMs: 200_000 }));
    await starts();
    await on("s1e2");
    expect(await starts()).toBe(200_000);
  });

  it("goes on from this viewing's place where the one before was left part way", async () => {
    offline("s1e1", episode(1, 1), episode(1, 2, again));
    await starts();
    await on("s1e2", 60_000);
    expect(await starts()).toBe(200_000);
  });

  it("begins one the server said was an old rewatch's, unless it was played here since", async () => {
    offline("s1e1", episode(1, 1), episode(1, 2, { ...again, oldRewatch: true }));
    await starts();
    await on("s1e2", 60_000);
    expect(await starts()).toBe(0);
    cleanup();
    forgetStored();
    const unsent: Played = { profile: "p", work: "s1e2", copy: "c1", positionMs: 300_000, playedMs: 1, at: 1 };
    storePlayed(unsent);
    offline("s1e1", episode(1, 1), episode(1, 2, { ...again, oldRewatch: true }));
    await starts();
    await on("s1e2", 60_000);
    expect(await starts()).toBe(300_000);
  });

  it("goes on in the show's own first after its last special: that's no going on through it", async () => {
    offline("s0e1", episode(0, 1), episode(1, 1, again));
    await starts();
    await on("s1e1");
    expect(await starts()).toBe(200_000);
  });

  it("chosen itself, goes on from its place", async () => {
    offline("s1e2", episode(1, 2, { ...again, oldRewatch: true }));
    expect(await starts()).toBe(200_000);
  });
});

describe("what follows a download while Bosh answers", () => {
  /** S1 E1's download played to its end, or left at `leftAt` (null: playing still); the server says `next` of S1 E2, a stream, or `kept` here. */
  async function follows(next: object | (() => Promise<never>), kept: Kept[] = [], leftAt?: number | null) {
    const place = { position_ms: 200_000, duration_ms: LENGTH };
    serve({
      "GET /api/v1/server": () => ({ status: 200, body: { version: "1", name: null } }),
      "GET /api/v1/shows/show/seasons/1": () => ({
        status: 200,
        body: { episodes: [1, 2].map((number) => ({ id: `s1e${number}`, number, copies: 1, state: "here" })) },
      }),
      "GET /api/v1/works/s1e2":
        typeof next === "function"
          ? (next as () => Promise<never>)
          : () => ({ status: 200, body: { id: "s1e2", resume: place, ...next } }),
    });
    storeKept(episode(1, 1), ...kept);
    render(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter initialEntries={["/play/s1e1/downloaded"]}>
          <Address />
          <Routes>
            <Route path="/play/:work/downloaded" element={<DownloadedRoute profile="p" />} />
            <Route path="*" element={null} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    );
    await starts();
    if (leftAt !== null) await on("s1e2", leftAt);
  }

  it("streams one seen before from its start, and one left the first time from its place", async () => {
    await follows({ watched: true, begins_in_turn: false });
    expect([path, state]).toEqual(["/play/s1e2", { start_ms: 0, back: false }]);
    cleanup();
    forgetStored();
    await follows({ watched: false, begins_in_turn: false });
    expect([path, state]).toEqual(["/play/s1e2", { resume: true, back: false }]);
  });

  it("plays its download so too, by what the server says of it now", async () => {
    await follows({ watched: true, begins_in_turn: false }, [episode(1, 2, { resumeMs: 90_000 })]);
    expect(path).toBe("/play/s1e2/downloaded");
    expect(await starts()).toBe(0);
    cleanup();
    forgetStored();
    await follows({ watched: false, begins_in_turn: false }, [episode(1, 2, { ...again, resumeMs: 90_000 })]);
    expect(await starts()).toBe(200_000);
  });

  it("begins one finished elsewhere since, whatever place is kept here", async () => {
    await follows({ watched: true, begins_in_turn: false, resume: null }, [episode(1, 2, { resumeMs: 90_000 })]);
    expect(await starts()).toBe(0);
  });

  it("asks of one gone on to by Next too", async () => {
    // What's kept says it's an old rewatch's place; seen on another device since, it's this viewing's.
    const old = episode(1, 2, { ...again, resumeMs: 90_000, oldRewatch: true });
    await follows({ watched: true, begins_in_turn: false }, [old], 60_000);
    expect(await starts()).toBe(200_000);
  });

  it("goes on once however often Next is pressed while Bosh is asked", async () => {
    let answer = (_: never) => {};
    let asked = 0;
    await follows(() => ((asked += 1), new Promise((resolve) => (answer = resolve))), [episode(1, 2, again)], null);
    video().currentTime = 60;
    fireEvent(video(), new Event("timeupdate"));
    fireEvent.keyDown(document.body, { key: "n" });
    await waitFor(() => expect(asked).toBe(1));
    fireEvent.keyDown(document.body, { key: "n" });
    answer({ status: 200, body: { id: "s1e2", watched: false, resume: null, begins_in_turn: false } } as never);
    await waitFor(() => expect(path).toBe("/play/s1e2/downloaded"));
    expect(asked).toBe(1);
  });

  it("goes by what's kept where Bosh doesn't say in time", async () => {
    await follows(
      () => new Promise(() => {}),
      [episode(1, 2, { ...again, resumeMs: 90_000, oldRewatch: true })],
      60_000,
    );
    expect(await starts()).toBe(0);
  });
});

it("a play past where it counts as watched finishes it, and keeps it as watched", async () => {
  const kept = episode(1, 1);
  expect(finishedAt(kept, LENGTH * 0.9 - 1)).toBe(false);
  expect(finishedAt(kept, LENGTH * 0.9)).toBe(true);
  expect(finishedAt({ ...kept, watchedFrom: 1000 }, 1000)).toBe(true);
  expect(finishedAt({ ...kept, finishedFrom: 1000 }, 1000)).toBe(true);
  expect(finishedAt({ ...kept, durationMs: null }, LENGTH)).toBe(false);
  storeKept(kept);
  expect(await watchedHere("p", kept.work, 1000)).toBe(false);
  expect(stored.kept.get(kept.id)!.watched).toBeUndefined();
  expect(await watchedHere("p", kept.work, LENGTH)).toBe(false);
  expect(stored.kept.get(kept.id)!.watched).toBe(true);
});

it("an episode finished here, and not told yet, begins, and counts as watched whatever the server says", () => {
  const kept = episode(1, 2, { resumeMs: 200_000 });
  const told = { watched: false, begins: false };
  expect(beginsInTurn({ finished: false }, kept, LENGTH * 0.95)).toBe(true);
  expect(beginsInTurn({ finished: false, told }, { ...kept, watched: true }, 300_000)).toBe(false);
  expect(beginsInTurn({ finished: true, told }, { ...kept, watched: true }, 300_000)).toBe(true);
  // Played here since: that's this viewing's place, whatever the server had.
  expect(beginsInTurn({ finished: false, told: { watched: true, begins: true } }, kept, 300_000)).toBe(false);
});

it("kept before Bosh said whether it was watched, a download goes on from its place", () => {
  expect(beginsInTurn({ finished: true }, episode(1, 2, { resumeMs: 200_000 }))).toBe(false);
});
