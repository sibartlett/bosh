import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "./ahead";
import { at, events, me, serve, settled, start, type Route, noFacts } from "./testing";
import { PHONE } from "./ui";
import { refreshWatchState } from "./watchState";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

// The player isn't tested here.
vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => {
  localStorage.clear();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const movies = { id: "l1", name: "Movies", kind: "movies" };
const member = { ...me, profile: { ...me.profile, role: "member" } };

function work(id: string, title: string, year: number | null, more: Record<string, unknown> = {}) {
  return {
    id,
    kind: "movie",
    title,
    year,
    ...noFacts,
    copies: [],
    available: true,
    origin: "provider",
    ids: [],
    genres: [],
    credits: [],
    watched: false,
    ...more,
  };
}

const work_ = (id: string) => work(id, "Tenet", 2020, { library: movies, duration_ms: 9_000_000 });

function signedIn(routes: Record<string, Route>, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    ...routes,
  });
}

/** Tenet, 40 minutes into its 2½ hours, as the server keeps it: marks change it. */
function tenetServer(who: unknown = me) {
  const place = { position_ms: 2_400_000, duration_ms: 9_000_000 };
  let watched = false;
  const tenet = () => ({
    ...work("w1", "Tenet", 2020, { duration_ms: 9_000_000, library: movies }),
    watched,
    ...(watched ? { held: place } : { resume: place }),
  });
  const sent = signedIn(
    {
      "GET /api/v1/works/w1": () => ({ status: 200, body: tenet() }),
      "PUT /api/v1/works/w1/watched": (body) => {
        const was = watched;
        watched = (body as { watched: boolean }).watched;
        return {
          status: 200,
          body: {
            watched,
            ...(watched ? { held: place } : { resume: place }),
            was_watched: was,
            undo: was ? "w1.1.5" : "w0.0.-",
          },
        };
      },
    },
    who,
  );
  return sent;
}

test("More marks a work watched for anyone, says so, and Undo puts it back", async () => {
  const sent = tenetServer(member);
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  // A member has the marks, not the administrators' tools.
  expect(screen.queryByText("For administrators")).toBeNull();
  expect(screen.queryByRole("button", { name: /Scan its folder/ })).toBeNull();
  await user.click(screen.getByRole("button", { name: /Mark as watched.*Takes it off Continue Watching/ }));

  expect(await screen.findByText("Marked as watched.")).toBeTruthy();
  expect(sent.find((s) => s.route === "PUT /api/v1/works/w1/watched")?.body).toEqual({ watched: true });
  // In the facts line, and as the details' Watch status.
  expect(screen.getAllByText("Watched")).toHaveLength(2);
  expect(screen.queryByRole("button", { name: "Resume" })).toBeNull();
  // Unmarking would bring its place back.
  await user.click(screen.getByRole("button", { name: "More" }));
  expect(screen.getByRole("button", { name: /Mark as unwatched.*Back to Resume, 1 hr 50 min left/ })).toBeTruthy();
  await user.keyboard("{Escape}");

  await user.click(screen.getByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Undone.")).toBeTruthy();
  const marks = sent.filter((s) => s.route === "PUT /api/v1/works/w1/watched");
  expect(marks.at(-1)?.body).toEqual({ watched: false, restore: "w0.0.-" });
  expect(screen.queryByText("Watched")).toBeNull();
  expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
});

test("an administrator's More has the marks, then their tools", async () => {
  tenetServer();
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  const menu = screen.getByRole("dialog", { name: "More for Tenet" });
  // After phones' Done.
  const items = within(menu)
    .getAllByRole("button")
    .map((b) => b.textContent)
    .filter((text) => text !== "Done");
  expect(items[0]).toMatch(/^Mark as watched/);
  expect(within(menu).getByText("For administrators")).toBeTruthy();
  expect(within(menu).getByRole("button", { name: /Scan its folder/ })).toBeTruthy();
});

test("a mark refused says why, and offers no Undo", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: work("w1", "Tenet", 2020) }),
    "PUT /api/v1/works/w1/watched": () => ({
      status: 500,
      body: { code: "internal", message: "The mark couldn't be kept." },
    }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Mark as watched.*Shows it as seen/ }));
  expect(await screen.findByText("The mark couldn't be kept.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
});

