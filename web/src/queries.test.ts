import { InfiniteQueryObserver, notifyManager, onlineManager, QueryObserver } from "@tanstack/react-query";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { Failure } from "./api";
import { FRESH_FOR, inOrder, itemsOf, newQueryClient, pagedQuery, putRight, readPressed, showAhead } from "./queries";

describe("the query client", () => {
  it("takes browsing's answers as current for a minute, and asks again for what must stay live", () => {
    const client = newQueryClient();
    const staleTime = (key: unknown[]) => client.defaultQueryOptions({ queryKey: key }).staleTime;
    for (const key of [["home"], ["work", "w1"], ["works", "l1"], ["my-list"], ["library-home", "l1"]])
      expect(staleTime(key), JSON.stringify(key)).toBe(FRESH_FOR);
    for (const key of [
      ["me"],
      ["server"],
      ["activity", "sessions"],
      ["live", "guide"],
      ["scan", "l1"],
      ["settings", "x"],
    ])
      expect(staleTime(key), JSON.stringify(key)).toBe(0);
    // Asked for an explicit time, a query keeps it.
    expect(client.defaultQueryOptions({ queryKey: ["live", "groups"], staleTime: 5 }).staleTime).toBe(5);
  });
});

describe("with no connection", () => {
  /** Whether a change made then was sent at once, or is held. */
  const pressed = async (options: { networkMode?: "online"; scope?: { id: string } } = {}) => {
    onTestFinished(() => onlineManager.setOnline(true));
    const client = newQueryClient();
    onlineManager.setOnline(false);
    const send = vi.fn(() => Promise.reject(new TypeError("Failed to fetch")));
    const change = client.getMutationCache().build(client, { ...options, mutationFn: send });
    const answered = change.execute(undefined).catch(() => undefined);
    await vi.waitFor(() => expect(send.mock.calls.length || change.state.isPaused).toBeTruthy());
    return { client, change, send, answered };
  };

  it.each([{}, { scope: { id: "in-turn" } }])("a change fails at once, and isn't sent later (%o)", async (options) => {
    const { client, change, send, answered } = await pressed(options);
    expect(send).toHaveBeenCalledTimes(1);
    await answered;
    expect(change.state).toMatchObject({ status: "error", isPaused: false });
    onlineManager.setOnline(true);
    await client.resumePausedMutations();
    expect(send).toHaveBeenCalledTimes(1);
  });

  it("a change that says so waits, and is sent once there's one", async () => {
    const { client, change, send, answered } = await pressed({ networkMode: "online" });
    expect(change.state.isPaused).toBe(true);
    expect(send).not.toHaveBeenCalled();
    onlineManager.setOnline(true);
    await client.resumePausedMutations();
    await answered;
    expect(send).toHaveBeenCalledTimes(1);
  });
});

