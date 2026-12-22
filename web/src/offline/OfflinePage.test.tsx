import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { lastHere, noteLastHere } from "../downloads/device";
import { serve } from "../testing";
import { OfflinePage } from "./OfflinePage";
import { answerWithin } from "./keep";
import { reachable } from "./reach";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  noteLastHere(null);
});

describe("the server answering again", () => {
  it("is Bosh's own answer", async () => {
    serve({ "GET /api/v1/server": () => ({ status: 200, body: { version: "0.4.0", name: null } }) });
    expect(await reachable()).toBe(true);
  });

  it("releases a stalled request before the next check", async () => {
    vi.useFakeTimers();
    try {
      const fetch = vi.fn((_request: Request) => new Promise<Response>(() => {}));
      vi.stubGlobal("fetch", fetch);
      const answer = reachable();
      await vi.advanceTimersByTimeAsync(answerWithin);
      expect(await answer).toBe(false);
      expect(fetch.mock.calls[0]?.[0].signal.aborted).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("isn't a proxy's error, a portal's page, or no answer", async () => {
    serve({ "GET /api/v1/server": () => ({ status: 502, raw: "<h1>Bad Gateway</h1>" }) });
    expect(await reachable()).toBe(false);
    serve({
      "GET /api/v1/server": () => ({
        status: 200,
        raw: "<html>Welcome aboard</html>",
        headers: { "Content-Type": "text/html" },
      }),
    });
    expect(await reachable()).toBe(false);
    vi.stubGlobal("fetch", () => Promise.reject(new TypeError("Failed to fetch")));
    expect(await reachable()).toBe(false);
  });
});

function open(ask: () => Promise<boolean>, at = "/") {
  const reconnect = vi.fn();
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={[at]}>
        <OfflinePage profile={lastHere()?.profile} ask={ask} reconnect={reconnect} />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return reconnect;
}

describe("opened offline", () => {
  it("is Downloads alone, saying whose server can't be reached, and reconnects automatically", async () => {
    noteLastHere({ account: "a1", profile: "p1", owner: "Sam" });
    let answers = false;
    const reconnect = open(async () => answers, "/works/w1");
    expect(await screen.findByRole("heading", { level: 1, name: "Downloads" })).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("Sam’s server can’t be reached.");
    const nav = screen.getByRole("navigation");
    expect([...nav.querySelectorAll("a")].map((a) => a.textContent)).toEqual(["Downloads"]);
    expect(await screen.findByText("Nothing downloaded yet.")).toBeTruthy();

    answers = true;
    window.dispatchEvent(new Event("online"));
    await waitFor(() => expect(reconnect).toHaveBeenCalledOnce());
  });

  it("shows no one's downloads when no one used Bosh here", async () => {
    open(async () => false);
    expect(await screen.findByText("Nothing downloaded yet.")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("The server can’t be reached.");
  });
});
