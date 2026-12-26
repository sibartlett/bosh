// Two tabs of one browser, one session: a switch of profile in one, while
// the other shows, or is still sending, what's the profile before's
// (specs/web.md#two-tabs-one-session).
import {
  defaultScheduler,
  MutationObserver as ChangeObserver,
  notifyManager,
  QueryClient,
  QueryClientProvider,
  QueryObserver,
} from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useEffect, useRef, type ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "./ahead";
import { api, call, Failure, type Me } from "./api";
import {
  droppedOn,
  forNow,
  forgetTakenUp,
  inTurn,
  isDropped,
  isDroppedHere,
  isDroppedRead,
  isSwitching,
  noteDropped,
  onSwitchedElsewhere,
  overtakeSaves,
  profileTakenUp,
  savedBeforeSwitching,
  sentAfter,
  SWITCHED,
  takeUp,
  whichDropped,
} from "./askedAs";
import { playlistsQuery } from "./collections/data";
import { pageShown, promptMounted, settleConfirmation } from "./confirm/confirmation";
import { useGone } from "./downloads/gone";
import { usePreferences } from "./notices";
import { askPasskey, canceled, makePasskey } from "./passkeys/webauthn";
import { useSentTo } from "./player/whose";
import { usePlaying, useWatching } from "./player/store";
import { Changes, newQueryClient } from "./queries";
import { uploadBackup } from "./settings/backups";
import { askWho, nowWatching, useSwitchProfile } from "./signin/session";
import { fetchSubtitles } from "./subtitles";
import { Dialog } from "./ui";
import {
  at,
  DROPPED,
  kid,
  LEFT_BEHIND,
  me,
  noConnection,
  remoteSockets,
  serve,
  settled,
  start,
  twoTabs,
  type Handler,
  type Route,
  UNREACHABLE,
} from "./testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.player(), import("./downloads/OfflinePlayer"), import("./live/player/LivePlayer")]);

vi.mock("hls.js", () => ({ default: class {} }));
/** Whose the player of a download kept here was, each time one closed. */
const closedFor = vi.hoisted(() => [] as string[]);
vi.mock("./downloads/OfflinePlayer", () => ({
  OfflinePlayer: ({ profile }: { profile: string }) => {
    const now = useRef(profile);
    now.current = profile;
    useEffect(() => () => void closedFor.push(now.current), []);
    return null;
  },
}));

const alex = { ...me, profile: { id: "alex", name: "Alex", role: "member" } };

/** A promise settled by hand. */
function held() {
  let settle!: () => void;
  const promise = new Promise<void>((resolve) => (settle = resolve));
  return { promise, settle };
}

const title = (id: string, more: object = {}) => ({
  id,
  kind: "movie",
  title: id,
  year: 1995,
  copies: 1,
  available: true,
  origin: "provider",
  ...more,
});

/**
 * The server both tabs share: whose the session is (`who`, switched by the
 * other tab), Home as that profile's, and, as the server does, a request
 * naming another profile refused before anything's done. `done` is what
 * wasn't, and for whom.
 */
function household(more: Record<string, Route> = {}) {
  const session = { who: me as typeof me };
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: session.who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l1", name: "Movies", kind: "movies" }] } }),
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [
          {
            kind: "recently_added",
            title: "Recently Added in Movies",
            library: "l1",
            items: [title(session.who === me ? "Heat" : "Bluey")],
          },
        ],
        moving_in: null,
      },
    }),
    ...more,
  });
  return twoTabs(session);
}

/** Each time the page draws, whose name it has over whose title; and each time the cache changes, the same of what it holds. */
function watched(client: QueryClient) {
  const drawn = new Set<string>();
  const drawing = new MutationObserver(() => {
    const name = screen.queryByRole("button", { name: /^User menu for/ })?.getAttribute("aria-label");
    for (const of of ["Heat", "Bluey"])
      if (screen.queryByRole("link", { name: `${of} 1995` })) drawn.add(`${name}: ${of}`);
  });
  drawing.observe(document.body, { childList: true, subtree: true, attributes: true, characterData: true });
  const kept = new Set<string>();
  client.getQueryCache().subscribe(() => {
    const who = client.getQueryData<Me>(["me"])?.profile.name;
    const rows = client.getQueryData<{ rows: { items: { title: string }[] }[] }>(["home"])?.rows;
    if (rows) kept.add(`${who}: ${rows[0]?.items[0]?.title}`);
  });
  return { drawn, kept };
}

/** Neither profile's title was ever drawn under the other's name, nor the next one's held as the one before's. */
function unmixed({ drawn, kept }: ReturnType<typeof watched>) {
  expect(kept).not.toContain("Sam: Bluey");
  expect(drawn).not.toContain("User menu for Sam: Bluey");
  expect(drawn).not.toContain("User menu for Kid: Heat");
  expect(drawn).toContain("User menu for Kid: Bluey");
}

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  forgetTakenUp();
});
afterEach(() => {
  cleanup();
  notifyManager.setScheduler(defaultScheduler);
  vi.unstubAllGlobals();
});

describe("the page", () => {
  test("never holds the next profile's Home as the one before's, asked for again after another tab switched", async () => {
    const { session, refused } = household();
    const { client } = start("/");
    expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
    const seen = watched(client);
    session.who = kid;
    // The window's focus asks again, before this tab hears of the switch.
    act(() => void client.invalidateQueries({ queryKey: ["home"] }));
    expect(await screen.findByRole("link", { name: "Bluey 1995" })).toBeTruthy();
    await settled(client);
    unmixed(seen);
    // Heard once: nothing's asked for again and again.
    expect(refused).toEqual(["GET /api/v1/home"]);
    expect(profileTakenUp()).toBe("kid");
  });

  test("nor the one before's as the next's, found switched by asking who's signed in", async () => {
    const { session } = household();
    const { client } = start("/");
    expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
    const seen = watched(client);
    session.who = kid;
    act(() => void client.invalidateQueries({ queryKey: ["me"] }));
    expect(await screen.findByRole("link", { name: "Bluey 1995" })).toBeTruthy();
    unmixed(seen);
  });

  test("an answer about who's signed in from before a switch here doesn't undo it", async () => {
    const slow = held();
    const reached = held();
    let first = true;
    const { session } = household({
      "GET /api/v1/me": async () => {
        const who = session.who;
        if (first) {
          first = false;
          reached.settle();
          await slow.promise;
        }
        return { status: 200, body: who };
      },
    });
    takeUp("p");
    const client = new QueryClient();
    const asked = askWho(client);
    await reached.promise;
    session.who = kid;
    nowWatching(client, kid as unknown as Me);
    slow.settle();
    expect((await asked).profile.id).toBe("kid");
    expect(profileTakenUp()).toBe("kid");
  });
});

describe("a request", () => {
  const list = () => call(api.GET("/api/v1/my-list"));
  const change = () => call(api.PUT("/api/v1/live/pins", { body: { groups: [] } }));
  const routes: Record<string, Route> = {
    "GET /api/v1/my-list": () => ({ status: 200, body: { items: [] } }),
    "PUT /api/v1/live/pins": () => ({ status: 204 }),
  };

  test("read again when the session went to another profile and back; a change isn't", async () => {
    const { session, done, refused } = household(routes);
    takeUp("p");
    const stop = onSwitchedElsewhere(async () => void (session.who = me));
    session.who = kid;
    expect(await list()).toEqual({ items: [] });
    session.who = kid;
    await expect(change()).rejects.toMatchObject({ status: 409, code: SWITCHED });
    expect(done).toEqual([]);
    expect(refused).toEqual(["GET /api/v1/my-list", "PUT /api/v1/live/pins"]);
    stop();
  });

  test("always refused, or who's signed in not to be had, isn't asked for without end", async () => {
    const { session, refused } = household(routes);
    takeUp("p");
    const stop = onSwitchedElsewhere(() => Promise.reject(new Failure(0, "No answer.")));
    session.who = kid;
    await expect(list()).rejects.toBeInstanceOf(Failure);
    expect(refused).toHaveLength(3);
    stop();
  });

  test("answered once the page is another profile's isn't its answer", async () => {
    const slow = held();
    household({
      "GET /api/v1/my-list": async () => {
        await slow.promise;
        return { status: 200, body: { items: [] } };
      },
    });
    takeUp("p");
    const asked = list();
    takeUp("kid");
    slow.settle();
    await expect(asked).rejects.toMatchObject({ code: SWITCHED });
  });
});