test("Continue Watching's × takes a work off, and Undo puts it back", async () => {
  const resume = { position_ms: 120_000, duration_ms: 600_000 };
  const heat = work("w1", "Heat", 1995, { resume });
  const ronin = work("w2", "Ronin", 1998, { resume });
  const tenet = work("w3", "Tenet", 2020, { resume });
  let hidden = false;
  const sent = signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [
          {
            kind: "continue_watching",
            title: "Continue Watching",
            items: hidden ? [heat, tenet] : [heat, ronin, tenet],
          },
        ],
      },
    }),
    "PUT /api/v1/works/w2/hidden": (body) => {
      const was = hidden;
      hidden = (body as { hidden: boolean }).hidden;
      return { status: 200, body: { hidden, was_hidden: was } };
    },
  });
  const user = userEvent.setup();
  start();

  const row = await screen.findByRole("region", { name: "Continue Watching" });
  expect(within(row).getByRole("button", { name: "Remove Heat from Continue Watching" })).toBeTruthy();
  await user.click(within(row).getByRole("button", { name: "Remove Ronin from Continue Watching" }));
  expect(within(row).queryByRole("link", { name: /Ronin/ })).toBeNull();
  expect(within(row).getByText(/Removed/).textContent).toMatch(/Removed Ronin\./);
  // Focus goes on to the next work.
  expect(document.activeElement).toBe(within(row).getByRole("button", { name: /^Resume Tenet / }));
  expect(sent.find((s) => s.route === "PUT /api/v1/works/w2/hidden")?.body).toEqual({ hidden: true });

  await user.click(within(row).getByRole("button", { name: "Undo" }));
  expect(await within(row).findByText("Put back.")).toBeTruthy();
  expect(await within(row).findByRole("button", { name: /^Resume Ronin / })).toBeTruthy();
  expect(sent.filter((s) => s.route === "PUT /api/v1/works/w2/hidden").at(-1)?.body).toEqual({ hidden: false });
  await vi.waitFor(() =>
    expect(document.activeElement).toBe(within(row).getByRole("button", { name: /^Resume Ronin / })),
  );
});

test("the last work taken off leaves its Undo, which focus goes to", async () => {
  const resume = { position_ms: 120_000, duration_ms: 600_000 };
  let hidden = false;
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: hidden
          ? []
          : [
              {
                kind: "continue_watching",
                title: "Continue Watching",
                items: [work("w2", "Ronin", 1998, { resume })],
              },
            ],
      },
    }),
    "PUT /api/v1/works/w2/hidden": () => {
      hidden = true;
      return { status: 200, body: { hidden: true, was_hidden: false } };
    },
  });
  const user = userEvent.setup();
  start();
  const row = await screen.findByRole("region", { name: "Continue Watching" });
  await user.click(within(row).getByRole("button", { name: "Remove Ronin from Continue Watching" }));
  const undo = await screen.findByRole("button", { name: "Undo" });
  expect(document.activeElement).toBe(undo);
});

const onPhone = (phone: boolean) =>
  void vi.stubGlobal("matchMedia", (query: string) => ({
    matches: phone && query === PHONE,
    addEventListener: () => {},
    removeEventListener: () => {},
  }));

/**
 * Home with `titles` to go on with (`w1`, `w2`…), on a slow server: each ×
 * and Undo is saved once the test answers it, and Home too while it holds.
 */
