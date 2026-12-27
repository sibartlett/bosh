import { act, cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { held, ok } from "./forms/testing";
import { at, me, serve, start, type Route } from "./testing";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const batch = "GET /api/v1/search/collections";
const search = "GET /api/v1/search";
const error = { status: 500, code: "internal", message: "Could not read collections.", request_id: "example" };
const row = (library: string) => ({ id: library, library, title: "Night " + library, count: 1 });

function server(routes: Record<string, Route>, count = 2) {
  const items = Array.from({ length: count }, (_, i) => ({ id: "l" + i, name: "Shelf " + i, kind: "movies" }));
  return serve({
    "GET /api/v1/auth/setup": ok({ needed: false }),
    "GET /api/v1/me": ok(me),
    "GET /api/v1/libraries": ok({ items }),
    "GET /api/v1/playlists": ok({ items: [] }),
    [search]: ok({ titles: [], people: [] }),
    ...routes,
  });
}

test("collection search keeps library order and retries just the failed library", async () => {
  const sent = server(
    {
      [batch]: (_, url) => ({
        status: 200,
        body: url.searchParams
          .get("libraries")!
          .split(",")
          .map((id) => (id === "l1" ? error : { items: [row(id)] })),
      }),
      "GET /api/v1/libraries/l1/collections": ok({ items: [row("l1")] }),
    },
    10,
  );
  start("/search?q=night");
  expect(await screen.findByText(error.message)).toBeTruthy();
  expect(screen.getAllByText(/^Night l/)).toHaveLength(9);
  const groups = () => sent.filter((request) => request.route === batch);
  expect(groups().map(({ url }) => url.searchParams.get("libraries"))).toEqual(["l0,l1,l2,l3,l4,l5,l6,l7", "l8,l9"]);
  expect(groups().every(({ url }) => url.searchParams.get("q") === "night")).toBe(true);
  await userEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(await screen.findByText("Night l1")).toBeTruthy();
  expect(screen.getAllByText(/^Night l/).map((item) => item.textContent)).toEqual(
    Array.from({ length: 10 }, (_, i) => "Night l" + i),
  );
  expect(groups()).toHaveLength(2);
  expect(screen.queryByText(error.message)).toBeNull();
});

test("a collection deep link waits for the batch, including failures and their log links", async () => {
  const pages = held();
  server({
    [search]: ok({ titles: [{ id: "film", title: "Night film", kind: "movie" }], people: [] }),
    [batch]: pages.route,
    "GET /api/v1/libraries/l1/collections": ok({ items: [] }),
  });
  const { client } = start("/search?q=night&kind=collections");
  await pages.sent();
  await waitFor(() => expect(client.getQueryState(["search", "night"])?.status).toBe("success"));
  expect(screen.queryByText("Night film")).toBeNull();
  await pages.answer({ status: 200, body: [{ items: [row("l0")] }, error] });
  expect(await screen.findByText(error.message)).toBeTruthy();
  expect(document.querySelector('a[href="/settings/logs/request/example"]')).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("Night l0")).toBeTruthy();
  expect(screen.queryByText("Night film")).toBeNull();
});

test("typing again cancels the old search and collection reads and ignores their late answers", async () => {
  const titles = held();
  const pages = held();
  server({
    [search]: async (_, url) =>
      url.searchParams.get("q") === "n" ? titles.route(_, url) : { status: 200, body: { titles: [], people: [] } },
    [batch]: async (_, url) =>
      url.searchParams.get("q") === "n" ? pages.route(_, url) : { status: 200, body: [{ items: [] }, { items: [] }] },
  });
  const send = globalThis.fetch;
  const old: AbortSignal[] = [];
  vi.stubGlobal("fetch", (request: Request) => {
    if (new URL(request.url).searchParams.get("q") === "n") old.push(request.signal);
    return send(request);
  });
  start("/search?q=n");
  await Promise.all([titles.sent(), pages.sent()]);
  act(() => at.navigate("/search?q=none"));
  await waitFor(() => expect(old.map((signal) => signal.aborted)).toEqual([true, true]));
  await titles.answer({ status: 500, body: error });
  await pages.answer({ status: 200, body: [{ items: [row("l0")] }, { items: [] }] });
  expect(await screen.findByText(/No matches for/)).toBeTruthy();
  expect(screen.queryByText(error.message)).toBeNull();
  expect(screen.queryByText("Night l0")).toBeNull();
});

test("a failed refresh keeps both stale collections and the other library's updated page", async () => {
  const pages = held();
  server({ [batch]: pages.route });
  const { client } = start("/search?q=night");
  await pages.answer({ status: 200, body: [{ items: [row("l0")] }, { items: [row("l1")] }] });
  expect(await screen.findByText("Night l1")).toBeTruthy();
  act(() => {
    void client.invalidateQueries({ queryKey: ["collections"] });
  });
  await pages.answer({ status: 200, body: [error, { items: [] }] });
  expect(await screen.findByText(error.message)).toBeTruthy();
  expect(screen.getByText("Night l0")).toBeTruthy();
  expect(screen.queryByText("Night l1")).toBeNull();
});

test("one Try again retries a whole failed request on a collections deep link", async () => {
  const pages = held();
  server({ [batch]: pages.route });
  start("/search?q=night&kind=collections");
  await pages.answer({ status: 500, body: error });
  await userEvent.click(await screen.findByRole("button", { name: "Try again" }));
  await pages.answer({ status: 200, body: [{ items: [row("l0")] }, { items: [row("l1")] }] });
  expect(await screen.findByText("Night l0")).toBeTruthy();
  expect(screen.getByText("Night l1")).toBeTruthy();
  expect(screen.queryByText(error.message)).toBeNull();
});