describe("a read a press waits for", () => {
  /** A query whose page has it on its way, held for want of a connection. */
  const waiting = () => {
    onTestFinished(() => onlineManager.setOnline(true));
    const client = newQueryClient();
    client.mount();
    onTestFinished(() => client.unmount());
    onlineManager.setOnline(false);
    let up = false;
    const queryFn = vi.fn(() => (up ? Promise.resolve("read") : Promise.reject(new TypeError("Failed to fetch"))));
    const query = { queryKey: ["work", "w1"], queryFn };
    const page = new QueryObserver(client, query);
    onTestFinished(page.subscribe(() => undefined));
    expect(page.getCurrentResult().fetchStatus).toBe("paused");
    return { client, query, page, answers: () => (up = true) };
  };

  it("fails at once with no connection, while the page's own read of it goes on waiting", async () => {
    const { client, query, page, answers } = waiting();
    await expect(readPressed(client, query)).rejects.toThrow("Failed to fetch");
    await expect(readPressed(client, query)).rejects.toThrow("Failed to fetch");
    expect(page.getCurrentResult()).toMatchObject({ fetchStatus: "paused", status: "pending" });
    answers();
    onlineManager.setOnline(true);
    await expect(readPressed(client, query)).resolves.toBe("read");
  });

  it("is answered with no network by a server that needs none, or by what's kept while it's current", async () => {
    const { client, query, answers } = waiting();
    answers();
    await expect(readPressed(client, query)).resolves.toBe("read");
    query.queryFn.mockClear();
    await expect(readPressed(client, query)).resolves.toBe("read");
    expect(query.queryFn).not.toHaveBeenCalled();
    await expect(readPressed(client, { ...query, staleTime: 0 })).resolves.toBe("read");
    expect(query.queryFn).toHaveBeenCalledTimes(1);
  });

  it("fails at once with the server out of reach, not tried again", async () => {
    const client = newQueryClient();
    const queryFn = vi.fn(() => Promise.reject(new Failure(0, "Can't reach the server.")));
    await expect(readPressed(client, { queryKey: ["work", "w1"], queryFn })).rejects.toThrow("Can't reach the server.");
    expect(queryFn).toHaveBeenCalledTimes(1);
  });

  it("is tried again where the server is busy, as a page's read is", async () => {
    vi.useFakeTimers();
    onTestFinished(() => void vi.useRealTimers());
    const queryFn = vi.fn(() => Promise.resolve("read"));
    queryFn.mockRejectedValueOnce(new Failure(503, "Busy."));
    const read = readPressed(newQueryClient(), { queryKey: ["work", "w1"], queryFn });
    await vi.runAllTimersAsync();
    await expect(read).resolves.toBe("read");
    expect(queryFn).toHaveBeenCalledTimes(2);
  });

  it("answered, holds what was put right meanwhile, and is out of date where it was said to have changed", async () => {
    const client = newQueryClient();
    let answer!: (now: string) => void;
    const query = { queryKey: ["work", "w1"], queryFn: () => new Promise<string>((done) => (answer = done)) };
    const read = readPressed(client, query);
    putRight(client, ["work"], (data) => (typeof data === "string" ? `${data}, listed` : data));
    await client.invalidateQueries({ queryKey: ["work"] });
    answer("as it was");
    await expect(read).resolves.toBe("as it was, listed");
    expect(client.getQueryData(query.queryKey)).toBe("as it was, listed");
    expect(client.getQueryCache().find({ queryKey: query.queryKey })!.isStaleByTime(FRESH_FOR)).toBe(true);
  });

  it("answered once it's forgotten, as a profile's limits change, isn't kept", async () => {
    const client = newQueryClient();
    let answer!: (now: string) => void;
    const query = { queryKey: ["work", "w1"], queryFn: () => new Promise<string>((done) => (answer = done)) };
    const read = readPressed(client, query);
    void client.resetQueries({ queryKey: ["work"] });
    answer("before");
    await read;
    expect(client.getQueryData(query.queryKey)).toBeUndefined();
  });

  it("answered, doesn't take the place of what was read since, and is out of date if that was said meanwhile", async () => {
    const client = newQueryClient();
    let answer!: (now: string) => void;
    const query = { queryKey: ["work", "w1"], queryFn: () => new Promise<string>((done) => (answer = done)) };
    const first = readPressed(client, query);
    client.setQueryData(query.queryKey, "newer");
    answer("older");
    await expect(first).resolves.toBe("older");
    expect(client.getQueryData(query.queryKey)).toBe("newer");
    const second = readPressed(client, { ...query, staleTime: 0 });
    await client.invalidateQueries({ queryKey: query.queryKey });
    answer("as it was");
    await second;
    expect(client.getQueryData(query.queryKey)).toBe("as it was");
    expect(client.getQueryCache().find({ queryKey: query.queryKey })!.isStaleByTime(FRESH_FOR)).toBe(true);
  });
});