function slowContinue(...titles: string[]) {
  const works = titles.map((title, i) =>
    work(`w${i + 1}`, title, 2020, { resume: { position_ms: 120_000, duration_ms: 600_000 } }),
  );
  const off = new Set<string>();
  // Played on another device as its × is saved: on Home again.
  const played = new Set<string>();
  // Refused, once the test answers them.
  const refused = new Set<string>();
  const server = { hold: false, down: false, homes: [] as (() => void)[], saves: [] as (() => void)[] };
  const save = (id: string) => (body: unknown) =>
    new Promise<{ status: number; body: unknown }>((answer) => {
      const { hidden } = body as { hidden: boolean };
      server.saves.push(() => {
        if (refused.has(id)) return answer({ status: 500, body: { code: "internal", message: `Not ${id}.` } });
        const was = off.has(id);
        if (hidden) off.add(id);
        else off.delete(id);
        answer({ status: 200, body: { hidden, was_hidden: was } });
      });
    });
  const sent = signedIn({
    "GET /api/v1/home": async () => {
      const items = works.filter((w) => !off.has(w.id) || played.has(w.id));
      if (server.hold) await new Promise<void>((answer) => server.homes.push(answer));
      if (server.down) return { status: 400, body: { code: "bad_request", message: "Not now." } };
      return { status: 200, body: { rows: [{ kind: "continue_watching", title: "Continue Watching", items }] } };
    },
    ...Object.fromEntries(works.map((w) => [`PUT /api/v1/works/${w.id}/hidden`, save(w.id)])),
  });
  const user = userEvent.setup();
  return {
    server,
    user,
    play: (id: string) => void played.add(id),
    refuse: (id: string) => void refused.add(id),
    allow: (id: string) => void refused.delete(id),
    leave: (id: string) => void off.add(id),
    remove: async (title: string) =>
      user.click(await screen.findByRole("button", { name: `Remove ${title} from Continue Watching` })),
    undo: () => screen.getByRole("button", { name: "Undo" }),
    cards: () => screen.queryAllByRole("button", { name: /^Resume / }).map((card) => card.textContent),
    homes: () => sent.filter((s) => s.route === "GET /api/v1/home").length,
  };
}

test("works taken off one after another stay off while the server is slow, and focus stays in the row", async () => {
  const { server, remove, undo, cards, homes } = slowContinue("Heat", "Ronin", "Tenet");
  const { client } = start();
  await remove("Heat");
  await remove("Ronin");
  expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Resume Tenet / }));
  // Heat's is saved: Home is read again, and still lists Ronin.
  const before = homes();
  server.saves[0]!();
  await vi.waitFor(() => expect(homes()).toBe(before + 1));
  await settled(client);
  expect(cards()).toHaveLength(1);

  await remove("Tenet");
  expect(document.activeElement).toBe(undo());
  server.saves[1]!();
  server.saves[2]!();
  await vi.waitFor(() => expect(homes()).toBeGreaterThan(before + 1));
  await settled(client);
  expect(cards()).toHaveLength(0);
  expect(document.activeElement).toBe(undo());
});

test("a work taken off stays off when another's × stops Home being read again", async () => {
  const { server, remove, cards, homes } = slowContinue("Heat", "Ronin", "Tenet");
  const { client } = start();
  await remove("Heat");
  await remove("Ronin");
  const before = homes();
  server.saves[0]!();
  await vi.waitFor(() => expect(homes()).toBe(before + 1));
  await settled(client);
  // What's kept of Home lists Ronin, whose own reading of it Tenet's × stops.
  server.hold = true;
  server.saves[1]!();
  await vi.waitFor(() => expect(server.homes).toHaveLength(1));
  await remove("Tenet");
  await act(() => new Promise((heard) => setTimeout(heard, 0)));
  expect(cards()).toHaveLength(0);
});

test("Home that couldn't be read again after a × says so, without the work", async () => {
  const { server, remove, cards, homes } = slowContinue("Heat", "Ronin");
  const { client } = start();
  await remove("Heat");
  await remove("Ronin");
  const before = homes();
  server.saves[0]!();
  await vi.waitFor(() => expect(homes()).toBe(before + 1));
  await settled(client);
  // What's kept of Home lists Ronin.
  server.down = true;
  server.saves[1]!();
  expect(await screen.findByRole("button", { name: "Retry" })).toBeTruthy();
  await settled(client);
  expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  expect(cards()).toHaveLength(0);
});

