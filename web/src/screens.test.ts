import { InfiniteQueryObserver, QueryClient, QueryObserver, type InfiniteData } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Failure, type Me } from "./api";
import { forgetScreens, isKept, KEEP_AFTER, KEPT_FOR, keepScreens } from "./screens";

const KEY = "bosh-screens";

function me(account: string, profile: string, extra: Partial<Me["account"]> = {}, limits: string | null = "open"): Me {
  return {
    account: { id: account, name: account, password_change_needed: false, ...extra },
    profile: { id: profile, name: profile, role: "member", main: true, appearance: null, playing: null, limits },
    server: {},
  } as unknown as Me;
}

/** A page load: a client keeping its screens, as main.tsx starts it. */
function load() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: 60_000 } } });
  const stop = keepScreens(client);
  return { client, stop };
}

const signIn = (client: QueryClient, who: Me) => client.fetchQuery({ queryKey: ["me"], queryFn: async () => who });
/** A page asks for `key` and shows it. */
async function ask(client: QueryClient, key: unknown[], data: unknown) {
  await client.fetchQuery({ queryKey: key, queryFn: async () => data, staleTime: 0 });
  shows(client, key);
}
/** `key` is asked for again, and `error` comes instead of an answer. */
async function fails(client: QueryClient, key: unknown[], error: Error) {
  const queryFn = () => Promise.reject(error);
  await client.fetchQuery({ queryKey: key, queryFn, staleTime: 0 }).catch(() => {});
}
function shows(client: QueryClient, key: unknown[]) {
  stops.push(new QueryObserver(client, { queryKey: key, enabled: false }).subscribe(() => {}));
}
const kept = () =>
  JSON.parse(localStorage.getItem(KEY) ?? "null") as {
    owner: string;
    state: { queries: { queryKey: unknown[] }[] };
  } | null;
const keys = () => kept()?.state.queries.map((q) => q.queryKey) ?? [];

let stops: (() => void)[] = [];
function page() {
  const loaded = load();
  stops.push(loaded.stop);
  return loaded.client;
}

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
});
afterEach(() => {
  for (const stop of stops) stop();
  stops = [];
  vi.useRealTimers();
  localStorage.clear();
});

