import { cleanup, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { me, serve, start } from "./testing";

// The player's code can't be fetched: the server was updated, or went away.
// A mock factory that throws reaches React wrapped in vitest's own error,
// so the failure comes as the browser gives it, when the page is shown.
vi.mock("./Player", () => ({
  PlayerPage: () => {
    throw new TypeError("Failed to fetch dynamically imported module");
  },
}));

afterEach(() => {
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