test("a work taken off, then played elsewhere, is on Home again once it's read", async () => {
  const { server, remove, cards, play } = slowContinue("Ronin");
  const { client } = start();
  await remove("Ronin");
  play("w1");
  server.saves[0]!();
  await vi.waitFor(() => expect(cards()).toHaveLength(1));
  await settled(client);
  expect(cards()).toHaveLength(1);
});

test("a work saved as taken off once Home is left isn't brought back by a Home read before that", async () => {
  const { server, remove, cards } = slowContinue("Heat", "Ronin", "Tenet");
  const { client } = start();
  await remove("Heat");
  await remove("Ronin");
  server.hold = true;
  server.saves[0]!();
  await vi.waitFor(() => expect(server.homes).toHaveLength(1));
  act(() => at.navigate("/libraries/l1"));
  await vi.waitFor(() => expect(cards()).toHaveLength(0));
  server.saves[1]!();
  await vi.waitFor(() => expect(client.getQueryData<{ size: number }>(["home-off"])?.size).toBeLessThan(2));
  server.hold = false;
  server.homes[0]!();
  await settled(client);
  act(() => at.navigate("/"));
  await vi.waitFor(() => expect(cards().length).toBeGreaterThan(0));
  await settled(client);
  expect(cards()).toHaveLength(1);
});

test("two titles refused at once are both back, with no Undo for either", async () => {
  const { server, remove, cards, refuse } = slowContinue("Heat", "Ronin");
  const { client } = start();
  await remove("Heat");
  await remove("Ronin");
  refuse("w1");
  refuse("w2");
  server.saves[1]!();
  server.saves[0]!();
  await vi.waitFor(() => expect(cards()).toHaveLength(2));
  await settled(client);
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  expect(screen.getByText(/^Not w[12]\.$/)).toBeTruthy();
});

test("another title's late refusal is said under the Undo line, which stays and still works", async () => {
  const { server, user, remove, undo, cards, refuse } = slowContinue("Heat", "Ronin", "Tenet");
  const { client } = start();
  await remove("Heat");
  await remove("Ronin");
  undo().focus();
  refuse("w1");
  server.saves[0]!();
  const reason = await screen.findByText("Not w1.");
  await settled(client);
  // A line of its own, each said by a screen reader without the other.
  const line = screen.getByText("Ronin", { selector: "bdi" }).closest("[role=status]")!;
  expect(line.textContent).toBe("Removed Ronin. Undo");
  expect(reason.closest("[role=status]")).not.toBe(line);
  expect(reason.closest("[role=status]")!.previousElementSibling).toBe(line);
  expect(document.activeElement).toBe(undo());

  server.saves[1]!();
  await settled(client);
  await user.click(undo());
  await vi.waitFor(() => expect(server.saves).toHaveLength(3));
  server.saves[2]!();
  expect(await screen.findByText("Put back.")).toBeTruthy();
  await vi.waitFor(() => expect(cards()).toHaveLength(3));
  // Heat still couldn't be taken off.
  expect(screen.getByText("Not w1.")).toBeTruthy();
});

test("a refusal goes once it's no longer so: the title taken off again, or gone from Home", async () => {
  const { server, remove, cards, refuse, allow, leave } = slowContinue("Heat", "Ronin", "Tenet");
  const { client } = start();
  const refused = async (at: number) => {
    refuse("w1");
    server.saves[at]!();
    await screen.findByText("Not w1.");
    await settled(client);
  };
  await remove("Heat");
  await remove("Ronin");
  await refused(0);
  // Another title's × leaves it.
  await remove("Tenet");
  expect(screen.getByText("Not w1.")).toBeTruthy();
  await remove("Heat");
  expect(screen.queryByText("Not w1.")).toBeNull();
  expect(screen.getByText("Heat", { selector: ".row-note bdi" })).toBeTruthy();

  await refused(3);
  expect(cards()).toHaveLength(1);
  // Watched on another device.
  allow("w1");
  leave("w1");
  await act(() => client.invalidateQueries({ queryKey: ["home"] }));
  await vi.waitFor(() => expect(cards()).toHaveLength(0));
  expect(screen.queryByText("Not w1.")).toBeNull();
});