describe("the last screens", () => {
  it("are kept for whoever saw them, and shown again once the server says it's them", async () => {
    const first = page();
    await signIn(first, me("a1", "p1"));
    await ask(first, ["home"], { rows: ["kept"] });
    await ask(first, ["work", "w1"], { title: "Arrival" });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()?.owner).toBe("a1/p1/open");
    expect(keys()).toEqual(expect.arrayContaining([["home"], ["work", "w1"]]));

    const again = page();
    // Not before the server says who's signed in.
    expect(again.getQueryData(["home"])).toBeUndefined();
    await signIn(again, me("a1", "p1"));
    expect(again.getQueryData(["home"])).toEqual({ rows: ["kept"] });
    // Shown, and asked for afresh.
    expect(again.getQueryState(["home"])?.isInvalidated).toBe(true);
  });

  it("are never shown to another profile or account, and are forgotten for them", async () => {
    const first = page();
    await signIn(first, me("a1", "p1"));
    await ask(first, ["home"], { rows: ["p1's"] });
    vi.advanceTimersByTime(KEEP_AFTER);

    const other = page();
    await signIn(other, me("a1", "p2"));
    expect(other.getQueryData(["home"])).toBeUndefined();
    expect(kept()).toBeNull();

    const stranger = page();
    await signIn(stranger, me("a2", "p1"));
    expect(stranger.getQueryData(["home"])).toBeUndefined();
  });

  it("are never shown under other limits than they were seen by, and are forgotten when the limits change", async () => {
    const first = page();
    await signIn(first, me("a1", "p1", {}, "open"));
    await ask(first, ["home"], { rows: ["everything"] });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()).not.toBeNull();

    // Limited since: what it saw before isn't shown, even for a moment.
    const limited = page();
    await signIn(limited, me("a1", "p1", {}, "kids"));
    expect(limited.getQueryData(["home"])).toBeUndefined();
    expect(kept()).toBeNull();

    // Limited while the page is open: forgotten at once.
    await ask(limited, ["home"], { rows: ["kids'"] });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()?.owner).toBe("a1/p1/kids");
    limited.setQueryData(["me"], me("a1", "p1", {}, "younger"));
    expect(kept()).toBeNull();
    // And what it showed before is dropped from memory too.
    expect(limited.getQueryData(["home"])).toBeUndefined();
    expect(limited.getQueryData(["me"])).toEqual(me("a1", "p1", {}, "younger"));

    // Limits that couldn't be read: nothing kept, nothing shown.
    const unknown = page();
    await signIn(unknown, me("a1", "p1", {}, null));
    await ask(unknown, ["home"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()).toBeNull();
  });

  it("are forgotten on switching profile, and the one before's answers aren't kept as the new one's", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["home"], { rows: ["p1's"] });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()).not.toBeNull();

    client.setQueryData(["me"], me("a1", "p2"));
    expect(kept()).toBeNull();
    // An answer of the one before's that changes now isn't the new one's to keep.
    client.setQueryData(["home"], { rows: ["p1's still"] });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([]);

    await ask(client, ["home"], { rows: ["p2's"] });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()?.owner).toBe("a1/p2/open");
    expect(kept()?.state.queries).toHaveLength(1);
  });

  it("are forgotten on signing out, and when the session has ended", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["home"], { rows: [] });
    vi.advanceTimersByTime(KEEP_AFTER);
    client.clear();
    expect(kept()).toBeNull();

    const next = page();
    await signIn(next, me("a1", "p1"));
    await ask(next, ["home"], { rows: [] });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()).not.toBeNull();
    await fails(next, ["me"], new Failure(401, "Sign in first."));
    expect(kept()).toBeNull();
  });

  it("a session that ended before the page loaded forgets them, and a server out of reach doesn't", async () => {
    const first = page();
    await signIn(first, me("a1", "p1"));
    await ask(first, ["home"], { rows: [] });
    vi.advanceTimersByTime(KEEP_AFTER);

    const unreachable = page();
    await fails(unreachable, ["me"], new Failure(0, "No answer."));
    expect(kept()).not.toBeNull();

    const ended = page();
    await fails(ended, ["me"], new Failure(401, "Sign in first."));
    expect(kept()).toBeNull();
  });

  it.each([
    ["the server failed", new Failure(503, "Busy.")],
    ["no answer came", new Failure(0, "No answer.")],
  ])("keep the last good answer when it's asked for again and %s", async (_, error) => {
    const first = page();
    await signIn(first, me("a1", "p1"));
    await ask(first, ["home"], { rows: ["kept"] });
    vi.advanceTimersByTime(KEEP_AFTER);
    const answered = first.getQueryState(["home"])?.dataUpdatedAt;
    await fails(first, ["home"], error);
    await ask(first, ["work", "w1"], { title: "Arrival" });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["work", "w1"], ["home"]]);

    // It comes back as the good answer it was, from when it was.
    const again = page();
    await signIn(again, me("a1", "p1"));
    expect(again.getQueryState(["home"])).toMatchObject({
      data: { rows: ["kept"] },
      dataUpdatedAt: answered,
      status: "success",
      error: null,
      errorUpdatedAt: 0,
      fetchFailureCount: 0,
      fetchFailureReason: null,
    });
  });

  it("don't serialize an answer again because asking again failed", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    const toJSON = vi.fn(() => ({ rows: ["kept"] }));
    await ask(client, ["home"], { toJSON });
    vi.advanceTimersByTime(KEEP_AFTER);
    await fails(client, ["home"], new Failure(503, "Busy."));
    await ask(client, ["work", "w1"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toHaveLength(2);
    expect(toJSON).toHaveBeenCalledTimes(1);
  });

  it("don't keep the last good answer past its time while asking fails", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    // Held by the page, or it's dropped as unused.
    shows(client, ["me"]);
    await ask(client, ["home"], {});
    vi.advanceTimersByTime(KEPT_FOR);
    await fails(client, ["home"], new Failure(503, "Busy."));
    await ask(client, ["work", "w1"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["work", "w1"]]);
  });

  it("drop a screen the server refuses, until it answers again", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["home"], {});
    await ask(client, ["work", "w1"], { title: "Arrival" });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toHaveLength(2);

    // By itself: nothing else has to change first.
    await fails(client, ["work", "w1"], new Failure(404, "Not found."));
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["home"]]);

    // Still refused, though the last time asked there was no answer.
    await fails(client, ["work", "w1"], new Failure(0, "No answer."));
    await ask(client, ["home"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["home"]]);

    await ask(client, ["work", "w1"], { title: "Arrival" });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toHaveLength(2);
  });

  it("don't bring a refused screen back for a change made by hand", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["home"], {});
    await ask(client, ["works", "l1"], { rows: ["gone"] });
    await fails(client, ["works", "l1"], new Failure(404, "Not found."));
    client.setQueryData(["works", "l1"], { rows: ["gone", "marked"] });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["home"]]);
  });

  it("drop a refused screen that had left memory", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["home"], {});
    await ask(client, ["work", "w1"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    client.removeQueries({ queryKey: ["work"] });
    await fails(client, ["work", "w1"], new Failure(404, "Not found."));
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["home"]]);
  });

  it("keep the last good answer when one already out of date takes its place on the page", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["work", "w1"], { title: "Arrival" });
    client.setQueryData(["work", "w1"], { title: "Changed since" }, { updatedAt: 0 });
    await fails(client, ["work", "w1"], new Failure(503, "Busy."));
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["work", "w1"]]);
  });

  it("aren't kept under limits read since for a change made by hand", async () => {
    const client = page();
    await signIn(client, me("a1", "p1", {}, null));
    await ask(client, ["home"], { rows: ["before"] });
    client.setQueryData(["me"], me("a1", "p1", {}, "kids"));
    await fails(client, ["home"], new Failure(503, "Busy."));
    client.setQueryData(["home"], { rows: ["before", "marked"] });
    await ask(client, ["libraries"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()?.owner).toBe("a1/p1/kids");
    expect(keys()).toEqual([["libraries"]]);
  });

  it("keep an answer that came another way when asking had failed", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await fails(client, ["work", "w1"], new Failure(503, "Busy."));
    shows(client, ["work", "w1"]);
    client.setQueryData(["work", "w1"], { title: "Arrival" });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["work", "w1"]]);
  });

  it.each([
    ["keep a grid's first page when its next one's place is gone", 400, [["home"], ["works", "l1"]]],
    ["drop a grid whose next page says it's gone", 404, [["home"]]],
  ])("%s", async (_, status, left) => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    const grid = new InfiniteQueryObserver(client, {
      queryKey: ["works", "l1"],
      queryFn: async ({ pageParam }) => {
        if (pageParam) throw new Failure(status, "Refused.");
        return "one";
      },
      initialPageParam: "",
      getNextPageParam: () => "b",
    });
    stops.push(grid.subscribe(() => {}));
    await grid.refetch();
    await grid.fetchNextPage();
    expect(grid.getCurrentResult().isFetchNextPageError).toBe(true);
    vi.advanceTimersByTime(1);
    await ask(client, ["home"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual(left);
  });

  it("aren't kept as the next profile's when asking as it fails", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["home"], { rows: ["p1's"] });
    client.setQueryData(["me"], me("a1", "p2"));
    await fails(client, ["home"], new Failure(503, "Busy."));
    await ask(client, ["work", "w1"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()?.owner).toBe("a1/p2/open");
    expect(keys()).toEqual([["work", "w1"]]);
  });

  it("keep only the browsing screens", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["home"], {});
    await ask(client, ["settings", "server"], { secret: "no" });
    await ask(client, ["account", "apps"], {});
    await ask(client, ["activity", "sessions"], {});
    await ask(client, ["work", "w1", "previews"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["home"]]);
    expect(localStorage.getItem(KEY)).not.toContain("secret");
  });

  it("keep a title fetched ahead only once it's opened", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["home"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    const before = localStorage.getItem(KEY);
    await client.prefetchQuery({ queryKey: ["work", "w1"], queryFn: async () => ({ title: "Pointed at" }) });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["home"]]);
    expect(localStorage.getItem(KEY)).toBe(before);
    shows(client, ["work", "w1"]);
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual(expect.arrayContaining([["home"], ["work", "w1"]]));
  });

  it("serialize each answer once, including those too large for the space left", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    const older = vi.fn(() => "x".repeat(800_000));
    const newer = vi.fn(() => "y".repeat(800_000));
    await ask(client, ["libraries"], {});
    vi.advanceTimersByTime(1);
    await ask(client, ["home"], { toJSON: older });
    vi.advanceTimersByTime(1);
    await ask(client, ["works", "l1"], { toJSON: newer });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["works", "l1"], ["libraries"]]);

    await ask(client, ["work", "w1"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["work", "w1"], ["works", "l1"], ["libraries"]]);
    expect(older).toHaveBeenCalledTimes(1);
    expect(newer).toHaveBeenCalledTimes(1);

    // With room now, the older answer fits again.
    client.removeQueries({ queryKey: ["works"] });
    client.setQueryData(["work", "w1"], { title: "Updated" });
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(keys()).toEqual([["work", "w1"], ["home"], ["libraries"]]);
    expect(older).toHaveBeenCalledTimes(2);
  });

  it("replace changed answers even at the same timestamp and escape text in the whole snapshot", async () => {
    const client = page();
    const who = me('a"1', "p1");
    await signIn(client, who);
    await ask(client, ["home"], { rows: [] });
    globalThis.dispatchEvent(new Event("pagehide"));
    const changed = { rows: ['"quoted"\n', "line\nbreak"] };
    client.setQueryData(["home"], changed);
    globalThis.dispatchEvent(new Event("pagehide"));

    const again = page();
    await signIn(again, who);
    expect(again.getQueryData(["home"])).toEqual(changed);
  });

  it("keep nothing while a password must change first", async () => {
    const client = page();
    await signIn(client, me("a1", "p1", { password_change_needed: true }));
    await ask(client, ["home"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    expect(kept()).toBeNull();
  });

  it("keep a library's grid to its first page", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await client.fetchQuery({ queryKey: ["works", "l1"], queryFn: async () => "unused" });
    shows(client, ["works", "l1"]);
    client.setQueryData(["works", "l1"], {
      pages: [{ items: ["one"], stops: [{ value: "O", count: 1 }] }, { items: ["two"] }],
      pageParams: ["", "b"],
    });
    vi.advanceTimersByTime(KEEP_AFTER);
    const grid = kept()?.state.queries.find((q) => q.queryKey[0] === "works") as unknown as {
      state: { data: InfiniteData<{ items: string[] }, string> };
    };
    expect(grid.state.data).toEqual({ pages: [{ items: ["one"] }], pageParams: [""] });
  });

  it("from another build, or too old, are forgotten", async () => {
    const first = page();
    await signIn(first, me("a1", "p1"));
    await ask(first, ["home"], {});
    vi.advanceTimersByTime(KEEP_AFTER);
    const text = localStorage.getItem(KEY) ?? "";
    localStorage.setItem(KEY, text.replace(/"build":"[^"]*"/, '"build":"0:/assets/index-old.js"'));
    const newer = page();
    await signIn(newer, me("a1", "p1"));
    expect(newer.getQueryData(["home"])).toBeUndefined();
    expect(kept()).toBeNull();

    localStorage.setItem(KEY, text);
    vi.advanceTimersByTime(KEPT_FOR + 1);
    const later = page();
    await signIn(later, me("a1", "p1"));
    expect(later.getQueryData(["home"])).toBeUndefined();
    expect(kept()).toBeNull();
  });

  it("are written at once when the page is hidden", async () => {
    const client = page();
    await signIn(client, me("a1", "p1"));
    await ask(client, ["home"], {});
    expect(kept()).toBeNull();
    globalThis.dispatchEvent(new Event("pagehide"));
    expect(keys()).toEqual([["home"]]);
  });

  it("where the browser keeps nothing, pages ask as before", async () => {
    const get = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new DOMException("denied", "SecurityError");
    });
    const set = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("denied", "SecurityError");
    });
    const remove = vi.spyOn(Storage.prototype, "removeItem").mockImplementation(() => {
      throw new DOMException("denied", "SecurityError");
    });
    try {
      const client = page();
      await signIn(client, me("a1", "p1"));
      await ask(client, ["home"], { rows: [] });
      expect(() => vi.advanceTimersByTime(KEEP_AFTER)).not.toThrow();
      expect(client.getQueryData(["home"])).toEqual({ rows: [] });
      expect(() => forgetScreens()).not.toThrow();
    } finally {
      get.mockRestore();
      set.mockRestore();
      remove.mockRestore();
    }
  });
});

describe("isKept", () => {
  it("is the browsing screens' queries alone", () => {
    for (const key of [
      ["home"],
      ["libraries"],
      ["library-home", "l1"],
      ["works", "l1"],
      ["works", "l1", "filtered", {}],
      ["work", "w1"],
      ["show", "s1"],
      ["season", "s1", 2],
      ["my-list"],
      ["person", "p1"],
      ["collections", "one", "c1"],
      ["box-sets", "one", "b1"],
    ])
      expect(isKept(key), JSON.stringify(key)).toBe(true);
    for (const key of [
      ["me"],
      ["setup"],
      ["server"],
      ["account", "picks"],
      ["settings", "server"],
      ["activity", "sessions"],
      ["live", "guide"],
      ["works", "l1", "head", 1],
      ["works", "l1", "filtered", '[{},"k1"]', "jump"],
      ["work", "w1", "previews"],
      ["box-sets", "posters", "b1"],
      ["libraries", "order"],
      ["search", "q"],
    ])
      expect(isKept(key), JSON.stringify(key)).toBe(false);
  });
});
