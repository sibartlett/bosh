import { QueryClient, QueryObserver, type InfiniteData } from "@tanstack/react-query";
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { api } from "../api";
import { newQueryClient } from "../queries";
import { refreshList } from "./myList";

type Page = { items: { id: string; in_my_list?: boolean }[] };

function grid(client: QueryClient) {
  client.setQueryData<InfiniteData<Page, string>>(["works", "l1"], {
    pages: [{ items: [{ id: "a", in_my_list: false }] }, { items: [{ id: "b", in_my_list: false }] }],
    pageParams: ["", "x"],
  });
}

/** What the work's page says of My List, asked for. */
const answers = (in_my_list: boolean) =>
  vi.spyOn(api, "GET").mockResolvedValue({ data: { in_my_list }, response: new Response() } as never);

describe("refreshList", () => {
  afterEach(() => vi.restoreAllMocks());

  it("puts a change made here right into a library's grid, without asking for its pages again", async () => {
    const client = new QueryClient();
    grid(client);
    const read = vi.spyOn(api, "GET");
    await refreshList(client, "b", true);
    const data = client.getQueryData<InfiniteData<Page, string>>(["works", "l1"]);
    expect(data?.pages[1]?.items[0]?.in_my_list).toBe(true);
    expect(data?.pages[0]?.items[0]?.in_my_list).toBe(false);
    expect(read).not.toHaveBeenCalled();
    expect(client.getQueryState(["works", "l1"])?.isInvalidated).toBe(true);
  });

  it("asks for the work's page for a change made elsewhere, and puts its answer in the grid", async () => {
    const client = new QueryClient();
    grid(client);
    const read = answers(true);
    await refreshList(client, "a");
    expect(read).toHaveBeenCalledTimes(1);
    const data = client.getQueryData<InfiniteData<Page, string>>(["works", "l1"]);
    expect(data?.pages[0]?.items[0]?.in_my_list).toBe(true);
  });

  it("asks for nothing more when no grid shows the work", async () => {
    const client = new QueryClient();
    grid(client);
    const read = vi.spyOn(api, "GET");
    await refreshList(client, "zzz");
    expect(read).not.toHaveBeenCalled();
  });

  /** A grid that shows `shown` while it's asked for again; its answer, from before any change, shows `b`. */
  function refreshing(shown: string) {
    const client = newQueryClient();
    onTestFinished(() => client.clear());
    const page = (id: string) => ({ pages: [{ items: [{ id, in_my_list: false }] }], pageParams: [""] });
    client.setQueryData(["works", "l1"], page(shown), { updatedAt: 1 });
    let answer = () => {};
    const queryFn = () => new Promise<unknown>((done) => (answer = () => done(page("b"))));
    onTestFinished(new QueryObserver(client, { queryKey: ["works", "l1"], queryFn }).subscribe(() => {}));
    const listed = () => client.getQueryData<InfiniteData<Page>>(["works", "l1"])!.pages[0]!.items[0];
    const answered = async () => {
      answer();
      await vi.waitFor(() => expect(client.isFetching({ queryKey: ["works"] })).toBe(0));
    };
    return { client, listed, answered };
  }

  it("keeps a change made here in a grid whose refresh under way answers from before it", async () => {
    const { client, listed, answered } = refreshing("b");
    await refreshList(client, "b", true);
    expect(listed()).toEqual({ id: "b", in_my_list: true });
    await answered();
    expect(listed()).toEqual({ id: "b", in_my_list: true });
    expect(client.getQueryState(["works", "l1"])).toMatchObject({ isInvalidated: true });
  });

  it("puts a change made elsewhere in a grid that gets its card only as its refresh answers", async () => {
    const { client, listed, answered } = refreshing("a");
    answers(true);
    await refreshList(client, "b");
    await answered();
    expect(listed()).toEqual({ id: "b", in_my_list: true });
  });

  it("doesn't take an answer about the title that was asked for before the change", async () => {
    const { client, listed, answered } = refreshing("b");
    let old = () => {};
    const queryFn = () => new Promise((done) => (old = () => done({ in_my_list: false })));
    void client.fetchQuery({ queryKey: ["work", "b"], queryFn });
    answers(true);
    const refreshed = refreshList(client, "b");
    old();
    await refreshed;
    await answered();
    expect(listed()).toEqual({ id: "b", in_my_list: true });
  });

  it("goes by the last of two changes, whichever answer comes first", async () => {
    const { client, listed } = refreshing("b");
    // One before both, answered.
    answers(true);
    await refreshList(client, "b");
    const reads: ((in_my_list: boolean) => void)[] = [];
    vi.spyOn(api, "GET").mockImplementation(
      (() =>
        new Promise((done) =>
          reads.push((in_my_list) => done({ data: { in_my_list }, response: new Response() })),
        )) as never,
    );
    const added = refreshList(client, "b");
    await vi.waitFor(() => expect(reads).toHaveLength(1));
    const removed = refreshList(client, "b");
    await vi.waitFor(() => expect(reads).toHaveLength(2));
    reads[1]!(false);
    await removed;
    reads[0]!(true);
    await added;
    expect(listed()).toEqual({ id: "b", in_my_list: false });
  });
});