test("a × refused after its Undo was pressed says nothing: the title is where it was asked to be", async () => {
  const { server, user, remove, undo, cards, refuse, allow } = slowContinue("Heat", "Ronin");
  const { client } = start();
  await remove("Heat");
  await user.click(undo());
  refuse("w1");
  server.saves[0]!();
  await vi.waitFor(() => expect(server.saves).toHaveLength(2));
  expect(undo()).toBeTruthy();
  allow("w1");
  server.saves[1]!();
  expect(await screen.findByText("Put back.")).toBeTruthy();
  await settled(client);
  expect(cards()).toHaveLength(2);
  expect(screen.queryByText("Not w1.")).toBeNull();
});

test("a × and its Undo both refused say nothing: focus goes from Undo to the title, back where it was", async () => {
  const { server, user, remove, undo, cards, refuse } = slowContinue("Heat", "Ronin");
  const { client } = start();
  await remove("Heat");
  undo().focus();
  await user.click(undo());
  refuse("w1");
  server.saves[0]!();
  await vi.waitFor(() => expect(server.saves).toHaveLength(2));
  server.saves[1]!();
  await vi.waitFor(() => expect(cards()).toHaveLength(2));
  await settled(client);
  expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Resume Heat / }));
  expect(screen.queryByText("Not w1.")).toBeNull();
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
});

test("a work whose Undo is refused stays off, even while Home can't be read", async () => {
  const { server, user, remove, undo, cards, refuse } = slowContinue("Heat", "Ronin");
  const { client } = start();
  await remove("Ronin");
  await user.click(undo());
  server.down = true;
  server.saves[0]!();
  await vi.waitFor(() => expect(server.saves).toHaveLength(2));
  refuse("w2");
  server.saves[1]!();
  expect(await screen.findByText("Not w2.")).toBeTruthy();
  await settled(client);
  expect(cards()).toHaveLength(1);
});

test.each([
  ["scrolls to it", 0],
  ["leaves the page where the viewer has scrolled meanwhile", 900],
])("a work put back gets focus and %s", async (_, scrolled) => {
  const { server, user, remove, undo } = slowContinue("Heat", "Ronin");
  const { client } = start();
  await remove("Ronin");
  server.saves[0]!();
  await settled(client);
  await user.click(undo());
  await vi.waitFor(() => expect(server.saves).toHaveLength(2));
  vi.stubGlobal("scrollY", scrolled);
  const focus = vi.spyOn(HTMLElement.prototype, "focus");
  server.saves[1]!();
  await vi.waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Resume Ronin / })));
  expect(focus.mock.lastCall?.[0]?.preventScroll ?? false).toBe(scrolled > 0);
});

test("a work taken off stays off Home left and come back to before it's saved", async () => {
  const { server, remove, cards, homes } = slowContinue("Heat", "Ronin", "Tenet");
  const { client } = start();
  await remove("Heat");
  await remove("Ronin");
  act(() => at.navigate("/libraries/l1"));
  await vi.waitFor(() => expect(cards()).toHaveLength(0));
  // Heat's is saved: Home is asked for again on coming back, and still lists Ronin.
  server.saves[0]!();
  await settled(client);
  const before = homes();
  act(() => at.navigate("/"));
  await vi.waitFor(() => expect(homes()).toBe(before + 1));
  await settled(client);
  expect(cards()).toHaveLength(1);
  server.saves[1]!();
  await settled(client);
  expect(cards()).toHaveLength(1);
});

