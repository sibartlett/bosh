// Whether a work waits in Needs a match, while the list is asked for and
// when it can't be had.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, expect, test, vi } from "vitest";
import { serve } from "./testing";
import { useWaiting } from "./waiting";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

/** `useWaiting` for an administrator, with the client's own retries, slowed. */
function waitingFor(work: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: 3, retryDelay: 60_000 } } });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  return renderHook(() => useWaiting(true)(work), { wrapper });
}

test("a failing list isn't waited for while it's asked again: the work is on its way", async () => {
  serve({
    "GET /api/v1/libraries/needs-match": () => ({ status: 500, body: { code: "internal", message: "Not today." } }),
  });
  const { result } = waitingFor("w1");
  expect(result.current).toBeUndefined();
  await waitFor(() => expect(result.current).toBe(false));
});

test("a work listed waits; one not listed doesn't", async () => {
  serve({ "GET /api/v1/libraries/needs-match": () => ({ status: 200, body: { total: 1, items: [{ id: "w1" }] } }) });
  const listed = waitingFor("w1");
  await waitFor(() => expect(listed.result.current).toBe(true));
  const other = waitingFor("w2");
  await waitFor(() => expect(other.result.current).toBe(false));
});

test("it reads the newest page of the most a page holds, once", async () => {
  const asked: string[] = [];
  serve({
    "GET /api/v1/libraries/needs-match": (_, url) => {
      asked.push(url.search);
      return { status: 200, body: { total: 300, next: "n1", items: [{ id: "w1" }] } };
    },
  });
  const { result } = waitingFor("w1");
  await waitFor(() => expect(result.current).toBe(true));
  expect(asked).toEqual(["?limit=200"]);
});

test("anyone but an administrator never waits, and isn't asked", () => {
  const sent = serve({});
  const client = new QueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const { result } = renderHook(() => useWaiting(false)("w1"), { wrapper });
  expect(result.current).toBe(false);
  expect(sent).toHaveLength(0);
});
