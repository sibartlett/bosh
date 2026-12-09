// The demo starts dark once per browser, then what's chosen holds (README.md#media-and-live-tv); the web
// client a server sends follows the system (web/src/account/appearance.test.tsx).
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { demoStorageKey } from "./clock";

const html = readFileSync(new URL("index.html", import.meta.url), "utf8");
const seed = html.match(/<script>([\s\S]*?)<\/script>/)![1]!;

/** A page load with `stored` kept: what it draws. */
function load(stored: Map<string, string> | "refused") {
  const refuse = () => {
    throw new Error("refused");
  };
  const localStorage =
    stored === "refused"
      ? { getItem: refuse, setItem: refuse }
      : { getItem: (name: string) => stored.get(name) ?? null, setItem: stored.set.bind(stored) };
  const document = { documentElement: { dataset: {} as Record<string, string> } };
  new Function("localStorage", "document", seed)(localStorage, document);
  return document.documentElement.dataset.theme;
}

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

test("the demo's page runs it in its head, before its styles and the app", () => {
  const at = html.indexOf("<script>");
  expect(at).toBeLessThan(html.indexOf("</head>"));
  expect(html.match(/<script\b/g)).toHaveLength(2);
  expect(html.slice(0, at)).not.toMatch(/<link rel="stylesheet"|<script/);
});

test("a choice kept when storage refuses new ones still holds", () => {
  const stored = new Map([["bosh-theme", "light"]]);
  const localStorage = {
    getItem: (name: string) => stored.get(name) ?? null,
    setItem: () => {
      throw new Error("full");
    },
  };
  const document = { documentElement: { dataset: {} as Record<string, string> } };
  new Function("localStorage", "document", seed)(localStorage, document);
  expect(document.documentElement.dataset.theme).toBe("light");
});