test("a work whose × is refused is back even while Home can't be read", async () => {
  const { server, remove, cards, refuse } = slowContinue("Ronin");
  const { client } = start();
  await remove("Ronin");
  expect(cards()).toHaveLength(0);
  refuse("w1");
  server.down = true;
  server.saves[0]!();
  expect(await screen.findByText("Not w1.")).toBeTruthy();
  await settled(client);
  expect(cards()).toHaveLength(1);
});

test("the only work put back while Home can't be read keeps the row, with focus, until it can", async () => {
  const { server, user, remove, undo, cards } = slowContinue("Ronin");
  const { client } = start();
  await remove("Ronin");
  server.saves[0]!();
  await settled(client);
  await user.click(undo());
  await vi.waitFor(() => expect(server.saves).toHaveLength(2));
  server.down = true;
  server.saves[1]!();
  const retry = await screen.findByRole("button", { name: "Retry" });
  await settled(client);
  expect(document.activeElement).toBe(screen.getByText("Put back."));
  server.down = false;
  await user.click(retry);
  await vi.waitFor(() => expect(cards()).toHaveLength(1));
});

test("the row leaving with focus on what it says gives it to what the page has", async () => {
  const { server, user, remove, undo, leave } = slowContinue("Ronin");
  const { client } = start();
  await remove("Ronin");
  server.saves[0]!();
  await settled(client);
  await user.click(undo());
  await vi.waitFor(() => expect(server.saves).toHaveLength(2));
  server.down = true;
  server.saves[1]!();
  const retry = await screen.findByRole("button", { name: "Retry" });
  await settled(client);
  const note = screen.getByText("Put back.");
  expect(document.activeElement).toBe(note);
  // Watched on another device before Home can be read.
  leave("w1");
  server.down = false;
  fireEvent.click(retry);
  await vi.waitFor(() => expect(note.isConnected).toBe(false));
  expect(document.activeElement).not.toBe(document.body);
});

test("focus goes to Put back, not to another title's refusal, while Home can't be read", async () => {
  const { server, user, remove, undo, refuse } = slowContinue("Heat", "Ronin");
  const { client } = start();
  await remove("Heat");
  await remove("Ronin");
  refuse("w1");
  server.saves[0]!();
  await screen.findByText("Not w1.");
  server.saves[1]!();
  await settled(client);
  await user.click(undo());
  await vi.waitFor(() => expect(server.saves).toHaveLength(3));
  server.down = true;
  server.saves[2]!();
  const note = await screen.findByText("Put back.");
  await vi.waitFor(() => expect(document.activeElement).toBe(note));
  expect(screen.getByText("Not w1.")).toBeTruthy();
});

test("Undo pressed twice keeps its line, with focus, until the work is back", async () => {
  const { server, user, remove, undo } = slowContinue("Ronin");
  const { client } = start();
  await remove("Ronin");
  server.saves[0]!();
  await settled(client);
  await user.dblClick(undo());
  await vi.waitFor(() => expect(server.saves).toHaveLength(2));
  server.saves[1]!();
  await vi.waitFor(() => expect(server.saves).toHaveLength(3));
  await act(() => new Promise((heard) => setTimeout(heard, 0)));
  expect(document.activeElement).toBe(undo());
  server.saves[2]!();
  await vi.waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Resume Ronin / })));
});

test("on a phone, the card after one taken off is brought to the row's start; not on a desk (#491)", async () => {
  const brought = vi.fn();
  const own = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = function (this: Element, how) {
    if (this.matches(".resume-item")) brought(this.getAttribute("data-work"), how);
  };
  onTestFinished(() => {
    Element.prototype.scrollIntoView = own;
  });
  for (const phone of [true, false]) {
    brought.mockClear();
    onPhone(phone);
    const { remove } = slowContinue("Heat", "Ronin");
    start();
    await remove("Heat");
    const next = screen.getByRole("button", { name: /^Resume Ronin / });
    expect(document.activeElement).toBe(next);
    expect(brought.mock.calls).toEqual(
      phone
        ? [
            [
              next.closest("[data-work]")!.getAttribute("data-work"),
              { block: "nearest", inline: "start", behavior: "instant" },
            ],
          ]
        : [],
    );
    cleanup();
  }
});

