// The demo starts dark once per browser, then what's chosen holds (README.md#media-and-live-tv); the web
// client a server sends follows the system (web/src/account/appearance.test.tsx).
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { demoStorageKey } from "./clock";

const html = readFileSync(new URL("index.html", import.meta.url), "utf8");
const seed = html.match(/<script>([\s\S]*?)<\/script>/)![1]!;
// The web client's, which `bun run public` copies beside the demo's page.
const theme = readFileSync(new URL("../web/public/theme.js", import.meta.url), "utf8");

type Storage = { getItem(name: string): string | null; setItem(name: string, value: string): void };
const kept = (stored: Map<string, string>): Storage => ({
  getItem: (name) => stored.get(name) ?? null,
  setItem: (name, value) => void stored.set(name, value),
});
const refuse = () => {
  throw new Error("refused");
};

/** A page load at `path`, as index.html runs its scripts, with `storage`: the root's attributes as drawn. */
function draw(storage: Storage, path = "/demo/") {
  const dataset: Record<string, string> = {};
  const document = {
    documentElement: { dataset },
    currentScript: { src: "https://bosh.media/demo/theme.js" },
  };
  for (const script of [seed, theme]) {
    new Function("localStorage", "document", "location", script)(storage, document, { pathname: path });
  }
  return dataset;
}

/** A page load with `stored` kept: light or dark, as drawn. */
const load = (stored: Map<string, string> | "refused") =>
  draw(stored === "refused" ? { getItem: refuse, setItem: refuse } : kept(stored)).theme;

test("a first visit is dark from the first paint, and stays dark", () => {
  const stored = new Map<string, string>();
  expect(load(stored)).toBe("dark");
  expect(load(stored)).toBe("dark");
  expect(stored.get("bosh-theme")).toBe("dark");
});

test("Light or Dark, once chosen, holds", () => {
  for (const choice of ["light", "dark"]) {
    const stored = new Map<string, string>();
    load(stored);
    stored.set("bosh-theme", choice);
    expect(load(stored)).toBe(choice);
  }
});

test("System, once chosen, follows the system on every load after", () => {
  const stored = new Map<string, string>();
  load(stored);
  // Appearance keeps System as no choice at all (web/src/shell/theme.ts).
  stored.delete("bosh-theme");
  expect(load(stored)).toBeUndefined();
  expect(load(stored)).toBeUndefined();
});

test("Light, chosen before the demo started dark, holds", () => {
  expect(load(new Map([["bosh-theme", "light"]]))).toBe("light");
});

test("a visitor from before the demo started dark keeps System", () => {
  expect(load(new Map([[`${demoStorageKey}:birthday`, "{}"]]))).toBeUndefined();
});

test("with storage refused, the page follows the system, as Appearance says", () => {
  expect(load("refused")).toBeUndefined();
});

test("the demo's page runs them in its head, before its styles and the app, the seed first", () => {
  const at = html.indexOf("<script>");
  expect(at).toBeLessThan(html.indexOf('<script src="/theme.js">'));
  expect(html.indexOf('<script src="/theme.js">')).toBeLessThan(html.indexOf("</head>"));
  // Beside the structured data, which nothing runs.
  expect(html.match(/<script\b(?! type="application\/ld\+json")/g)).toHaveLength(3);
  expect(html.slice(0, at)).not.toMatch(/<link rel="stylesheet"|<script/);
});

test("a choice kept when storage refuses new ones still holds", () => {
  const stored = new Map([["bosh-theme", "light"]]);
  expect(draw({ ...kept(stored), setItem: refuse }).theme).toBe("light");
});

test("the last profile's theme, font set and text size are drawn before the page is", () => {
  const stored = new Map([["bosh-look", JSON.stringify({ theme: "plum", fonts: "marquee", size: "larger" })]]);
  for (const path of ["/demo/", "/demo/works/sintel", "/demo/account/profiles"]) {
    expect(draw(kept(stored), path)).toEqual({ theme: "dark", palette: "plum", fonts: "marquee", size: "larger" });
  }
});

test("Who's watching? stays Bosh's own, below the demo's folder too", () => {
  const stored = new Map([["bosh-look", JSON.stringify({ theme: "plum", fonts: "marquee", size: "larger" })]]);
  for (const path of ["/demo/profiles", "/demo/profiles/demo-riley"]) {
    expect(draw(kept(stored), path)).toEqual({ theme: "dark", beforeProfile: "" });
  }
});
