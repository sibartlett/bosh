import { afterEach, expect, it, vi } from "vitest";
import { fileBackground, handOver } from "./background";
import { sha256 } from "./chunks";
import { forgetStored, keptDownload, stored, storeKept } from "./testing";

vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual<typeof import("./kept")>()));

afterEach(() => {
  forgetStored();
  vi.unstubAllGlobals();
});

async function begun() {
  const chunks = await Promise.all(["abcd", "efgh", "ij"].map((part) => sha256(new TextEncoder().encode(part))));
  const kept = keptDownload({ bytes: 10, chunkBytes: 4, chunks, have: 1, attempt: "a", state: "collecting" });
  storeKept(kept);
  return kept;
}

it.each([
  ["p", "Show · Heat"],
  ["another", ""],
])("hands off only the remaining range with the title visible to %s", async (profile, title) => {
  const kept = await begun();
  kept.show = { id: "s", title: "Show", season: 1, number: 1 };
  const fetch = vi.fn();
  let quota = 11;
  const active = { postMessage: (_: unknown, [port]: MessagePort[]) => port!.postMessage(true) };
  vi.stubGlobal("navigator", {
    storage: { estimate: async () => ({ quota, usage: 0 }) },
    serviceWorker: { getRegistration: async () => ({ active, backgroundFetch: { fetch } }) },
  });
  const url = "https://example.test/file";
  expect(await handOver(kept, url, profile)).toBe(false);
  quota++;
  expect(await handOver(kept, url, profile)).toBe(true);
  const [id, [request], options] = fetch.mock.calls[0]!;
  expect(id).toBe("bosh-download:d1:a");
  expect(request.headers.get("Range")).toBe("bytes=4-");
  expect(options.downloadTotal).toBe(6);
  expect(options.title).toBe(title);
  expect(kept.title).toBe("Heat");
  expect(kept.show.title).toBe("Show");
});

it.each([
  ["efghij", "bytes 4-9/10", true],
  ["abcdefghij", null, true],
  ["efghij", "bytes 5-9/10", false],
  ["BAD!ij", "bytes 4-9/10", false],
] as const)("files checked chunks from %s at %s without rewriting the first", async (body, range, ok) => {
  await begun();
  const id = "bosh-download:d1:a";
  const response = new Response(body, range ? { status: 206, headers: { "Content-Range": range } } : {});
  expect(
    await fileBackground(id, {
      id,
      abort: async () => false,
      matchAll: async () => [{ responseReady: Promise.resolve(response) }],
    }),
  ).toBe(ok);
  expect(stored.files.has("d1/000000.part")).toBe(false);
  expect(stored.files.size).toBe(ok ? 2 : 0);
  expect(stored.kept.get("d1")).toMatchObject({ have: ok ? 3 : 1, state: "collecting" });
});

it("ignores a late event from another attempt before reading any bytes", async () => {
  await begun();
  const id = "bosh-download:d1:previous";
  const matchAll = vi.fn();
  expect(await fileBackground(id, { id, abort: async () => false, matchAll })).toBe(false);
  expect(matchAll).not.toHaveBeenCalled();
});