test.each([
  ["just into sight", false, 900],
  ["to the row's start on a phone", true, 1200],
])(
  "a work put back out of sight in the shelf is brought %s, though the page was scrolled too",
  async (_, phone, by) => {
    onPhone(phone);
    const { scrollBy, scrollIntoView } = Element.prototype;
    Element.prototype.scrollIntoView = () => {};
    onTestFinished(() => {
      Object.assign(Element.prototype, { scrollBy, scrollIntoView });
    });
    const { server, user, remove, undo } = slowContinue("Heat", "Ronin");
    const { client } = start();
    await remove("Ronin");
    server.saves[0]!();
    await settled(client);
    await user.click(undo());
    await vi.waitFor(() => expect(server.saves).toHaveLength(2));
    // The shelf shows 400 of its pixels, and the card is 1,200 on, 100 wide.
    vi.stubGlobal("scrollY", 900);
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      if (this.matches(".poster-row")) return new DOMRect(0, 0, 400, 200);
      return this.matches(".resume-item") ? new DOMRect(1200, 0, 100, 200) : new DOMRect(0, 0, 0, 0);
    });
    const scrolled = vi.fn();
    Element.prototype.scrollBy = scrolled;
    server.saves[1]!();
    await vi.waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Resume Ronin / })));
    // Sideways only: the page stays where it was scrolled to.
    expect(scrolled.mock.calls).toEqual([[{ left: by, behavior: "instant" }]]);
  },
);

test("a work put back takes neither the next one's Undo nor focus the viewer moved on", async () => {
  const { server, user, remove, undo, cards } = slowContinue("Heat", "Ronin");
  const { client } = start();
  await remove("Heat");
  server.saves[0]!();
  await settled(client);
  await user.click(undo());
  await remove("Ronin");
  server.saves[1]!();
  await vi.waitFor(() => expect(cards()).toHaveLength(1));
  await settled(client);
  expect(screen.getByText("Ronin", { selector: ".row-note bdi" })).toBeTruthy();
  server.saves[2]!();
  await settled(client);

  await user.click(undo());
  const link = screen.getByRole("link", { name: "Movies" });
  link.focus();
  server.saves[3]!();
  await vi.waitFor(() => expect(cards()).toHaveLength(2));
  await settled(client);
  expect(document.activeElement).toBe(link);
});

test("Undo puts the last work back, with focus on it, though other refreshes overtake its own", async () => {
  const ronin = work("w2", "Ronin", 1998, { resume: { position_ms: 120_000, duration_ms: 600_000 } });
  const stream = events();
  let hidden = false;
  // From Undo on, each reading of Home waits for the test.
  let hold = false;
  const waiting: (() => void)[] = [];
  signedIn({
    "GET /api/v1/home": async () => {
      const items = hidden ? [] : [ronin];
      if (hold) await new Promise<void>((answer) => waiting.push(answer));
      return { status: 200, body: { rows: [{ kind: "continue_watching", title: "Continue Watching", items }] } };
    },
    "PUT /api/v1/works/w2/hidden": (body) => {
      const was = hidden;
      hidden = (body as { hidden: boolean }).hidden;
      return { status: 200, body: { hidden, was_hidden: was } };
    },
  });
  const user = userEvent.setup();
  const { client } = start();
  await user.click(await screen.findByRole("button", { name: "Remove Ronin from Continue Watching" }));
  await settled(client);
  hold = true;
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(waiting).toHaveLength(1));
  for (const count of [2, 3]) {
    stream.send("work_changed", { work: "w2", fields: ["hidden"], profile_seq: count });
    await vi.waitFor(() => expect(waiting).toHaveLength(count));
  }
  // Undo's own is long overtaken, and Home isn't in: nothing has moved.
  await act(() => new Promise((heard) => setTimeout(heard, 0)));
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Undo" }));
  for (const answer of waiting) answer();
  await vi.waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Resume Ronin / })));
});

