// A Downloads row's play (specs/web.md#offline-downloads): as Play does
// (playHere.ts), the stream while Bosh answers at home, else the download
// kept here, away from home too.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { MemoryRouter } from "react-router";
import { forgetTakenUp, onSwitchedElsewhere, PROFILE, SWITCHED, takeUp } from "../askedAs";
import { deviceId } from "../profile";
import { meQuery } from "../signin/session";
import * as push from "./push";
import { me, serve, type Route } from "../testing";
import { forgetCollecting, readHere } from "./collector";
import { RemoveAsk } from "./Control";
import { Downloads } from "./DownloadsPage";
import { forgetStored, keptDownload, stored, storeKept } from "./testing";

vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual<typeof import("./kept")>()));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  forgetStored();
  forgetCollecting();
  forgetTakenUp();
  vi.unstubAllGlobals();
});

/** Where Heat's row plays, kept here, with the server saying whether this device is at home. */
async function rowPlays(home: boolean, routes: Record<string, Route> = {}): Promise<string | null> {
  serve({
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: [], others: [] } }),
    "GET /api/v1/devices": () => ({
      status: 200,
      body: { devices: [], may_send: false, may_manage: false, chosen: [] },
    }),
    ...routes,
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  client.setQueryData(meQuery.queryKey, { ...me, server: { home } });
  storeKept(keptDownload({ work: "w1", title: "Heat" }));
  await readHere(me.profile.id, me.account.id);
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <Downloads online />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  const link = await screen.findByRole("link", { name: /Heat/ });
  return link.getAttribute("href");
}

test("at home, with Bosh answering, a row streams", async () => {
  expect(await rowPlays(true)).toBe("/play/w1");
});

test("away from home, a row plays the download kept here", async () => {
  expect(await rowPlays(false)).toBe("/play/w1/downloaded");
});

test("turning off download reminders leaves this browser subscribed to other alerts", async () => {
  vi.spyOn(push, "pushPossible").mockReturnValue(true);
  vi.spyOn(push, "usePushAnswer").mockReturnValue("on");
  const refuse = vi.spyOn(push, "refusePush").mockResolvedValue();
  const both = { bosh: true, push: true };
  const prefs = { kinds: { download_ready: both, requests: both }, summary_at: 540 };
  const put = vi.fn((body: unknown) => ({ status: 200, body }));
  await rowPlays(true, {
    "GET /api/v1/notifications/settings": () => ({ status: 200, body: prefs }),
    "PUT /api/v1/notifications/settings": put,
  });
  await userEvent.click(
    await screen.findByRole("switch", { name: /Notify me when downloads are ready/, checked: true }),
  );
  await waitFor(() =>
    expect(put.mock.calls[0]?.[0]).toEqual({
      ...prefs,
      kinds: { download_ready: { bosh: true, push: false }, requests: both },
    }),
  );
  expect(refuse).not.toHaveBeenCalled();
});

test("several removed are told as the profile that removed them, or not until its next check-in", async () => {
  const kept = ["d1", "d2"].map((id) => keptDownload({ id, work: id }));
  storeKept(...kept);
  const sent = serve({
    // Another tab switches as the first is told.
    "DELETE /api/v1/conversions/d1": () => {
      takeUp("kid");
      return { status: 204 };
    },
  });
  takeUp("p");
  const done = vi.fn();
  render(
    <QueryClientProvider client={new QueryClient()}>
      <RemoveAsk kept={kept} what="season 1" reachable onDone={done} />
    </QueryClientProvider>,
  );
  await userEvent.click(screen.getByRole("button", { name: "Remove 2 downloads" }));
  await waitFor(() => expect(done).toHaveBeenCalled());
  expect(sent.map((s) => [s.route, s.headers.get(PROFILE)])).toEqual([["DELETE /api/v1/conversions/d1", "p"]]);
  expect(stored.kept.get("d2")?.state).toBe("removed");
});

test("a removal that finds another tab switched profile isn't announced to the next one", async () => {
  takeUp(me.profile.id);
  const heard = onSwitchedElsewhere(async () => takeUp("kid", true));
  let asked = false;
  await rowPlays(true, {
    "DELETE /api/v1/conversions/d1": () => {
      asked = true;
      return { status: 409, body: { code: SWITCHED, message: "" } };
    },
  });
  await userEvent.click(screen.getByRole("button", { name: "Remove Heat from this device" }));
  await waitFor(() => expect(asked).toBe(true));
  await act(() => new Promise((done) => setTimeout(done, 50)));
  expect(document.body.textContent).not.toContain("Removed");
  heard();
});

test("one removed here that the server hasn't heard of isn't listed as coming", async () => {
  const removed = keptDownload({ id: "d2", work: "w2", title: "Ronin", state: "removed", have: 0 });
  storeKept(removed);
  const download = { ...removed, device: deviceId(), size: "720p", state: "ready", removing: false };
  await rowPlays(true, {
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: [download], others: [] } }),
  });
  await screen.findByRole("link", { name: /Heat/ });
  expect(screen.queryByText("Ronin")).toBeNull();
});

test("a failed one's Try again can't be pressed twice: the second would ask for one that's gone", async () => {
  const failed = { id: "x4", work: "w4", copy: "c4", title: "Ronin", device: deviceId(), size: "720p" };
  let answer = (): void => undefined;
  const answered = new Promise<void>((done) => (answer = done));
  const again = vi.fn(async () => {
    await answered;
    return { status: 201, body: { downloads: [] } };
  });
  await rowPlays(true, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: { downloads: [{ ...failed, state: "failed", removing: false }], others: [] },
    }),
    "POST /api/v1/conversions/x4/again": again,
  });
  const retry = await screen.findByRole("button", { name: "Try again" });
  await userEvent.dblClick(retry);
  expect(retry.getAttribute("aria-disabled")).toBe("true");
  // Focus stays on it, should it be refused.
  expect(document.activeElement).toBe(retry);
  answer();
  await waitFor(() => expect(retry.getAttribute("aria-disabled")).toBe("false"));
  expect(again).toHaveBeenCalledTimes(1);
});
