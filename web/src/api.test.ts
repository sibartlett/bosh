import { onlineManager } from "@tanstack/react-query";
import { afterEach, expect, it, onTestFinished, vi } from "vitest";
import { api, call, Failure, mayBeDone } from "./api";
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
  // Though it gives its page an id, as Bosh does its answers.
  expect(await heard({ status: 404, ...page, headers: { ...page.headers, "X-Request-Id": "r1" } })).toBe(0);
  // Nor is a page in place of what was asked for.
  expect(await heard({ status: 200, ...page })).toBe(0);
});

it("a refusal of Bosh's is never taken for no answer", async () => {
  for (const status of [404, 500, 503]) {
    const body = { code: "not_found", message: "There's nothing here." };
    expect(await heard({ status, body }), `${status}`).toBe(status);
  }
});

it("a sign-in proxy's refusal is passed on: it says nothing of whether Bosh answers", async () => {
  for (const status of [401, 403, 407]) expect(await heard({ status, ...page }), `${status}`).toBe(status);
});

it("Bosh isn't reached through a proxy that has nowhere to send its address", async () => {
  serve({ "GET /api/v1/server": () => ({ status: 404, ...page }) });
  expect(await reachable()).toBe(false);
});

it("what's asked with no connection was never sent; asked as the connection goes, it may have been done", async () => {
  onTestFinished(() => onlineManager.setOnline(true));
  const lost: (() => void)[] = [];
  const fetching = () => new Promise((_, fail) => lost.push(() => fail(new TypeError("Failed to fetch"))));
  vi.stubGlobal("fetch", fetching);
  const asked = async (connected: { before: boolean; after: boolean }) => {
    onlineManager.setOnline(connected.before);
    const answer = call(api.POST("/api/v1/auth/sign-out")).catch((error: unknown) => error);
    await vi.waitFor(() => expect(lost).toHaveLength(1));
    onlineManager.setOnline(connected.after);
    lost.pop()!();
    return mayBeDone(await answer);
  };
  expect(await asked({ before: false, after: true })).toBe(false);
  expect(await asked({ before: true, after: false })).toBe(true);
  // One on this computer answers with no network, whatever its address: it may have been done there too.
  serve({ "GET /api/v1/server": () => ({ status: 200, body: { version: "1" } }) });
  await call(api.GET("/api/v1/server"));
  vi.stubGlobal("fetch", fetching);
  expect(await asked({ before: false, after: false })).toBe(true);
  onlineManager.setOnline(true);
  serve({ "GET /api/v1/server": () => ({ status: 200, body: { version: "1" } }) });
  await call(api.GET("/api/v1/server"));
  vi.stubGlobal("fetch", fetching);
  expect(await asked({ before: false, after: false })).toBe(false);
  vi.stubGlobal("location", { hostname: "localhost" });
  expect(await asked({ before: false, after: false })).toBe(true);
  // Something in front of Bosh answered, so it left.
  serve({ "POST /api/v1/auth/sign-out": () => ({ status: 502 }) });
  expect(mayBeDone(await call(api.POST("/api/v1/auth/sign-out")).catch((error: unknown) => error))).toBe(true);
});