describe("a list's order shown ahead of its answer", () => {
  const list = (...ids: string[]) => ({ items: ids.map((id) => ({ id })) });
  const key = ["order"];
  const shown = (client: ReturnType<typeof newQueryClient>) =>
    client
      .getQueryData<ReturnType<typeof list>>(key)!
      .items.map(({ id }) => id)
      .join("");
  const order = (client: ReturnType<typeof newQueryClient>, ...ids: string[]) =>
    showAhead(client, key, itemsOf<{ id: string }>(), (was) => inOrder(was, ids));

  it("goes back to what's read meanwhile, which it still shows over", async () => {
    const client = newQueryClient();
    let now = list("a", "b", "c");
    const query = { queryKey: key, queryFn: () => Promise.resolve(now), staleTime: 0 };
    await client.fetchQuery(query);
    const first = order(client, "b", "a", "c");
    const second = order(client, "c", "b", "a");
    // Ordered in another tab, and one added.
    now = list("a", "c", "b", "d");
    await client.fetchQuery(query);
    expect(shown(client)).toBe("cbad");
    first(false);
    expect(shown(client)).toBe("cbad");
    second(false);
    expect(shown(client)).toBe("acbd");
  });

  it("refused once it's forgotten, as a profile's limits change, puts nothing back", () => {
    const client = newQueryClient();
    client.setQueryData(key, list("a", "b"));
    const answered = order(client, "b", "a");
    void client.resetQueries({ queryKey: key });
    answered(false);
    expect(client.getQueryData(key)).toBeUndefined();
  });

  it("refused once they've signed out, puts nothing of theirs back", () => {
    const client = newQueryClient();
    client.setQueryData(key, list("a", "b"));
    const answered = order(client, "b", "a");
    client.clear();
    answered(false);
    expect(client.getQueryData(key)).toBeUndefined();
  });

  it("made, stays so as a read from before it is answered", async () => {
    const client = newQueryClient();
    client.setQueryData(key, list("a", "b"));
    let answer!: (was: ReturnType<typeof list>) => void;
    const read = client.fetchQuery({
      queryKey: key,
      queryFn: () => new Promise<ReturnType<typeof list>>((done) => (answer = done)),
      staleTime: 0,
    });
    const answered = order(client, "b", "a");
    await vi.waitFor(() => expect(answer).toBeTruthy());
    answered(true);
    answer(list("a", "b"));
    await read;
    expect(shown(client)).toBe("ba");
  });
});

