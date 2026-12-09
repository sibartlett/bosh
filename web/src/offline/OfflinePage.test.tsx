import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { serve } from "../testing";
import { OfflinePage, reachable } from "./OfflinePage";

afterEach(() => vi.unstubAllGlobals());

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

describe("opened offline", () => {
  it("says it can't reach the server, and goes on once it answers", async () => {
    let answers = false;
    const goOn = vi.fn();
    const client = new QueryClient();
    render(
      <QueryClientProvider client={client}>
        <OfflinePage ask={async () => answers} onGoOn={goOn} />
      </QueryClientProvider>,
    );
    expect(await screen.findByRole("heading", { level: 1, name: "No downloads on this device" })).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("Can't reach the server.");
    expect(screen.queryByRole("navigation")).toBeNull();

    answers = true;
    await userEvent.click(await screen.findByRole("button", { name: "Try now" }));
    expect(await screen.findByText("Connected again.")).toBeTruthy();
    // Still on this page until asked to go on.
    expect(screen.getByRole("heading", { level: 1 })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(goOn).toHaveBeenCalled();
  });
});
