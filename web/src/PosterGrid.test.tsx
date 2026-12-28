import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, expect, test, vi } from "vitest";
import type { WorkSummary } from "./api";
import * as browse from "./browse";
import { PosterGrid } from "./PosterGrid";
import { setTvMode, stopTv } from "./shell/tv";
import { me, serve } from "./testing";

afterEach(() => {
  cleanup();
  stopTv();
  localStorage.removeItem("bosh-tv");
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test("appending reuses a focused poster until its details, viewer or layout change", async () => {
  serve({
    "GET /api/v1/libraries/needs-match": () => ({ status: 200, body: { items: [{ id: "a" }] } }),
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  client.setQueryData(["me"], { ...me, profile: { ...me.profile, role: "member" } });
  const grid = (works: WorkSummary[]) => (
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <PosterGrid works={works} place="library" />
      </MemoryRouter>
    </QueryClientProvider>
  );
  const first = { id: "a", title: "Alien", kind: "movie", available: true, listable: true, year: 1979 };
  const next = { ...first, id: "b", title: "Blade Runner", year: 1982 };
  const card = vi.spyOn(browse, "PosterCard");
  const { rerender } = render(grid([first]));
  const link = screen.getByRole("link", { name: "Alien 1979" });
  act(() => link.focus());
  card.mockClear();
  rerender(grid([first, next]));
  expect(card.mock.calls.map(([props]) => props.work.id)).toEqual(["b"]);
  expect(document.activeElement).toBe(link);

  const updated = { ...first, origin: "unidentified" };
  rerender(grid([updated, next]));
  expect(screen.getByRole("link", { name: "Alien 1979 · Waiting for its details" })).toBe(link);
  client.setQueryData(["me"], me);
  rerender(grid([updated, next]));
  expect(await screen.findByRole("link", { name: "Alien 1979 · Not matched yet" })).toBe(link);
  expect(document.activeElement).toBe(link);

  act(() => setTvMode(true));
  rerender(grid([updated, next]));
  expect(screen.queryByRole("button", { name: "More for Alien" })).toBeNull();
  act(() => setTvMode(false));
  rerender(grid([updated, next]));
  expect(screen.getByRole("button", { name: "More for Alien" })).toBeTruthy();
});
