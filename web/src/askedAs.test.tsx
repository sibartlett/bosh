// Two tabs of one browser, one session: a switch of profile in one, while
// the other shows, or is still sending, what's the profile before's
// (specs/web.md#two-tabs-one-session).
import {
  MutationObserver as ChangeObserver,
  QueryClient,
  QueryClientProvider,
  QueryObserver,
} from "@tanstack/react-query";
import { act, cleanup, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { api, call, Failure, type Me } from "./api";
import { forNow, forgetTakenUp, onSwitchedElsewhere, PROFILE, profileTakenUp, SWITCHED, takeUp } from "./askedAs";
import { playlistsQuery } from "./collections/data";
import { pageShown, promptMounted, settleConfirmation } from "./confirm/confirmation";
import { useGone } from "./downloads/gone";
import { askPasskey, canceled } from "./passkeys/webauthn";
import { Changes } from "./queries";
import { uploadBackup } from "./settings/backups";
import { askWho, nowWatching, useSwitchProfile } from "./signin/session";
import { fetchSubtitles } from "./subtitles";
import { at, me, serve, settled, start, type Route } from "./testing";

vi.mock("hls.js", () => ({ default: class {} }));

const kid = { ...me, profile: { id: "kid", name: "Kid", role: "member" } };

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
  const session = { who: me as typeof me | typeof kid };
  const done: string[] = [];
  const refused: string[] = [];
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
  const answer = globalThis.fetch;
  vi.stubGlobal("fetch", (request: Request) => {
    const route = `${request.method} ${new URL(request.url).pathname}`;
    const named = request.headers.get(PROFILE);
    if (named && named !== session.who.profile.id) {
      refused.push(route);
      const body = JSON.stringify({ code: SWITCHED, message: "The server can't answer that now. Try again." });
      return Promise.resolve(new Response(body, { status: 409 }));
    }
    if (request.method !== "GET") done.push(`${session.who.profile.name}: ${route}`);
    return answer(request);
  });
  return { session, done, refused };
}

/** Each time the page draws, whose name it has over whose title; and each time the cache changes, the same of what it holds. */
function watched(client: QueryClient) {
  const drawn = new Set<string>();
  const drawing = new MutationObserver(() => {
    const name = screen.queryByRole("button", { name: /^User menu for/ })?.getAttribute("aria-label");
    for (const of of ["Heat", "Bluey"])
      if (screen.queryByRole("link", { name: `${of}, 1995` })) drawn.add(`${name}: ${of}`);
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
  vi.unstubAllGlobals();
});

describe("the page", () => {
  test("never holds the next profile's Home as the one before's, asked for again after another tab switched", async () => {
    const { session, refused } = household();
    const { client } = start("/");
    expect(await screen.findByRole("link", { name: "Heat, 1995" })).toBeTruthy();
    const seen = watched(client);
    session.who = kid;
    // The window's focus asks again, before this tab hears of the switch.
    act(() => void client.invalidateQueries({ queryKey: ["home"] }));
    expect(await screen.findByRole("link", { name: "Bluey, 1995" })).toBeTruthy();
    await settled(client);
    unmixed(seen);
    // Heard once: nothing's asked for again and again.
    expect(refused).toEqual(["GET /api/v1/home"]);
    expect(profileTakenUp()).toBe("kid");
  });

  test("nor the one before's as the next's, found switched by asking who's signed in", async () => {
    const { session } = household();
    const { client } = start("/");
    expect(await screen.findByRole("link", { name: "Heat, 1995" })).toBeTruthy();
    const seen = watched(client);
    session.who = kid;
    act(() => void client.invalidateQueries({ queryKey: ["me"] }));
    expect(await screen.findByRole("link", { name: "Bluey, 1995" })).toBeTruthy();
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

  test("carries out first what was removed on Downloads, Undo still offered", async () => {
    const { session, done } = household({
      "DELETE /api/v1/conversions/d1": () => ({ status: 204 }),
      "POST /api/v1/auth/switch": () => ({ status: 200, body: (session.who = kid) }),
    });
    takeUp("p");
    const here = page(new QueryClient());
    act(() => here.current.gone[1]("d1", true));
    act(() => here.current.gone[1]("d2", true));
    act(() => here.current.gone[1]("d2", false));
    await act(() => here.current.switching.mutateAsync({ profile: "kid" }));
    expect(done).toEqual(["Sam: DELETE /api/v1/conversions/d1", "Sam: POST /api/v1/auth/switch"]);
    expect(here.current.gone[0].size).toBe(0);
  });

  test("refused, has carried them out all the same, as leaving Downloads does, and the list is asked for again", async () => {
    const { done } = household({
      "DELETE /api/v1/conversions/d1": () => ({ status: 204 }),
      "POST /api/v1/auth/switch": () => ({ status: 422, body: { code: "wrong_pin", message: "Wrong PIN." } }),
    });
    takeUp("p");
    const client = new QueryClient();
    client.setQueryData(["downloads"], []);
    const here = page(client);
    act(() => here.current.gone[1]("d1", true));
    await act(() => expect(here.current.switching.mutateAsync({ profile: "kid" })).rejects.toBeInstanceOf(Failure));
    expect(done[0]).toBe("Sam: DELETE /api/v1/conversions/d1");
    expect(here.current.gone[0].size).toBe(0);
    expect(client.getQueryState(["downloads"])?.isInvalidated).toBe(true);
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
});
