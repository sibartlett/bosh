// A Downloads row's play (specs/web.md#offline-downloads): as Play does
// (playHere.ts), the stream while Bosh answers at home, else the download
// kept here, away from home too.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { MemoryRouter } from "react-router";
import { meQuery } from "../signin/session";
import * as push from "./push";
import { me, serve, type Route } from "../testing";
import { forgetCollecting, readHere } from "./collector";
import { Downloads } from "./DownloadsPage";
import { forgetStored, keptDownload, storeKept } from "./testing";

vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual<typeof import("./kept")>()));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  forgetStored();
  forgetCollecting();
  vi.unstubAllGlobals();
});

/** Where Heat's row plays, kept here, with the server saying whether this device is at home. */
async function rowPlays(home: boolean, routes: Record<string, Route> = {}): Promise<string | null> {
  serve({
    ...routes,
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: [], others: [] } }),
    "GET /api/v1/devices": () => ({
      status: 200,
      body: { devices: [], may_send: false, may_manage: false, chosen: [] },
    }),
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
