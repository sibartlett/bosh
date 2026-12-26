import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, renderHook, screen, waitFor } from "@testing-library/react";
import { useContext, type ReactNode } from "react";
import { MemoryRouter, useLocation } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { pages } from "../ahead";
import { lastHere, noteLastHere } from "../downloads/device";
import { build } from "../screens";
import { forgetPageVersion, startAtKeptVersion, useServerReach } from "../shell/serverReach";
import { me, serve } from "../testing";
import { OfflinePage, OfflineSwitch } from "./OfflinePage";
import { answerWithin } from "./keep";
import { CheckConnection, GoOffline, reachable } from "./reach";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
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
        <OfflinePage profile={lastHere()?.profile ?? undefined} ask={ask} reconnect={reconnect} />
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

describe("switching in place", () => {
  it.each([null, {}])("prepares Downloads only before the worker controls the tab (controller %j)", (controller) => {
    vi.stubGlobal("navigator", { serviceWorker: { controller } });
    const load = vi.spyOn(pages, "downloads").mockImplementation(() => new Promise(() => {}));
    serve({ "GET /api/v1/server": () => ({ status: 200, body: { version: "1" } }) });
    const client = new QueryClient();
    const shell = (goOffline?: () => void) => (
      <QueryClientProvider client={client}>
        <CheckConnection profile="p" lost={vi.fn()} goOffline={goOffline} />
      </QueryClientProvider>
    );
    const view = render(shell());
    expect(load).not.toHaveBeenCalled();
    view.rerender(shell(vi.fn()));
    expect(load).toHaveBeenCalledTimes(controller === null ? 1 : 0);
  });

  function Whole() {
    const goOffline = useContext(GoOffline);
    const { pathname, search, hash, state } = useLocation();
    return (
      <main id="content" tabIndex={-1}>
        <button onClick={() => goOffline?.("p")}>Bosh is gone</button>
        <output aria-label="At">{pathname + search + hash + JSON.stringify(state)}</output>
      </main>
    );
  }

  /** The whole app, gone offline from a button, with Home kept in its cache. */
  type Answer = () => { status: number; body?: unknown; raw?: string };
  async function switched(
    answer: Answer,
    setup: Answer = () => ({ status: 200, body: { needed: false, keys_needed: false } }),
  ) {
    noteLastHere({ account: "a", profile: "p", owner: "Sam" });
    serve({
      "GET /api/v1/server": () => ({ status: 200, body: { version: "1", name: null } }),
      "GET /api/v1/me": answer,
      "GET /api/v1/auth/setup": setup,
    });
    const client = new QueryClient();
    client.setQueryData(["me"], me);
    client.setQueryData(["home"], { rows: [] });
    render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[{ pathname: "/works/w1", search: "?a=b", hash: "#c", state: "kept" }]}>
          <OfflineSwitch initial={false}>
            <Whole />
          </OfflineSwitch>
        </MemoryRouter>
      </QueryClientProvider>,
    );
    const button = screen.getByRole("button", { name: "Bosh is gone" });
    button.focus();
    act(() => button.click());
    await screen.findByRole("heading", { level: 1, name: "Downloads" });
    return client;
  }
  const whole = () => screen.findByRole("button", { name: "Bosh is gone" });
  const page = () => screen.getByLabelText("At").textContent;
  const heard = () => document.getElementById("announce")?.textContent;

  it("says so and moves focus to Downloads", async () => {
    await switched(() => ({ status: 502, raw: "" }));
    await waitFor(() => expect(document.activeElement).toBe(document.getElementById("content")));
    await waitFor(() => expect(heard()).toBe("Sam’s server can’t be reached."));
  });

  it("stays offline until who's signed in can be read, then keeps what the same person had", async () => {
    let gone = true;
    let asked = 0;
    const client = await switched(() => {
      asked += 1;
      return gone
        ? { status: 503, body: { code: "starting", message: "Bosh is starting." } }
        : { status: 200, body: { ...me, profile: { ...me.profile, limits: "new" } } };
    });
    await waitFor(() => expect(asked).toBe(1));
    expect(screen.getByRole("heading", { level: 1, name: "Downloads" })).toBeTruthy();
    gone = false;
    act(() => void window.dispatchEvent(new Event("online")));
    await whole();
    expect(client.getQueryData(["home"])).toEqual({ rows: [] });
    // With who they are now, so what their limits hide since can be dropped.
    expect(client.getQueryData(["me"])).toMatchObject({ profile: { limits: "new" } });
    expect(client.getQueryState(["home"])?.isInvalidated).toBe(true);
    // On the page they left.
    expect(page()).toBe('/works/w1?a=b#c"kept"');
    await waitFor(() => expect(document.activeElement).toBe(document.getElementById("content")));
  });

  it("hands over to the whole app when Bosh waits for a backup's keys", async () => {
    await switched(
      () => ({ status: 503, body: { code: "unavailable", message: "Bosh waits for its keys." } }),
      () => ({ status: 200, body: { needed: false, keys_needed: true } }),
    );
    expect(await whole()).toBeTruthy();
  });

  it("keeps nothing for another profile", async () => {
    const client = await switched(() => ({ status: 200, body: { ...me, profile: { ...me.profile, id: "other" } } }));
    await whole();
    // Nor the page they were on.
    expect(page()).toMatch(/^\/downloads/);
    expect(client.getQueryData(["home"])).toBeUndefined();
    expect(client.getQueryData(["me"])).toBeUndefined();
  });
});

describe("a page kept for offline, once Bosh answers", () => {
  it.each([
    ["updated meanwhile", "1", "newer"],
    ["the same", "2", null],
  ])("says the server was updated only when it was (%s)", async (_, was, state) => {
    forgetPageVersion();
    localStorage.setItem("bosh-server-version", JSON.stringify({ build: build(), version: was }));
    serve({ "GET /api/v1/server": () => ({ status: 200, body: { version: "2", name: null } }) });
    startAtKeptVersion();
    const client = new QueryClient();
    const { result } = renderHook(() => useServerReach(), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    });
    await waitFor(() => expect(client.getQueryData(["server"])).toBeTruthy());
    await waitFor(() => expect(result.current.state).toBe(state));
    localStorage.clear();
    forgetPageVersion();
  });
});
