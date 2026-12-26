// The window's title on the client's pages (specs/web.md#shape):
// each page's own name, then Bosh; given back on leaving a page.
import { act, cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetShellShown } from "./shell/Shell";
import { at, me, serve, start, noFacts } from "./testing";

vi.mock("hls.js", () => ({ default: class {} }));

const movies = { id: "l1", name: "Movies", kind: "movies" };
const work = (id: string, title: string) => ({
  id,
  kind: "movie",
  title,
  year: 2001,
  copies: [],
  available: true,
  origin: "provider",
  ids: [],
  genres: [],
  credits: [],
  watched: false,
  library: { id: "l1", name: "Movies", kind: "movies" },
  ...noFacts,
});

function signedIn() {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: work("w1", "Zoolander") }),
    "GET /api/v1/works/w2": () => ({ status: 200, body: work("w2", "Heat") }),
    "GET /api/v1/search": () => ({ status: 200, body: { titles: [], people: [] } }),
  });
}

beforeEach(() => {
  document.title = "Bosh";
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("each page titles the window, and leaving Downloads gives the next page its own", async () => {
  signedIn();
  start("/");
  await waitFor(() => expect(document.title).toBe("Home · Bosh"));
  act(() => at.navigate("/downloads"));
  await waitFor(() => expect(document.title).toBe("Downloads · Bosh"));
  act(() => at.navigate("/works/w1"));
  // Never Downloads while the work loads.
  expect(document.title).not.toBe("Downloads · Bosh");
  await waitFor(() => expect(document.title).toBe("Zoolander · Bosh"));
  // Another page of the same kind.
  act(() => at.navigate("/works/w2"));
  await waitFor(() => expect(document.title).toBe("Heat · Bosh"));
  act(() => at.navigate("/libraries/l1"));
  await waitFor(() => expect(document.title).toBe("Movies · Bosh"));
  act(() => at.navigate("/my-list"));
  await waitFor(() => expect(document.title).toBe("My List · Bosh"));
  act(() => at.navigate("/"));
  await waitFor(() => expect(document.title).toBe("Home · Bosh"));
});

test("search: Search, or what was searched for", async () => {
  signedIn();
  start("/search");
  await waitFor(() => expect(document.title).toBe("Search · Bosh"));
  act(() => at.navigate("/search?q=zoo"));
  await waitFor(() => expect(document.title).toBe("Results for “zoo” · Bosh"));
});

test("an address that leads nowhere says so in the title", async () => {
  signedIn();
  start("/works/gone");
  expect(await screen.findByRole("heading", { name: "Nothing here" })).toBeTruthy();
  expect(document.title).toBe("Nothing here · Bosh");
});