test("a mark made elsewhere updates the badge and the place without a reload", async () => {
  const stream = events();
  let watched = false;
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({
      status: 200,
      body: { total: 1, items: [work("w3", "Tenet", 2020, { watched })] },
    }),
  });
  start("/libraries/l1");
  expect(await screen.findByRole("link", { name: "Tenet 2020" })).toBeTruthy();
  watched = true;
  stream.send("work_changed", { work: "w3", fields: ["watched", "progress"], profile_seq: 7 });
  expect(await screen.findByRole("link", { name: "Tenet 2020 Watched" })).toBeTruthy();
});

test("a place moving on asks for the work and Home at most every half minute, and the lists once it stops", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let work = 0;
  let lists = 0;
  signedIn({
    "GET /api/v1/works/w3": () => {
      work += 1;
      return { status: 200, body: work_("w3") };
    },
    "GET /api/v1/libraries/l1/works": () => {
      lists += 1;
      return { status: 200, body: { total: 1, items: [work_("w3")] } };
    },
  });
  start("/works/w3");
  expect(await screen.findByRole("heading", { level: 1, name: "Tenet" })).toBeTruthy();
  stream.send("work_changed", { work: "w3", fields: ["progress"], profile_seq: 8 });
  await vi.waitFor(() => expect(work).toBe(2));
  stream.send("work_changed", { work: "w3", fields: ["progress"], profile_seq: 9 });
  await vi.advanceTimersByTimeAsync(10_000);
  expect(work).toBe(2);
  await vi.advanceTimersByTimeAsync(25_000);
  await vi.waitFor(() => expect(work).toBe(3));
  // No list is shown here, so none is asked for; still, none was asked while it moved.
  expect(lists).toBe(0);
});

test("a × refused says why and brings Home back as the server has it", async () => {
  const resume = { position_ms: 120_000, duration_ms: 600_000 };
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [
          {
            kind: "continue_watching",
            title: "Continue Watching",
            items: [work("w1", "Heat", 1995, { resume }), work("w2", "Ronin", 1998, { resume })],
          },
        ],
      },
    }),
    "PUT /api/v1/works/w2/hidden": () => ({
      status: 500,
      body: { code: "internal", message: "The mark couldn't be kept." },
    }),
  });
  const user = userEvent.setup();
  start();
  const row = await screen.findByRole("region", { name: "Continue Watching" });
  await user.click(within(row).getByRole("button", { name: "Remove Ronin from Continue Watching" }));
  expect(await within(row).findByText("The mark couldn't be kept.")).toBeTruthy();
  expect(await within(row).findByRole("button", { name: /^Resume Ronin / })).toBeTruthy();
});

test.each([
  ["its season was asked for", { episodes: [{ id: "e1" }] }],
  ["its show can't be told", undefined],
])("playing an episode asks again whether its show is followed, when %s", async (_, season) => {
  const client = new QueryClient();
  client.setQueryData(["work", "s1"], { kind: "show", following: false });
  client.setQueryData(["show", "s1"], { seasons: [] });
  if (season) client.setQueryData(["season", "s1", 1], season);
  await refreshWatchState(client, "e1");
  expect(client.getQueryState(["work", "s1"])?.isInvalidated).toBe(true);
});

test("the last work's × refused gives focus from its Undo to the reason", async () => {
  const items = [work("w1", "Heat", 1995, { resume: { position_ms: 120_000, duration_ms: 600_000 } })];
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [{ kind: "continue_watching", title: "Continue Watching", items }] },
    }),
    "PUT /api/v1/works/w1/hidden": () => ({
      status: 500,
      body: { code: "internal", message: "The mark couldn't be kept." },
    }),
  });
  const user = userEvent.setup();
  start();
  await user.click(await screen.findByRole("button", { name: "Remove Heat from Continue Watching" }));
  const reason = await screen.findByText("The mark couldn't be kept.");
  await vi.waitFor(() => expect(document.activeElement).toBe(reason));
});
