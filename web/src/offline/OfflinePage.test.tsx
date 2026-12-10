import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { noteLastHere } from "../downloads/device";
import { serve } from "../testing";
import { OfflinePage } from "./OfflinePage";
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
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={[at]}>
        <OfflinePage ask={ask} />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("opened offline", () => {
  it("is Downloads alone, saying whose server can't be reached, and Go to Home once it answers", async () => {
    noteLastHere({ account: "a1", profile: "p1", owner: "Sam" });
    let answers = false;
    open(async () => answers, "/works/w1");
    expect(await screen.findByRole("heading", { level: 1, name: "Downloads" })).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("Sam’s server can’t be reached.");
    const nav = screen.getByRole("navigation");
    expect([...nav.querySelectorAll("a")].map((a) => a.textContent)).toEqual(["Downloads"]);
    expect(await screen.findByText("Nothing downloaded yet.")).toBeTruthy();

    answers = true;
    window.dispatchEvent(new Event("online"));
    expect(await screen.findByText("Connected to Sam’s server again.")).toBeTruthy();
    // Still on this page until asked to go on.
    expect(screen.getByRole("heading", { level: 1 })).toBeTruthy();
    expect(screen.getByRole("link", { name: "Go to Home" }).getAttribute("href")).toBe("/");
  });

  it("shows no one's downloads when no one used Bosh here", async () => {
    open(async () => false);
    expect(await screen.findByText("Nothing downloaded yet.")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("The server can’t be reached.");
  });
});