describe("what changes while its read is on its way", () => {
  /** What an answer brings about is done: it's heard from a timer of no length, set once it has come. */
  const heard = async () => {
    for (let i = 0; i < 2; i++) await new Promise((done) => setTimeout(done, 0));
  };

  /** A list no one has read yet, each read of it held until it's answered or fails. */
  function list(retry = 0) {
    const client = newQueryClient();
    client.setDefaultOptions({ queries: { retry, retryDelay: 0, staleTime: Infinity } });
    onTestFinished(() => client.clear());
    const reads: { answer: (to: string) => void; fail: () => void }[] = [];
    const options = {
      queryKey: ["list"],
      queryFn: () =>
        new Promise<string>((answer, reject) => reads.push({ answer, fail: () => reject(new Error("gone")) })),
    };
    const show = () => new QueryObserver(client, options).subscribe(() => {});
    const state = () => client.getQueryState<string>(["list"])!;
    const changed = () => client.invalidateQueries({ queryKey: ["list"] });
    const answered = async (read: number, to: string | null) => {
      if (to === null) reads[read]!.fail();
      else reads[read]!.answer(to);
      await heard();
    };
    return { client, reads, show, state, changed, answered };
  }

  it("is asked for once more, however much changed, and the first answer shows meanwhile", async () => {
    const { reads, show, state, changed, answered } = list();
    show();
    for (let i = 0; i < 5; i++) void changed();
    // Never started over: a busy server's events would keep the page from showing.
    expect(reads).toHaveLength(1);
    await answered(0, "old");
    expect(state()).toMatchObject({ data: "old", status: "success", fetchStatus: "fetching" });
    expect(reads).toHaveLength(2);
    await answered(1, "new");
    expect(state()).toMatchObject({ data: "new", fetchStatus: "idle", isInvalidated: false });
    expect(reads).toHaveLength(2);
  });

  it("isn't asked for twice with nothing changed, or changed only before", async () => {
    const { reads, show, state, changed, answered } = list();
    void changed();
    show();
    await answered(0, "new");
    expect(state()).toMatchObject({ data: "new", fetchStatus: "idle" });
    // One shown already is started over by the library, and that one is from after the change.
    void changed();
    void changed();
    expect(reads).toHaveLength(3);
    await answered(2, "newer");
    expect(state()).toMatchObject({ data: "newer", fetchStatus: "idle", isInvalidated: false });
    expect(reads).toHaveLength(3);
  });

  it("is asked for once more after a first read that failed", async () => {
    const { reads, show, state, changed, answered } = list();
    show();
    void changed();
    await answered(0, null);
    expect(state()).toMatchObject({ status: "pending", fetchStatus: "fetching" });
    await answered(1, "there now");
    expect(state()).toMatchObject({ data: "there now", status: "success" });
    expect(reads).toHaveLength(2);
  });

  it("isn't asked for again after a first read that failed when tried again, so a server that's down is said to be", async () => {
    const { reads, show, state, changed, answered } = list(1);
    show();
    void changed();
    await answered(0, null);
    await vi.waitFor(() => expect(reads).toHaveLength(2));
    await answered(1, null);
    expect(state()).toMatchObject({ status: "error", fetchStatus: "idle" });
    expect(reads).toHaveLength(2);
  });

  /** A list of two pages, shown, each read of a page held until it's answered or fails. */
  function pages() {
    const client = newQueryClient();
    client.setDefaultOptions({ queries: { retry: false, staleTime: Infinity } });
    onTestFinished(() => client.clear());
    const reads: { after: string; answer: (it: { items: string[]; next?: string }) => void; fail: () => void }[] = [];
    const options = pagedQuery(
      ["paged"],
      (after) =>
        new Promise<{ items: string[]; next?: string }>((answer, reject) =>
          reads.push({ after, answer, fail: () => reject(new Error("gone")) }),
        ),
    );
    const shown = new InfiniteQueryObserver(client, options);
    shown.subscribe(() => {});
    /** Answers the newest read, of page `after`, or fails it. */
    const answered = async (after: string, item: string | null) => {
      const read = reads.at(-1)!;
      expect(read.after).toBe(after);
      if (item === null) read.fail();
      else read.answer({ items: [item], next: after ? undefined : "2" });
      await heard();
    };
    const items = () => shown.getCurrentResult().data?.pages.map((page) => page.items[0]);
    return { client, options, shown, reads, answered, items };
  }

  it.each([
    ["", false],
    [" that failed once", true],
  ])("is asked for again after a list's next page%s, which took the place of that read", async (_, fails) => {
    const { client, shown, reads, answered, items } = pages();
    let done = false;
    void client.invalidateQueries({ queryKey: ["paged"] }).then(() => (done = true));
    await answered("", "old");
    // Its end is in view: the next page is asked for at once.
    void shown.fetchNextPage();
    if (fails) {
      await answered("2", null);
      expect(shown.getCurrentResult()).toMatchObject({ isFetchNextPageError: true, fetchStatus: "idle" });
      void shown.fetchNextPage();
    }
    await answered("2", "more");
    expect(items()).toEqual(["old", "more"]);
    if (!fails) expect(done).toBe(false);
    await answered("", "new");
    await answered("2", "more");
    expect(items()).toEqual(["new", "more"]);
    expect(done).toBe(true);
    expect(shown.getCurrentResult()).toMatchObject({ fetchStatus: "idle", isStale: false });
    expect(reads.map(({ after }) => after)).toEqual(fails ? ["", "", "2", "2", "", "2"] : ["", "", "2", "", "2"]);
  });

  it("isn't asked for again after the next page of a list only marked, which stays out of date till it's next shown", async () => {
    const { client, shown, reads, answered } = pages();
    await answered("", "right");
    void client.invalidateQueries({ queryKey: ["paged"], refetchType: "none" });
    void shown.fetchNextPage();
    await answered("2", "more");
    expect(reads.map(({ after }) => after)).toEqual(["", "2"]);
    expect(client.getQueryState(["paged"])).toMatchObject({ isInvalidated: true, fetchStatus: "idle" });
  });

  it("is asked for again where a next page took the place of a kept list's refresh, with nothing said to have changed", async () => {
    const { shown, reads, answered, items } = pages();
    await answered("", "kept");
    void shown.refetch();
    void shown.fetchNextPage();
    await answered("2", "more");
    await answered("", "new");
    await answered("2", "more");
    expect(items()).toEqual(["new", "more"]);
    expect(reads.map(({ after }) => after)).toEqual(["", "", "2", "", "2"]);
  });

  it("isn't asked for twice where its read waited for the network as it changed", async () => {
    onTestFinished(() => onlineManager.setOnline(true));
    const { client, reads, show, state, changed, answered } = list();
    // Shown in a page, it hears of the network.
    client.mount();
    onTestFinished(() => client.unmount());
    onlineManager.setOnline(false);
    show();
    void changed();
    expect(state().fetchStatus).toBe("paused");
    expect(reads).toHaveLength(0);
    onlineManager.setOnline(true);
    await vi.waitFor(() => expect(reads).toHaveLength(1));
    await answered(0, "new");
    expect(state()).toMatchObject({ data: "new", fetchStatus: "idle", isInvalidated: false });
    expect(reads).toHaveLength(1);
  });

  it("stays marked where a list's read goes on from a page that failed, with the first from before", async () => {
    onTestFinished(() => onlineManager.setOnline(true));
    const { client, options, shown, reads, answered } = pages();
    client.mount();
    onTestFinished(() => client.unmount());
    await answered("", "one");
    void shown.fetchNextPage();
    await answered("2", "two");
    shown.setOptions({ ...options, retry: 1, retryDelay: 0 });
    void shown.refetch();
    await answered("", "one");
    void client.invalidateQueries({ queryKey: ["paged"], refetchType: "none" });
    onlineManager.setOnline(false);
    await answered("2", null);
    await vi.waitFor(() => expect(shown.getCurrentResult().fetchStatus).toBe("paused"));
    onlineManager.setOnline(true);
    await vi.waitFor(() => expect(reads).toHaveLength(5));
    await answered("2", "two");
    expect(client.getQueryState(["paged"])).toMatchObject({ isInvalidated: true, fetchStatus: "idle" });
    expect(reads.map(({ after }) => after)).toEqual(["", "2", "", "2", "2"]);
  });

  it("is waited for where a list's next page is asked for as soon as its first answer is heard", async () => {
    const { client, shown, reads, answered, items } = pages();
    let done = false;
    // As React hears of it, once the answer is all dealt with.
    const heardOf = notifyManager.batchCalls(() => {
      const { hasNextPage, isFetching } = shown.getCurrentResult();
      if (hasNextPage && !isFetching) void shown.fetchNextPage();
    });
    shown.subscribe(heardOf);
    void client.invalidateQueries({ queryKey: ["paged"] }).then(() => (done = true));
    await answered("", "old");
    while (reads.at(-1)!.after === "2") await answered("2", "more");
    expect(done).toBe(false);
    await answered("", "new");
    await answered("2", "more");
    expect(items()).toEqual(["new", "more"]);
    expect(done).toBe(true);
  });

  it("is out of date for a page left meanwhile, and asked for as it's next shown", async () => {
    const { reads, show, state, changed, answered } = list();
    // Left with its first read on its way, then with one after it.
    for (const [read, said] of ["old", "older"].entries()) {
      show()();
      void changed();
      await answered(read, said);
      expect(state()).toMatchObject({ data: said, fetchStatus: "idle", isInvalidated: true });
      expect(reads).toHaveLength(read + 1);
    }
    show();
    expect(reads).toHaveLength(3);
  });

  it("is waited for by what said it changed", async () => {
    for (const how of ["invalidateQueries", "refetchQueries"] as const) {
      const { client, show, answered } = list();
      show();
      let done = false;
      void client[how]({ queryKey: ["list"] }).then(() => (done = true));
      await answered(0, "old");
      expect(done).toBe(false);
      await answered(1, "new");
      expect(done).toBe(true);
    }
  });

  it("isn't asked for again where the read on its way will do", async () => {
    const { client, reads, show, answered } = list();
    show();
    void client.refetchQueries({ queryKey: ["list"] }, { cancelRefetch: false });
    void client.invalidateQueries({ queryKey: ["list"] }, { cancelRefetch: false });
    await answered(0, "new");
    expect(reads).toHaveLength(1);
  });

  it("stays as it's shown where it's only marked, but for a first answer still to come", async () => {
    const { client, reads, show, state, answered } = list();
    const marked = () => void client.invalidateQueries({ queryKey: ["list"], refetchType: "none" });
    show();
    marked();
    await answered(0, "old");
    expect(reads).toHaveLength(2);
    marked();
    await answered(1, "shown");
    expect(state()).toMatchObject({ data: "shown", fetchStatus: "idle", isInvalidated: true });
    expect(reads).toHaveLength(2);
  });

  it("is said to be read before it's asked for again, for a page that waits for that", async () => {
    const { client, reads, changed, answered } = list();
    const said: string[] = [];
    new QueryObserver<string>(client, {
      queryKey: ["list"],
      queryFn: () => new Promise((answer) => reads.push({ answer, fail: () => {} })),
    }).subscribe(({ data, isFetching }) => said.push(`${data ?? "none"}${isFetching ? ", asking" : ""}`));
    void changed();
    await answered(0, "old");
    await answered(1, "new");
    expect(said.filter((one, i) => one !== said[i - 1])).toEqual(["none, asking", "old", "old, asking", "new"]);
  });

  /** What's put right in a list: `name` said to be changed, where it's there. */
  const right = (name: string) => (data: unknown) => {
    const was = data as { pages: { items: string[] }[] };
    if (!was.pages.some((page) => page.items.includes(name))) return data;
    const items = (from: string[]) => from.map((item) => (item === name ? `${name}, changed` : item));
    return { ...was, pages: was.pages.map((page) => ({ ...page, items: items(page.items) })) };
  };

  it("stays put right as a refresh under way answers from before the change", async () => {
    const { client, shown, reads, answered, items } = pages();
    await answered("", "one");
    void shown.refetch();
    putRight(client, ["paged"], right("one"));
    void client.invalidateQueries({ queryKey: ["paged"], refetchType: "none" });
    expect(items()).toEqual(["one, changed"]);
    await answered("", "one");
    expect(items()).toEqual(["one, changed"]);
    // Still asked for as it's next shown.
    expect(client.getQueryState(["paged"])).toMatchObject({ isInvalidated: true, fetchStatus: "idle" });
    // That read is from after the change: what it says stands.
    void shown.refetch();
    await answered("", "one");
    expect(items()).toEqual(["one"]);
    expect(reads).toHaveLength(3);
  });

  it("stays put right in the pages kept, and in the next one, as that page comes", async () => {
    onTestFinished(() => onlineManager.setOnline(true));
    const { client, shown, answered, reads, items } = pages();
    client.mount();
    onTestFinished(() => client.unmount());
    await answered("", "one");
    // Waiting for the network, it holds the first page as it was asked for.
    onlineManager.setOnline(false);
    void shown.fetchNextPage();
    putRight(client, ["paged"], right("one"));
    putRight(client, ["paged"], right("two"));
    onlineManager.setOnline(true);
    await vi.waitFor(() => expect(reads).toHaveLength(2));
    await answered("2", "two");
    expect(items()).toEqual(["one, changed", "two, changed"]);
  });

  it("is put right in what's shown alone where nothing is on its way, as old as it was", async () => {
    const { client, shown, answered, items } = pages();
    await answered("", "one");
    const { dataUpdatedAt } = client.getQueryState(["paged"])!;
    await new Promise((done) => setTimeout(done, 2));
    putRight(client, ["paged"], right("one"));
    expect(items()).toEqual(["one, changed"]);
    expect(client.getQueryState(["paged"])).toMatchObject({ dataUpdatedAt });
    void shown.refetch();
    await answered("", "one");
    expect(items()).toEqual(["one"]);
  });
});
