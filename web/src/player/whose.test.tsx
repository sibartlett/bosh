// Back, Forward and a reload to a player's address after a switch of
// profile (specs/web.md#two-tabs-one-session): another profile's goes
// Home, showing and playing nothing; their own, and one opened afresh, opens.
import type { QueryClient } from "@tanstack/react-query";
import { act, cleanup, renderHook, screen, waitFor } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import type { Me } from "../api";
import { forgetTakenUp } from "../askedAs";
import { nowWatching } from "../signin/session";
import { at, kid, me, serve, settled, start, twoTabs } from "../testing";
import { usePlaying, useWatching } from "./store";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.player(), import("../live/player/LivePlayer"), import("../downloads/OfflinePlayer")]);

vi.mock("hls.js", () => ({ default: class {} }));
// Only that they're opened counts: played, they fail here, and a small one that does opens its address by itself.
vi.mock("../Player", () => ({ PlayerPage: () => null, default: () => null }));
vi.mock("../live/player/LivePlayer", () => ({ LivePlayer: () => null, default: () => null }));
/** What opened, and for whom: a film, a channel or a download kept here. */
const opened = vi.hoisted(() => [] as string[]);
vi.mock("../downloads/OfflinePlayer", () => ({
  OfflinePlayer: ({ profile, work }: { profile: string; work: string }) => {
    useEffect(() => void opened.push(`${profile}: ${work}`), [profile, work]);
    return null;
  },
}));

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  opened.length = 0;
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function household() {
  const session = { who: me as typeof me };
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: session.who }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [], moving_in: null } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
  });
  return twoTabs(session).session;
}

/** Notes each film and channel the player opens, by whose the page is. */
function watchPlayer(session: { who: typeof me }) {
  renderHook(() => {
    const film = usePlaying()?.work;
    const now = useWatching()?.channel ?? film;
    useEffect(() => {
      if (now) opened.push(`${session.who.profile.id}: ${now}`);
    }, [now]);
  });
}

/** This tab, on Home as Sam. */
async function tab() {
  const session = household();
  const { client } = start("/");
  watchPlayer(session);
  await settled(client);
  const visit = async (to: string | number) => {
    act(() => (typeof to === "number" ? at.go(to) : at.navigate(to)));
    // Its page may still have to load, and isn't drawn until it has.
    if (typeof to === "string") await waitFor(() => expect(at.current).toBe(to));
    await settled(client);
  };
  return { client, session, visit };
}

/** The profile is switched, here or `inAnotherTab`. */
async function switched(client: QueryClient, session: { who: typeof me }, who: typeof me, inAnotherTab: boolean) {
  session.who = who;
  act(() => nowWatching(client, who as unknown as Me, inAnotherTab));
  await settled(client);
}

const PLAYERS: [string, string, string][] = [
  ["a film", "/play/w1", "w1"],
  ["a channel", "/live/watch/w1?here", "w1"],
  ["a download kept here", "/play/w1/downloaded", "w1"],
];

describe.each(PLAYERS)("%s", (_, path, what) => {
  test.each([
    ["here", false],
    ["in another tab", true],
  ])("the last profile left before a switch %s isn't opened by Back", async (__, inAnotherTab) => {
    const { client, session, visit } = await tab();
    await visit(path);
    expect(opened).toEqual([`p: ${what}`]);
    await visit("/my-list");
    await visit("/search");
    await switched(client, session, kid, inAnotherTab);
    opened.length = 0;
    await visit(-2);
    await waitFor(() => expect(at.current).toBe("/"));
    expect(opened).toEqual([]);
    expect(screen.getByRole("button", { name: "User menu for Kid" })).toBeTruthy();
  });

  test("their own is, also once they're back from another profile", async () => {
    const { client, session, visit } = await tab();
    await visit(path);
    await visit("/my-list");
    // Still playing, a film or a channel isn't opened again.
    await visit(-1);
    expect(at.current).toBe(path);
    await visit("/my-list");
    await switched(client, session, kid, false);
    await switched(client, session, me, false);
    opened.length = 0;
    await visit(-1);
    expect(at.current).toBe(path);
    expect(opened).toEqual([`p: ${what}`]);
  });

  test("the same one opened afresh by the next profile is theirs", async () => {
    const { client, session, visit } = await tab();
    await visit(path);
    await visit("/my-list");
    await switched(client, session, kid, false);
    opened.length = 0;
    await visit(path);
    expect(at.current).toBe(path);
    expect(opened).toEqual([`kid: ${what}`]);
  });

  test("loaded again, it opens for whoever opened it, and goes Home for another", async () => {
    const { visit, session } = await tab();
    await visit(path);
    const { key } = at;
    for (const who of [me, kid]) {
      cleanup();
      forgetTakenUp();
      session.who = who;
      opened.length = 0;
      const { client } = start(path, { reloaded: key });
      watchPlayer(session);
      await settled(client);
      await waitFor(() => expect(at.current).toBe(who === me ? path : "/"));
      expect(opened).toEqual(who === me ? [`p: ${what}`] : []);
    }
  });
});
