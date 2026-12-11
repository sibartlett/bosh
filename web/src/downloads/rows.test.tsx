// A Downloads row's play (specs/web.md#offline-downloads): as Play does
// (playHere.ts), the stream while Bosh answers at home, else the download
// kept here, away from home too.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { MemoryRouter } from "react-router";
import { meQuery } from "../signin/session";
import { me, serve } from "../testing";
import { forgetCollecting, readHere } from "./collector";
import { Downloads } from "./DownloadsPage";
import { forgetStored, keptDownload, storeKept } from "./testing";

vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual<typeof import("./kept")>()));

afterEach(() => {
  cleanup();
  forgetStored();
  forgetCollecting();
  vi.unstubAllGlobals();
});

/** Where Heat's row plays, kept here, with the server saying whether this device is at home. */
async function rowPlays(home: boolean): Promise<string | null> {
  serve({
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
