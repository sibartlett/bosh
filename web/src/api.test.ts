import { afterEach, expect, it, vi } from "vitest";
import { api, call, Failure } from "./api";
import { reachable } from "./offline/reach";
import { serve } from "./testing";

afterEach(() => vi.unstubAllGlobals());

type Answer = { status: number; body?: unknown; raw?: string; headers?: Record<string, string> };

/** The status of the failure a page hears of when its request is answered so: 0 is no answer from Bosh. */
async function heard(answer: Answer): Promise<number> {
  serve({ "GET /api/v1/works/w1": () => answer });
  const failure: unknown = await call(api.GET("/api/v1/works/{id}", { params: { path: { id: "w1" } } })).then(
    () => null,
    (error: unknown) => error,
  );
  expect(failure).toBeInstanceOf(Failure);
  return (failure as Failure).status;
}

const page = { raw: "<h1>Not here</h1>", headers: { "Content-Type": "text/html" } };

it("a proxy's own page, where it can't have Bosh's answer, is no answer", async () => {
  for (const status of [404, 500, 502, 503, 504, 521]) expect(await heard({ status, ...page }), `${status}`).toBe(0);
  // Nor is a page in place of what was asked for.
  expect(await heard({ status: 200, ...page })).toBe(0);
});

it("a refusal of Bosh's is never taken for no answer", async () => {
  const id = { "X-Request-Id": "0d4c2f5e-8a61-4b1e-9f2a-3c7d5e6f7a8b" };
  for (const status of [404, 500, 503]) {
    const body = { code: "not_found", message: "There's nothing here." };
    // By its error, though a proxy dropped the id; by its id, whatever the body came as.
    expect(await heard({ status, body }), `${status}`).toBe(status);
    expect(await heard({ status, body, headers: id }), `${status}`).toBe(status);
  }
  expect(await heard({ status: 404, ...page, headers: id })).toBe(404);
});

it("a sign-in proxy's refusal is passed on: it says nothing of whether Bosh answers", async () => {
  for (const status of [401, 403, 407]) expect(await heard({ status, ...page }), `${status}`).toBe(status);
});

it("Bosh isn't reached through a proxy that has nowhere to send its address", async () => {
  serve({ "GET /api/v1/server": () => ({ status: 404, ...page }) });
  expect(await reachable()).toBe(false);
});
