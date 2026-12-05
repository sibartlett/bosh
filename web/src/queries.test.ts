import { describe, expect, it } from "vitest";
import { FRESH_FOR, newQueryClient } from "./queries";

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
