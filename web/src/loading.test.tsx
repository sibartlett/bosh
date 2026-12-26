import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { at, me, serve, start } from "./testing";

// The player's code can't be fetched: the server was updated, or went away.
// A mock factory that throws reaches React wrapped in vitest's own error,
// so the failure comes as the browser gives it, when the page is shown.
vi.mock("./Player", () => ({
  PlayerPage: () => {
    throw new TypeError("Failed to fetch dynamically imported module");
  },
}));

vi.mock("./person", () => ({
  PersonPage: () => {
    throw new TypeError("Failed to fetch dynamically imported module");
  },
}));

vi.mock("./collections/WorkCardMenu", () => ({
  default: () => {
    throw new TypeError("Failed to fetch dynamically imported module");
  },
}));

afterEach(() => {
  vi.restoreAllMocks();
  cleanup();
  vi.unstubAllGlobals();
});

test("a part of the client that can't load offers to load the page again", async () => {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
  });
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  start("/play/w1");
  expect((await screen.findByRole("alert")).textContent).toMatch(/The player couldn.t load/);
  expect(screen.getByRole("button", { name: "Reload" })).toBeTruthy();
});

test("a failed deep link leaves the shell usable and its error behind on Home", async () => {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  start("/people/p1/actor");
  expect((await screen.findByRole("alert")).textContent).toContain("This page couldn't load.");
  expect(screen.getByRole("button", { name: "Reload" })).toBeTruthy();
  expect(screen.getByRole("searchbox")).toBeTruthy();
  await act(() => at.navigate("/"));
  expect(await screen.findByRole("button", { name: "Add a library" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Reload" })).toBeNull();
});

test("a card menu that failed to load still closes with Escape", async () => {
  const items = [{ id: "w1", kind: "movie", title: "Tenet", available: true, copies: 1, ids: [] }];
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l1", kind: "movies", name: "Movies" }] } }),
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [{ kind: "recently_added", title: "Recently Added", library: "l1", items }] },
    }),
  });
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Tenet/ }), { key: "ContextMenu" });
  const reload = await screen.findByRole("button", { name: "Reload" });
  fireEvent.keyDown(reload, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "More for Tenet" })));
});