test("subtitles beside a stream name no profile: the stream's own key opens them", async () => {
  const { refused } = household({ "GET /api/v1/streams/key/subtitles.vtt": () => ({ status: 200, raw: "WEBVTT" }) });
  takeUp("kid");
  const { text } = await fetchSubtitles("/api/v1/streams/key/subtitles.vtt", new AbortController().signal);
  expect(text).toBe("WEBVTT");
  expect(refused).toEqual([]);
});

describe("a change made before a switch", () => {
  const routes: Record<string, Route> = { "PUT /api/v1/live/pins": () => ({ status: 204 }) };
  const pins = (groups: string[]) => call(api.PUT("/api/v1/live/pins", { body: { groups } }));

  test("isn't sent as the next profile, waiting on another", async () => {
    const { session, done } = household(routes);
    takeUp("p");
    const first = held();
    const waiting = first.promise.then(forNow(() => pins(["news"])));
    session.who = kid;
    takeUp("kid");
    first.settle();
    await expect(waiting).rejects.toMatchObject({ code: SWITCHED });
    expect(done).toEqual([]);
    await pins(["cartoons"]);
    expect(done).toEqual(["Kid: PUT /api/v1/live/pins"]);
  });

  test("nor in a queue of changes, the page drawn again meanwhile", async () => {
    const slow = held();
    const { session, done } = household({
      "PUT /api/v1/live/pins": async () => {
        await slow.promise;
        return { status: 204 };
      },
    });
    takeUp("p");
    const client = new QueryClient({ mutationCache: new Changes() });
    client.mount();
    const options = { scope: { id: "pins" }, mutationFn: pins };
    const sends = [new ChangeObserver(client, options), new ChangeObserver(client, options)] as const;
    const answers = Promise.allSettled([sends[0].mutate(["news"]), sends[1].mutate(["news", "sport"])]);
    await waitFor(() => expect(done).toEqual(["Sam: PUT /api/v1/live/pins"]));
    session.who = kid;
    takeUp("kid");
    // A page drawn again gives its waiting change the functions it has now.
    sends[1].setOptions({ ...options, mutationFn: (groups: string[]) => pins(groups) });
    slow.settle();
    expect((await answers)[1]).toMatchObject({ status: "rejected", reason: { code: SWITCHED } });
    expect(done).toEqual(["Sam: PUT /api/v1/live/pins"]);
    client.unmount();
  });

  test("refused after it, doesn't put back what it drew ahead", async () => {
    const { session } = household(routes);
    takeUp("p");
    const client = new QueryClient({ mutationCache: new Changes() });
    const onError = vi.fn();
    const change = new ChangeObserver(client, { mutationFn: pins, onError });
    session.who = kid;
    const stop = onSwitchedElsewhere(async () => takeUp("kid"));
    await expect(change.mutate(["news"])).rejects.toMatchObject({ code: SWITCHED });
    expect(onError).not.toHaveBeenCalled();
    stop();
  });

  test("nor with a passkey used once the page is another's", async () => {
    const get = async () => {
      takeUp("kid");
      return {};
    };
    vi.stubGlobal("navigator", { credentials: { get } });
    takeUp("p");
    const refused = await askPasskey({ publicKey: { challenge: "AAAA" } }).catch((error: unknown) => error);
    expect(canceled(refused)).toBe(true);
  });

  test("Undo on Home, behind the × it undoes", async () => {
    const slow = held();
    const resume = { position_ms: 120_000, duration_ms: 600_000 };
    const { session, done } = household({
      "GET /api/v1/home": () => ({
        status: 200,
        body: {
          rows: [
            {
              kind: "continue_watching",
              title: "Continue Watching",
              items: session.who === me ? [title("Heat", { resume }), title("Ronin", { resume })] : [],
            },
          ],
        },
      }),
      "PUT /api/v1/works/Heat/hidden": async () => {
        await slow.promise;
        return { status: 200, body: { hidden: true, was_hidden: false } };
      },
    });
    const { client } = start("/");
    const user = userEvent.setup();
    const row = await screen.findByRole("region", { name: "Continue Watching" });
    await user.click(within(row).getByRole("button", { name: "Remove Heat from Continue Watching" }));
    await user.click(within(row).getByRole("button", { name: "Undo" }));
    session.who = kid;
    await act(() => client.invalidateQueries({ queryKey: ["me"] }));
    slow.settle();
    await settled(client);
    expect(done).toEqual(["Sam: PUT /api/v1/works/Heat/hidden"]);
    // Neither what Sam took off nor what became of it is told to the kid.
    expect(screen.queryByRole("region", { name: "Continue Watching" })).toBeNull();
  });

  test("the editor's, saved before this tab hears of the switch", async () => {
    const { session, done, refused } = household({ "POST /api/v1/playlists": () => ({ status: 201, body: {} }) });
    start("/playlists/new");
    const user = userEvent.setup();
    await user.type(await screen.findByRole("textbox", { name: "Name" }), "Rainy days");
    session.who = kid;
    await user.click(screen.getByRole("button", { name: "Make the playlist" }));
    await screen.findByRole("button", { name: "User menu for Kid" });
    expect(refused).toContain("POST /api/v1/playlists");
    expect(done).toEqual([]);
    // Nor left for the kid to save as theirs.
    expect((await screen.findByRole<HTMLInputElement>("textbox", { name: "Name" })).value).toBe("");
  });

  test("the editor's, answered just before it, doesn't take the kid to what Sam made", async () => {
    const lists = held();
    let made = false;
    const { session } = household({
      "POST /api/v1/playlists": () => {
        made = true;
        return { status: 201, body: { id: "rainy" } };
      },
      "GET /api/v1/playlists": async () => {
        if (made && session.who === me) await lists.promise;
        return { status: 200, body: { items: [] } };
      },
    });
    const { client } = start("/playlists/new");
    const user = userEvent.setup();
    // Shown somewhere (a picker): read again once one's made, before the editor's left.
    const shown = new QueryObserver(client, playlistsQuery).subscribe(() => {});
    await user.type(await screen.findByRole("textbox", { name: "Name" }), "Rainy days");
    await user.click(screen.getByRole("button", { name: "Make the playlist" }));
    await waitFor(() => expect(made).toBe(true));
    session.who = kid;
    act(() => void client.invalidateQueries({ queryKey: ["me"] }));
    await screen.findByRole("button", { name: "User menu for Kid" });
    lists.settle();
    await settled(client);
    expect(at.current).toBe("/playlists/new");
    shown();
  });

  test("a backup sent again once the password is given", async () => {
    let asked = false;
    const { session, done } = household({
      "POST /api/v1/server/backups/uploads": () => {
        if (asked) return { status: 201, body: { id: "b1" } };
        asked = true;
        return { status: 403, body: { code: "confirmation_required", message: "Confirm it's you." } };
      },
    });
    takeUp("p");
    const unmount = promptMounted();
    pageShown("/settings/backups");
    const refusal = expect(uploadBackup(new Blob(["SQLite format 3"]))).rejects.toMatchObject({ code: SWITCHED });
    await waitFor(() => expect(asked).toBe(true));
    session.who = kid;
    takeUp("kid");
    await act(async () => settleConfirmation(true));
    await refusal;
    expect(done).toEqual(["Sam: POST /api/v1/server/backups/uploads"]);
    unmount();
    pageShown("/");
  });
});

