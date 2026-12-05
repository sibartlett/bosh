import { QueryClient, type InfiniteData } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { refreshList } from "./myList";

type Page = { items: { id: string; in_my_list?: boolean }[] };

function grid(client: QueryClient) {
  client.setQueryData<InfiniteData<Page, string>>(["works", "l1"], {
    pages: [{ items: [{ id: "a", in_my_list: false }] }, { items: [{ id: "b", in_my_list: false }] }],
    pageParams: ["", "x"],
  });
}

describe("refreshList", () => {
  it("puts a change made here right into a library's grid, without asking for its pages again", async () => {
    const client = new QueryClient();
    grid(client);
    const fetched = vi.spyOn(client, "fetchQuery");
    await refreshList(client, "b", true);
    const data = client.getQueryData<InfiniteData<Page, string>>(["works", "l1"]);
    expect(data?.pages[1]?.items[0]?.in_my_list).toBe(true);
    expect(data?.pages[0]?.items[0]?.in_my_list).toBe(false);
    expect(fetched).not.toHaveBeenCalled();
    expect(client.getQueryState(["works", "l1"])?.isInvalidated).toBe(true);
  });

  it("asks for the work's page for a change made elsewhere, and puts its answer in the grid", async () => {
    const client = new QueryClient();
    grid(client);
    const fetched = vi.spyOn(client, "fetchQuery").mockResolvedValue({ in_my_list: true });
    await refreshList(client, "a");
    expect(fetched).toHaveBeenCalledTimes(1);
    const data = client.getQueryData<InfiniteData<Page, string>>(["works", "l1"]);
    expect(data?.pages[0]?.items[0]?.in_my_list).toBe(true);
  });

  it("asks for nothing more when no grid shows the work", async () => {
    const client = new QueryClient();
    grid(client);
    const fetched = vi.spyOn(client, "fetchQuery");
    await refreshList(client, "zzz");
    expect(fetched).not.toHaveBeenCalled();
  });
});
