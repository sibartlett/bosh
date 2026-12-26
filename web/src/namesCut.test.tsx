// Names written right to left in the pages of titles (DESIGN.md, "Long names").
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Label } from "./downloads/Label";
import { UpNext } from "./player/markers";
import { MiniBar } from "./player/MiniBar";
import { ARABIC, HEBREW, leftToRight, me, serve, start, type Route } from "./testing";

beforeEach(() => localStorage.clear());

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const resume = { position_ms: 120_000, duration_ms: 600_000 };

function work(id: string, title: string, year: number, more: Record<string, unknown> = {}) {
  return {
    id,
    kind: "movie",
    title,
    year,
    copies: 1,
    available: true,
    origin: "provider",
    ids: [],
    genres: [],
    credits: [],
    watched: false,
    resume,
    ...more,
  };
}

/** A signed-in server with a Movies library, and `routes`. */
function signedIn(routes: Record<string, Route>) {
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [{ id: "l1", name: "Movies", kind: "movies" }] },
    }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    ...routes,
  });
}

test("Continue Watching and search give each name written right to left its own direction, and keep the line's order", async () => {
  const episode = work("e1", HEBREW, 2022, {
    kind: "episode",
    show: { id: "s1", title: ARABIC, season: 1, number: 3 },
    episode: { show: "s1", show_title: ARABIC, season: 1, number: 3, next: true },
  });
  const film = work("w1", HEBREW, 1995);
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [{ kind: "continue_watching", title: "Continue Watching", items: [film, episode] }] },
    }),
    "GET /api/v1/search": () => ({
      status: 200,
      body: { titles: [film, episode], people: [] },
    }),
  });
  start("/");
  const row = await screen.findByRole("region", { name: "Continue Watching" });
  await within(row).findAllByText(HEBREW);
  expect(leftToRight(row)).toEqual([]);
  // What cuts a title has its direction too, or the "…" would take its beginning.
  const titles = (root: Element) => [...root.querySelectorAll("strong")].map((e) => [e.textContent, e.dir]);
  expect(titles(row)).toEqual([HEBREW, ARABIC].map((name) => [name, "auto"]));
  cleanup();
  start("/search?q=x");
  const found = await screen.findAllByRole("link", { name: new RegExp(HEBREW) });
  expect(found.map((link) => link.querySelector("small, .meta") !== null && leftToRight(link))).toEqual([[], []]);
});

test("Up next's card gives each name written right to left its own direction, asking or not", () => {
  const card = (asking: boolean) =>
    render(
      <UpNext
        title={`${ARABIC} · S1 E3 · ${HEBREW}`}
        names={[ARABIC, HEBREW]}
        from="In your queue"
        left={8}
        seconds={10}
        paused={false}
        counting={!asking}
        asking={asking}
        onPlay={() => {}}
        onStay={() => {}}
        onQueue={() => {}}
      />,
    );
  for (const asking of [false, true]) {
    const { container, unmount } = card(asking);
    expect([...container.querySelectorAll("bdi")].map((e) => e.textContent)).toEqual([ARABIC, HEBREW]);
    expect(leftToRight(container)).toEqual([]);
    unmount();
  }
});

test("a download's button names a device written right to left in its own direction, how far it is after it", () => {
  const { container } = render(
    <Label text={`Downloading on ${HEBREW}`} narrow="Coming" names={[HEBREW]}>
      <span className="dl-pct"> 42%</span>
    </Label>,
  );
  expect(container.querySelector(".dl-wide")!.textContent).toBe(`Downloading on ${HEBREW} 42%`);
  expect(container.querySelector(".dl-narrow")!.textContent).toBe("Coming 42%");
  expect(leftToRight(container)).toEqual([]);
});

test("the small player's episode keeps its line's order, each name in its own direction", () => {
  const title = `The Last Train · S1 E3 · ${HEBREW}`;
  const none = () => {};
  const { container } = render(
    <MiniBar title={title} line={null} paused waits={false} share={0} onExpand={none} onToggle={none} onClose={none} />,
  );
  const shown = container.querySelector("strong")!;
  expect(shown.textContent).toBe(title);
  expect([...shown.querySelectorAll("[dir=auto]")].map((e) => e.textContent)).toEqual([HEBREW]);
  expect(leftToRight(shown)).toEqual([]);
});