describe("a switch here", () => {
  /** What switches profile, and removes downloads, on a page of `client`'s. */
  const page = (client: QueryClient) =>
    renderHook(() => ({ switching: useSwitchProfile(), gone: useGone() }), {
      wrapper: ({ children }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
    }).result;

  const removedWith = (body: unknown) => (body as { removed?: string[] }).removed;
  const canceledWith = (body: unknown) => (body as { canceled?: string[] }).canceled;

  test("pressed with no connection, it was never made, so nothing waits to know", async () => {
    const { done } = household({ "POST /api/v1/auth/switch": () => ({ status: 200, body: kid }) });
    takeUp("p");
    const client = newQueryClient();
    const here = page(client);
    noConnection(client);
    await act(() => expect(here.current.switching.mutateAsync({ profile: "kid" })).rejects.toThrow(UNREACHABLE));
    expect(isSwitching()).toBe(false);
    expect(done).toEqual([]);
  });

  test("carries out with it what was removed on Downloads, Undo still offered, as the profile before", async () => {
    let asked: unknown;
    const { session, done } = household({
      "POST /api/v1/auth/switch": (body) => {
        asked = body;
        return { status: 200, body: (session.who = kid) };
      },
    });
    takeUp("p");
    const here = page(new QueryClient());
    act(() => here.current.gone[1]("d1", true));
    act(() => here.current.gone[1]("d2", true));
    act(() => here.current.gone[1]("d2", false));
    // Canceled on its way: apart, as one that arrives first stays.
    act(() => here.current.gone[1]("d3", true, { title: "Tenet", device: "iPad" }));
    await act(() => here.current.switching.mutateAsync({ profile: "kid" }));
    expect(removedWith(asked)).toEqual(["d1"]);
    expect(canceledWith(asked)).toEqual(["d3"]);
    expect(done).toEqual(["Sam: POST /api/v1/auth/switch"]);
    expect(here.current.gone[0].size).toBe(0);
    expect(isDropped()).toBe(false);
  });

  test("refused, leaves them to Undo", async () => {
    const { done } = household({
      "DELETE /api/v1/conversions/d1": () => ({ status: 204 }),
      "POST /api/v1/auth/switch": () => ({ status: 422, body: { code: "wrong_pin", message: "Wrong PIN." } }),
    });
    takeUp("p");
    const here = page(new QueryClient());
    act(() => here.current.gone[1]("d1", true));
    await act(() =>
      expect(here.current.switching.mutateAsync({ profile: "kid" })).rejects.toMatchObject({ code: "wrong_pin" }),
    );
    expect(done).toEqual(["Sam: POST /api/v1/auth/switch"]);
    expect([...here.current.gone[0].keys()]).toEqual(["d1"]);
  });

  test("after another tab's, never removes them as that profile, and says they weren't", async () => {
    const asked: unknown[] = [];
    const { session, refused } = household({
      "POST /api/v1/auth/switch": (body) => {
        asked.push(body);
        return { status: 200, body: (session.who = alex) };
      },
    });
    takeUp("p");
    const client = new QueryClient();
    const stop = onSwitchedElsewhere(() => askWho(client));
    const here = page(client);
    act(() => here.current.gone[1]("d1", true));
    session.who = kid;
    await act(() => here.current.switching.mutateAsync({ profile: "alex" }));
    expect(refused).toEqual(["POST /api/v1/auth/switch"]);
    expect(asked.map(removedWith)).toEqual([undefined]);
    expect(profileTakenUp()).toBe("alex");
    expect(here.current.gone[0].size).toBe(0);
    expect(isDropped()).toBe(true);
    stop();
  });

  test("with a removal, heard of from another request first, is made once and nothing's said to be lost", async () => {
    const [slow, reached] = [held(), held()];
    const { session, done } = household({
      "GET /api/v1/my-list": () => ({ status: 200, body: { items: [] } }),
      "POST /api/v1/auth/switch": async () => {
        session.who = kid;
        reached.settle();
        await slow.promise;
        return { status: 200, body: kid };
      },
    });
    takeUp("p");
    const client = new QueryClient();
    const stop = onSwitchedElsewhere(() => askWho(client));
    const here = page(client);
    act(() => here.current.gone[1]("d1", true));
    await act(async () => {
      const switched = here.current.switching.mutateAsync({ profile: "kid" });
      await reached.promise;
      await call(api.GET("/api/v1/my-list")).catch(() => undefined);
      expect(profileTakenUp()).toBe("kid");
      slow.settle();
      await switched;
    });
    expect(done).toEqual(["Sam: POST /api/v1/auth/switch"]);
    expect(isDropped()).toBe(false);
    stop();
  });

  test("waiting for a save as another tab makes the same switch, still says what that dropped", async () => {
    const slow = held();
    const { session } = household({
      "POST /api/v1/auth/switch": () => ({ status: 200, body: (session.who = kid) }),
    });
    takeUp("p");
    const client = new QueryClient();
    const here = page(client);
    act(() => here.current.gone[1]("d1", true));
    void savedBeforeSwitching(slow.promise);
    await act(async () => {
      const switched = here.current.switching.mutateAsync({ profile: "kid" });
      await Promise.resolve();
      session.who = kid;
      await askWho(client);
      slow.settle();
      await switched;
    });
    expect(isDropped()).toBe(true);
  });

  test("isn't made while the page's save fails or never ends, which it says as itself", async () => {
    const { done } = household();
    takeUp("p");
    const here = page(new QueryClient());
    const switched = () => here.current.switching.mutateAsync({ profile: "kid" }).catch((error: unknown) => error);
    let refused: unknown;
    // Not the switch's own refusal, which a 404 would say of the profile.
    const save = held();
    const failing = save.promise.then(() => Promise.reject(new Failure(404, "There's nothing here.")));
    savedBeforeSwitching(failing).catch(() => undefined);
    await act(async () => {
      const waiting = switched();
      await Promise.resolve();
      save.settle();
      refused = await waiting;
    });
    expect(refused).not.toBeInstanceOf(Failure);
    expect(refused).toMatchObject({ message: "There's nothing here." });
    vi.useFakeTimers();
    void savedBeforeSwitching(new Promise(() => {}));
    const waiting = switched();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(await waiting).toMatchObject({ message: expect.stringMatching(/^Can't reach the server/) as string });
    vi.useRealTimers();
    expect(done).toEqual([]);
    // Asked again, it isn't waited for.
    await act(async () => void (refused = await switched()));
    expect(done).toEqual(["Sam: POST /api/v1/auth/switch"]);
  });

  test("whose answer was lost isn't taken for another tab's", async () => {
    const { session } = household({
      "POST /api/v1/auth/switch": () => {
        session.who = kid;
        throw new TypeError("Failed to fetch");
      },
    });
    takeUp("p");
    const client = new QueryClient();
    const here = page(client);
    act(() => here.current.gone[1]("d1", true));
    await act(() => here.current.switching.mutateAsync({ profile: "kid" }).catch(() => undefined));
    await act(() => askWho(client));
    expect(profileTakenUp()).toBe("kid");
    expect(isDropped()).toBe(false);
  });

  test("whose answer was lost is still to be known after another that was never sent", async () => {
    let down = true;
    const { session } = household({
      "POST /api/v1/auth/switch": () => {
        session.who = kid;
        throw new TypeError("Failed to fetch");
      },
      "GET /api/v1/me": () => {
        if (down) throw new TypeError("Failed to fetch");
        return { status: 200, body: session.who };
      },
    });
    takeUp("p");
    const client = newQueryClient();
    const here = page(client);
    const pressed = () => here.current.switching.mutateAsync({ profile: "kid" }).catch(() => undefined);
    await act(pressed);
    const { back } = noConnection(client);
    await act(pressed);
    expect(isSwitching()).toBe(true);
    down = false;
    await back();
    await act(() => askWho(client));
    expect(isSwitching()).toBe(false);
    expect(profileTakenUp()).toBe("kid");
    expect(isDropped()).toBe(false);
  });

  /** A switch to the kid whose answer was lost, then one to Alex, answered by `then`; the server can be asked who it is from `up`. */
  async function lostThen(then: (session: { who: typeof me }) => ReturnType<Handler>, made = true) {
    let down = true;
    let first = true;
    const { session } = household({
      "POST /api/v1/auth/switch": () => {
        if (!first) return then(session);
        first = false;
        if (made) session.who = kid;
        throw new TypeError("Failed to fetch");
      },
      "GET /api/v1/me": () => {
        if (down) throw new TypeError("Failed to fetch");
        return { status: 200, body: session.who };
      },
    });
    takeUp("p");
    const client = newQueryClient();
    const here = page(client);
    act(() => here.current.gone[1]("d1", true));
    const pressed = (profile: string) =>
      act(() => here.current.switching.mutateAsync({ profile }).catch(() => undefined));
    await pressed("kid");
    const up = () => (down = false);
    return { client, session, here, up, alex: () => pressed("alex") };
  }
  const wrongPin: ReturnType<Handler> = { status: 403, body: { code: "wrong_pin", message: "That isn't the PIN." } };

  test("whose answer was lost is still to be known after another that's refused, and asked for at once", async () => {
    const { client, up, alex } = await lostThen(() => wrongPin);
    await alex();
    expect(isSwitching()).toBe(true);
    expect(profileTakenUp()).toBe("p");
    up();
    await alex();
    await waitFor(() => expect(profileTakenUp()).toBe("kid"));
    expect(isSwitching()).toBe(false);
    // Switched to here, not in another tab.
    expect(isDropped()).toBe(false);
    expect(client.getQueryData<Me>(["me"])?.profile.id).toBe("kid");
  });

  test("whose answer was lost, and the next one's too, is whichever the server says", async () => {
    const lost = () => {
      throw new TypeError("Failed to fetch");
    };
    const { client, up, alex } = await lostThen(lost);
    await alex();
    up();
    await act(() => askWho(client));
    expect(profileTakenUp()).toBe("kid");
    expect(isDropped()).toBe(false);
    expect(isSwitching()).toBe(false);
  });

  test("not made, nor the next one, leaves neither to be taken for one another tab makes later", async () => {
    const { client, session, here, up, alex } = await lostThen(() => wrongPin, false);
    up();
    await alex();
    await waitFor(() => expect(isSwitching()).toBe(false));
    expect(profileTakenUp()).toBe("p");
    act(() => here.current.gone[1]("d2", true));
    session.who = kid;
    await act(() => askWho(client));
    expect(isDropped()).toBe(true);
  });

  test("not made after all, isn't taken for one another tab makes later", async () => {
    const { session } = household({
      "POST /api/v1/auth/switch": () => {
        throw new TypeError("Failed to fetch");
      },
    });
    takeUp("p");
    const client = new QueryClient();
    const here = page(client);
    await act(() => here.current.switching.mutateAsync({ profile: "kid" }).catch(() => undefined));
    await act(() => askWho(client));
    act(() => here.current.gone[1]("d1", true));
    session.who = kid;
    await act(() => askWho(client));
    expect(isDropped()).toBe(true);
  });

  test("is taken up once, heard of from a request refused before it was answered", async () => {
    const slow = held();
    const { session } = household({
      "GET /api/v1/my-list": () => ({ status: 200, body: { items: [] } }),
      "POST /api/v1/auth/switch": async () => {
        session.who = kid;
        await slow.promise;
        return { status: 200, body: kid };
      },
    });
    takeUp("p");
    const client = new QueryClient();
    const stop = onSwitchedElsewhere(() => askWho(client));
    const here = page(client);
    const switched = here.current.switching.mutateAsync({ profile: "kid" });
    await waitFor(() => expect(session.who).toBe(kid));
    await expect(call(api.GET("/api/v1/my-list"))).rejects.toMatchObject({ code: SWITCHED });
    expect(profileTakenUp()).toBe("kid");
    client.setQueryData(["home"], "the kid's");
    slow.settle();
    await act(() => switched);
    expect(client.getQueryData(["home"])).toBe("the kid's");
    stop();
  });

  test("isn't another tab's: a change it overtook says it was left behind", async () => {
    const slow = held();
    const { session, refused } = household({
      "PUT /api/v1/live/pins": () => ({ status: 204 }),
      "POST /api/v1/auth/switch": async () => {
        session.who = kid;
        await slow.promise;
        return { status: 200, body: kid };
      },
    });
    takeUp("p");
    const client = new QueryClient();
    const stop = onSwitchedElsewhere(() => askWho(client));
    const here = page(client);
    const switched = here.current.switching.mutateAsync({ profile: "kid" });
    await waitFor(() => expect(session.who).toBe(kid));
    await expect(call(api.PUT("/api/v1/live/pins", { body: { groups: [] } }))).rejects.toMatchObject({
      code: SWITCHED,
    });
    expect(refused).toEqual(["PUT /api/v1/live/pins"]);
    expect(profileTakenUp()).toBe("kid");
    const said = whichDropped();
    expect(isDroppedHere()).toBe(true);
    slow.settle();
    await act(() => switched);
    expect(whichDropped()).toBe(said);
    expect(isDroppedHere()).toBe(true);
    stop();
  });

  test.each<[string, () => ReturnType<Handler>, boolean]>([
    ["refused, says so", () => ({ status: 422, body: { code: "invalid", message: "Sam's words." } }), true],
    ["unanswered, says so", () => Promise.reject(new TypeError("Failed to fetch")) as never, true],
    ["of what's gone, says nothing", () => ({ status: 404, body: { code: "not_found", message: "Gone." } }), false],
    ["answered by a proxy, says so", () => ({ status: 404, body: "<h1>Not found</h1>" }), true],
    ["saved, says nothing", () => ({ status: 204 }), false],
  ])("overtaking a change of one request that's then %s, once, and never sends it again", async (_, answer, said) => {
    const [slow, reached] = [held(), held()];
    const { session, done } = household({
      "PUT /api/v1/live/pins": async () => {
        reached.settle();
        await slow.promise;
        return answer();
      },
      "POST /api/v1/auth/switch": () => ({ status: 200, body: (session.who = kid) }),
    });
    takeUp("p");
    const here = page(new QueryClient());
    const pin = () =>
      call(api.PUT("/api/v1/live/pins", { body: { groups: [] } })).then(
        () => undefined,
        () => undefined,
      );
    const changes = [pin(), pin()];
    await reached.promise;
    await act(() => here.current.switching.mutateAsync({ profile: "kid" }));
    expect(isDropped()).toBe(false);
    const before = whichDropped();
    slow.settle();
    await act(() => Promise.all(changes));
    expect(isDropped()).toBe(said);
    expect(isDroppedHere()).toBe(said);
    if (said) expect(whichDropped() - before).toBeGreaterThan(0);
    const which = whichDropped();
    // The next profile's own refusals are theirs to hear where they made them.
    await act(pin);
    expect(whichDropped()).toBe(which);
    expect(done.filter((route) => route.endsWith("pins"))).toEqual([
      "Sam: PUT /api/v1/live/pins",
      "Sam: PUT /api/v1/live/pins",
      "Kid: PUT /api/v1/live/pins",
    ]);
  });
});

describe("a switch here partway through a change of several requests", () => {
  const LIST = "PUT /api/v1/works/w1/my-list";
  const PINS = "PUT /api/v1/live/pins";
  const SWITCH = "POST /api/v1/auth/switch";
  const list = () =>
    call(api.PUT("/api/v1/works/{id}/my-list", { params: { path: { id: "w1" } }, body: { listed: true } }));
  const pins = () => call(api.PUT("/api/v1/live/pins", { body: { groups: [] } }));

  /** Sam's page, its list held on its way and its pins still to be sent, and a switch to Kid asked for. */
  async function partway(more: Record<string, Route> = {}, steps: Parameters<typeof inTurn>[0] = [list, pins]) {
    const [first, reached] = [held(), held()];
    const house = household({
      [LIST]: async () => {
        reached.settle();
        await first.promise;
        return { status: 200, body: { listed: true } };
      },
      [PINS]: () => ({ status: 204 }),
      [SWITCH]: () => ({ status: 200, body: (house.session.who = kid) }),
      ...more,
    });
    takeUp("p");
    const client = new QueryClient();
    const stop = onSwitchedElsewhere(() => askWho(client));
    onTestFinished(stop);
    const { result } = renderHook(() => useSwitchProfile(), {
      wrapper: ({ children }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
    });
    const change = inTurn(steps).then(
      () => "saved",
      (error: Error) => error.message,
    );
    await reached.promise;
    const press = () =>
      result.current.mutateAsync({ profile: "kid" }).then(
        () => "switched",
        (error: Error) => error.message,
      );
    return { ...house, client, first, change, press };
  }

  test.each([
    ["one after the other", [list, pins]],
    ["one within the other", [() => inTurn([list, pins])]],
  ])("is made once all of it is, %s", async (_, steps) => {
    const { done, first, change, press } = await partway({}, steps);
    await act(async () => {
      const pressed = press();
      first.settle();
      expect(await pressed).toBe("switched");
    });
    expect(await change).toBe("saved");
    expect(done).toEqual([`Sam: ${LIST}`, `Sam: ${PINS}`, `Sam: ${SWITCH}`]);
    expect(isDropped()).toBe(false);
  });

  test("waits for what's queued behind it too", async () => {
    const { done, first, change, press } = await partway();
    void change.then(() => inTurn([list, pins]));
    await act(async () => {
      const pressed = press();
      first.settle();
      expect(await pressed).toBe("switched");
    });
    expect(done).toEqual([LIST, PINS, LIST, PINS, SWITCH].map((route) => `Sam: ${route}`));
  });

  test("isn't made if the rest is refused, and says why; asked for again, it is", async () => {
    const { done, first, press } = await partway({
      [PINS]: () => ({ status: 422, body: { code: "invalid", message: "That can't be pinned." } }),
    });
    await act(async () => {
      const pressed = press();
      first.settle();
      expect(await pressed).toBe("That can't be pinned.");
    });
    expect(profileTakenUp()).toBe("p");
    expect(done).not.toContain(`Sam: ${SWITCH}`);
    await act(async () => expect(await press()).toBe("switched"));
    expect(isDropped()).toBe(false);
  });

  test("waits for changes sent in turn, those still waiting for theirs too", async () => {
    const { done, first, press } = await partway();
    const client = new QueryClient({ mutationCache: new Changes() });
    const inScope = (mutationFn: () => Promise<unknown>) =>
      void new ChangeObserver(client, { scope: { id: "settings" }, mutationFn }).mutate();
    inScope(list);
    inScope(pins);
    const queued = sentAfter(first.promise, pins);
    await act(async () => {
      const pressed = press();
      first.settle();
      expect(await pressed).toBe("switched");
    });
    await queued;
    expect(done.at(-1)).toBe(`Sam: ${SWITCH}`);
    // The first change's two, and the three queued.
    expect(done.filter((route) => route.endsWith(PINS))).toHaveLength(3);
    expect(isDropped()).toBe(false);
  });

  /** The switch waits as long as it does. */
  async function waitedOut(press: () => Promise<string>) {
    vi.useFakeTimers();
    onTestFinished(() => void vi.useRealTimers());
    await act(async () => {
      const pressed = press();
      await vi.advanceTimersByTimeAsync(9_000);
      expect(profileTakenUp()).toBe("p");
      await vi.advanceTimersByTimeAsync(1_000);
      expect(await pressed).toBe("switched");
    });
    vi.useRealTimers();
  }

  test("goes ahead once that takes too long, and says some of it wasn't saved, once", async () => {
    const { done, refused, first, change, press } = await partway();
    await waitedOut(press);
    expect(profileTakenUp()).toBe("kid");
    expect(isDropped()).toBe(true);
    expect(isDroppedHere()).toBe(true);
    const said = whichDropped();
    first.settle();
    await change;
    expect(whichDropped()).toBe(said);
    // Never sent as Kid's.
    expect(done).toEqual([`Sam: ${LIST}`, `Sam: ${SWITCH}`]);
    expect(refused).toEqual([]);
  });

  test.each([
    ["saved", 200, false],
    ["refused", 500, true],
  ])("goes ahead with only the last on its way: %s", async (_, status, said) => {
    const [last, reached] = [held(), held()];
    const { first, change, press } = await partway(
      {
        [PINS]: async () => {
          reached.settle();
          await last.promise;
          return { status, body: status === 200 ? {} : { code: "internal", message: "It broke." } };
        },
      },
      [list, pins],
    );
    first.settle();
    await reached.promise;
    await waitedOut(press);
    expect(isDropped()).toBe(false);
    last.settle();
    await change;
    expect(isDropped()).toBe(said);
    expect(isDroppedHere()).toBe(said);
  });

  test("refused for its PIN after that, drops nothing, and the next doesn't wait again", async () => {
    let refuse = true;
    const { done, first, change, press, session } = await partway({
      [SWITCH]: () =>
        refuse
          ? { status: 422, body: { code: "wrong_pin", message: "Wrong PIN." } }
          : { status: 200, body: (session.who = kid) },
    });
    vi.useFakeTimers();
    await act(async () => {
      const pressed = press();
      await vi.advanceTimersByTimeAsync(10_000);
      expect(await pressed).toBe("Wrong PIN.");
    });
    vi.useRealTimers();
    expect(isDropped()).toBe(false);
    refuse = false;
    await act(async () => expect(await press()).toBe("switched"));
    expect(isDroppedHere()).toBe(true);
    first.settle();
    await change;
    expect(done).toEqual([LIST, SWITCH, SWITCH].map((route) => `Sam: ${route}`));
  });

  test("isn't made if another tab switches as it waits, which is said", async () => {
    const { client, first, press, session, done } = await partway();
    await act(async () => {
      const pressed = press();
      session.who = alex;
      await askWho(client);
      first.settle();
      expect(await pressed).toBe(DROPPED);
    });
    expect(profileTakenUp()).toBe("alex");
    expect(isDropped()).toBe(true);
    expect(isDroppedHere()).toBe(false);
    expect(done).toEqual([`Sam: ${LIST}`]);
  });

  test("isn't made after another tab's while it waits, though what it waits for never ends", async () => {
    const { client, press, session, done } = await partway();
    vi.useFakeTimers();
    onTestFinished(() => void vi.useRealTimers());
    await act(async () => {
      const pressed = press();
      session.who = alex;
      await askWho(client);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(await pressed).toBe(DROPPED);
    });
    expect(profileTakenUp()).toBe("alex");
    expect(done).toEqual([`Sam: ${LIST}`]);
  });

  test("is the one chosen last, where one made here before it is answered as it waits", async () => {
    const asked: string[] = [];
    const { press, session, client } = await partway({
      [SWITCH]: (body) => {
        const { profile } = body as { profile: string };
        asked.push(profile);
        return { status: 200, body: (session.who = profile === "kid" ? kid : alex) };
      },
    });
    const { result } = renderHook(() => useSwitchProfile(), {
      wrapper: ({ children }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
    });
    vi.useFakeTimers();
    onTestFinished(() => void vi.useRealTimers());
    await act(async () => {
      const first = press();
      await vi.advanceTimersByTimeAsync(3_000);
      const second = result.current.mutateAsync({ profile: "alex" });
      await vi.advanceTimersByTimeAsync(10_000);
      expect(await first).toBe("switched");
      await second;
    });
    expect(asked).toEqual(["kid", "alex"]);
    expect(profileTakenUp()).toBe("alex");
  });

  test("isn't held by what another tab's switch dropped, though a switch is never made without it", async () => {
    const { client, press, session } = await partway({
      [SWITCH]: () => ({ status: 200, body: (session.who = kid) }),
    });
    void savedBeforeSwitching(new Promise(() => undefined));
    session.who = alex;
    await act(() => askWho(client));
    vi.useFakeTimers();
    onTestFinished(() => void vi.useRealTimers());
    await act(async () => {
      const pressed = press();
      await vi.advanceTimersByTimeAsync(10_000);
      expect(await pressed).toBe("switched");
    });
  });

  test("is made after one in another tab before it, though what that dropped fails meanwhile", async () => {
    const { client, first, press, session } = await partway({
      [SWITCH]: () => ({ status: 200, body: (session.who = kid) }),
    });
    session.who = alex;
    await act(async () => {
      await askWho(client);
      const pressed = press();
      first.settle();
      expect(await pressed).toBe("switched");
    });
    expect(profileTakenUp()).toBe("kid");
  });

  test("goes ahead of what was left by a switch in another tab before it, and says so once", async () => {
    const { client, first, change, press, session } = await partway({
      [SWITCH]: () => ({ status: 200, body: (session.who = kid) }),
    });
    session.who = alex;
    await act(() => askWho(client));
    vi.useFakeTimers();
    onTestFinished(() => void vi.useRealTimers());
    await act(async () => {
      const pressed = press();
      await vi.advanceTimersByTimeAsync(10_000);
      expect(await pressed).toBe("switched");
    });
    vi.useRealTimers();
    expect(isDroppedHere()).toBe(true);
    const said = whichDropped();
    overtakeSaves();
    first.settle();
    await change;
    expect(whichDropped()).toBe(said);
  });

  test("waits for one begun after another failed within a third, which went on", async () => {
    const { change, done, first, press } = await partway({}, [
      () => inTurn([() => list().then(() => Promise.reject(new Error("No."))), pins]).catch(() => undefined),
      pins,
    ]);
    first.settle();
    expect(await change).toBe("saved");
    void inTurn([pins, pins]);
    await act(async () => expect(await press()).toBe("switched"));
    expect(done).toEqual([LIST, PINS, PINS, PINS, SWITCH].map((route) => `Sam: ${route}`));
  });

  test("is said on the page they're on, in its own words, until the next", async () => {
    const first = held();
    const house = household({
      "GET /api/v1/account/profiles": () => ({
        status: 200,
        body: [
          { id: "p", name: "Sam", main: true, current: house.session.who === me, pin_needed: false },
          { id: "kid", name: "Kid", main: false, current: house.session.who === kid, pin_needed: false },
        ],
      }),
      [PINS]: async () => (await first.promise, { status: 204 }),
      [SWITCH]: () => ({ status: 200, body: (house.session.who = kid) }),
    });
    const { client } = start("/my-list");
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "User menu for Sam" }));
    const kids = await screen.findByRole("button", { name: "Switch to Kid" });
    void inTurn([pins, pins]).catch(() => undefined);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    onTestFinished(() => void vi.useRealTimers());
    fireEvent.click(kids);
    await act(() => vi.advanceTimersByTimeAsync(11_000));
    vi.useRealTimers();
    expect(await screen.findByRole("button", { name: "User menu for Kid" })).toBeTruthy();
    expect(at.current).toBe("/my-list");
    expect((await screen.findByText(LEFT_BEHIND)).closest("[role=alert]")).toBeTruthy();
    expect(screen.queryByText(DROPPED)).toBeNull();
    first.settle();
    await settled(client);
    expect(screen.getAllByText(LEFT_BEHIND)).toHaveLength(1);
    act(() => at.navigate("/"));
    await waitFor(() => expect(screen.queryByText(LEFT_BEHIND)).toBeNull());
  });
});

describe("the player, as another tab switches profile", () => {
  /** What the player opens from here on, in order: what fails to play closes again. */
  function opened() {
    const seen: string[] = [];
    let was: string | undefined;
    renderHook(() => {
      const now = [usePlaying()?.work, useWatching()?.channel].find(Boolean);
      useEffect(() => {
        if (now && was !== undefined && now !== was) seen.push(now);
        was = now ?? "";
      }, [now]);
    });
    return seen;
  }

  test.each(["/play/Heat", "/play/Heat/downloaded", "/live/watch/c1"])("%s goes Home", async (path) => {
    const { switchTo } = household();
    const { client } = start(path);
    await waitFor(() => expect(client.getQueryData(["me"])).toBeTruthy());
    await settled(client);
    expect(at.current).toBe(path);
    await switchTo(kid, client);
    expect(await screen.findByRole("link", { name: "Bluey 1995" })).toBeTruthy();
    expect(at.current).toBe("/");
    // Nothing the person asked for was dropped.
    expect(screen.queryByText(DROPPED)).toBeNull();
    // Where the film got to is noted as it closes: for the one who watched it.
    if (path.endsWith("downloaded")) expect(closedFor[0]).toBe("p");
  });

  describe.each([
    ["/", "/play/w1"],
    ["/play/w1", "/play/w2"],
    ["/", "/live/watch/c1"],
    ["/live/watch/c1", "/live/watch/c2"],
  ])("from %s, %s opens nothing for them", (from, to) => {
    test.each(["and drawn before it is", "before it's drawn", "just after"])("the switch found %s", async (when) => {
      const { session } = household();
      const { client } = start(from);
      await waitFor(() => expect(client.getQueryData(["me"])).toBeTruthy());
      await settled(client);
      const seen = opened();
      const found = () => {
        session.who = kid;
        nowWatching(client, kid as unknown as Me, true);
      };
      // The pages hear who it is at once, before the address asked for, which can wait, is drawn.
      if (when === "and drawn before it is") notifyManager.setScheduler((run) => run());
      // Drawn, and what the address does then, which opens the player, still to come.
      if (when === "just after") vi.spyOn(at.visited, "push").mockImplementationOnce(() => (found(), 0));
      act(() => {
        at.navigate(to);
        if (when !== "just after") found();
      });
      expect(await screen.findByRole("button", { name: "User menu for Kid" })).toBeTruthy();
      expect(at.current).toBe("/");
      expect(seen).toEqual([]);
    });
  });

  test.each(["/play/w1", "/live/watch/c1"])(
    "%s, left as the switch was found, goes Home when come back to",
    async (path) => {
      const { session } = household();
      const { client } = start("/");
      await settled(client);
      act(() => at.navigate(path));
      await settled(client);
      const seen = opened();
      notifyManager.setScheduler((run) => run());
      act(() => {
        at.navigate("/my-list");
        session.who = kid;
        nowWatching(client, kid as unknown as Me, true);
      });
      expect(at.current).toBe("/my-list");
      act(() => at.go(-1));
      await waitFor(() => expect(at.current).toBe("/"));
      expect(seen).toEqual([]);
    },
  );

  test("a channel waiting for the devices to be listed isn't opened for them", async () => {
    const sockets = remoteSockets();
    const { session } = household();
    const { client } = start("/live/watch/c1");
    await screen.findByText("Starting…");
    await waitFor(() => expect(sockets).toHaveLength(1));
    const seen = opened();
    act(() => {
      session.who = kid;
      nowWatching(client, kid as unknown as Me, true);
      // Listed before the page has gone Home.
      sockets[0]!.accept();
      sockets[0]!.say({ type: "targets", targets: [] });
    });
    expect(await screen.findByRole("button", { name: "User menu for Kid" })).toBeTruthy();
    expect(at.current).toBe("/");
    expect(seen).toEqual([]);
  });

  test("where the page was sent is known under a host's own path too", () => {
    const wrapper = ({ children }: { children: ReactNode }) => (
      <MemoryRouter basename="/bosh" initialEntries={["/bosh/play/w1"]}>
        {children}
      </MemoryRouter>
    );
    expect(renderHook(useSentTo, { wrapper }).result.current().pathname).toBe("/play/w1");
  });
});

describe("a change dropped by a switch in another tab", () => {
  const notices = () => screen.queryAllByText(DROPPED);

  test("is said once, however many drop, by an alert, until the next page", async () => {
    const { session, refused } = household({
      "PUT /api/v1/live/pins": () => ({ status: 204 }),
      "GET /api/v1/my-list": () => ({ status: 200, body: { items: [] } }),
    });
    start("/");
    await screen.findByRole("link", { name: "Heat 1995" });
    session.who = kid;
    const change = () => call(api.PUT("/api/v1/live/pins", { body: { groups: ["news"] } })).catch(() => undefined);
    await act(() => Promise.all([change(), change()]));
    expect(refused.filter((route) => route.startsWith("PUT"))).toHaveLength(2);
    await screen.findByRole("button", { name: "User menu for Kid" });
    await waitFor(() => expect(notices()).toHaveLength(1));
    expect(within(screen.getByRole("main")).getByRole("alert").textContent).toBe(DROPPED);
    act(() => at.navigate("/my-list"));
    await waitFor(() => expect(notices()).toHaveLength(0));
  });

  test.each(["/play/w1", "/play/w1/downloaded", "/live/watch/c1", "/profiles"])(
    "is read once they've gone to %s, and not said again on the way back",
    async (away) => {
      const { session } = household({ "PUT /api/v1/live/pins": () => ({ status: 204 }) });
      start("/my-list");
      await screen.findByRole("button", { name: "User menu for Sam" });
      session.who = kid;
      await call(api.PUT("/api/v1/live/pins", { body: { groups: [] } })).catch(() => undefined);
      await waitFor(() => expect(notices()).toHaveLength(1));
      act(() => at.navigate(away));
      expect(at.current).toBe(away);
      expect(notices()).toHaveLength(0);
      act(() => at.go(-1));
      await waitFor(() => expect(at.current).toBe("/my-list"));
      await screen.findByRole("button", { name: "User menu for Kid" });
      expect(notices()).toHaveLength(0);
      // Another, dropped while they're where nothing says it, is said on the way back.
      act(() => at.navigate(away));
      session.who = me;
      await call(api.PUT("/api/v1/live/pins", { body: { groups: [] } })).catch(() => undefined);
      await waitFor(() => expect(isDropped()).toBe(true));
      act(() => at.navigate("/downloads"));
      await waitFor(() => expect(notices()).toHaveLength(1));
    },
  );

  test("isn't said of a read, nor of what the page sends by itself", async () => {
    const { session, refused } = household();
    const { client } = start("/");
    await screen.findByRole("link", { name: "Heat 1995" });
    session.who = kid;
    await act(async () => {
      await call(api.GET("/api/v1/my-list")).catch(() => undefined);
      await call(api.POST("/api/v1/rules/count", { body: {} as never })).catch(() => undefined);
    });
    await screen.findByRole("button", { name: "User menu for Kid" });
    await settled(client);
    expect(refused).toContain("GET /api/v1/my-list");
    expect(notices()).toHaveLength(0);
  });

  test("the session back on its profile, is said where it was made", async () => {
    const { session } = household({ "PUT /api/v1/live/pins": () => ({ status: 204 }) });
    takeUp("p");
    const stop = onSwitchedElsewhere(async () => void (session.who = me));
    session.who = kid;
    await expect(call(api.PUT("/api/v1/live/pins", { body: { groups: [] } }))).rejects.toMatchObject({
      message: DROPPED,
    });
    expect(isDropped()).toBe(false);
    stop();
  });

  test("a playlist not saved yet, as the editor can't ask", async () => {
    const { switchTo } = household();
    const { client } = start("/playlists/new");
    await userEvent.type(await screen.findByRole("textbox", { name: "Name" }), "Rainy days");
    await switchTo(kid, client);
    await waitFor(() => expect(notices()).toHaveLength(1));
    // Nothing typed since: another switch has nothing to say, and this one stays to be read.
    await switchTo(alex, client);
    expect(notices()).toHaveLength(1);
  });

  test("a download removed on another device, its Undo still offered", async () => {
    const { switchTo, done } = household({ "DELETE /api/v1/conversions/d1": () => ({ status: 204 }) });
    const { client } = start("/");
    await screen.findByRole("link", { name: "Heat 1995" });
    const gone = renderHook(() => useGone()).result;
    act(() => gone.current[1]("d1", true));
    await switchTo(kid, client);
    await waitFor(() => expect(notices()).toHaveLength(1));
    expect(gone.current[0].size).toBe(0);
    expect(done).toEqual([]);
  });

  test("notifications, as the browser asked to allow them", async () => {
    const { done } = household({ "PUT /api/v1/notifications/settings": () => ({ status: 200, body: {} }) });
    takeUp("p");
    const client = new QueryClient();
    client.setQueryData(["me"], me);
    const { result } = renderHook(() => usePreferences(false), {
      wrapper: ({ children }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
    });
    const { change } = result.current;
    act(() => nowWatching(client, kid as unknown as Me, true));
    act(() => change("download_ready", "push", true));
    expect(isDropped()).toBe(true);
    expect(done).toEqual([]);
  });

  test("a dialog's changes not saved yet; nothing of one unchanged", () => {
    for (const dirty of [false, true]) {
      forgetTakenUp();
      takeUp("p");
      const { unmount } = render(
        <Dialog open title="Edit" onClose={() => {}} editor={{ dirty, saving: false }}>
          <p>Its fields</p>
        </Dialog>,
      );
      takeUp("kid", true);
      unmount();
      expect(isDropped()).toBe(dirty);
    }
  });

  test("a passkey made as it happened", async () => {
    takeUp("p");
    const create = async () => {
      takeUp("kid", true);
      return {};
    };
    vi.stubGlobal("navigator", { credentials: { create } });
    const made = makePasskey({ publicKey: { challenge: "AAAA", user: { id: "AAAA" } } });
    expect(canceled(await made.catch((error: unknown) => error))).toBe(true);
    expect(isDropped()).toBe(true);
    // Closed instead, there was nothing to save.
    forgetTakenUp();
    takeUp("p");
    const close = async () => {
      takeUp("kid", true);
      throw new DOMException("", "NotAllowedError");
    };
    vi.stubGlobal("navigator", { credentials: { create: close } });
    await makePasskey({ publicKey: { challenge: "AAAA", user: { id: "AAAA" } } }).catch(() => undefined);
    expect(isDropped()).toBe(false);
  });
});

test("a second change dropped is said, though the first one's notice was never left for another page", () => {
  takeUp(me.profile.id);
  takeUp(kid.profile.id, true);
  noteDropped();
  droppedOn("/works/1", false);
  expect(isDroppedRead("/live", false)).toBe(true);
  // In the player, which says neither.
  takeUp(me.profile.id, true);
  noteDropped();
  expect(isDroppedRead("/live", false)).toBe(false);
  droppedOn("/live", false);
  expect(isDropped()).toBe(true);
  droppedOn("/works/1", false);
  expect(isDropped()).toBe(false);
});

describe("a change of several requests", () => {
  const pins = () => call(api.PUT("/api/v1/live/pins", { body: { groups: [] } }));
  const listed = () =>
    call(api.PUT("/api/v1/works/{id}/my-list", { params: { path: { id: "w1" } }, body: { listed: true } }));
  const PINS = "PUT /api/v1/live/pins";
  const LISTED = "PUT /api/v1/works/w1/my-list";
  const pair = async (more: Record<string, Route> = {}) => {
    const tabs = household({
      [PINS]: () => ({ status: 204 }),
      [LISTED]: () => ({ status: 200, body: { listed: true } }),
      ...more,
    });
    const client = new QueryClient();
    takeUp("p");
    onSwitchedElsewhere(() => askWho(client));
    // Shown by the page, so it's asked again.
    const asked = { queryKey: ["me"], queryFn: () => askWho(client) };
    await client.fetchQuery(asked);
    new QueryObserver(client, asked).subscribe(() => {});
    return { ...tabs, client };
  };

  test("stopped between two by another tab's switch says so, and sends no more", async () => {
    const { client, done, refused, switchAfter } = await pair();
    switchAfter(PINS, client);
    await expect(inTurn([pins, listed])).rejects.toMatchObject({ code: SWITCHED });
    expect(isDropped()).toBe(true);
    expect(done).toEqual([`Sam: ${PINS}`]);
    expect(refused).toEqual([]);
  });

  test("so does what it only read first", async () => {
    const { client, done, switchAfter } = await pair();
    switchAfter("GET /api/v1/libraries", client);
    await expect(inTurn([() => call(api.GET("/api/v1/libraries")), pins])).rejects.toMatchObject({ code: SWITCHED });
    expect(isDropped()).toBe(true);
    expect(done).toEqual([]);
  });

  test("made whole before the switch, though its last answer comes after, says nothing", async () => {
    const { client, done, switchAfter } = await pair();
    switchAfter(LISTED, client);
    await expect(inTurn([pins, listed])).rejects.toMatchObject({ code: SWITCHED });
    expect(isDropped()).toBe(false);
    expect(done).toEqual([`Sam: ${PINS}`, `Sam: ${LISTED}`]);
  });

  test("refused for a reason of its own, heard after the switch, says so too", async () => {
    const { client, switchAfter } = await pair({ [LISTED]: () => ({ status: 422, body: { code: "invalid" } }) });
    switchAfter(LISTED, client);
    await expect(inTurn([pins, listed])).rejects.toMatchObject({ code: SWITCHED });
    expect(isDropped()).toBe(true);
  });

  test("failed by itself goes no further, and says nothing of a switch", async () => {
    const { done } = await pair();
    const failed = () => Promise.reject(new Error("No."));
    await expect(inTurn([failed, pins])).rejects.toThrow("No.");
    expect(isDropped()).toBe(false);
    expect(done).toEqual([]);
  });

  test("is one profile's to the end, and answers as its last does", async () => {
    const { done } = await pair();
    expect(await inTurn([pins, listed])).toEqual({ listed: true });
    expect(done).toEqual([`Sam: ${PINS}`, `Sam: ${LISTED}`]);
  });
});

describe("a new picture in the collection editor, as it's saved", () => {
  const picture = (address: string) => ({ address, hash: address, width: 600, height: 900 });
  const lateNight = {
    id: "c1",
    title: "Late Night",
    library: "l1",
    count: 1,
    for_whoever_is_looking: false,
    sort: "custom",
    made: { kind: "manual", builtin: null, home_row: null, library_row: null, renamed: false, rule: null },
  };

  /** Late Night's editor with a picture chosen and Save pressed: its first request `reached`, waiting on `first`. */
  async function saving(more: Record<string, Route> = {}) {
    const [first, reached] = [held(), held()];
    const house = household({
      "GET /api/v1/libraries/l1": () => ({ status: 200, body: { id: "l1", name: "Movies", kind: "movies" } }),
      "GET /api/v1/collections/c1": () => ({ status: 200, body: lateNight }),
      "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [lateNight] } }),
      "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
      "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
      "GET /api/v1/collections/c1/artwork": () => ({
        status: 200,
        body: {
          poster: {
            chosen: "automatic",
            automatic: picture("/k"),
            works: [{ work: "w1", title: "Tenet", picture: picture("/p") }],
          },
          backdrop: { chosen: "automatic", works: [] },
        },
      }),
      "GET /api/v1/account/profiles": () => ({
        status: 200,
        body: [
          { id: "p", name: "Sam", main: true, current: house.session.who === me, pin_needed: false },
          { id: "kid", name: "Kid", main: false, current: house.session.who === kid, pin_needed: false },
        ],
      }),
      "PATCH /api/v1/collections/c1": async () => {
        reached.settle();
        await first.promise;
        return { status: 200, body: lateNight };
      },
      "PATCH /api/v1/collections/c1/artwork": () => ({ status: 200, body: {} }),
      "POST /api/v1/auth/switch": () => ({ status: 200, body: (house.session.who = kid) }),
      ...more,
    });
    const { client } = start("/collections/c1/edit");
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: /^Choose artwork/ }));
    const dialog = await screen.findByRole("dialog", { name: "Choose artwork" });
    await user.click(await within(dialog).findByRole("radio", { name: "Tenet, Its film’s poster" }));
    await user.click(within(dialog).getByRole("button", { name: "Use these" }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await reached.promise;
    const switchHere = async () => {
      await user.click(screen.getByRole("button", { name: "User menu for Sam" }));
      await user.click(await screen.findByRole("button", { name: "Switch to Kid" }));
    };
    return { ...house, client, first, switchHere };
  }

  test("is saved before a switch here is made", async () => {
    const { client, done, first, switchHere } = await saving();
    await switchHere();
    first.settle();
    await screen.findByRole("button", { name: "User menu for Kid" });
    await settled(client);
    expect(done).toEqual([
      "Sam: PATCH /api/v1/collections/c1",
      "Sam: PATCH /api/v1/collections/c1/artwork",
      // Home, where the switch goes, counts nothing of Sam's.
      ...done.slice(2),
    ]);
    expect(done[2]).toBe("Sam: POST /api/v1/auth/switch");
    expect(screen.queryByText(DROPPED)).toBeNull();
  });

  test("refused, stops the switch, and says why", async () => {
    const { client, done, first, switchHere } = await saving({
      "PATCH /api/v1/collections/c1/artwork": () => ({
        status: 422,
        body: { code: "invalid", message: "That picture can't be read." },
      }),
    });
    await switchHere();
    first.settle();
    expect((await screen.findAllByText("That picture can't be read.")).length).toBeGreaterThan(0);
    await settled(client);
    expect(done).not.toContain("Sam: POST /api/v1/auth/switch");
    expect(profileTakenUp()).toBe("p");
  });

  test("is dropped by a switch in another tab, and that's said", async () => {
    const { client, switchTo, done, first } = await saving();
    await switchTo(kid, client);
    first.settle();
    expect(await screen.findByText(DROPPED)).toBeTruthy();
    expect(done).toEqual(["Sam: PATCH /api/v1/collections/c1"]);
  });
});
