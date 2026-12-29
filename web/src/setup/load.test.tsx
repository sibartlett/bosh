import { cleanup, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { serve, start } from "../testing";

// Setup's piece of the client, gone from a server updated since the page opened.
const failure = vi.hoisted(
  () => new TypeError("Failed to fetch dynamically imported module: /assets/SetupPage-abc.js"),
);
vi.mock("./SetupPage", () => {
  throw failure;
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test("setup that can't load says so, with Reload, rather than a blank page", async () => {
  serve({ "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: true } }) });
  const caught = vi.fn();
  start("/setup", { onCaughtError: caught });
  // The test's loader wraps the failure in its own words, so either of the boundary's messages.
  expect(await screen.findByRole("button", { name: "Reload" })).toBeTruthy();
  expect(caught).toHaveBeenCalledOnce();
  const error = caught.mock.calls[0]![0];
  expect(error.cause ?? error).toBe(failure);
  expect(screen.getByRole("alert").textContent).toMatch(/Setup couldn't load\.|Something went wrong showing Setup\./);
});
