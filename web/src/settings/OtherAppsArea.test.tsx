import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { me, serve, start } from "../testing";
import type { components } from "../schema";
import { askAgainIn } from "./OtherAppsArea";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("Quick Connect turns off from its switch, and says what off means", async () => {
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/other-apps/settings": () => ({
      status: 200,
      body: { quick_connect: true, discovery: true, discovery_state: "listening" },
    }),
    "PATCH /api/v1/other-apps/settings": (body) => ({
      status: 200,
      body: { quick_connect: true, discovery: true, discovery_state: "listening", ...(body as object) },
    }),
  });
  start("/settings/other-apps");
  const toggle = await screen.findByRole("switch", { name: /Quick Connect/ });
  expect(toggle.getAttribute("aria-checked")).toBe("true");
  await userEvent.click(toggle);
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/other-apps/settings").map((s) => s.body)).toEqual([
      { quick_connect: false },
    ]),
  );
  expect(await screen.findByText(/Quick Connect off\. Saved\./)).toBeTruthy();
  expect(screen.getByText(/apps hide their Quick Connect button/)).toBeTruthy();
});

function serveSettings(settings: { discovery: boolean; discovery_state: string | null }) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/other-apps/settings": () => ({ status: 200, body: { quick_connect: true, ...settings } }),
    "PATCH /api/v1/other-apps/settings": (body) => ({
      status: 200,
      body: { quick_connect: true, ...settings, ...(body as object), discovery_state: "off" },
    }),
  });
}

test("Answering apps looking for servers turns off from its switch", async () => {
  const sent = serveSettings({ discovery: true, discovery_state: "listening" });
  start("/settings/other-apps");
  const toggle = await screen.findByRole("switch", { name: /Apps find Bosh on the network/ });
  expect(toggle.getAttribute("aria-checked")).toBe("true");
  expect(screen.getByText(/on UDP port 7359/)).toBeTruthy();
  await userEvent.click(toggle);
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/other-apps/settings").map((s) => s.body)).toEqual([
      { discovery: false },
    ]),
  );
  expect(await screen.findByText(/Apps don't find Bosh by themselves\. Saved\./)).toBeTruthy();
  expect(screen.getByText(/people type its address in them/)).toBeTruthy();
});

test("A port another program has is said, while it's on", async () => {
  serveSettings({ discovery: true, discovery_state: "port_taken" });
  start("/settings/other-apps");
  expect(await screen.findByText("Another program has UDP port 7359.")).toBeTruthy();
  expect(screen.getByText(/Jellyfin, perhaps, on this computer/)).toBeTruthy();
});

test("Nothing is said of the port while it's off", async () => {
  serveSettings({ discovery: false, discovery_state: "off" });
  start("/settings/other-apps");
  const toggle = await screen.findByRole("switch", { name: /Apps find Bosh on the network/ });
  expect(toggle.getAttribute("aria-checked")).toBe("false");
  expect(screen.queryByText("Another program has UDP port 7359.")).toBeNull();
});

test("The page asks again only while discovery catches up, or the port is taken", () => {
  const at = (discovery: boolean, discovery_state: components["schemas"]["DiscoveryState"] | null) =>
    askAgainIn({ quick_connect: true, discovery, discovery_state });
  expect(at(true, "listening")).toBe(false);
  expect(at(true, "off")).toBe(1000);
  expect(at(true, "starting")).toBe(1000);
  expect(at(true, "port_taken")).toBe(30_000);
  expect(at(true, "failed")).toBe(30_000);
  expect(at(false, "off")).toBe(false);
  expect(at(false, "listening")).toBe(1000);
  expect(at(false, "port_taken")).toBe(1000);
  expect(at(false, "not_on_ipv4")).toBe(false);
  expect(at(true, "not_on_ipv4")).toBe(false);
  expect(at(true, null)).toBe(false);
});

test("Turned on, the page follows discovery until it answers", async () => {
  let asked = 0;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/other-apps/settings": () => {
      asked += 1;
      return {
        status: 200,
        body: { quick_connect: true, discovery: true, discovery_state: asked < 2 ? "off" : "port_taken" },
      };
    },
  });
  start("/settings/other-apps");
  expect(await screen.findByText("Another program has UDP port 7359.", undefined, { timeout: 3000 })).toBeTruthy();
});

test("Stuck catching up, the page asks each second for half a minute, then each half minute", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    let asked = 0;
    serve({
      "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
      "GET /api/v1/me": () => ({ status: 200, body: me }),
      "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
      // On, but discovery never catches up: its setting can't be read.
      "GET /api/v1/other-apps/settings": () => {
        asked += 1;
        return { status: 200, body: { quick_connect: true, discovery: true, discovery_state: "off" } };
      },
    });
    start("/settings/other-apps");
    await waitFor(() => expect(asked).toBe(1));
    await vi.advanceTimersByTimeAsync(10_000);
    expect(asked).toBeGreaterThanOrEqual(9);
    await vi.advanceTimersByTimeAsync(25_000);
    const quick = asked;
    expect(quick).toBeGreaterThanOrEqual(25);
    // A minute on: twice more, not sixty.
    await vi.advanceTimersByTimeAsync(60_000);
    expect(asked - quick).toBeGreaterThanOrEqual(1);
    expect(asked - quick).toBeLessThanOrEqual(3);
  } finally {
    vi.useRealTimers();
  }
});
