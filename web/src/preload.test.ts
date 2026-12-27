import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { __vitePreload as preload } from "./preload";

const links = () => [...document.head.querySelectorAll("link")];
const names = () => links().map((link) => new URL(link.href).pathname);
const settle = () => new Promise((resolve) => setTimeout(resolve));
/** What the browser says of a file asked for. */
async function answer(name: string, how: "load" | "error") {
  const link = links().find((asked) => asked.href.endsWith(name));
  link!.dispatchEvent(new Event(how));
  await settle();
}

/** The script asked for a second time, not by a link. */
const again = vi.fn<typeof fetch>();
beforeEach(() => {
  again.mockReset().mockRejectedValue(new TypeError("Failed to fetch"));
  vi.stubGlobal("fetch", again);
});
afterEach(() => document.head.replaceChildren());

test("a part's code runs once every file it needs has come", async () => {
  const load = vi.fn(async () => "shown");
  const part = preload(load, ["a.js", "a.css"]);
  expect(names()).toEqual(["/a.js", "/a.css"]);
  await answer("a.js", "load");
  expect(load).not.toHaveBeenCalled();
  await answer("a.css", "load");
  await expect(part).resolves.toBe("shown");
  // Already here: not asked for again.
  await expect(preload(load, ["a.js", "a.css"])).resolves.toBe("shown");
  expect(links()).toHaveLength(2);
});

test.each(["b.js", "b.css"])("%s, dropped twice, is asked for again with the next import", async (name) => {
  const load = vi.fn(async () => "shown");
  const failed = expect(preload(load, [name])).rejects.toThrow("preload failed");
  await answer(name, "error");
  if (name === "b.css") await answer(name, "error");
  await failed;
  expect(again).toHaveBeenCalledTimes(name === "b.js" ? 1 : 0);
  expect(load).not.toHaveBeenCalled();
  expect(links()).toHaveLength(0);
  // Another part that needs it waits for it too.
  const other = `with-${name}.js`;
  const parts = [preload(load, [name]), preload(load, [name, other])];
  expect(names()).toEqual([`/${name}`, `/${other}`]);
  await answer(other, "load");
  expect(load).not.toHaveBeenCalled();
  await answer(`/${name}`, "load");
  await expect(Promise.all(parts)).resolves.toEqual(["shown", "shown"]);
});

const script = { headers: { "Content-Type": "text/javascript; charset=utf-8" } };

test("a script a link won't ask for again is fetched", async () => {
  again.mockResolvedValue(new Response("export {}", script));
  const part = preload(async () => "shown", ["f.js"]);
  await answer("f.js", "error");
  await expect(part).resolves.toBe("shown");
  expect(again).toHaveBeenCalledExactlyOnceWith("/f.js");
});

test.each([
  ["gone from the server", () => new Response("", { ...script, status: 404 })],
  ["a sign-in page", () => new Response("<!doctype html>", { headers: { "Content-Type": "text/html" } })],
  ["cut off partway", () => new Response(new ReadableStream({ start: (body) => body.error(new TypeError()) }), script)],
])("a script fetched and %s didn't come", async (_, answered) => {
  again.mockResolvedValue(answered());
  const load = vi.fn(async () => "shown");
  const failed = expect(preload(load, ["g.js"])).rejects.toThrow("preload failed");
  await answer("g.js", "error");
  await failed;
  expect(load).not.toHaveBeenCalled();
});

test("a part isn't held up, or stopped, by a file only another needs", async () => {
  const other = preload(async () => "other", ["d.css"]);
  await expect(preload(async () => "shown", [])).resolves.toBe("shown");
  const failed = expect(other).rejects.toThrow();
  await answer("d.css", "error");
  await answer("d.css", "error");
  await failed;
  await expect(preload(async () => "shown")).resolves.toBe("shown");
});

test("a file the page came with isn't asked for", async () => {
  document.head.innerHTML = '<link rel="modulepreload" href="/e.js">';
  await expect(preload(async () => "shown", ["e.js"])).resolves.toBe("shown");
  expect(links()).toHaveLength(1);
});
