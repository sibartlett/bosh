// Two episodes in one file are "S1 E1–2" wherever their code is written
// (DESIGN.md#a-shows-seasons-and-episodes): search, the player, the queue,
// Downloads and Activity.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "./ahead";
import { forgetCollecting, readHere } from "./downloads/collector";
import { Downloads } from "./downloads/DownloadsPage";
import { forgetStored, keptDownload, storeKept } from "./downloads/testing";
import { entryName, episodeLine, type Entry } from "./queue/data";
import { episodeCode, rowNumber, rowTitle, type EpisodeInfo } from "./shows/episodes";
import { meQuery } from "./signin/session";
import { me, serve, start, type Route } from "./testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

vi.mock("hls.js", () => ({ default: class {} }));
vi.mock("./downloads/kept", async (actual) =>
  (await import("./downloads/testing")).keptInMemory(await actual<typeof import("./downloads/kept")>()),
);

beforeEach(() => {
  localStorage.clear();
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  forgetStored();
  forgetCollecting();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const show = { id: "s", title: "Harbor Lights", season: 1, number: 1, also_numbers: [2] };
const pilot = {
  id: "e1",
  kind: "episode",
  title: "Pilot",
  origin: "provider",
  available: true,
  watched: false,
  duration_ms: 5_400_000,
  ids: [],
  genres: [],
  credits: [],
  copies: [],
  show,
};

const signedIn = (routes: Record<string, Route>) =>
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    ...routes,
  });

test("in search's results, with every title in the file, whichever was typed", async () => {
  signedIn({
    "GET /api/v1/search": () => ({
      status: 200,
      body: { titles: [{ ...pilot, also_titles: ["Second Shift"] }], people: [], box_sets: [] },
    }),
  });
  start("/search?q=second");
  expect((await screen.findByRole("link", { name: /Harbor Lights/ })).textContent).toContain(
    "S1 E1–2 · Pilot / Second Shift",
  );
});

test("in the player's title and the window's", async () => {
  signedIn({ "GET /api/v1/works/e1": () => ({ status: 200, body: pilot }) });
  start("/play/e1");
  await waitFor(() => expect(document.title).toContain("S1 E1–2 · Pilot"));
});

test("in the queue", () => {
  const entry: Entry = {
    id: "q1",
    work: "e1",
    kind: "episode",
    title: "Pilot",
    show: "Harbor Lights",
    season: 1,
    episode: 1,
    also_episodes: [2],
  };
  expect(episodeLine(entry)).toBe("S1 E1–2 · Pilot");
  expect(entryName(entry)).toContain("S1 E1–2");
  expect(episodeLine({ ...entry, also_episodes: undefined })).toBe("S1 E1 · Pilot");
});

test("in Downloads, kept here", async () => {
  serve({
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: [], others: [] } }),
    "GET /api/v1/devices": () => ({
      status: 200,
      body: { devices: [], may_send: false, may_manage: false, chosen: [] },
    }),
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  client.setQueryData(meQuery.queryKey, { ...me, server: { home: true } });
  storeKept(
    keptDownload({
      work: "e1",
      title: "Pilot",
      show: { id: "s", title: "Harbor Lights", season: 1, number: 1, also_numbers: [2] },
    }),
  );
  await readHere(me.profile.id, me.account.id);
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <Downloads online />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  expect(await screen.findByText(/S1 E1–2/)).toBeTruthy();
});

test("two specials in one file say both numbers", () => {
  expect(episodeCode(0, 1, [2])).toBe("Specials 1–2");
  expect(episodeCode(0, 1)).toBe("Special 1");
});

test("a file's episodes that don't follow on are each named, never the one between", () => {
  expect(episodeCode(1, 1, [3])).toBe("S1 E1, E3");
  expect(episodeCode(1, 1, [2, 4])).toBe("S1 E1–2, E4");
  expect(episodeCode(1, 1, [2, 3])).toBe("S1 E1–3");
  expect(episodeCode(0, 1, [3])).toBe("Specials 1, 3");
  const episode = (number: number, title: string) => ({ id: title, number, title }) as EpisodeInfo;
  const row = { ...episode(1, "Pilot"), also: [episode(3, "Third")] } as EpisodeInfo;
  expect(rowNumber(row)).toBe("1, 3");
  expect(rowTitle(row)).toBe("Pilot / Third");
});
